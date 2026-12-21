//! 11-integration health hub (`GET /api/v1/integrations/health`).
//!
//! Runs bounded, concurrent probes (2s per probe, 10s TTL cache) across all
//! external credentials, bridges, vaults, and MCP servers while strictly
//! preserving `SEC-10`: zero tokens, secrets, or pairing codes ever appear in
//! [`IntegrationStatus`] payloads or logs.

use std::collections::BTreeSet;
use std::fs::{self, OpenOptions};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use std::time::{Duration, Instant, UNIX_EPOCH};

use reqwest::redirect::Policy as RedirectPolicy;
use serde::{Deserialize, Serialize};
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::process::Command;

use crate::bridge::protocol::{
    BridgeEvent, BridgeRequest, MAX_BRIDGE_LINE, PlatformState, encode as encode_bridge,
};
use crate::config::OAuthProviderConfig;
use crate::daemon::DaemonServices;
use crate::lines::{self, Line};
use crate::protocol::{AgentState, McpOAuthWarningKind};
use crate::store::{self, DeviceRole};

const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
const HEALTH_CACHE_TTL: Duration = Duration::from_secs(10);
const EXPIRING_SOON_MS: i64 = 24 * 60 * 60 * 1000;
const MAX_TOKEN_INSPECT_BYTES: u64 = 128 * 1024;
const MAX_MCP_OAUTH_INSPECT_BYTES: u64 = 2 * 1024 * 1024;

/// Canonical identifier for each of the 11 monitored integrations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IntegrationId {
    Agy,
    Claude,
    GoogleWorkspace,
    Linear,
    Spotify,
    Whatsapp,
    Signal,
    Tablet,
    VpnGitlab,
    Obsidian,
    McpSlack,
}

/// High-level health state of an integration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IntegrationState {
    Ok,
    Warn,
    AuthRequired,
    Offline,
    Unconfigured,
}

/// Action supported by the dashboard Connections view for an integration.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IntegrationActionKind {
    None,
    AgyLogin,
    ClaudeToken,
    OAuth,
    QrPair,
    TabletCode,
    ExternalLink,
}

/// Secret-free diagnostic status row for one integration.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IntegrationStatus {
    pub id: IntegrationId,
    pub name: String,
    pub state: IntegrationState,
    pub summary: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expires_at_ms: Option<i64>,
    pub action_kind: IntegrationActionKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action_url: Option<String>,
    pub last_checked_ms: i64,
}

/// Short-lived TTL cache (10s) around [`probe_all_integrations`].
pub struct HealthCache {
    ttl: Duration,
    entry: Mutex<Option<(Instant, Vec<IntegrationStatus>)>>,
}

impl Default for HealthCache {
    fn default() -> Self {
        Self::new()
    }
}

impl HealthCache {
    pub fn new() -> Self {
        Self {
            ttl: HEALTH_CACHE_TTL,
            entry: Mutex::new(None),
        }
    }

    /// Drop any cached snapshot so the next request probes fresh state.
    pub fn invalidate(&self) {
        if let Ok(mut guard) = self.entry.lock() {
            *guard = None;
        }
    }

    /// Return cached integration statuses if fresh (< 10s), otherwise probe now.
    pub(crate) async fn get_or_probe(&self, svc: &DaemonServices) -> Vec<IntegrationStatus> {
        if let Ok(guard) = self.entry.lock()
            && let Some((at, ref list)) = *guard
            && at.elapsed() < self.ttl
        {
            return list.clone();
        }
        let fresh = probe_all_integrations(svc).await;
        if let Ok(mut guard) = self.entry.lock() {
            *guard = Some((Instant::now(), fresh.clone()));
        }
        fresh
    }
}

/// Probe all 11 integrations concurrently with a strict 2-second cap per probe.
pub(crate) async fn probe_all_integrations(svc: &DaemonServices) -> Vec<IntegrationStatus> {
    let now_ms = store::unix_timestamp_ms();
    let (
        agy,
        claude,
        google_workspace,
        linear,
        spotify,
        messenger_pair,
        tablet,
        vpn_gitlab,
        obsidian,
        mcp_slack,
    ) = tokio::join!(
        probe_agy(svc, now_ms),
        probe_claude(svc, now_ms),
        probe_google_workspace(svc, now_ms),
        probe_linear(svc, now_ms),
        probe_spotify(svc, now_ms),
        probe_messengers(svc, now_ms),
        probe_tablet(svc, now_ms),
        probe_vpn_gitlab(svc, now_ms),
        probe_obsidian(svc, now_ms),
        probe_mcp_slack(svc, now_ms),
    );
    let (whatsapp, signal) = messenger_pair;

    vec![
        agy,
        claude,
        google_workspace,
        linear,
        spotify,
        whatsapp,
        signal,
        tablet,
        vpn_gitlab,
        obsidian,
        mcp_slack,
    ]
}

async fn probe_agy(svc: &DaemonServices, now_ms: i64) -> IntegrationStatus {
    let st = svc.handle.status();
    let (state, summary, action_kind) = match st.agent {
        AgentState::Ready => (
            IntegrationState::Ok,
            "Agent warm and ready".to_string(),
            IntegrationActionKind::AgyLogin,
        ),
        AgentState::Starting => (
            IntegrationState::Warn,
            "Agent starting".to_string(),
            IntegrationActionKind::AgyLogin,
        ),
        AgentState::Locked => (
            IntegrationState::AuthRequired,
            "Keyring locked; authentication required".to_string(),
            IntegrationActionKind::AgyLogin,
        ),
        AgentState::Down => (
            IntegrationState::Offline,
            "Agent stopped or authentication required".to_string(),
            IntegrationActionKind::AgyLogin,
        ),
    };
    IntegrationStatus {
        id: IntegrationId::Agy,
        name: "Antigravity (agy)".to_string(),
        state,
        summary,
        expires_at_ms: None,
        action_kind,
        action_url: None,
        last_checked_ms: now_ms,
    }
}

async fn probe_claude(svc: &DaemonServices, now_ms: i64) -> IntegrationStatus {
    let path = svc
        .config
        .server
        .integrations
        .claude_oauth_token_file
        .clone()
        .or_else(|| svc.config.coding.sandbox.claude_oauth_token_file.clone());
    let Some(token_path) = path else {
        return IntegrationStatus {
            id: IntegrationId::Claude,
            name: "Claude Code".to_string(),
            state: IntegrationState::Unconfigured,
            summary: "Not configured".to_string(),
            expires_at_ms: None,
            action_kind: IntegrationActionKind::None,
            action_url: None,
            last_checked_ms: now_ms,
        };
    };

    let inspected = tokio::task::spawn_blocking(move || inspect_token_file(&token_path))
        .await
        .unwrap_or(TokenFileInspection::Unreadable);

    let (state, summary, expires_at_ms) = match inspected {
        TokenFileInspection::Missing => (
            IntegrationState::AuthRequired,
            "OAuth token not configured".to_string(),
            None,
        ),
        TokenFileInspection::Empty => (
            IntegrationState::AuthRequired,
            "OAuth token file is empty".to_string(),
            None,
        ),
        TokenFileInspection::Unreadable => (
            IntegrationState::Warn,
            "OAuth token file unreadable".to_string(),
            None,
        ),
        TokenFileInspection::Opaque => (
            IntegrationState::Ok,
            "OAuth token configured".to_string(),
            None,
        ),
        TokenFileInspection::Json {
            expires_at_ms,
            has_refresh_token,
        } => classify_expiry(expires_at_ms, has_refresh_token, now_ms, "OAuth token"),
    };

    IntegrationStatus {
        id: IntegrationId::Claude,
        name: "Claude Code".to_string(),
        state,
        summary,
        expires_at_ms,
        action_kind: IntegrationActionKind::ClaudeToken,
        action_url: None,
        last_checked_ms: now_ms,
    }
}

const GOOGLE_WORKSPACE_KEYS: &[&str] = &["google_workspace", "google-workspace"];

fn resolve_google_workspace_credentials_dir(
    config: &crate::config::Config,
    state_dir: &Path,
) -> (PathBuf, bool) {
    let mcp_server = GOOGLE_WORKSPACE_KEYS
        .iter()
        .find_map(|k| config.mcp.get(*k))
        .filter(|s| s.enabled);

    let configured_via_mcp = mcp_server.is_some();
    let creds_dir = mcp_server
        .and_then(|s| s.env.get("WORKSPACE_MCP_CREDENTIALS_DIR"))
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| state_dir.join("google-workspace-mcp").join("credentials"));

    (creds_dir, configured_via_mcp)
}

async fn probe_google_workspace(svc: &DaemonServices, now_ms: i64) -> IntegrationStatus {
    if GOOGLE_WORKSPACE_KEYS
        .iter()
        .any(|k| svc.config.server.oauth.contains_key(*k))
    {
        return probe_oauth_integration(
            svc,
            IntegrationId::GoogleWorkspace,
            "Google Workspace",
            GOOGLE_WORKSPACE_KEYS,
            now_ms,
        )
        .await;
    }

    let (creds_dir, configured_via_mcp) =
        resolve_google_workspace_credentials_dir(&svc.config, &svc.state_dir);

    tokio::task::spawn_blocking(move || {
        inspect_google_workspace_credentials_dir(&creds_dir, configured_via_mcp, now_ms)
    })
    .await
    .unwrap_or_else(|_| IntegrationStatus {
        id: IntegrationId::GoogleWorkspace,
        name: "Google Workspace".to_string(),
        state: IntegrationState::Warn,
        summary: "Credentials directory unreadable".to_string(),
        expires_at_ms: None,
        action_kind: IntegrationActionKind::None,
        action_url: None,
        last_checked_ms: now_ms,
    })
}

/// Strictly read-only inspection of a `google-workspace-mcp` credentials
/// directory. NEVER returns or logs token strings, client secrets, or
/// account email addresses (`SEC-10`).
fn inspect_google_workspace_credentials_dir(
    dir: &Path,
    configured_via_mcp: bool,
    now_ms: i64,
) -> IntegrationStatus {
    let entries = match fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let (state, summary) = if configured_via_mcp {
                (
                    IntegrationState::AuthRequired,
                    "Run google-workspace-auth to connect accounts",
                )
            } else {
                (IntegrationState::Unconfigured, "Not configured")
            };
            return IntegrationStatus {
                id: IntegrationId::GoogleWorkspace,
                name: "Google Workspace".to_string(),
                state,
                summary: summary.to_string(),
                expires_at_ms: None,
                action_kind: IntegrationActionKind::None,
                action_url: None,
                last_checked_ms: now_ms,
            };
        }
        Err(_) => {
            return IntegrationStatus {
                id: IntegrationId::GoogleWorkspace,
                name: "Google Workspace".to_string(),
                state: IntegrationState::Warn,
                summary: "Credentials directory unreadable".to_string(),
                expires_at_ms: None,
                action_kind: IntegrationActionKind::None,
                action_url: None,
                last_checked_ms: now_ms,
            };
        }
    };

    let mut account_count: usize = 0;
    let mut earliest_expiry_ms: Option<i64> = None;

    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        // Skip hidden/temp files and google-workspace-mcp's transient PKCE state file.
        if name.starts_with('.') || name == "oauth_states.json" || !name.ends_with(".json") {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if !meta.is_file() || meta.len() == 0 {
            continue;
        }
        if let TokenFileInspection::Json { expires_at_ms, .. } = inspect_token_file(&path) {
            account_count += 1;
            if let Some(exp) = expires_at_ms {
                earliest_expiry_ms = Some(match earliest_expiry_ms {
                    Some(prev) => prev.min(exp),
                    None => exp,
                });
            }
        }
    }

    if account_count > 0 {
        IntegrationStatus {
            id: IntegrationId::GoogleWorkspace,
            name: "Google Workspace".to_string(),
            state: IntegrationState::Ok,
            summary: format!("{account_count} account(s) authenticated"),
            expires_at_ms: earliest_expiry_ms,
            action_kind: IntegrationActionKind::None,
            action_url: None,
            last_checked_ms: now_ms,
        }
    } else {
        IntegrationStatus {
            id: IntegrationId::GoogleWorkspace,
            name: "Google Workspace".to_string(),
            state: IntegrationState::AuthRequired,
            summary: "Run google-workspace-auth to connect accounts".to_string(),
            expires_at_ms: None,
            action_kind: IntegrationActionKind::None,
            action_url: None,
            last_checked_ms: now_ms,
        }
    }
}

async fn probe_linear(svc: &DaemonServices, now_ms: i64) -> IntegrationStatus {
    if svc.config.server.oauth.contains_key("linear") {
        return probe_oauth_integration(svc, IntegrationId::Linear, "Linear", &["linear"], now_ms)
            .await;
    }

    let cfg = svc.config.clone();
    let sd = svc.state_dir.clone();
    tokio::task::spawn_blocking(move || inspect_linear_mcp(&cfg, &sd, now_ms))
        .await
        .unwrap_or_else(|_| IntegrationStatus {
            id: IntegrationId::Linear,
            name: "Linear".to_string(),
            state: IntegrationState::Warn,
            summary: "Linear MCP OAuth inspection failed".to_string(),
            expires_at_ms: None,
            action_kind: IntegrationActionKind::AgyLogin,
            action_url: None,
            last_checked_ms: now_ms,
        })
}

fn find_enabled_linear_mcp_server(
    config: &crate::config::Config,
) -> Option<(&str, &crate::config::McpServer)> {
    if let Some((name, server)) = config.mcp.get_key_value("linear")
        && server.enabled
    {
        return Some((name.as_str(), server));
    }
    config.mcp.iter().find_map(|(name, server)| {
        if server.enabled
            && (name.eq_ignore_ascii_case("linear")
                || server.url.to_ascii_lowercase().contains("linear.app"))
        {
            Some((name.as_str(), server))
        } else {
            None
        }
    })
}

enum McpTokenEntryStatus {
    Found { expires_at_ms: Option<i64> },
    Missing,
    Unreadable,
}

/// Strictly read-only metadata lookup for a single MCP server entry inside
/// `mcp_oauth_tokens.json` (`<state_dir>/agy/antigravity-cli/mcp_oauth_tokens.json`
/// or `config.agent.mcp_oauth_tokens_file`). Checks only key presence and
/// expiry metadata — NEVER retains, logs, or returns token strings (`SEC-10`).
fn inspect_mcp_oauth_token_entry(
    config: &crate::config::Config,
    state_dir: &Path,
    server_url: &str,
) -> McpTokenEntryStatus {
    let mut candidates = vec![
        state_dir
            .join("agy")
            .join("antigravity-cli")
            .join("mcp_oauth_tokens.json"),
    ];
    if !config.agent.mcp_oauth_tokens_file.as_os_str().is_empty() {
        candidates.push(config.agent.mcp_oauth_tokens_file.clone());
    }

    let target_url = server_url.trim().trim_end_matches('/');
    let mut seen_files: BTreeSet<PathBuf> = BTreeSet::new();
    let mut had_unreadable = false;

    for path in candidates {
        if !path.exists() {
            continue;
        }
        let canonical = fs::canonicalize(&path).unwrap_or_else(|_| path.clone());
        if !seen_files.insert(canonical) {
            continue;
        }
        let Ok(mut file) = OpenOptions::new()
            .read(true)
            .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
            .open(&path)
        else {
            had_unreadable = true;
            continue;
        };
        if !file.metadata().map(|m| m.is_file()).unwrap_or(false) {
            had_unreadable = true;
            continue;
        }
        let mut bytes = Vec::new();
        if Read::by_ref(&mut file)
            .take(MAX_MCP_OAUTH_INSPECT_BYTES + 1)
            .read_to_end(&mut bytes)
            .is_err()
            || bytes.len() as u64 > MAX_MCP_OAUTH_INSPECT_BYTES
        {
            had_unreadable = true;
            continue;
        }
        let Ok(parsed) = serde_json::from_slice::<serde_json::Value>(&bytes) else {
            had_unreadable = true;
            continue;
        };
        let Some(root) = parsed.as_object() else {
            had_unreadable = true;
            continue;
        };

        let mut matched: Option<Option<i64>> = None;
        for (url, entry) in root {
            let normalized = url.trim().trim_end_matches('/');
            let is_match = if !target_url.is_empty() {
                normalized == target_url
            } else {
                normalized.to_ascii_lowercase().contains("linear.app")
            };
            if !is_match {
                continue;
            }
            let Some(entry_obj) = entry.as_object() else {
                continue;
            };
            let token_obj = entry_obj
                .get("token")
                .and_then(serde_json::Value::as_object)
                .unwrap_or(entry_obj);
            if token_obj.is_empty() {
                continue;
            }
            let expires_at_ms = extract_expiry_ms(token_obj, None).filter(|&ms| ms > 0);
            matched = Some(expires_at_ms);
            break;
        }

        // Explicitly drop parsed JSON value before returning metadata only.
        drop(parsed);

        if let Some(expires_at_ms) = matched {
            return McpTokenEntryStatus::Found { expires_at_ms };
        }
    }

    if had_unreadable {
        McpTokenEntryStatus::Unreadable
    } else {
        McpTokenEntryStatus::Missing
    }
}

fn inspect_linear_mcp(
    config: &crate::config::Config,
    state_dir: &Path,
    now_ms: i64,
) -> IntegrationStatus {
    let Some((server_name, server)) = find_enabled_linear_mcp_server(config) else {
        return IntegrationStatus {
            id: IntegrationId::Linear,
            name: "Linear".to_string(),
            state: IntegrationState::Unconfigured,
            summary: "Not configured".to_string(),
            expires_at_ms: None,
            action_kind: IntegrationActionKind::None,
            action_url: None,
            last_checked_ms: now_ms,
        };
    };

    let warnings = crate::mcp::inspect_mcp_oauth_warnings(config, state_dir);
    let entry_status = inspect_mcp_oauth_token_entry(config, state_dir, &server.url);
    let expires_at_ms = match entry_status {
        McpTokenEntryStatus::Found { expires_at_ms } => expires_at_ms,
        McpTokenEntryStatus::Missing | McpTokenEntryStatus::Unreadable => None,
    };

    let linear_warnings: Vec<_> = warnings
        .iter()
        .filter(|w| {
            w.server.eq_ignore_ascii_case(server_name)
                || w.server.to_ascii_lowercase().contains("linear")
        })
        .collect();

    let has_auth_required = linear_warnings.iter().any(|w| {
        matches!(
            w.kind,
            McpOAuthWarningKind::MissingToken
                | McpOAuthWarningKind::TokenExpired
                | McpOAuthWarningKind::RefreshFailed
        )
    });
    if has_auth_required {
        return IntegrationStatus {
            id: IntegrationId::Linear,
            name: "Linear".to_string(),
            state: IntegrationState::AuthRequired,
            summary: "Re-authenticate Linear MCP token".to_string(),
            expires_at_ms,
            action_kind: IntegrationActionKind::AgyLogin,
            action_url: None,
            last_checked_ms: now_ms,
        };
    }

    let has_missing_refresh = linear_warnings
        .iter()
        .any(|w| w.kind == McpOAuthWarningKind::MissingRefreshToken);
    if has_missing_refresh {
        return IntegrationStatus {
            id: IntegrationId::Linear,
            name: "Linear".to_string(),
            state: IntegrationState::Warn,
            summary: "Linear MCP token missing refresh token".to_string(),
            expires_at_ms,
            action_kind: IntegrationActionKind::AgyLogin,
            action_url: None,
            last_checked_ms: now_ms,
        };
    }

    match entry_status {
        McpTokenEntryStatus::Found { expires_at_ms } => IntegrationStatus {
            id: IntegrationId::Linear,
            name: "Linear".to_string(),
            state: IntegrationState::Ok,
            summary: "Authenticated via MCP OAuth".to_string(),
            expires_at_ms,
            action_kind: IntegrationActionKind::None,
            action_url: None,
            last_checked_ms: now_ms,
        },
        McpTokenEntryStatus::Missing => IntegrationStatus {
            id: IntegrationId::Linear,
            name: "Linear".to_string(),
            state: IntegrationState::AuthRequired,
            summary: "Re-authenticate Linear MCP token".to_string(),
            expires_at_ms: None,
            action_kind: IntegrationActionKind::AgyLogin,
            action_url: None,
            last_checked_ms: now_ms,
        },
        McpTokenEntryStatus::Unreadable => IntegrationStatus {
            id: IntegrationId::Linear,
            name: "Linear".to_string(),
            state: IntegrationState::Warn,
            summary: "MCP OAuth token file unreadable".to_string(),
            expires_at_ms: None,
            action_kind: IntegrationActionKind::AgyLogin,
            action_url: None,
            last_checked_ms: now_ms,
        },
    }
}

async fn probe_spotify(svc: &DaemonServices, now_ms: i64) -> IntegrationStatus {
    if svc.config.server.oauth.contains_key("spotify") {
        return probe_oauth_integration(
            svc,
            IntegrationId::Spotify,
            "Spotify",
            &["spotify"],
            now_ms,
        )
        .await;
    }

    let creds_path = svc
        .config
        .server
        .integrations
        .spotify_credentials_file
        .clone();

    tokio::task::spawn_blocking(move || {
        inspect_spotify_credentials_fallback(creds_path.as_deref(), now_ms)
    })
    .await
    .unwrap_or_else(|_| IntegrationStatus {
        id: IntegrationId::Spotify,
        name: "Spotify".to_string(),
        state: IntegrationState::Warn,
        summary: "Spotify credentials file unreadable".to_string(),
        expires_at_ms: None,
        action_kind: IntegrationActionKind::None,
        action_url: None,
        last_checked_ms: now_ms,
    })
}

fn inspect_spotify_credentials_fallback(path: Option<&Path>, now_ms: i64) -> IntegrationStatus {
    let Some(path) = path else {
        return IntegrationStatus {
            id: IntegrationId::Spotify,
            name: "Spotify".to_string(),
            state: IntegrationState::Unconfigured,
            summary: "Not configured".to_string(),
            expires_at_ms: None,
            action_kind: IntegrationActionKind::None,
            action_url: None,
            last_checked_ms: now_ms,
        };
    };
    inspect_spotify_credentials_file(path, now_ms)
}

/// Strictly metadata-only inspection of `spotify-player`'s `credentials.json`.
/// Uses `fs::symlink_metadata` exclusively — rejects symlinks and non-regular
/// files, and NEVER opens, reads, logs, or returns file contents (`SEC-10`).
fn inspect_spotify_credentials_file(path: &Path, now_ms: i64) -> IntegrationStatus {
    let (state, summary) = match fs::symlink_metadata(path) {
        Ok(meta) => {
            let ft = meta.file_type();
            if ft.is_symlink() {
                (
                    IntegrationState::Warn,
                    "Spotify credentials path must be a regular file (symlink rejected)",
                )
            } else if !ft.is_file() {
                (
                    IntegrationState::Warn,
                    "Spotify credentials path is not a regular file",
                )
            } else if meta.len() == 0 {
                (
                    IntegrationState::AuthRequired,
                    "Authenticate spotify-player credentials",
                )
            } else {
                (IntegrationState::Ok, "Authenticated via spotify-player")
            }
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => (
            IntegrationState::AuthRequired,
            "Authenticate spotify-player credentials",
        ),
        Err(_) => (
            IntegrationState::Warn,
            "Spotify credentials file unreadable",
        ),
    };

    IntegrationStatus {
        id: IntegrationId::Spotify,
        name: "Spotify".to_string(),
        state,
        summary: summary.to_string(),
        expires_at_ms: None,
        action_kind: IntegrationActionKind::None,
        action_url: None,
        last_checked_ms: now_ms,
    }
}

async fn probe_oauth_integration(
    svc: &DaemonServices,
    id: IntegrationId,
    display_name: &str,
    keys: &[&str],
    now_ms: i64,
) -> IntegrationStatus {
    let cfg: Option<&OAuthProviderConfig> =
        keys.iter().find_map(|k| svc.config.server.oauth.get(*k));

    let Some(oauth_cfg) = cfg else {
        return IntegrationStatus {
            id,
            name: display_name.to_string(),
            state: IntegrationState::Unconfigured,
            summary: "Not configured".to_string(),
            expires_at_ms: None,
            action_kind: IntegrationActionKind::None,
            action_url: None,
            last_checked_ms: now_ms,
        };
    };

    let Some(token_path) = oauth_cfg.token_file.clone() else {
        return IntegrationStatus {
            id,
            name: display_name.to_string(),
            state: IntegrationState::Unconfigured,
            summary: "Token file path not configured".to_string(),
            expires_at_ms: None,
            action_kind: IntegrationActionKind::None,
            action_url: None,
            last_checked_ms: now_ms,
        };
    };

    let inspected = tokio::task::spawn_blocking(move || inspect_token_file(&token_path))
        .await
        .unwrap_or(TokenFileInspection::Unreadable);

    let (state, summary, expires_at_ms) = match inspected {
        TokenFileInspection::Missing | TokenFileInspection::Empty => (
            IntegrationState::AuthRequired,
            "Not connected".to_string(),
            None,
        ),
        TokenFileInspection::Unreadable => (
            IntegrationState::Warn,
            "Token file unreadable".to_string(),
            None,
        ),
        TokenFileInspection::Opaque => (IntegrationState::Ok, "Connected".to_string(), None),
        TokenFileInspection::Json {
            expires_at_ms,
            has_refresh_token,
        } => classify_expiry(expires_at_ms, has_refresh_token, now_ms, "Token"),
    };

    IntegrationStatus {
        id,
        name: display_name.to_string(),
        state,
        summary,
        expires_at_ms,
        action_kind: IntegrationActionKind::OAuth,
        action_url: None,
        last_checked_ms: now_ms,
    }
}

async fn probe_messengers(
    svc: &DaemonServices,
    now_ms: i64,
) -> (IntegrationStatus, IntegrationStatus) {
    let (mut connected, mut wa_state, mut sig_state) = svc.messenger.platform_states();
    let bridge_sock = svc
        .config
        .server
        .integrations
        .bridge_socket
        .clone()
        .or_else(|| {
            if !svc.config.messenger.socket.as_os_str().is_empty() {
                Some(svc.config.messenger.socket.clone())
            } else {
                None
            }
        });

    if !connected
        && let Some(ref sock_path) = bridge_sock
        && let Some((wa, sig)) = probe_bridge_socket_status(sock_path).await
    {
        connected = true;
        wa_state = wa;
        sig_state = sig;
    }

    let wa_configured = svc.config.messenger.enabled
        || bridge_sock.is_some()
        || svc
            .config
            .server
            .integrations
            .whatsapp_session_dir
            .is_some();
    let sig_configured = svc.config.messenger.enabled
        || bridge_sock.is_some()
        || svc.config.server.integrations.signal_config_dir.is_some();

    let whatsapp = build_messenger_status(
        IntegrationId::Whatsapp,
        "WhatsApp",
        connected,
        wa_state,
        wa_configured,
        now_ms,
    );
    let signal = build_messenger_status(
        IntegrationId::Signal,
        "Signal",
        connected,
        sig_state,
        sig_configured,
        now_ms,
    );
    (whatsapp, signal)
}

fn build_messenger_status(
    id: IntegrationId,
    name: &str,
    bridge_connected: bool,
    platform_state: PlatformState,
    configured: bool,
    now_ms: i64,
) -> IntegrationStatus {
    if !configured {
        return IntegrationStatus {
            id,
            name: name.to_string(),
            state: IntegrationState::Unconfigured,
            summary: "Bridge not configured".to_string(),
            expires_at_ms: None,
            action_kind: IntegrationActionKind::None,
            action_url: None,
            last_checked_ms: now_ms,
        };
    }
    if !bridge_connected {
        return IntegrationStatus {
            id,
            name: name.to_string(),
            state: IntegrationState::Offline,
            summary: "Messenger bridge offline".to_string(),
            expires_at_ms: None,
            action_kind: IntegrationActionKind::QrPair,
            action_url: None,
            last_checked_ms: now_ms,
        };
    }
    let (state, summary) = match platform_state {
        PlatformState::Connected => (IntegrationState::Ok, "Connected (read-only)"),
        PlatformState::Starting => (IntegrationState::Warn, "Starting"),
        PlatformState::Reconnecting => (IntegrationState::Warn, "Reconnecting"),
        PlatformState::AuthRequired => (IntegrationState::AuthRequired, "QR pairing required"),
        PlatformState::Disabled => (IntegrationState::Unconfigured, "Disabled on bridge"),
    };
    let action_kind = if platform_state == PlatformState::Disabled {
        IntegrationActionKind::None
    } else {
        IntegrationActionKind::QrPair
    };
    IntegrationStatus {
        id,
        name: name.to_string(),
        state,
        summary: summary.to_string(),
        expires_at_ms: None,
        action_kind,
        action_url: None,
        last_checked_ms: now_ms,
    }
}

async fn probe_bridge_socket_status(sock_path: &Path) -> Option<(PlatformState, PlatformState)> {
    let fut = async {
        let stream = UnixStream::connect(sock_path).await.ok()?;
        let (read, mut write) = stream.into_split();
        let mut line = encode_bridge(&BridgeRequest::Status);
        line.push('\n');
        write.write_all(line.as_bytes()).await.ok()?;
        write.flush().await.ok()?;
        let mut reader = BufReader::new(read);
        match lines::read(&mut reader, MAX_BRIDGE_LINE).await.ok()? {
            Line::Text(raw) => match serde_json::from_str::<BridgeEvent>(&raw).ok()? {
                BridgeEvent::Status {
                    whatsapp, signal, ..
                } => Some((whatsapp, signal)),
                _ => None,
            },
            _ => None,
        }
    };
    tokio::time::timeout(PROBE_TIMEOUT, fut)
        .await
        .ok()
        .flatten()
}

async fn probe_tablet(svc: &DaemonServices, now_ms: i64) -> IntegrationStatus {
    let status_cmd = &svc.config.server.integrations.tablet_pairing_status_cmd;
    let has_pair_cmd = !svc.config.server.integrations.tablet_pairing_cmd.is_empty();
    let action_kind = if has_pair_cmd {
        IntegrationActionKind::TabletCode
    } else {
        IntegrationActionKind::None
    };

    if !status_cmd.is_empty() {
        let ok = run_bounded_status_cmd(status_cmd).await;
        let (state, summary) = classify_tablet_status_cmd(ok);
        return IntegrationStatus {
            id: IntegrationId::Tablet,
            name: "Tablet Companion".to_string(),
            state,
            summary: summary.to_string(),
            expires_at_ms: None,
            action_kind,
            action_url: None,
            last_checked_ms: now_ms,
        };
    }

    let sd = svc.state_dir.clone();
    let mobile_count = tokio::task::spawn_blocking(move || {
        store::list_devices(&sd)
            .map(|devs| {
                devs.into_iter()
                    .filter(|d| d.role == DeviceRole::Mobile && d.revoked_at.is_none())
                    .count()
            })
            .unwrap_or(0)
    })
    .await
    .unwrap_or(0);

    let (state, summary) = if mobile_count > 0 {
        (
            IntegrationState::Ok,
            format!("{mobile_count} mobile/tablet device(s) enrolled"),
        )
    } else if has_pair_cmd {
        (
            IntegrationState::Warn,
            "Ready to generate pairing code".to_string(),
        )
    } else {
        (IntegrationState::Unconfigured, "Not configured".to_string())
    };

    IntegrationStatus {
        id: IntegrationId::Tablet,
        name: "Tablet Companion".to_string(),
        state,
        summary,
        expires_at_ms: None,
        action_kind,
        action_url: None,
        last_checked_ms: now_ms,
    }
}

async fn probe_vpn_gitlab(svc: &DaemonServices, now_ms: i64) -> IntegrationStatus {
    let health_url = svc
        .config
        .server
        .integrations
        .vpn_gitlab_health_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let login_url = svc
        .config
        .server
        .integrations
        .vpn_gitlab_login_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let action_kind = if login_url.is_some() {
        IntegrationActionKind::ExternalLink
    } else {
        IntegrationActionKind::None
    };

    let Some(url) = health_url else {
        let (state, summary) = if login_url.is_some() {
            (IntegrationState::Warn, "Health probe URL not configured")
        } else {
            (IntegrationState::Unconfigured, "Not configured")
        };
        return IntegrationStatus {
            id: IntegrationId::VpnGitlab,
            name: "VPN / GitLab".to_string(),
            state,
            summary: summary.to_string(),
            expires_at_ms: None,
            action_kind,
            action_url: login_url,
            last_checked_ms: now_ms,
        };
    };

    let client = match reqwest::Client::builder()
        .timeout(PROBE_TIMEOUT)
        .redirect(RedirectPolicy::none())
        .build()
    {
        Ok(c) => c,
        Err(_) => {
            return IntegrationStatus {
                id: IntegrationId::VpnGitlab,
                name: "VPN / GitLab".to_string(),
                state: IntegrationState::Offline,
                summary: "HTTP probe client unavailable".to_string(),
                expires_at_ms: None,
                action_kind,
                action_url: login_url,
                last_checked_ms: now_ms,
            };
        }
    };

    let (state, summary) = match tokio::time::timeout(PROBE_TIMEOUT, client.get(&url).send()).await
    {
        Ok(Ok(resp)) => {
            let status = resp.status();
            if status.is_success() {
                (IntegrationState::Ok, "Reachable".to_string())
            } else if status == reqwest::StatusCode::UNAUTHORIZED
                || status == reqwest::StatusCode::FORBIDDEN
                || status.is_redirection()
            {
                (
                    IntegrationState::AuthRequired,
                    "VPN or SSO sign-in required".to_string(),
                )
            } else {
                (
                    IntegrationState::Warn,
                    format!("Health endpoint returned HTTP {}", status.as_u16()),
                )
            }
        }
        Ok(Err(_)) => (
            IntegrationState::Offline,
            "Unreachable (check VPN connection)".to_string(),
        ),
        Err(_) => (
            IntegrationState::Offline,
            "Probe timed out (check VPN connection)".to_string(),
        ),
    };

    IntegrationStatus {
        id: IntegrationId::VpnGitlab,
        name: "VPN / GitLab".to_string(),
        state,
        summary,
        expires_at_ms: None,
        action_kind,
        action_url: login_url,
        last_checked_ms: now_ms,
    }
}

async fn probe_obsidian(svc: &DaemonServices, now_ms: i64) -> IntegrationStatus {
    let status_cmd = &svc.config.server.integrations.obsidian_status_cmd;
    if !status_cmd.is_empty() {
        let ok = run_bounded_status_cmd(status_cmd).await;
        let (state, summary) = match ok {
            Some(true) => (IntegrationState::Ok, "Vault sync healthy"),
            Some(false) => (IntegrationState::Warn, "Vault sync check reported warning"),
            None => (IntegrationState::Offline, "Vault status check timed out"),
        };
        return IntegrationStatus {
            id: IntegrationId::Obsidian,
            name: "Obsidian Vault".to_string(),
            state,
            summary: summary.to_string(),
            expires_at_ms: None,
            action_kind: IntegrationActionKind::None,
            action_url: None,
            last_checked_ms: now_ms,
        };
    }

    let vault_dir = svc
        .config
        .server
        .integrations
        .obsidian_vault_dir
        .clone()
        .or_else(|| {
            if !svc.config.instructions.vault.as_os_str().is_empty() {
                Some(svc.config.instructions.vault.clone())
            } else {
                None
            }
        });

    let (state, summary) = match vault_dir {
        None => (IntegrationState::Unconfigured, "Not configured"),
        Some(dir) => {
            let exists = tokio::task::spawn_blocking(move || dir.is_dir())
                .await
                .unwrap_or(false);
            if exists {
                (IntegrationState::Ok, "Vault directory accessible")
            } else {
                (IntegrationState::Offline, "Vault directory not found")
            }
        }
    };

    IntegrationStatus {
        id: IntegrationId::Obsidian,
        name: "Obsidian Vault".to_string(),
        state,
        summary: summary.to_string(),
        expires_at_ms: None,
        action_kind: IntegrationActionKind::None,
        action_url: None,
        last_checked_ms: now_ms,
    }
}

async fn probe_mcp_slack(svc: &DaemonServices, now_ms: i64) -> IntegrationStatus {
    let enabled_mcp = svc.config.mcp.values().filter(|m| m.enabled).count();
    if enabled_mcp == 0 {
        return IntegrationStatus {
            id: IntegrationId::McpSlack,
            name: "MCP & Slack OAuth".to_string(),
            state: IntegrationState::Unconfigured,
            summary: "No MCP servers configured".to_string(),
            expires_at_ms: None,
            action_kind: IntegrationActionKind::None,
            action_url: None,
            last_checked_ms: now_ms,
        };
    }

    let cfg = svc.config.clone();
    let sd = svc.state_dir.clone();
    let warnings =
        tokio::task::spawn_blocking(move || crate::mcp::inspect_mcp_oauth_warnings(&cfg, &sd))
            .await
            .unwrap_or_default();

    if warnings.is_empty() {
        return IntegrationStatus {
            id: IntegrationId::McpSlack,
            name: "MCP & Slack OAuth".to_string(),
            state: IntegrationState::Ok,
            summary: format!("{enabled_mcp} MCP server(s) healthy"),
            expires_at_ms: None,
            action_kind: IntegrationActionKind::None,
            action_url: None,
            last_checked_ms: now_ms,
        };
    }

    let has_auth_required = warnings.iter().any(|w| {
        matches!(
            w.kind,
            McpOAuthWarningKind::MissingToken
                | McpOAuthWarningKind::TokenExpired
                | McpOAuthWarningKind::RefreshFailed
        )
    });
    let mut servers: Vec<String> = warnings.iter().map(|w| w.server.clone()).collect();
    servers.sort();
    servers.dedup();
    let list_preview = servers.into_iter().take(4).collect::<Vec<_>>().join(", ");

    let (state, summary) = if has_auth_required {
        (
            IntegrationState::AuthRequired,
            format!("OAuth attention required ({list_preview})"),
        )
    } else {
        (
            IntegrationState::Warn,
            format!("OAuth warning ({list_preview})"),
        )
    };

    IntegrationStatus {
        id: IntegrationId::McpSlack,
        name: "MCP & Slack OAuth".to_string(),
        state,
        summary,
        expires_at_ms: None,
        action_kind: IntegrationActionKind::AgyLogin,
        action_url: None,
        last_checked_ms: now_ms,
    }
}

enum TokenFileInspection {
    Missing,
    Empty,
    Unreadable,
    Opaque,
    Json {
        expires_at_ms: Option<i64>,
        has_refresh_token: bool,
    },
}

/// Strictly read-only inspection of a token file's existence and expiry metadata.
/// NEVER retains, returns, or logs any token or secret string value (`SEC-10`).
fn inspect_token_file(path: &Path) -> TokenFileInspection {
    let meta = match fs::metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return TokenFileInspection::Missing,
        Err(_) => return TokenFileInspection::Unreadable,
    };
    if !meta.is_file() {
        return TokenFileInspection::Unreadable;
    }
    if meta.len() == 0 {
        return TokenFileInspection::Empty;
    }
    if meta.len() > MAX_TOKEN_INSPECT_BYTES {
        return TokenFileInspection::Opaque;
    }
    let mtime_ms = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis() as i64);

    let Ok(raw) = fs::read_to_string(path) else {
        return TokenFileInspection::Unreadable;
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return TokenFileInspection::Empty;
    }
    let Ok(parsed) = serde_json::from_str::<serde_json::Value>(trimmed) else {
        return TokenFileInspection::Opaque;
    };
    let Some(obj) = parsed.as_object() else {
        return TokenFileInspection::Opaque;
    };
    if obj.is_empty() {
        return TokenFileInspection::Empty;
    }

    let has_refresh_token = obj
        .get("refresh_token")
        .and_then(|v| v.as_str())
        .is_some_and(|s| !s.trim().is_empty());

    let expires_at_ms = extract_expiry_ms(obj, mtime_ms);

    // Explicitly drop parsed JSON value before returning metadata only.
    drop(parsed);

    TokenFileInspection::Json {
        expires_at_ms,
        has_refresh_token,
    }
}

fn extract_expiry_ms(
    obj: &serde_json::Map<String, serde_json::Value>,
    mtime_ms: Option<i64>,
) -> Option<i64> {
    if let Some(ms) = obj.get("expires_at_ms").and_then(|v| v.as_i64()) {
        return Some(ms);
    }
    if let Some(ms) = obj.get("expiry_date").and_then(|v| v.as_i64()) {
        return Some(normalize_epoch_ms(ms));
    }
    for key in ["expires_at", "expiry"] {
        if let Some(val) = obj.get(key)
            && let Some(ms) = parse_expiry_value(val)
        {
            return Some(ms);
        }
    }
    if let Some(expires_in) = obj.get("expires_in").and_then(|v| v.as_i64()) {
        let base_ms = obj
            .get("obtained_at_ms")
            .and_then(|v| v.as_i64())
            .or(mtime_ms)?;
        return Some(base_ms.saturating_add(expires_in.saturating_mul(1000)));
    }
    None
}

fn parse_expiry_value(val: &serde_json::Value) -> Option<i64> {
    if let Some(num) = val.as_i64() {
        return Some(normalize_epoch_ms(num));
    }
    let s = val.as_str()?.trim();
    if s.is_empty() {
        return None;
    }
    if let Ok(dt) = time::OffsetDateTime::parse(s, &time::format_description::well_known::Rfc3339) {
        return Some((dt.unix_timestamp_nanos() / 1_000_000) as i64);
    }
    // `google-auth` / `google-workspace-mcp` may serialize naive UTC ISO-8601
    // timestamps without a trailing `Z` (e.g. `2026-12-21T13:00:00.123456`).
    let with_z = format!("{s}Z");
    if let Ok(dt) =
        time::OffsetDateTime::parse(&with_z, &time::format_description::well_known::Rfc3339)
    {
        return Some((dt.unix_timestamp_nanos() / 1_000_000) as i64);
    }
    None
}

fn classify_tablet_status_cmd(result: Option<bool>) -> (IntegrationState, &'static str) {
    match result {
        Some(true) => (IntegrationState::Ok, "Tablet bridge healthy"),
        Some(false) => (IntegrationState::AuthRequired, "Tablet pairing required"),
        None => (
            IntegrationState::Offline,
            "Tablet status check timed out or failed",
        ),
    }
}

fn normalize_epoch_ms(val: i64) -> i64 {
    if val > 0 && val < 10_000_000_000 {
        val.saturating_mul(1000)
    } else {
        val
    }
}

fn classify_expiry(
    expires_at_ms: Option<i64>,
    has_refresh_token: bool,
    now_ms: i64,
    label: &str,
) -> (IntegrationState, String, Option<i64>) {
    match expires_at_ms {
        Some(exp) if exp <= now_ms => {
            if has_refresh_token {
                (
                    IntegrationState::Warn,
                    format!("{label} expired (refresh available)"),
                    Some(exp),
                )
            } else {
                (
                    IntegrationState::AuthRequired,
                    format!("{label} expired"),
                    Some(exp),
                )
            }
        }
        Some(exp) if exp <= now_ms.saturating_add(EXPIRING_SOON_MS) => (
            IntegrationState::Warn,
            format!("{label} expiring within 24h"),
            Some(exp),
        ),
        Some(exp) => (IntegrationState::Ok, "Connected".to_string(), Some(exp)),
        None => (IntegrationState::Ok, "Connected".to_string(), None),
    }
}

async fn run_bounded_status_cmd(cmd_args: &[String]) -> Option<bool> {
    let (bin, args) = cmd_args.split_first()?;
    let mut cmd = Command::new(bin);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    // SAFETY: setpgid(0, 0) is async-signal-safe and isolates the probe child.
    unsafe {
        cmd.pre_exec(|| {
            libc::setpgid(0, 0);
            Ok(())
        });
    }
    let mut child = cmd.spawn().ok()?;
    let child_pid = child.id();
    match tokio::time::timeout(PROBE_TIMEOUT, child.wait()).await {
        Ok(Ok(status)) => Some(status.success()),
        Ok(Err(_)) => None,
        Err(_) => {
            if let Some(pid) = child_pid {
                kill_process_group(pid);
            }
            if tokio::time::timeout(Duration::from_millis(200), child.wait())
                .await
                .is_err()
            {
                if let Some(pid) = child_pid {
                    force_kill_process_group(pid);
                }
                let _ = child.start_kill();
                let _ = tokio::time::timeout(Duration::from_millis(200), child.wait()).await;
            }
            None
        }
    }
}

pub(crate) fn kill_process_group(pid: u32) {
    let Ok(pgid) = libc::pid_t::try_from(pid) else {
        return;
    };
    // SAFETY: getpgrp() is always safe; kill(-pgid, ...) is only sent when pgid > 1
    // and strictly distinct from our own process group.
    unsafe {
        let my_pgrp = libc::getpgrp();
        if pgid > 1 && pgid != my_pgrp {
            libc::kill(-pgid, libc::SIGTERM);
        }
    }
}

pub(crate) fn force_kill_process_group(pid: u32) {
    let Ok(pgid) = libc::pid_t::try_from(pid) else {
        return;
    };
    // SAFETY: getpgrp() is always safe; kill(-pgid, SIGKILL) is only sent when
    // pgid > 1 and strictly distinct from our own process group.
    unsafe {
        let my_pgrp = libc::getpgrp();
        if pgid > 1 && pgid != my_pgrp {
            libc::kill(-pgid, libc::SIGKILL);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inspect_token_file_parses_expiry_without_exposing_secrets() {
        let dir = std::env::temp_dir().join(format!(
            "hc-health-tok-{}-{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("token.json");
        let now_ms = store::unix_timestamp_ms();
        let exp = now_ms + 72 * 3600 * 1000;
        fs::write(
            &path,
            serde_json::json!({
                "access_token": "SUPER-SECRET-ACCESS-TOKEN-VALUE",
                "refresh_token": "SUPER-SECRET-REFRESH-TOKEN-VALUE",
                "expires_at_ms": exp,
            })
            .to_string(),
        )
        .unwrap();

        match inspect_token_file(&path) {
            TokenFileInspection::Json {
                expires_at_ms,
                has_refresh_token,
            } => {
                assert_eq!(expires_at_ms, Some(exp));
                assert!(has_refresh_token);
            }
            _ => panic!("expected Json token inspection"),
        }

        let (state, summary, _) = classify_expiry(Some(exp), true, now_ms, "Token");
        assert_eq!(state, IntegrationState::Ok);
        assert!(!summary.contains("SUPER-SECRET"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn google_workspace_credentials_dir_probe_states_and_secret_hygiene() {
        let dir = std::env::temp_dir().join(format!(
            "hc-health-gw-{}-{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        let now_ms = store::unix_timestamp_ms();

        // Missing directory without MCP config -> Unconfigured; with MCP config -> AuthRequired.
        let uncfg = inspect_google_workspace_credentials_dir(&dir, false, now_ms);
        assert_eq!(uncfg.state, IntegrationState::Unconfigured);
        let missing_mcp = inspect_google_workspace_credentials_dir(&dir, true, now_ms);
        assert_eq!(missing_mcp.state, IntegrationState::AuthRequired);
        assert!(missing_mcp.summary.contains("google-workspace-auth"));

        // Existing empty directory (plus transient/empty/non-json files) -> AuthRequired.
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("oauth_states.json"), r#"{"state":"transient"}"#).unwrap();
        fs::write(dir.join("empty.json"), "").unwrap();
        fs::write(dir.join("blank_obj.json"), "{}").unwrap();
        fs::write(dir.join("notes.txt"), "not json").unwrap();
        let zero_creds = inspect_google_workspace_credentials_dir(&dir, true, now_ms);
        assert_eq!(zero_creds.state, IntegrationState::AuthRequired);
        assert_eq!(zero_creds.expires_at_ms, None);

        // Two valid credential JSON files -> Ok with account count, earliest expiry, zero leaked secrets/emails.
        let token_canary_1 = "GW-ACCESS-CANARY-ALPHA-999";
        let refresh_canary_1 = "GW-REFRESH-CANARY-ALPHA-888";
        let secret_canary_1 = "GW-CLIENT-SECRET-CANARY-777";
        let token_canary_2 = "GW-ACCESS-CANARY-BETA-666";
        let refresh_canary_2 = "GW-REFRESH-CANARY-BETA-555";

        fs::write(
            dir.join("alice@example.com.json"),
            serde_json::json!({
                "token": token_canary_1,
                "refresh_token": refresh_canary_1,
                "client_secret": secret_canary_1,
                "expiry": "2027-06-15T12:00:00Z",
                "scopes": ["https://www.googleapis.com/auth/calendar.readonly"],
            })
            .to_string(),
        )
        .unwrap();
        fs::write(
            dir.join("bob@example.com.json"),
            serde_json::json!({
                "token": token_canary_2,
                "refresh_token": refresh_canary_2,
                "expiry": "2027-01-10T08:30:00.500000",
                "scopes": ["https://www.googleapis.com/auth/gmail.readonly"],
            })
            .to_string(),
        )
        .unwrap();

        let ok_status = inspect_google_workspace_credentials_dir(&dir, true, now_ms);
        assert_eq!(ok_status.state, IntegrationState::Ok);
        assert_eq!(ok_status.summary, "2 account(s) authenticated");

        let expected_earliest = (time::OffsetDateTime::parse(
            "2027-01-10T08:30:00.500000Z",
            &time::format_description::well_known::Rfc3339,
        )
        .unwrap()
        .unix_timestamp_nanos()
            / 1_000_000) as i64;
        assert_eq!(ok_status.expires_at_ms, Some(expected_earliest));

        let serialized = serde_json::to_string(&ok_status).unwrap();
        for forbidden in [
            token_canary_1,
            refresh_canary_1,
            secret_canary_1,
            token_canary_2,
            refresh_canary_2,
            "alice@example.com",
            "bob@example.com",
        ] {
            assert!(
                !serialized.contains(forbidden),
                "SEC-10 violation: {forbidden} leaked into Google Workspace health status"
            );
        }

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_google_workspace_credentials_dir_respects_mcp_env_and_fallback() {
        let state_dir = PathBuf::from("/var/lib/example-state");
        let mut cfg = crate::config::Config::default();

        let (default_dir, via_mcp) = resolve_google_workspace_credentials_dir(&cfg, &state_dir);
        assert_eq!(
            default_dir,
            state_dir.join("google-workspace-mcp").join("credentials")
        );
        assert!(!via_mcp);

        let mut srv = crate::config::McpServer {
            enabled: true,
            command: "workspace-mcp".to_string(),
            ..Default::default()
        };
        srv.env.insert(
            "WORKSPACE_MCP_CREDENTIALS_DIR".to_string(),
            "/custom/gw/creds".to_string(),
        );
        cfg.mcp.insert("google-workspace".to_string(), srv);

        let (custom_dir, via_mcp) = resolve_google_workspace_credentials_dir(&cfg, &state_dir);
        assert_eq!(custom_dir, PathBuf::from("/custom/gw/creds"));
        assert!(via_mcp);

        cfg.mcp.get_mut("google-workspace").unwrap().enabled = false;
        let (disabled_dir, via_mcp) = resolve_google_workspace_credentials_dir(&cfg, &state_dir);
        assert_eq!(
            disabled_dir,
            state_dir.join("google-workspace-mcp").join("credentials")
        );
        assert!(!via_mcp);
    }

    #[test]
    fn linear_mcp_fallback_probe_states_and_secret_hygiene() {
        let dir = std::env::temp_dir().join(format!(
            "hc-health-linear-{}-{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        fs::create_dir_all(&dir).unwrap();
        let now_ms = store::unix_timestamp_ms();

        // 1. No Linear MCP server -> Unconfigured.
        let mut cfg = crate::config::Config::default();
        let uncfg = inspect_linear_mcp(&cfg, &dir, now_ms);
        assert_eq!(uncfg.id, IntegrationId::Linear);
        assert_eq!(uncfg.state, IntegrationState::Unconfigured);
        assert_eq!(uncfg.summary, "Not configured");

        // Disabled Linear MCP server -> still Unconfigured.
        cfg.mcp.insert(
            "linear".to_string(),
            crate::config::McpServer {
                enabled: false,
                url: "https://mcp.linear.app/mcp".to_string(),
                ..Default::default()
            },
        );
        assert_eq!(
            inspect_linear_mcp(&cfg, &dir, now_ms).state,
            IntegrationState::Unconfigured
        );

        // 2. Enabled Linear MCP server with missing token file -> AuthRequired.
        cfg.mcp.get_mut("linear").unwrap().enabled = true;
        let missing = inspect_linear_mcp(&cfg, &dir, now_ms);
        assert_eq!(missing.state, IntegrationState::AuthRequired);
        assert_eq!(missing.summary, "Re-authenticate Linear MCP token");
        assert_eq!(missing.action_kind, IntegrationActionKind::AgyLogin);

        // 3. Valid token entry via config.agent.mcp_oauth_tokens_file -> Ok + expiry + SEC-10.
        let tokens_path = dir.join("mcp_oauth_tokens.json");
        cfg.agent.mcp_oauth_tokens_file = tokens_path.clone();
        let access_canary = "LIN-ACCESS-CANARY-SECRET-111";
        let refresh_canary = "LIN-REFRESH-CANARY-SECRET-222";
        let client_canary = "LIN-CLIENT-CANARY-SECRET-333";
        let future_expiry = "2028-06-15T15:04:01.448926141+01:00";

        // Include another unrelated enabled MCP server with missing token to verify isolation.
        cfg.mcp.insert(
            "other-remote".to_string(),
            crate::config::McpServer {
                enabled: true,
                url: "https://mcp.other.example.com/mcp".to_string(),
                ..Default::default()
            },
        );

        fs::write(
            &tokens_path,
            serde_json::json!({
                "https://mcp.linear.app/mcp": {
                    "client_id": client_canary,
                    "token": {
                        "access_token": access_canary,
                        "refresh_token": refresh_canary,
                        "expiry": future_expiry,
                        "token_type": "Bearer",
                    }
                }
            })
            .to_string(),
        )
        .unwrap();

        let ok = inspect_linear_mcp(&cfg, &dir, now_ms);
        assert_eq!(ok.state, IntegrationState::Ok);
        assert_eq!(ok.summary, "Authenticated via MCP OAuth");
        assert_eq!(ok.action_kind, IntegrationActionKind::None);
        let expected_exp = (time::OffsetDateTime::parse(
            future_expiry,
            &time::format_description::well_known::Rfc3339,
        )
        .unwrap()
        .unix_timestamp_nanos()
            / 1_000_000) as i64;
        assert_eq!(ok.expires_at_ms, Some(expected_exp));

        let serialized = serde_json::to_string(&ok).unwrap();
        for forbidden in [access_canary, refresh_canary, client_canary] {
            assert!(
                !serialized.contains(forbidden),
                "SEC-10 violation: {forbidden} leaked into Linear health status"
            );
        }

        // 4. URL-matched Linear server (non-"linear" key) + Go zero-time expiry -> Ok with None expiry.
        let mut custom_key_cfg = crate::config::Config::default();
        custom_key_cfg.agent.mcp_oauth_tokens_file = tokens_path.clone();
        custom_key_cfg.mcp.insert(
            "work-issues".to_string(),
            crate::config::McpServer {
                enabled: true,
                url: "https://mcp.linear.app/mcp/".to_string(),
                ..Default::default()
            },
        );
        fs::write(
            &tokens_path,
            serde_json::json!({
                "https://mcp.linear.app/mcp": {
                    "token": {
                        "access_token": access_canary,
                        "refresh_token": refresh_canary,
                        "expiry": "0001-01-01T00:00:00Z",
                    }
                }
            })
            .to_string(),
        )
        .unwrap();
        let zero_exp_ok = inspect_linear_mcp(&custom_key_cfg, &dir, now_ms);
        assert_eq!(zero_exp_ok.state, IntegrationState::Ok);
        assert_eq!(zero_exp_ok.summary, "Authenticated via MCP OAuth");
        assert_eq!(zero_exp_ok.expires_at_ms, None);

        // 5. Missing refresh_token -> Warn.
        fs::write(
            &tokens_path,
            serde_json::json!({
                "https://mcp.linear.app/mcp": {
                    "token": {
                        "access_token": access_canary,
                        "expiry": future_expiry,
                    }
                }
            })
            .to_string(),
        )
        .unwrap();
        let no_refresh = inspect_linear_mcp(&cfg, &dir, now_ms);
        assert_eq!(no_refresh.state, IntegrationState::Warn);
        assert_eq!(no_refresh.action_kind, IntegrationActionKind::AgyLogin);

        // 6. Expired access token -> AuthRequired.
        fs::write(
            &tokens_path,
            serde_json::json!({
                "https://mcp.linear.app/mcp": {
                    "token": {
                        "access_token": access_canary,
                        "refresh_token": refresh_canary,
                        "expiry": "2020-01-01T00:00:00Z",
                    }
                }
            })
            .to_string(),
        )
        .unwrap();
        let expired = inspect_linear_mcp(&cfg, &dir, now_ms);
        assert_eq!(expired.state, IntegrationState::AuthRequired);
        assert_eq!(expired.summary, "Re-authenticate Linear MCP token");

        // 7. Corrupt/unreadable token file -> Warn.
        fs::write(&tokens_path, "{corrupt json").unwrap();
        let corrupt = inspect_linear_mcp(&cfg, &dir, now_ms);
        assert_eq!(corrupt.state, IntegrationState::Warn);
        assert_eq!(corrupt.summary, "MCP OAuth token file unreadable");

        // 8. Token file under <state_dir>/agy/antigravity-cli/mcp_oauth_tokens.json works when
        //    config.agent.mcp_oauth_tokens_file is unset, and ACP log RefreshFailed -> AuthRequired.
        let mut agy_only_cfg = crate::config::Config::default();
        agy_only_cfg.mcp.insert(
            "linear".to_string(),
            crate::config::McpServer {
                enabled: true,
                url: "https://mcp.linear.app/mcp".to_string(),
                ..Default::default()
            },
        );
        let agy_cli_dir = dir.join("agy").join("antigravity-cli");
        let agy_log_dir = agy_cli_dir.join("log");
        fs::create_dir_all(&agy_log_dir).unwrap();
        fs::write(
            agy_cli_dir.join("mcp_oauth_tokens.json"),
            serde_json::json!({
                "https://mcp.linear.app/mcp": {
                    "token": {
                        "access_token": access_canary,
                        "refresh_token": refresh_canary,
                        "expiry": future_expiry,
                    }
                }
            })
            .to_string(),
        )
        .unwrap();
        assert_eq!(
            inspect_linear_mcp(&agy_only_cfg, &dir, now_ms).state,
            IntegrationState::Ok
        );

        fs::write(
            agy_log_dir.join("acp-server-1.log"),
            "ERROR Failed to refresh token for linear: invalid_grant\n",
        )
        .unwrap();
        let refresh_failed = inspect_linear_mcp(&agy_only_cfg, &dir, now_ms);
        assert_eq!(refresh_failed.state, IntegrationState::AuthRequired);
        assert_eq!(refresh_failed.summary, "Re-authenticate Linear MCP token");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn spotify_credentials_file_fallback_probe_and_symlink_rejection() {
        let dir = std::env::temp_dir().join(format!(
            "hc-health-spotify-{}-{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        fs::create_dir_all(&dir).unwrap();
        let now_ms = store::unix_timestamp_ms();

        // 0. Unconfigured when spotify_credentials_file is None.
        let uncfg = inspect_spotify_credentials_fallback(None, now_ms);
        assert_eq!(uncfg.id, IntegrationId::Spotify);
        assert_eq!(uncfg.state, IntegrationState::Unconfigured);
        assert_eq!(uncfg.summary, "Not configured");

        // 1. Missing file -> AuthRequired.
        let creds_path = dir.join("credentials.json");
        let missing = inspect_spotify_credentials_fallback(Some(&creds_path), now_ms);
        assert_eq!(missing.id, IntegrationId::Spotify);
        assert_eq!(missing.state, IntegrationState::AuthRequired);
        assert_eq!(missing.summary, "Authenticate spotify-player credentials");
        assert_eq!(missing.action_kind, IntegrationActionKind::None);

        // 2. Empty file -> AuthRequired.
        fs::write(&creds_path, "").unwrap();
        let empty = inspect_spotify_credentials_file(&creds_path, now_ms);
        assert_eq!(empty.state, IntegrationState::AuthRequired);
        assert_eq!(empty.summary, "Authenticate spotify-player credentials");

        // 3. Non-empty regular file -> Ok, zero content leaked (SEC-10).
        let secret_canary = "SPOTIFY-OAUTH-CREDENTIAL-CANARY-987654321";
        fs::write(
            &creds_path,
            serde_json::json!({
                "username": "listener-canary",
                "auth_data": secret_canary,
            })
            .to_string(),
        )
        .unwrap();
        let ok = inspect_spotify_credentials_file(&creds_path, now_ms);
        assert_eq!(ok.state, IntegrationState::Ok);
        assert_eq!(ok.summary, "Authenticated via spotify-player");
        assert_eq!(ok.expires_at_ms, None);
        assert_eq!(ok.action_kind, IntegrationActionKind::None);

        let ok_serialized = serde_json::to_string(&ok).unwrap();
        for forbidden in [secret_canary, "listener-canary", "credentials.json"] {
            assert!(
                !ok_serialized.contains(forbidden),
                "SEC-10 violation: {forbidden} leaked into Spotify health status"
            );
        }

        // 4. Symlink pointing to valid credentials file -> rejected (NOT Ok), zero content leaked.
        let sym_path = dir.join("credentials-link.json");
        std::os::unix::fs::symlink(&creds_path, &sym_path).unwrap();
        let sym = inspect_spotify_credentials_file(&sym_path, now_ms);
        assert_eq!(sym.state, IntegrationState::Warn);
        assert!(sym.summary.contains("symlink rejected"));
        let sym_serialized = serde_json::to_string(&sym).unwrap();
        assert!(!sym_serialized.contains(secret_canary));

        // 5. Directory instead of regular file -> rejected (NOT Ok).
        let sub_dir = dir.join("not-a-file");
        fs::create_dir_all(&sub_dir).unwrap();
        let dir_status = inspect_spotify_credentials_file(&sub_dir, now_ms);
        assert_eq!(dir_status.state, IntegrationState::Warn);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn tablet_status_cmd_exit_codes_map_to_ok_auth_required_offline() {
        assert_eq!(
            classify_tablet_status_cmd(Some(true)).0,
            IntegrationState::Ok
        );
        assert_eq!(
            classify_tablet_status_cmd(Some(false)).0,
            IntegrationState::AuthRequired
        );
        assert_eq!(
            classify_tablet_status_cmd(None).0,
            IntegrationState::Offline
        );
    }
}
