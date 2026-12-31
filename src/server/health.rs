//! Integration health hub (`GET /api/v1/integrations/health`): 11 integrations that are always
//! listed, and Stremio where it is configured.
//!
//! Runs bounded, concurrent probes (2s per probe, 10s TTL cache) across all
//! external credentials, bridges, vaults, and MCP servers while strictly
//! preserving `SEC-10`: zero tokens, secrets, or pairing codes ever appear in
//! [`IntegrationStatus`] payloads or logs.
//!
//! Files alone cannot tell whether Google still accepts a sign-in, so each Google
//! account's refresh token is tried at its token endpoint, at most every 15 minutes.

use std::collections::{BTreeSet, HashMap};
use std::fs::{self, OpenOptions};
use std::io::Read;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::Mutex;
use std::time::{Duration, Instant, UNIX_EPOCH};

use reqwest::redirect::Policy as RedirectPolicy;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncWriteExt, BufReader};
use tokio::net::UnixStream;
use tokio::process::Command;

use crate::bridge::protocol::{
    BridgeEvent, BridgeRequest, MAX_BRIDGE_LINE, PlatformState, encode as encode_bridge,
};
use crate::config::{IntegrationGuideConfig, IntegrationGuideStepConfig, OAuthProviderConfig};
use crate::daemon::DaemonServices;
use crate::lines::{self, Line};
use crate::protocol::{AgentState, McpOAuthWarningKind};
use crate::server::oauth::{self, wipe_bytes, wipe_string};
use crate::store::{self, DeviceRole};

const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
const HEALTH_CACHE_TTL: Duration = Duration::from_secs(10);
const FORCE_REFRESH_FLOOR: Duration = Duration::from_secs(2);
const SLACK_PROBE_CACHE_TTL: Duration = Duration::from_secs(60);
/// How long Google's answer about a refresh token is reused. A dead one never comes back to life and
/// a new sign-in brings a new token, so this only delays noticing a revoked one.
const GOOGLE_GRANT_CACHE_TTL: Duration = Duration::from_secs(15 * 60);
/// The same when Google gave no answer, so that an outage does not stay on the card.
const GOOGLE_GRANT_RETRY_TTL: Duration = Duration::from_secs(60);
const MAX_GOOGLE_TOKEN_RESPONSE_BYTES: usize = 64 * 1024;
const SLACK_AUTH_TEST_URL: &str = "https://slack.com/api/auth.test";
const MAX_SLACK_RESPONSE_BYTES: usize = 16 * 1024;
const MAX_SLACK_TOKEN_FILE_BYTES: u64 = 16 * 1024;
const EXPIRING_SOON_MS: i64 = 24 * 60 * 60 * 1000;
const MAX_TOKEN_INSPECT_BYTES: u64 = 128 * 1024;
const MAX_MCP_OAUTH_INSPECT_BYTES: u64 = 2 * 1024 * 1024;

/// Guided setup/recovery instructions attached to an [`IntegrationStatus`].
pub type IntegrationGuide = IntegrationGuideConfig;
/// Single step inside an [`IntegrationGuide`].
pub type IntegrationGuideStep = IntegrationGuideStepConfig;

/// Canonical identifier for each monitored integration.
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
    Stremio,
}

impl IntegrationId {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Agy => "agy",
            Self::Claude => "claude",
            Self::GoogleWorkspace => "google_workspace",
            Self::Linear => "linear",
            Self::Spotify => "spotify",
            Self::Whatsapp => "whatsapp",
            Self::Signal => "signal",
            Self::Tablet => "tablet",
            Self::VpnGitlab => "vpn_gitlab",
            Self::Obsidian => "obsidian",
            Self::McpSlack => "mcp_slack",
            Self::Stremio => "stremio",
        }
    }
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
    #[serde(rename = "oauth")]
    OAuth,
    #[serde(rename = "google_workspace_oauth")]
    GoogleWorkspaceOAuth,
    SpotifyCredentials,
    QrPair,
    TabletCode,
    TabletRegister,
    VpnLogin,
    StremioInstall,
    GuidedHelp,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub guide: Option<IntegrationGuide>,
    pub last_checked_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SlackAuthTestOutcome {
    Ok,
    AuthRequired,
    Warn,
}

/// What Google said about one stored refresh token.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GoogleGrantOutcome {
    Valid,
    /// `invalid_grant`: expired or revoked, only a new sign-in helps.
    Rejected,
    /// No usable answer (network, timeout, any other error).
    Unknown,
}

impl GoogleGrantOutcome {
    fn ttl(self) -> Duration {
        match self {
            Self::Valid | Self::Rejected => GOOGLE_GRANT_CACHE_TTL,
            Self::Unknown => GOOGLE_GRANT_RETRY_TTL,
        }
    }
}

/// The parts of a `google-workspace-mcp` credential file that a token refresh needs.
#[derive(Deserialize)]
struct GoogleGrant {
    refresh_token: String,
    client_id: String,
    client_secret: String,
    #[serde(default)]
    token_uri: Option<String>,
}

impl GoogleGrant {
    fn cache_key(&self) -> [u8; 32] {
        Sha256::digest(self.refresh_token.as_bytes()).into()
    }
}

impl Drop for GoogleGrant {
    fn drop(&mut self) {
        wipe_string(&mut self.refresh_token);
        wipe_string(&mut self.client_secret);
    }
}

#[derive(Default)]
struct HealthCacheInner {
    entry: Option<(Instant, Vec<IntegrationStatus>)>,
    last_forced_refresh: Option<Instant>,
    slack_auth_test: Option<(Instant, SlackAuthTestOutcome)>,
    /// Keyed by the SHA-256 of the refresh token, so a new sign-in is checked at once.
    google_grants: HashMap<[u8; 32], (Instant, GoogleGrantOutcome)>,
    spotify_cli_override: Option<bool>,
}

/// Short-lived TTL cache (10s) around [`probe_all_integrations`], with a 2s
/// rate floor for `?refresh=1` forced refreshes, a 60s cache for opt-in
/// Slack `auth.test` checks and a 15min cache for Google refresh tokens.
pub struct HealthCache {
    ttl: Duration,
    force_floor: Duration,
    slack_ttl: Duration,
    inner: Mutex<HealthCacheInner>,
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
            force_floor: FORCE_REFRESH_FLOOR,
            slack_ttl: SLACK_PROBE_CACHE_TTL,
            inner: Mutex::new(HealthCacheInner::default()),
        }
    }

    /// Drop any cached snapshot so the next request probes fresh state.
    pub fn invalidate(&self) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.entry = None;
            guard.last_forced_refresh = None;
            guard.slack_auth_test = None;
        }
    }

    /// Override `spotify_player` PATH lookup for deterministic integration tests.
    #[doc(hidden)]
    pub fn set_spotify_cli_override(&self, installed: Option<bool>) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.spotify_cli_override = installed;
            guard.entry = None;
            guard.last_forced_refresh = None;
        }
    }

    fn spotify_cli_override(&self) -> Option<bool> {
        self.inner.lock().ok()?.spotify_cli_override
    }

    /// Return integration statuses, honoring `force = true` (`?refresh=1`)
    /// subject to a 2-second rate floor (`last_forced_refresh`) to prevent
    /// probe amplification.
    pub(crate) async fn get_or_probe_force(
        &self,
        svc: &DaemonServices,
        force: bool,
    ) -> Vec<IntegrationStatus> {
        if let Ok(mut guard) = self.inner.lock() {
            if !force {
                if let Some((at, ref list)) = guard.entry
                    && at.elapsed() < self.ttl
                {
                    return list.clone();
                }
            } else {
                if let Some((_, ref list)) = guard.entry
                    && let Some(last_forced) = guard.last_forced_refresh
                    && last_forced.elapsed() < self.force_floor
                {
                    return list.clone();
                }
                guard.last_forced_refresh = Some(Instant::now());
            }
        }
        let fresh = probe_all_integrations(svc).await;
        if let Ok(mut guard) = self.inner.lock() {
            guard.entry = Some((Instant::now(), fresh.clone()));
        }
        fresh
    }

    fn cached_slack_auth_test(&self) -> Option<SlackAuthTestOutcome> {
        let guard = self.inner.lock().ok()?;
        let (at, outcome) = guard.slack_auth_test?;
        if at.elapsed() < self.slack_ttl {
            Some(outcome)
        } else {
            None
        }
    }

    fn store_slack_auth_test(&self, outcome: SlackAuthTestOutcome) {
        if let Ok(mut guard) = self.inner.lock() {
            guard.slack_auth_test = Some((Instant::now(), outcome));
        }
    }

    /// Ask Google about each grant whose last answer is too old, all at once.
    async fn check_google_grants(&self, grants: Vec<GoogleGrant>) -> Vec<GoogleGrantOutcome> {
        let keys: Vec<[u8; 32]> = grants.iter().map(GoogleGrant::cache_key).collect();
        let mut known = HashMap::new();
        if let Ok(mut guard) = self.inner.lock() {
            guard
                .google_grants
                .retain(|key, (at, outcome)| keys.contains(key) && at.elapsed() < outcome.ttl());
            known.extend(guard.google_grants.iter().map(|(k, (_, o))| (*k, *o)));
        }

        let mut checks = tokio::task::JoinSet::new();
        for (key, grant) in keys.iter().copied().zip(grants) {
            if !known.contains_key(&key) {
                checks.spawn(async move { (key, check_google_grant(&grant).await) });
            }
        }
        while let Some(done) = checks.join_next().await {
            let Ok((key, outcome)) = done else { continue };
            known.insert(key, outcome);
            if let Ok(mut guard) = self.inner.lock() {
                guard.google_grants.insert(key, (Instant::now(), outcome));
            }
        }

        keys.iter()
            .map(|key| {
                known
                    .get(key)
                    .copied()
                    .unwrap_or(GoogleGrantOutcome::Unknown)
            })
            .collect()
    }
}

fn configured_guide(config: &crate::config::Config, id: IntegrationId) -> Option<IntegrationGuide> {
    let key = id.as_str();
    if let Some(g) = config.server.integrations.guides.get(key) {
        return Some(g.clone());
    }
    let dashed = key.replace('_', "-");
    if dashed != key {
        return config.server.integrations.guides.get(&dashed).cloned();
    }
    None
}

/// Probe all integrations concurrently with a strict 2-second cap per probe.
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
        stremio,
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
        probe_stremio(svc, now_ms),
    );
    let (whatsapp, signal) = messenger_pair;

    let mut integrations = vec![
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
    ];
    integrations.extend(stremio);
    integrations
}

async fn probe_agy(svc: &DaemonServices, now_ms: i64) -> IntegrationStatus {
    let st = svc.handle.status();
    let (state, summary, action_kind) = match st.agent {
        AgentState::Ready => (
            IntegrationState::Ok,
            "Computer warm and ready".to_string(),
            IntegrationActionKind::AgyLogin,
        ),
        AgentState::Starting => (
            IntegrationState::Warn,
            "Computer starting".to_string(),
            IntegrationActionKind::AgyLogin,
        ),
        AgentState::Locked => (
            IntegrationState::AuthRequired,
            "Keyring locked; sign-in required".to_string(),
            IntegrationActionKind::AgyLogin,
        ),
        AgentState::Down => (
            IntegrationState::Offline,
            "Computer stopped or sign-in required".to_string(),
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
        guide: configured_guide(&svc.config, IntegrationId::Agy),
        last_checked_ms: now_ms,
    }
}

async fn probe_claude(svc: &DaemonServices, now_ms: i64) -> IntegrationStatus {
    let guide = configured_guide(&svc.config, IntegrationId::Claude);
    let path = svc
        .config
        .server
        .integrations
        .claude_oauth_token_file
        .clone()
        .or_else(|| svc.config.coding.sandbox.claude_oauth_token_file.clone());
    let Some(token_path) = path else {
        let action_kind = if guide.is_some() {
            IntegrationActionKind::GuidedHelp
        } else {
            IntegrationActionKind::None
        };
        return IntegrationStatus {
            id: IntegrationId::Claude,
            name: "Claude Code".to_string(),
            state: IntegrationState::Unconfigured,
            summary: "Not configured".to_string(),
            expires_at_ms: None,
            action_kind,
            action_url: None,
            guide,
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
        guide,
        last_checked_ms: now_ms,
    }
}

const GOOGLE_WORKSPACE_KEYS: &[&str] = &["google_workspace", "google-workspace"];

pub(crate) fn resolve_google_workspace_credentials_dir(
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
    let has_client_secret = svc
        .config
        .resolve_google_workspace_client_secret_file()
        .is_some();
    if !has_client_secret
        && GOOGLE_WORKSPACE_KEYS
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
    let expected_accounts = svc
        .config
        .server
        .integrations
        .google_workspace_accounts
        .len();
    let guide = configured_guide(&svc.config, IntegrationId::GoogleWorkspace);
    let fallback_guide = guide.clone();

    let inspected = tokio::task::spawn_blocking(move || {
        let status = inspect_google_workspace_credentials_dir(
            &creds_dir,
            configured_via_mcp,
            has_client_secret,
            expected_accounts,
            guide,
            now_ms,
        );
        (status, load_google_grants(&creds_dir))
    })
    .await;
    if let Ok((mut status, grants)) = inspected {
        let outcomes = svc.health_cache.check_google_grants(grants).await;
        apply_google_grant_outcomes(&mut status, &outcomes);
        return status;
    }
    IntegrationStatus {
        id: IntegrationId::GoogleWorkspace,
        name: "Google Workspace".to_string(),
        state: IntegrationState::Warn,
        summary: "Credentials directory unreadable".to_string(),
        expires_at_ms: None,
        action_kind: if has_client_secret {
            IntegrationActionKind::GoogleWorkspaceOAuth
        } else if fallback_guide.is_some() {
            IntegrationActionKind::GuidedHelp
        } else {
            IntegrationActionKind::None
        },
        action_url: None,
        guide: fallback_guide,
        last_checked_ms: now_ms,
    }
}

/// Whether `path` is an account of `google-workspace-mcp`: skips hidden and
/// temporary files, its transient PKCE state file, symlinks and empty files.
fn is_google_credential_file(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    if name.starts_with('.') || name == "oauth_states.json" || !name.ends_with(".json") {
        return false;
    }
    fs::symlink_metadata(path).is_ok_and(|meta| meta.file_type().is_file() && meta.len() > 0)
}

/// Read the accounts whose refresh token can be checked with Google.
fn load_google_grants(dir: &Path) -> Vec<GoogleGrant> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    entries
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| is_google_credential_file(path))
        .filter_map(|path| {
            if fs::metadata(&path).ok()?.len() > MAX_TOKEN_INSPECT_BYTES {
                return None;
            }
            let mut raw = fs::read(&path).ok()?;
            let grant = serde_json::from_slice::<GoogleGrant>(&raw).ok();
            wipe_bytes(&mut raw);
            grant.filter(|g| !g.refresh_token.trim().is_empty())
        })
        .collect()
}

/// Refresh once, as `google-workspace-mcp` does itself: the only way to learn
/// whether Google still accepts a refresh token. Google keeps the refresh token
/// as it is, and the new access token is dropped unread.
async fn check_google_grant(grant: &GoogleGrant) -> GoogleGrantOutcome {
    let token_uri = grant
        .token_uri
        .as_deref()
        .unwrap_or(oauth::DEFAULT_GOOGLE_TOKEN_URI);
    let Ok(token_uri) = oauth::validate_oauth_endpoint_url(token_uri) else {
        return GoogleGrantOutcome::Unknown;
    };
    let Ok(client) = reqwest::Client::builder()
        .timeout(PROBE_TIMEOUT)
        .redirect(RedirectPolicy::none())
        .build()
    else {
        return GoogleGrantOutcome::Unknown;
    };
    let form = [
        ("grant_type", "refresh_token"),
        ("refresh_token", grant.refresh_token.as_str()),
        ("client_id", grant.client_id.as_str()),
        ("client_secret", grant.client_secret.as_str()),
    ];
    let Ok(resp) = client.post(token_uri).form(&form).send().await else {
        return GoogleGrantOutcome::Unknown;
    };
    let Ok((status, mut body)) =
        oauth::read_bounded_http_body(resp, MAX_GOOGLE_TOKEN_RESPONSE_BYTES).await
    else {
        return GoogleGrantOutcome::Unknown;
    };
    let rejected = !status.is_success()
        && serde_json::from_slice::<serde_json::Value>(&body)
            .is_ok_and(|v| v.get("error").and_then(|e| e.as_str()) == Some("invalid_grant"));
    wipe_bytes(&mut body);
    if status.is_success() {
        GoogleGrantOutcome::Valid
    } else if rejected {
        GoogleGrantOutcome::Rejected
    } else {
        GoogleGrantOutcome::Unknown
    }
}

/// Correct what the credential files alone suggest by what Google said.
fn apply_google_grant_outcomes(status: &mut IntegrationStatus, outcomes: &[GoogleGrantOutcome]) {
    let count = |wanted| outcomes.iter().filter(|o| **o == wanted).count();
    let total = outcomes.len();
    let rejected = count(GoogleGrantOutcome::Rejected);
    let unknown = count(GoogleGrantOutcome::Unknown);
    if rejected > 0 {
        status.state = IntegrationState::AuthRequired;
        status.summary = format!("Sign-in expired or revoked for {rejected} of {total} account(s)");
    } else if unknown > 0 && status.state == IntegrationState::Ok {
        status.state = IntegrationState::Warn;
        status.summary = format!("Could not check {unknown} of {total} account(s) with Google");
    }
}

/// Strictly read-only inspection of a `google-workspace-mcp` credentials
/// directory. Counts only valid JSON credentials containing a `refresh_token`,
/// reports no expiry (the one in the file is that of the hourly access token,
/// which renews itself), and NEVER returns or logs token strings, client
/// secrets, or account email addresses (`SEC-10`).
fn inspect_google_workspace_credentials_dir(
    dir: &Path,
    configured_via_mcp: bool,
    has_client_secret: bool,
    expected_accounts: usize,
    guide: Option<IntegrationGuide>,
    now_ms: i64,
) -> IntegrationStatus {
    let action_kind = if has_client_secret {
        IntegrationActionKind::GoogleWorkspaceOAuth
    } else if guide.is_some() {
        IntegrationActionKind::GuidedHelp
    } else {
        IntegrationActionKind::None
    };

    let missing_summary = || {
        if expected_accounts > 0 {
            format!("0 of {expected_accounts} accounts authenticated")
        } else if has_client_secret {
            "Connect Google Workspace account(s)".to_string()
        } else {
            "Run google-workspace-auth to connect accounts".to_string()
        }
    };

    let entries = match fs::read_dir(dir) {
        Ok(rd) => rd,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let (state, summary) =
                if configured_via_mcp || has_client_secret || expected_accounts > 0 {
                    (IntegrationState::AuthRequired, missing_summary())
                } else {
                    (IntegrationState::Unconfigured, "Not configured".to_string())
                };
            return IntegrationStatus {
                id: IntegrationId::GoogleWorkspace,
                name: "Google Workspace".to_string(),
                state,
                summary,
                expires_at_ms: None,
                action_kind,
                action_url: None,
                guide,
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
                action_kind,
                action_url: None,
                guide,
                last_checked_ms: now_ms,
            };
        }
    };

    let mut account_count: usize = 0;

    for entry in entries.flatten() {
        let path = entry.path();
        if is_google_credential_file(&path)
            && matches!(
                inspect_token_file(&path),
                TokenFileInspection::Json {
                    has_refresh_token: true,
                    ..
                }
            )
        {
            account_count += 1;
        }
    }

    if account_count == 0 {
        IntegrationStatus {
            id: IntegrationId::GoogleWorkspace,
            name: "Google Workspace".to_string(),
            state: IntegrationState::AuthRequired,
            summary: missing_summary(),
            expires_at_ms: None,
            action_kind,
            action_url: None,
            guide,
            last_checked_ms: now_ms,
        }
    } else if expected_accounts > 0 && account_count < expected_accounts {
        IntegrationStatus {
            id: IntegrationId::GoogleWorkspace,
            name: "Google Workspace".to_string(),
            state: IntegrationState::Warn,
            summary: format!("{account_count} of {expected_accounts} accounts authenticated"),
            expires_at_ms: None,
            action_kind,
            action_url: None,
            guide,
            last_checked_ms: now_ms,
        }
    } else {
        IntegrationStatus {
            id: IntegrationId::GoogleWorkspace,
            name: "Google Workspace".to_string(),
            state: IntegrationState::Ok,
            summary: format!("{account_count} account(s) authenticated"),
            expires_at_ms: None,
            action_kind,
            action_url: None,
            guide,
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
    let fallback_guide = configured_guide(&svc.config, IntegrationId::Linear);
    tokio::task::spawn_blocking(move || inspect_linear_mcp(&cfg, &sd, now_ms))
        .await
        .unwrap_or_else(|_| IntegrationStatus {
            id: IntegrationId::Linear,
            name: "Linear".to_string(),
            state: IntegrationState::Warn,
            summary: "Linear MCP OAuth inspection failed".to_string(),
            expires_at_ms: None,
            action_kind: IntegrationActionKind::OAuth,
            action_url: None,
            guide: fallback_guide,
            last_checked_ms: now_ms,
        })
}

pub(crate) fn find_enabled_linear_mcp_server(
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
    let guide = configured_guide(config, IntegrationId::Linear);
    let Some((server_name, server)) = find_enabled_linear_mcp_server(config) else {
        let action_kind = if guide.is_some() {
            IntegrationActionKind::GuidedHelp
        } else {
            IntegrationActionKind::None
        };
        return IntegrationStatus {
            id: IntegrationId::Linear,
            name: "Linear".to_string(),
            state: IntegrationState::Unconfigured,
            summary: "Not configured".to_string(),
            expires_at_ms: None,
            action_kind,
            action_url: None,
            guide,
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
            action_kind: IntegrationActionKind::OAuth,
            action_url: None,
            guide,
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
            action_kind: IntegrationActionKind::OAuth,
            action_url: None,
            guide,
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
            action_kind: IntegrationActionKind::OAuth,
            action_url: None,
            guide,
            last_checked_ms: now_ms,
        },
        McpTokenEntryStatus::Missing => IntegrationStatus {
            id: IntegrationId::Linear,
            name: "Linear".to_string(),
            state: IntegrationState::AuthRequired,
            summary: "Re-authenticate Linear MCP token".to_string(),
            expires_at_ms: None,
            action_kind: IntegrationActionKind::OAuth,
            action_url: None,
            guide,
            last_checked_ms: now_ms,
        },
        McpTokenEntryStatus::Unreadable => IntegrationStatus {
            id: IntegrationId::Linear,
            name: "Linear".to_string(),
            state: IntegrationState::Warn,
            summary: "MCP OAuth token file unreadable".to_string(),
            expires_at_ms: None,
            action_kind: IntegrationActionKind::OAuth,
            action_url: None,
            guide,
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
    let guide = configured_guide(&svc.config, IntegrationId::Spotify);
    let fallback_guide = guide.clone();
    let has_creds_path = creds_path.is_some();
    let cli_override = svc.health_cache.spotify_cli_override();

    tokio::task::spawn_blocking(move || {
        let cli_on_path = cli_override.unwrap_or_else(|| find_executable_on_path("spotify_player"));
        inspect_spotify_credentials_fallback_with_cli(
            creds_path.as_deref(),
            cli_on_path,
            guide,
            now_ms,
        )
    })
    .await
    .unwrap_or_else(|_| IntegrationStatus {
        id: IntegrationId::Spotify,
        name: "Spotify".to_string(),
        state: IntegrationState::Warn,
        summary: "Spotify credentials file unreadable".to_string(),
        expires_at_ms: None,
        action_kind: if has_creds_path {
            IntegrationActionKind::SpotifyCredentials
        } else if fallback_guide.is_some() {
            IntegrationActionKind::GuidedHelp
        } else {
            IntegrationActionKind::None
        },
        action_url: None,
        guide: fallback_guide,
        last_checked_ms: now_ms,
    })
}

fn find_executable_on_path_in<I>(dirs: I, program: &str) -> bool
where
    I: IntoIterator<Item = PathBuf>,
{
    use std::os::unix::fs::PermissionsExt;

    if program.is_empty() || program.contains('/') {
        return false;
    }
    for dir in dirs {
        if dir.as_os_str().is_empty() {
            continue;
        }
        let candidate = dir.join(program);
        // Follow profile symlinks (e.g. NixOS `/run/current-system/sw/bin/...`)
        // to verify the target is a regular executable file.
        if let Ok(meta) = fs::metadata(&candidate)
            && meta.is_file()
            && (meta.permissions().mode() & 0o111) != 0
        {
            return true;
        }
    }
    false
}

fn find_executable_on_path(program: &str) -> bool {
    let Some(path_var) = std::env::var_os("PATH") else {
        return false;
    };
    find_executable_on_path_in(std::env::split_paths(&path_var), program)
}

/// Strictly metadata-only scan of `dir` for at least one non-empty regular
/// non-symlink file ending in `_token.json` (e.g. `<client_id>_token.json`).
/// Uses `fs::read_dir` + `fs::symlink_metadata` ONLY — NEVER opens, reads,
/// logs, or returns token filenames or contents (`SEC-10`).
fn has_spotify_web_api_token_file(dir: &Path) -> bool {
    let Ok(dir_meta) = fs::symlink_metadata(dir) else {
        return false;
    };
    if dir_meta.file_type().is_symlink() || !dir_meta.file_type().is_dir() {
        return false;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        if name.starts_with('.') || !name.ends_with("_token.json") || name == "_token.json" {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        let ft = meta.file_type();
        if !ft.is_symlink() && ft.is_file() && meta.len() > 0 {
            return true;
        }
    }
    false
}

fn inspect_spotify_credentials_fallback_with_cli(
    path: Option<&Path>,
    spotify_cli_on_path: bool,
    guide: Option<IntegrationGuide>,
    now_ms: i64,
) -> IntegrationStatus {
    let Some(path) = path else {
        let action_kind = if guide.is_some() {
            IntegrationActionKind::GuidedHelp
        } else {
            IntegrationActionKind::None
        };
        return IntegrationStatus {
            id: IntegrationId::Spotify,
            name: "Spotify".to_string(),
            state: IntegrationState::Unconfigured,
            summary: "Not configured".to_string(),
            expires_at_ms: None,
            action_kind,
            action_url: None,
            guide,
            last_checked_ms: now_ms,
        };
    };
    inspect_spotify_credentials_file(path, spotify_cli_on_path, guide, now_ms)
}

/// Strictly metadata-only inspection of `spotify-player`'s `credentials.json`
/// and sibling `*_token.json` Web API OAuth cache. Uses `fs::symlink_metadata`
/// exclusively on credential and token files — refuses symlinks and non-regular
/// files, and NEVER opens, reads, logs, or returns file contents (`SEC-10`).
fn inspect_spotify_credentials_file(
    path: &Path,
    spotify_cli_on_path: bool,
    guide: Option<IntegrationGuide>,
    now_ms: i64,
) -> IntegrationStatus {
    let (state, summary) = if !spotify_cli_on_path {
        (
            IntegrationState::Warn,
            "spotify_player CLI not installed on PATH",
        )
    } else {
        match fs::symlink_metadata(path) {
            Ok(meta) => {
                let ft = meta.file_type();
                if ft.is_symlink() || !ft.is_file() || meta.len() == 0 {
                    (
                        IntegrationState::AuthRequired,
                        "Authenticate spotify-player credentials",
                    )
                } else if path.parent().is_some_and(has_spotify_web_api_token_file) {
                    (IntegrationState::Ok, "Authenticated via spotify-player")
                } else {
                    (
                        IntegrationState::AuthRequired,
                        "Authenticate spotify-player Web API token (run spotify_player authenticate)",
                    )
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
        }
    };

    IntegrationStatus {
        id: IntegrationId::Spotify,
        name: "Spotify".to_string(),
        state,
        summary: summary.to_string(),
        expires_at_ms: None,
        action_kind: IntegrationActionKind::SpotifyCredentials,
        action_url: None,
        guide,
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
    let guide = configured_guide(&svc.config, id);
    let cfg: Option<&OAuthProviderConfig> =
        keys.iter().find_map(|k| svc.config.server.oauth.get(*k));

    let Some(oauth_cfg) = cfg else {
        let action_kind = if guide.is_some() {
            IntegrationActionKind::GuidedHelp
        } else {
            IntegrationActionKind::None
        };
        return IntegrationStatus {
            id,
            name: display_name.to_string(),
            state: IntegrationState::Unconfigured,
            summary: "Not configured".to_string(),
            expires_at_ms: None,
            action_kind,
            action_url: None,
            guide,
            last_checked_ms: now_ms,
        };
    };

    let Some(token_path) = oauth_cfg.token_file.clone() else {
        let action_kind = if guide.is_some() {
            IntegrationActionKind::GuidedHelp
        } else {
            IntegrationActionKind::None
        };
        return IntegrationStatus {
            id,
            name: display_name.to_string(),
            state: IntegrationState::Unconfigured,
            summary: "Token file path not configured".to_string(),
            expires_at_ms: None,
            action_kind,
            action_url: None,
            guide,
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
        guide,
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
        configured_guide(&svc.config, IntegrationId::Whatsapp),
        now_ms,
    );
    let signal = build_messenger_status(
        IntegrationId::Signal,
        "Signal",
        connected,
        sig_state,
        sig_configured,
        configured_guide(&svc.config, IntegrationId::Signal),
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
    guide: Option<IntegrationGuide>,
    now_ms: i64,
) -> IntegrationStatus {
    if !configured {
        let action_kind = if guide.is_some() {
            IntegrationActionKind::GuidedHelp
        } else {
            IntegrationActionKind::None
        };
        return IntegrationStatus {
            id,
            name: name.to_string(),
            state: IntegrationState::Unconfigured,
            summary: "Bridge not configured".to_string(),
            expires_at_ms: None,
            action_kind,
            action_url: None,
            guide,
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
            guide,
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
        if guide.is_some() {
            IntegrationActionKind::GuidedHelp
        } else {
            IntegrationActionKind::None
        }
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
        guide,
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
    let has_register_cmd = !svc
        .config
        .server
        .integrations
        .tablet_register_cmd
        .is_empty();
    let has_pair_cmd = !svc.config.server.integrations.tablet_pairing_cmd.is_empty();
    let guide = configured_guide(&svc.config, IntegrationId::Tablet);
    let register_url = svc
        .config
        .server
        .integrations
        .tablet_register_url
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string);

    let (action_kind, action_url) = if has_register_cmd {
        (IntegrationActionKind::TabletRegister, register_url)
    } else if has_pair_cmd {
        (IntegrationActionKind::TabletCode, None)
    } else if guide.is_some() {
        (IntegrationActionKind::GuidedHelp, None)
    } else {
        (IntegrationActionKind::None, None)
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
            action_url,
            guide,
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
    } else if has_register_cmd {
        (
            IntegrationState::Warn,
            "Ready to register tablet device".to_string(),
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
        action_url,
        guide,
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
    let has_auth_socket = svc
        .config
        .server
        .integrations
        .vpn_gitlab_auth_socket
        .is_some();
    let guide = configured_guide(&svc.config, IntegrationId::VpnGitlab);

    let (action_kind, action_url) = if has_auth_socket {
        (IntegrationActionKind::VpnLogin, None)
    } else if guide.is_some() {
        (IntegrationActionKind::GuidedHelp, None)
    } else if login_url.is_some() {
        (IntegrationActionKind::ExternalLink, login_url)
    } else {
        (IntegrationActionKind::None, None)
    };

    let Some(url) = health_url else {
        let (state, summary) = if has_auth_socket || action_url.is_some() || guide.is_some() {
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
            action_url,
            guide,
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
                action_url,
                guide,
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
        action_url,
        guide,
        last_checked_ms: now_ms,
    }
}

fn default_obsidian_guide() -> IntegrationGuide {
    IntegrationGuide {
        title: "Obsidian Headless Sync Setup".to_string(),
        summary: "Authenticate obsidian-headless over SSH on the server host to establish or repair vault sync."
            .to_string(),
        steps: vec![
            IntegrationGuideStep {
                title: "Sign in to Obsidian Sync".to_string(),
                detail: Some(
                    "Run as the hey-computer service user on the server host to authenticate your Obsidian Sync account."
                        .to_string(),
                ),
                command: Some("ob login".to_string()),
                url: None,
            },
            IntegrationGuideStep {
                title: "Link the server vault directory".to_string(),
                detail: Some(
                    "Configure obsidian-headless to synchronize your remote vault into the configured server vault path."
                        .to_string(),
                ),
                command: Some("ob sync-setup".to_string()),
                url: None,
            },
            IntegrationGuideStep {
                title: "Restart sync unit and re-check".to_string(),
                detail: Some(
                    "Restart the obsidian-sync service if active, then click Re-check Health below."
                        .to_string(),
                ),
                command: None,
                url: None,
            },
        ],
    }
}

async fn probe_obsidian(svc: &DaemonServices, now_ms: i64) -> IntegrationStatus {
    let status_cmd = &svc.config.server.integrations.obsidian_status_cmd;
    let custom_guide = configured_guide(&svc.config, IntegrationId::Obsidian);

    if !status_cmd.is_empty() {
        let outcome = run_bounded_status_cmd_code(status_cmd).await;
        let (state, summary) = classify_obsidian_status_cmd(outcome);
        return IntegrationStatus {
            id: IntegrationId::Obsidian,
            name: "Obsidian Vault".to_string(),
            state,
            summary: summary.to_string(),
            expires_at_ms: None,
            action_kind: IntegrationActionKind::GuidedHelp,
            action_url: None,
            guide: Some(custom_guide.unwrap_or_else(default_obsidian_guide)),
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

    let configured = vault_dir.is_some();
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

    let guide = if configured {
        Some(custom_guide.unwrap_or_else(default_obsidian_guide))
    } else {
        custom_guide
    };
    let action_kind = if guide.is_some() {
        IntegrationActionKind::GuidedHelp
    } else {
        IntegrationActionKind::None
    };

    IntegrationStatus {
        id: IntegrationId::Obsidian,
        name: "Obsidian Vault".to_string(),
        state,
        summary: summary.to_string(),
        expires_at_ms: None,
        action_kind,
        action_url: None,
        guide,
        last_checked_ms: now_ms,
    }
}

/// `None` without a status command: the watchlist add-on is not something every server has.
async fn probe_stremio(svc: &DaemonServices, now_ms: i64) -> Option<IntegrationStatus> {
    let status_cmd = &svc.config.server.integrations.stremio_status_cmd;
    if status_cmd.is_empty() {
        return None;
    }
    let outcome = run_bounded_status_cmd_code(status_cmd).await;
    let (state, summary) = classify_stremio_status_cmd(outcome);
    let guide = configured_guide(&svc.config, IntegrationId::Stremio)
        .filter(|_| stremio_needs_guide(outcome));
    let can_install = !svc
        .config
        .server
        .integrations
        .stremio_install_cmd
        .is_empty();
    Some(IntegrationStatus {
        id: IntegrationId::Stremio,
        name: "Stremio Watchlist".to_string(),
        state,
        summary: summary.to_string(),
        expires_at_ms: None,
        action_kind: if outcome == STREMIO_NOT_INSTALLED && can_install {
            IntegrationActionKind::StremioInstall
        } else if guide.is_some() {
            IntegrationActionKind::GuidedHelp
        } else {
            IntegrationActionKind::None
        },
        action_url: None,
        guide,
        last_checked_ms: now_ms,
    })
}

fn default_mcp_slack_guide() -> IntegrationGuide {
    IntegrationGuide {
        title: "Slack & MCP Secret Rotation".to_string(),
        summary: "Slack credentials are kept read-only (e.g. under /run/agenix). Rotate them from your workstation and redeploy."
            .to_string(),
        steps: vec![
            IntegrationGuideStep {
                title: "Copy fresh Slack tokens from browser DevTools".to_string(),
                detail: Some(
                    "Open Slack in a browser, inspect Application -> Cookies for the `d` cookie (`xoxd-...`), and copy the `xoxc-...` token from local session state or an authenticated API request."
                        .to_string(),
                ),
                command: None,
                url: None,
            },
            IntegrationGuideStep {
                title: "Update encrypted agenix secrets and redeploy".to_string(),
                detail: Some(
                    "Edit your encrypted Slack token secret files with agenix and deploy the updated configuration to the server."
                        .to_string(),
                ),
                command: Some("agenix -e slack-xoxc-token.age".to_string()),
                url: None,
            },
            IntegrationGuideStep {
                title: "Verify connection health".to_string(),
                detail: Some(
                    "After the service picks up the refreshed secret files, click Re-check Health below."
                        .to_string(),
                ),
                command: None,
                url: None,
            },
        ],
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SlackEnvFilesHealth {
    NotConfigured,
    Present,
    MissingOrEmpty,
    Unreadable,
}

fn find_enabled_slack_mcp_server(
    config: &crate::config::Config,
) -> Option<(&str, &crate::config::McpServer)> {
    if let Some((name, server)) = config.mcp.get_key_value("slack")
        && server.enabled
    {
        return Some((name.as_str(), server));
    }
    config.mcp.iter().find_map(|(name, server)| {
        if server.enabled && name.eq_ignore_ascii_case("slack") {
            Some((name.as_str(), server))
        } else {
            None
        }
    })
}

/// Strictly metadata-only inspection of `mcp["slack"].env_files` regular-file
/// non-empty presence. Follows directory symlinks (such as `/run/agenix ->
/// /run/agenix.d/N`) via `fs::metadata` while rejecting missing, empty, or
/// non-regular files and NEVER logging or returning secret contents (`SEC-10`).
fn inspect_slack_env_files(server: &crate::config::McpServer) -> SlackEnvFilesHealth {
    if server.env_files.is_empty() {
        return SlackEnvFilesHealth::NotConfigured;
    }
    let mut had_missing_or_empty = false;
    let mut had_unreadable = false;
    for path in server.env_files.values() {
        match fs::metadata(path) {
            Ok(meta) => {
                if !meta.is_file() {
                    had_unreadable = true;
                } else if meta.len() == 0 {
                    had_missing_or_empty = true;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                had_missing_or_empty = true;
            }
            Err(_) => {
                had_unreadable = true;
            }
        }
    }
    if had_missing_or_empty {
        SlackEnvFilesHealth::MissingOrEmpty
    } else if had_unreadable {
        SlackEnvFilesHealth::Unreadable
    } else {
        SlackEnvFilesHealth::Present
    }
}

fn read_secret_file_for_probe(path: &Path) -> Option<String> {
    let mut file = OpenOptions::new()
        .read(true)
        .custom_flags(libc::O_NONBLOCK | libc::O_NOCTTY)
        .open(path)
        .ok()?;
    let meta = file.metadata().ok()?;
    if !meta.is_file() || meta.len() == 0 || meta.len() > MAX_SLACK_TOKEN_FILE_BYTES {
        return None;
    }
    let mut buf = Vec::new();
    Read::by_ref(&mut file)
        .take(MAX_SLACK_TOKEN_FILE_BYTES + 1)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() as u64 > MAX_SLACK_TOKEN_FILE_BYTES {
        wipe_bytes(&mut buf);
        return None;
    }
    let text = String::from_utf8(buf).ok()?;
    let trimmed = text.trim().to_string();
    let mut raw = text;
    wipe_string(&mut raw);
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        let mut t = trimmed;
        wipe_string(&mut t);
        return None;
    }
    Some(trimmed)
}

fn load_slack_probe_tokens(server: &crate::config::McpServer) -> Option<(String, Option<String>)> {
    let load_var = |key: &str| -> Option<String> {
        if let Some(path) = server.env_files.get(key) {
            return read_secret_file_for_probe(path);
        }
        server
            .env
            .get(key)
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty() && !s.chars().any(char::is_control))
    };

    if let Some(xoxc) = load_var("SLACK_MCP_XOXC_TOKEN") {
        let xoxd = load_var("SLACK_MCP_XOXD_TOKEN");
        return Some((xoxc, xoxd));
    }
    for key in ["SLACK_MCP_XOXP_TOKEN", "SLACK_BOT_TOKEN", "SLACK_TOKEN"] {
        if let Some(tok) = load_var(key) {
            return Some((tok, None));
        }
    }
    None
}

async fn run_slack_auth_test_probe(
    url: &str,
    mut token: String,
    mut cookie_d: Option<String>,
) -> SlackAuthTestOutcome {
    let client = match reqwest::Client::builder()
        .timeout(PROBE_TIMEOUT)
        .redirect(RedirectPolicy::none())
        .build()
    {
        Ok(c) => c,
        Err(_) => {
            wipe_string(&mut token);
            if let Some(ref mut d) = cookie_d {
                wipe_string(d);
            }
            return SlackAuthTestOutcome::Warn;
        }
    };

    let mut req = client
        .post(url)
        .header(reqwest::header::AUTHORIZATION, format!("Bearer {token}"));
    if let Some(ref d) = cookie_d {
        req = req.header(reqwest::header::COOKIE, format!("d={d}"));
    }

    let send_res = tokio::time::timeout(PROBE_TIMEOUT, req.send()).await;
    wipe_string(&mut token);
    if let Some(ref mut d) = cookie_d {
        wipe_string(d);
    }

    let Ok(Ok(mut resp)) = send_res else {
        return SlackAuthTestOutcome::Warn;
    };
    if !resp.status().is_success() {
        return SlackAuthTestOutcome::Warn;
    }
    if resp
        .content_length()
        .is_some_and(|len| len > MAX_SLACK_RESPONSE_BYTES as u64)
    {
        return SlackAuthTestOutcome::Warn;
    }
    let mut body = Vec::new();
    while let Ok(Some(chunk)) = resp.chunk().await {
        if body.len().saturating_add(chunk.len()) > MAX_SLACK_RESPONSE_BYTES {
            wipe_bytes(&mut body);
            return SlackAuthTestOutcome::Warn;
        }
        body.extend_from_slice(&chunk);
    }

    // Parse ONLY the boolean `ok` field; wipe response bytes immediately so
    // team/user/workspace metadata never lingers (`SEC-10`).
    let ok_flag = serde_json::from_slice::<serde_json::Value>(&body)
        .ok()
        .and_then(|v| v.get("ok").and_then(serde_json::Value::as_bool));
    wipe_bytes(&mut body);

    match ok_flag {
        Some(true) => SlackAuthTestOutcome::Ok,
        Some(false) => SlackAuthTestOutcome::AuthRequired,
        None => SlackAuthTestOutcome::Warn,
    }
}

async fn probe_mcp_slack(svc: &DaemonServices, now_ms: i64) -> IntegrationStatus {
    let custom_guide = configured_guide(&svc.config, IntegrationId::McpSlack);
    let linear_name = find_enabled_linear_mcp_server(&svc.config).map(|(n, _)| n.to_string());
    let is_linear_server = |name: &str| {
        name.eq_ignore_ascii_case("linear")
            || linear_name
                .as_deref()
                .is_some_and(|ln| name.eq_ignore_ascii_case(ln))
            || name.to_ascii_lowercase().contains("linear")
    };

    let non_linear_enabled_mcp = svc
        .config
        .mcp
        .iter()
        .filter(|(name, server)| server.enabled && !is_linear_server(name))
        .count();
    let slack_server = find_enabled_slack_mcp_server(&svc.config).map(|(_, s)| s.clone());

    if non_linear_enabled_mcp == 0 {
        let action_kind = if custom_guide.is_some() {
            IntegrationActionKind::GuidedHelp
        } else {
            IntegrationActionKind::None
        };
        return IntegrationStatus {
            id: IntegrationId::McpSlack,
            name: "MCP & Slack OAuth".to_string(),
            state: IntegrationState::Unconfigured,
            summary: "No Slack or additional MCP servers configured".to_string(),
            expires_at_ms: None,
            action_kind,
            action_url: None,
            guide: custom_guide,
            last_checked_ms: now_ms,
        };
    }

    let guide = Some(custom_guide.unwrap_or_else(default_mcp_slack_guide));

    let slack_env_health = if let Some(ref srv) = slack_server {
        let srv_c = srv.clone();
        tokio::task::spawn_blocking(move || inspect_slack_env_files(&srv_c))
            .await
            .unwrap_or(SlackEnvFilesHealth::Unreadable)
    } else {
        SlackEnvFilesHealth::NotConfigured
    };

    let slack_probe_outcome = if svc.config.server.integrations.slack_probe_auth_test
        && slack_env_health != SlackEnvFilesHealth::MissingOrEmpty
        && slack_env_health != SlackEnvFilesHealth::Unreadable
        && let Some(ref srv) = slack_server
    {
        if let Some(cached) = svc.health_cache.cached_slack_auth_test() {
            Some(cached)
        } else {
            let srv_c = srv.clone();
            let tokens = tokio::task::spawn_blocking(move || load_slack_probe_tokens(&srv_c))
                .await
                .ok()
                .flatten();
            if let Some((tok, cookie_d)) = tokens {
                let outcome = run_slack_auth_test_probe(SLACK_AUTH_TEST_URL, tok, cookie_d).await;
                svc.health_cache.store_slack_auth_test(outcome);
                Some(outcome)
            } else {
                None
            }
        }
    } else {
        None
    };

    let cfg = svc.config.clone();
    let sd = svc.state_dir.clone();
    let raw_warnings =
        tokio::task::spawn_blocking(move || crate::mcp::inspect_mcp_oauth_warnings(&cfg, &sd))
            .await
            .unwrap_or_default();

    // Decouple Linear from `mcp_slack` (Linear has its own dedicated card).
    let warnings: Vec<_> = raw_warnings
        .into_iter()
        .filter(|w| !is_linear_server(&w.server))
        .collect();

    if slack_env_health == SlackEnvFilesHealth::MissingOrEmpty {
        return IntegrationStatus {
            id: IntegrationId::McpSlack,
            name: "MCP & Slack OAuth".to_string(),
            state: IntegrationState::AuthRequired,
            summary: "Slack credential file(s) missing or empty".to_string(),
            expires_at_ms: None,
            action_kind: IntegrationActionKind::GuidedHelp,
            action_url: None,
            guide,
            last_checked_ms: now_ms,
        };
    }

    if slack_probe_outcome == Some(SlackAuthTestOutcome::AuthRequired) {
        return IntegrationStatus {
            id: IntegrationId::McpSlack,
            name: "MCP & Slack OAuth".to_string(),
            state: IntegrationState::AuthRequired,
            summary: "Slack credentials expired or revoked (rotate secrets)".to_string(),
            expires_at_ms: None,
            action_kind: IntegrationActionKind::GuidedHelp,
            action_url: None,
            guide,
            last_checked_ms: now_ms,
        };
    }

    if !warnings.is_empty() {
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

        return IntegrationStatus {
            id: IntegrationId::McpSlack,
            name: "MCP & Slack OAuth".to_string(),
            state,
            summary,
            expires_at_ms: None,
            action_kind: IntegrationActionKind::GuidedHelp,
            action_url: None,
            guide,
            last_checked_ms: now_ms,
        };
    }

    if slack_env_health == SlackEnvFilesHealth::Unreadable {
        return IntegrationStatus {
            id: IntegrationId::McpSlack,
            name: "MCP & Slack OAuth".to_string(),
            state: IntegrationState::Warn,
            summary: "Slack credential file unreadable".to_string(),
            expires_at_ms: None,
            action_kind: IntegrationActionKind::GuidedHelp,
            action_url: None,
            guide,
            last_checked_ms: now_ms,
        };
    }

    if slack_probe_outcome == Some(SlackAuthTestOutcome::Warn) {
        return IntegrationStatus {
            id: IntegrationId::McpSlack,
            name: "MCP & Slack OAuth".to_string(),
            state: IntegrationState::Warn,
            summary: "Slack auth.test probe timed out or failed".to_string(),
            expires_at_ms: None,
            action_kind: IntegrationActionKind::GuidedHelp,
            action_url: None,
            guide,
            last_checked_ms: now_ms,
        };
    }

    let summary = match (slack_env_health, slack_probe_outcome) {
        (_, Some(SlackAuthTestOutcome::Ok)) => {
            format!("Slack verified · {non_linear_enabled_mcp} MCP server(s) healthy")
        }
        (SlackEnvFilesHealth::Present, _) => {
            format!("Slack secrets present · {non_linear_enabled_mcp} MCP server(s) healthy")
        }
        _ => format!("{non_linear_enabled_mcp} MCP server(s) healthy"),
    };

    IntegrationStatus {
        id: IntegrationId::McpSlack,
        name: "MCP & Slack OAuth".to_string(),
        state: IntegrationState::Ok,
        summary,
        expires_at_ms: None,
        action_kind: IntegrationActionKind::GuidedHelp,
        action_url: None,
        guide,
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StatusCmdOutcome {
    Exited(i32),
    TimedOutOrFailed,
}

fn classify_obsidian_status_cmd(outcome: StatusCmdOutcome) -> (IntegrationState, &'static str) {
    match outcome {
        StatusCmdOutcome::Exited(0) => (IntegrationState::Ok, "Vault sync active"),
        StatusCmdOutcome::Exited(2) => (
            IntegrationState::AuthRequired,
            "Obsidian Sync login/setup required",
        ),
        StatusCmdOutcome::Exited(_) => {
            (IntegrationState::Warn, "Vault sync check reported warning")
        }
        StatusCmdOutcome::TimedOutOrFailed => {
            (IntegrationState::Offline, "Vault status check timed out")
        }
    }
}

const STREMIO_NOT_INSTALLED: StatusCmdOutcome = StatusCmdOutcome::Exited(4);

/// The guide renews the key of the account, which helps with nothing else.
fn stremio_needs_guide(outcome: StatusCmdOutcome) -> bool {
    outcome == StatusCmdOutcome::Exited(2)
}

fn classify_stremio_status_cmd(outcome: StatusCmdOutcome) -> (IntegrationState, &'static str) {
    match outcome {
        StatusCmdOutcome::Exited(0) => (IntegrationState::Ok, "Watchlist and Library connected"),
        StatusCmdOutcome::Exited(2) => (
            IntegrationState::AuthRequired,
            "Stremio account not connected",
        ),
        StatusCmdOutcome::Exited(3) => (IntegrationState::Warn, "Library sync is failing"),
        STREMIO_NOT_INSTALLED => (IntegrationState::Warn, "Not installed in Stremio"),
        StatusCmdOutcome::Exited(_) | StatusCmdOutcome::TimedOutOrFailed => {
            (IntegrationState::Offline, "Watchlist not reachable")
        }
    }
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

async fn run_bounded_status_cmd_code(cmd_args: &[String]) -> StatusCmdOutcome {
    let Some((bin, args)) = cmd_args.split_first() else {
        return StatusCmdOutcome::TimedOutOrFailed;
    };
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
    let Ok(mut child) = cmd.spawn() else {
        return StatusCmdOutcome::TimedOutOrFailed;
    };
    let child_pid = child.id();
    match tokio::time::timeout(PROBE_TIMEOUT, child.wait()).await {
        Ok(Ok(status)) => StatusCmdOutcome::Exited(status.code().unwrap_or(-1)),
        Ok(Err(_)) => StatusCmdOutcome::TimedOutOrFailed,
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
            StatusCmdOutcome::TimedOutOrFailed
        }
    }
}

async fn run_bounded_status_cmd(cmd_args: &[String]) -> Option<bool> {
    match run_bounded_status_cmd_code(cmd_args).await {
        StatusCmdOutcome::Exited(code) => Some(code == 0),
        StatusCmdOutcome::TimedOutOrFailed => None,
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
        let uncfg = inspect_google_workspace_credentials_dir(&dir, false, false, 0, None, now_ms);
        assert_eq!(uncfg.state, IntegrationState::Unconfigured);
        let missing_mcp =
            inspect_google_workspace_credentials_dir(&dir, true, false, 0, None, now_ms);
        assert_eq!(missing_mcp.state, IntegrationState::AuthRequired);
        assert!(missing_mcp.summary.contains("google-workspace-auth"));

        // Existing empty directory (plus transient/empty/non-json files and token without refresh_token) -> AuthRequired.
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("oauth_states.json"), r#"{"state":"transient"}"#).unwrap();
        fs::write(dir.join("empty.json"), "").unwrap();
        fs::write(dir.join("blank_obj.json"), "{}").unwrap();
        fs::write(dir.join("notes.txt"), "not json").unwrap();
        fs::write(
            dir.join("norefresh@example.com.json"),
            r#"{"token":"access-only-no-refresh"}"#,
        )
        .unwrap();
        let zero_creds =
            inspect_google_workspace_credentials_dir(&dir, true, true, 2, None, now_ms);
        assert_eq!(zero_creds.state, IntegrationState::AuthRequired);
        assert_eq!(zero_creds.summary, "0 of 2 accounts authenticated");
        assert_eq!(
            zero_creds.action_kind,
            IntegrationActionKind::GoogleWorkspaceOAuth
        );
        assert_eq!(zero_creds.expires_at_ms, None);

        // One valid credential out of 2 expected -> Warn ("1 of 2 accounts authenticated").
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

        let partial = inspect_google_workspace_credentials_dir(&dir, true, true, 2, None, now_ms);
        assert_eq!(partial.state, IntegrationState::Warn);
        assert_eq!(partial.summary, "1 of 2 accounts authenticated");
        assert_eq!(
            partial.action_kind,
            IntegrationActionKind::GoogleWorkspaceOAuth
        );

        // Two valid credential JSON files -> Ok with account count, no access-token expiry, zero leaked secrets/emails.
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

        let ok_status = inspect_google_workspace_credentials_dir(&dir, true, true, 2, None, now_ms);
        assert_eq!(ok_status.state, IntegrationState::Ok);
        assert_eq!(ok_status.summary, "2 account(s) authenticated");
        assert_eq!(
            ok_status.action_kind,
            IntegrationActionKind::GoogleWorkspaceOAuth
        );

        assert_eq!(ok_status.expires_at_ms, None);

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

    #[tokio::test]
    async fn google_grants_are_checked_once_and_decide_the_state() {
        use std::sync::Arc;
        use std::sync::atomic::{AtomicUsize, Ordering};

        let hits = Arc::new(AtomicUsize::new(0));
        let hits_in_mock = hits.clone();
        let app = axum::Router::new().route(
            "/token",
            axum::routing::post(move |body: String| {
                let hits = hits_in_mock.clone();
                async move {
                    hits.fetch_add(1, Ordering::SeqCst);
                    assert!(body.contains("grant_type=refresh_token"));
                    let (code, json) = if body.contains("refresh_token=live") {
                        (200, r#"{"access_token":"new"}"#)
                    } else if body.contains("refresh_token=dead") {
                        (400, r#"{"error":"invalid_grant"}"#)
                    } else {
                        (503, "busy")
                    };
                    (axum::http::StatusCode::from_u16(code).unwrap(), json)
                }
            }),
        );
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let token_uri = format!("http://{}/token", listener.local_addr().unwrap());
        let mock = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });
        let grants = |tokens: &[&str]| -> Vec<GoogleGrant> {
            tokens
                .iter()
                .map(|token| GoogleGrant {
                    refresh_token: token.to_string(),
                    client_id: "id".to_string(),
                    client_secret: "secret".to_string(),
                    token_uri: Some(token_uri.clone()),
                })
                .collect()
        };
        let healthy = || IntegrationStatus {
            id: IntegrationId::GoogleWorkspace,
            name: "Google Workspace".to_string(),
            state: IntegrationState::Ok,
            summary: "2 account(s) authenticated".to_string(),
            expires_at_ms: None,
            action_kind: IntegrationActionKind::GoogleWorkspaceOAuth,
            action_url: None,
            guide: None,
            last_checked_ms: 0,
        };

        use GoogleGrantOutcome::{Rejected, Unknown, Valid};
        let cache = HealthCache::new();
        let all = ["live", "dead", "busy"];
        assert_eq!(
            cache.check_google_grants(grants(&all)).await,
            [Valid, Rejected, Unknown]
        );
        assert_eq!(
            cache.check_google_grants(grants(&all)).await,
            [Valid, Rejected, Unknown]
        );
        assert_eq!(hits.load(Ordering::SeqCst), 3, "answers are cached");
        // A new sign-in brings a new token, which must not inherit the old answer.
        assert_eq!(
            cache.check_google_grants(grants(&["live", "live2"])).await,
            [Valid, Valid]
        );
        assert_eq!(hits.load(Ordering::SeqCst), 4);
        mock.abort();

        let mut status = healthy();
        apply_google_grant_outcomes(&mut status, &[Valid, Valid]);
        assert_eq!(status, healthy());
        apply_google_grant_outcomes(&mut status, &[Valid, Unknown]);
        assert_eq!(status.state, IntegrationState::Warn);
        let mut status = healthy();
        apply_google_grant_outcomes(&mut status, &[Unknown, Rejected]);
        assert_eq!(status.state, IntegrationState::AuthRequired);
        assert_eq!(
            status.summary,
            "Sign-in expired or revoked for 1 of 2 account(s)"
        );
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

        // 2. Enabled Linear MCP server with missing token file -> AuthRequired + OAuth (NOT AgyLogin).
        cfg.mcp.get_mut("linear").unwrap().enabled = true;
        let missing = inspect_linear_mcp(&cfg, &dir, now_ms);
        assert_eq!(missing.state, IntegrationState::AuthRequired);
        assert_eq!(missing.summary, "Re-authenticate Linear MCP token");
        assert_eq!(missing.action_kind, IntegrationActionKind::OAuth);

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
        assert_eq!(ok.action_kind, IntegrationActionKind::OAuth);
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
        assert_eq!(no_refresh.action_kind, IntegrationActionKind::OAuth);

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
    fn find_executable_on_path_checks_regular_executable_files() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!(
            "hc-health-path-{}-{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        let bin_dir = dir.join("bin");
        let target_dir = dir.join("store");
        fs::create_dir_all(&bin_dir).unwrap();
        fs::create_dir_all(&target_dir).unwrap();

        // Missing -> false.
        assert!(!find_executable_on_path_in(
            vec![bin_dir.clone()],
            "spotify_player"
        ));

        // Directory with matching name -> false.
        let dir_named = bin_dir.join("spotify_player");
        fs::create_dir_all(&dir_named).unwrap();
        assert!(!find_executable_on_path_in(
            vec![bin_dir.clone()],
            "spotify_player"
        ));
        fs::remove_dir(&dir_named).unwrap();

        // Non-executable file (0644) -> false.
        fs::write(&dir_named, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&dir_named, fs::Permissions::from_mode(0o644)).unwrap();
        assert!(!find_executable_on_path_in(
            vec![bin_dir.clone()],
            "spotify_player"
        ));

        // Executable regular file (0755) -> true.
        fs::set_permissions(&dir_named, fs::Permissions::from_mode(0o755)).unwrap();
        assert!(find_executable_on_path_in(
            vec![bin_dir.clone()],
            "spotify_player"
        ));

        // Symlink to executable target (matching Nix profile layout) -> true.
        fs::remove_file(&dir_named).unwrap();
        let store_bin = target_dir.join("spotify_player");
        fs::write(&store_bin, "#!/bin/sh\n").unwrap();
        fs::set_permissions(&store_bin, fs::Permissions::from_mode(0o555)).unwrap();
        std::os::unix::fs::symlink(&store_bin, &dir_named).unwrap();
        assert!(find_executable_on_path_in(
            vec![bin_dir.clone()],
            "spotify_player"
        ));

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

        // 0. Unconfigured when spotify_credentials_file is None (even if CLI missing).
        let uncfg = inspect_spotify_credentials_fallback_with_cli(None, false, None, now_ms);
        assert_eq!(uncfg.id, IntegrationId::Spotify);
        assert_eq!(uncfg.state, IntegrationState::Unconfigured);
        assert_eq!(uncfg.summary, "Not configured");

        // 1. CLI missing on PATH -> Warn.
        let creds_path = dir.join("credentials.json");
        let no_cli =
            inspect_spotify_credentials_fallback_with_cli(Some(&creds_path), false, None, now_ms);
        assert_eq!(no_cli.id, IntegrationId::Spotify);
        assert_eq!(no_cli.state, IntegrationState::Warn);
        assert_eq!(no_cli.summary, "spotify_player CLI not installed on PATH");
        assert_eq!(
            no_cli.action_kind,
            IntegrationActionKind::SpotifyCredentials
        );

        // 2. CLI present, missing credentials.json -> AuthRequired.
        let missing =
            inspect_spotify_credentials_fallback_with_cli(Some(&creds_path), true, None, now_ms);
        assert_eq!(missing.id, IntegrationId::Spotify);
        assert_eq!(missing.state, IntegrationState::AuthRequired);
        assert_eq!(missing.summary, "Authenticate spotify-player credentials");
        assert_eq!(
            missing.action_kind,
            IntegrationActionKind::SpotifyCredentials
        );

        // 3. Empty credentials.json -> AuthRequired.
        fs::write(&creds_path, "").unwrap();
        let empty = inspect_spotify_credentials_file(&creds_path, true, None, now_ms);
        assert_eq!(empty.state, IntegrationState::AuthRequired);
        assert_eq!(empty.summary, "Authenticate spotify-player credentials");
        assert_eq!(empty.action_kind, IntegrationActionKind::SpotifyCredentials);

        // 4. Valid credentials.json WITHOUT sibling `*_token.json` -> AuthRequired for Web API token.
        let secret_canary = "SPOTIFY-OAUTH-CREDENTIAL-CANARY-987654321";
        let token_canary = "SPOTIFY-WEB-API-TOKEN-CANARY-123456789";
        fs::write(
            &creds_path,
            serde_json::json!({
                "username": "listener-canary",
                "auth_data": secret_canary,
            })
            .to_string(),
        )
        .unwrap();
        let no_token = inspect_spotify_credentials_file(&creds_path, true, None, now_ms);
        assert_eq!(no_token.state, IntegrationState::AuthRequired);
        assert_eq!(
            no_token.summary,
            "Authenticate spotify-player Web API token (run spotify_player authenticate)"
        );
        assert_eq!(
            no_token.action_kind,
            IntegrationActionKind::SpotifyCredentials
        );

        // 5. Empty, hidden, bare `_token.json`, or symlinked `*_token.json` must NOT satisfy check.
        let external_token = dir.join("outside-token.txt");
        fs::write(&external_token, token_canary).unwrap();
        let sym_token = dir.join("clientabc_token.json");
        std::os::unix::fs::symlink(&external_token, &sym_token).unwrap();
        fs::write(dir.join("empty_token.json"), "").unwrap();
        fs::write(dir.join(".hidden_token.json"), token_canary).unwrap();
        fs::write(dir.join("_token.json"), token_canary).unwrap();

        let sym_tok_status = inspect_spotify_credentials_file(&creds_path, true, None, now_ms);
        assert_eq!(sym_tok_status.state, IntegrationState::AuthRequired);
        assert_eq!(
            sym_tok_status.summary,
            "Authenticate spotify-player Web API token (run spotify_player authenticate)"
        );
        let sym_tok_serialized = serde_json::to_string(&sym_tok_status).unwrap();
        for forbidden in [secret_canary, token_canary, "clientabc_token.json"] {
            assert!(
                !sym_tok_serialized.contains(forbidden),
                "SEC-10 violation: {forbidden} leaked"
            );
        }
        fs::remove_file(&sym_token).unwrap();

        // 6. Both valid regular `credentials.json` and valid regular `<client_id>_token.json`
        //    with CLI on PATH -> Ok, zero secret/filename leakage (SEC-10).
        let valid_token = dir.join("clientid42_token.json");
        fs::write(
            &valid_token,
            serde_json::json!({ "access_token": token_canary }).to_string(),
        )
        .unwrap();
        let ok = inspect_spotify_credentials_file(&creds_path, true, None, now_ms);
        assert_eq!(ok.state, IntegrationState::Ok);
        assert_eq!(ok.summary, "Authenticated via spotify-player");
        assert_eq!(ok.expires_at_ms, None);
        assert_eq!(ok.action_kind, IntegrationActionKind::SpotifyCredentials);

        let ok_serialized = serde_json::to_string(&ok).unwrap();
        for forbidden in [
            secret_canary,
            token_canary,
            "listener-canary",
            "credentials.json",
            "clientid42_token.json",
        ] {
            assert!(
                !ok_serialized.contains(forbidden),
                "SEC-10 violation: {forbidden} leaked into Spotify health status"
            );
        }

        // 7. Symlink pointing to valid credentials.json -> rejected (AuthRequired), zero content leaked.
        let sym_path = dir.join("credentials-link.json");
        std::os::unix::fs::symlink(&creds_path, &sym_path).unwrap();
        let sym = inspect_spotify_credentials_file(&sym_path, true, None, now_ms);
        assert_eq!(sym.state, IntegrationState::AuthRequired);
        assert_eq!(sym.summary, "Authenticate spotify-player credentials");
        let sym_serialized = serde_json::to_string(&sym).unwrap();
        assert!(!sym_serialized.contains(secret_canary));

        // 8. Directory instead of regular file -> rejected (AuthRequired).
        let sub_dir = dir.join("not-a-file");
        fs::create_dir_all(&sub_dir).unwrap();
        let dir_status = inspect_spotify_credentials_file(&sub_dir, true, None, now_ms);
        assert_eq!(dir_status.state, IntegrationState::AuthRequired);
        assert_eq!(
            dir_status.summary,
            "Authenticate spotify-player credentials"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn stremio_status_cmd_exit_codes() {
        for (outcome, state, guide) in [
            (StatusCmdOutcome::Exited(0), IntegrationState::Ok, false),
            (
                StatusCmdOutcome::Exited(2),
                IntegrationState::AuthRequired,
                true,
            ),
            (StatusCmdOutcome::Exited(3), IntegrationState::Warn, false),
            (StatusCmdOutcome::Exited(4), IntegrationState::Warn, false),
            (
                StatusCmdOutcome::Exited(1),
                IntegrationState::Offline,
                false,
            ),
            (
                StatusCmdOutcome::TimedOutOrFailed,
                IntegrationState::Offline,
                false,
            ),
        ] {
            assert_eq!(classify_stremio_status_cmd(outcome).0, state);
            assert_eq!(stremio_needs_guide(outcome), guide);
        }
    }

    #[test]
    fn obsidian_and_tablet_status_cmd_exit_codes() {
        assert_eq!(
            classify_obsidian_status_cmd(StatusCmdOutcome::Exited(0)),
            (IntegrationState::Ok, "Vault sync active")
        );
        assert_eq!(
            classify_obsidian_status_cmd(StatusCmdOutcome::Exited(2)),
            (
                IntegrationState::AuthRequired,
                "Obsidian Sync login/setup required"
            )
        );
        assert_eq!(
            classify_obsidian_status_cmd(StatusCmdOutcome::Exited(1)).0,
            IntegrationState::Warn
        );
        assert_eq!(
            classify_obsidian_status_cmd(StatusCmdOutcome::TimedOutOrFailed).0,
            IntegrationState::Offline
        );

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

    #[test]
    fn inspect_slack_env_files_checks_presence_and_non_empty() {
        let dir = std::env::temp_dir().join(format!(
            "hc-health-slack-{}-{}",
            std::process::id(),
            rand::random::<u32>()
        ));
        fs::create_dir_all(&dir).unwrap();
        let tok_file = dir.join("xoxc");

        let mut srv = crate::config::McpServer {
            enabled: true,
            command: "slack-mcp".to_string(),
            ..Default::default()
        };
        assert_eq!(
            inspect_slack_env_files(&srv),
            SlackEnvFilesHealth::NotConfigured
        );

        srv.env_files
            .insert("SLACK_MCP_XOXC_TOKEN".to_string(), tok_file.clone());
        assert_eq!(
            inspect_slack_env_files(&srv),
            SlackEnvFilesHealth::MissingOrEmpty
        );

        fs::write(&tok_file, "").unwrap();
        assert_eq!(
            inspect_slack_env_files(&srv),
            SlackEnvFilesHealth::MissingOrEmpty
        );

        fs::write(&tok_file, "xoxc-canary-123").unwrap();
        assert_eq!(inspect_slack_env_files(&srv), SlackEnvFilesHealth::Present);

        // Directory symlink (matching /run/agenix -> /run/agenix.d/1) resolves regular file cleanly.
        let link_dir = dir.join("agenix-link");
        let real_dir = dir.join("agenix-real");
        fs::create_dir_all(&real_dir).unwrap();
        fs::write(real_dir.join("xoxd"), "xoxd-canary-456").unwrap();
        std::os::unix::fs::symlink(&real_dir, &link_dir).unwrap();
        srv.env_files
            .insert("SLACK_MCP_XOXD_TOKEN".to_string(), link_dir.join("xoxd"));
        assert_eq!(inspect_slack_env_files(&srv), SlackEnvFilesHealth::Present);

        let _ = fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn slack_auth_test_probe_parses_ok_bool_only() {
        use axum::Router;
        use axum::routing::post;
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let app = Router::new()
            .route(
                "/ok",
                post(|| async {
                    r#"{"ok":true,"team":"SecretCorp","user":"alice-canary","url":"https://secret.slack.com/"}"#
                }),
            )
            .route(
                "/bad",
                post(|| async { r#"{"ok":false,"error":"invalid_auth"}"# }),
            );
        let task = tokio::spawn(async move {
            let _ = axum::serve(listener, app).await;
        });

        let ok = run_slack_auth_test_probe(
            &format!("http://127.0.0.1:{}/ok", addr.port()),
            "xoxc-test-token".to_string(),
            Some("xoxd-test-cookie".to_string()),
        )
        .await;
        assert_eq!(ok, SlackAuthTestOutcome::Ok);

        let bad = run_slack_auth_test_probe(
            &format!("http://127.0.0.1:{}/bad", addr.port()),
            "xoxc-expired".to_string(),
            None,
        )
        .await;
        assert_eq!(bad, SlackAuthTestOutcome::AuthRequired);

        task.abort();
    }

    #[test]
    fn integration_action_kind_wire_serialization_matches_dashboard_types() {
        let cases = [
            (IntegrationActionKind::None, "\"none\""),
            (IntegrationActionKind::AgyLogin, "\"agy_login\""),
            (IntegrationActionKind::ClaudeToken, "\"claude_token\""),
            (IntegrationActionKind::OAuth, "\"oauth\""),
            (
                IntegrationActionKind::GoogleWorkspaceOAuth,
                "\"google_workspace_oauth\"",
            ),
            (
                IntegrationActionKind::SpotifyCredentials,
                "\"spotify_credentials\"",
            ),
            (IntegrationActionKind::QrPair, "\"qr_pair\""),
            (IntegrationActionKind::TabletCode, "\"tablet_code\""),
            (IntegrationActionKind::TabletRegister, "\"tablet_register\""),
            (IntegrationActionKind::VpnLogin, "\"vpn_login\""),
            (IntegrationActionKind::StremioInstall, "\"stremio_install\""),
            (IntegrationActionKind::GuidedHelp, "\"guided_help\""),
            (IntegrationActionKind::ExternalLink, "\"external_link\""),
        ];
        for (kind, expected) in cases {
            assert_eq!(serde_json::to_string(&kind).unwrap(), expected);
        }
    }
}
