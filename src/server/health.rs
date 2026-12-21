//! 11-integration health hub (`GET /api/v1/integrations/health`).
//!
//! Runs bounded, concurrent probes (2s per probe, 10s TTL cache) across all
//! external credentials, bridges, vaults, and MCP servers while strictly
//! preserving `SEC-10`: zero tokens, secrets, or pairing codes ever appear in
//! [`IntegrationStatus`] payloads or logs.

use std::fs;
use std::path::Path;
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
        probe_oauth_integration(
            svc,
            IntegrationId::GoogleWorkspace,
            "Google Workspace",
            &["google_workspace", "google-workspace"],
            now_ms,
        ),
        probe_oauth_integration(svc, IntegrationId::Linear, "Linear", &["linear"], now_ms),
        probe_oauth_integration(svc, IntegrationId::Spotify, "Spotify", &["spotify"], now_ms),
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
        let (state, summary) = match ok {
            Some(true) => (IntegrationState::Ok, "Tablet bridge healthy".to_string()),
            Some(false) => (
                IntegrationState::Warn,
                "Tablet pairing required or disconnected".to_string(),
            ),
            None => (
                IntegrationState::Offline,
                "Tablet status check timed out or failed".to_string(),
            ),
        };
        return IntegrationStatus {
            id: IntegrationId::Tablet,
            name: "Tablet Companion".to_string(),
            state,
            summary,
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
    if let Some(val) = obj.get("expires_at") {
        if let Some(num) = val.as_i64() {
            return Some(normalize_epoch_ms(num));
        }
        if let Some(s) = val.as_str()
            && let Ok(dt) = time::OffsetDateTime::parse(
                s.trim(),
                &time::format_description::well_known::Rfc3339,
            )
        {
            return Some((dt.unix_timestamp_nanos() / 1_000_000) as i64);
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
}
