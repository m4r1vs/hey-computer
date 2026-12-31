export type DeviceRole = 'host_node' | 'mobile' | 'cli' | 'web';

export type AuditOutcome = 'ok' | 'denied' | 'error';

export type IntegrationId =
  | 'agy'
  | 'claude'
  | 'google_workspace'
  | 'linear'
  | 'spotify'
  | 'whatsapp'
  | 'signal'
  | 'tablet'
  | 'vpn_gitlab'
  | 'obsidian'
  | 'mcp_slack'
  | 'stremio';

export type IntegrationState = 'ok' | 'warn' | 'auth_required' | 'offline' | 'unconfigured';

export type IntegrationActionKind =
  | 'none'
  | 'agy_login'
  | 'claude_token'
  | 'oauth'
  | 'google_workspace_oauth'
  | 'spotify_credentials'
  | 'qr_pair'
  | 'tablet_code'
  | 'tablet_register'
  | 'vpn_login'
  | 'stremio_install'
  | 'guided_help'
  | 'external_link';

export interface IntegrationGuideStep {
  title: string;
  detail?: string;
  command?: string;
  url?: string;
}

export interface IntegrationGuide {
  title: string;
  summary: string;
  steps: IntegrationGuideStep[];
}

export interface IntegrationStatus {
  id: IntegrationId;
  name: string;
  state: IntegrationState;
  summary: string;
  expires_at_ms?: number;
  action_kind: IntegrationActionKind;
  action_url?: string;
  guide?: IntegrationGuide;
  last_checked_ms: number;
}

export interface IntegrationsHealthResponse {
  integrations: IntegrationStatus[];
}

export interface AuthStatusResponse {
  passkey_registered: boolean;
  authenticated: boolean;
  step_up_active: boolean;
  step_up_until_ms?: number;
  csrf_token?: string;
  rp_id: string;
}

export interface WebAuthnStartResponse {
  challenge_id: string;
  options: Record<string, unknown>;
}

export interface RegisterFinishResponse {
  ok: boolean;
  credential_id: string;
  label: string;
}

export interface LoginFinishResponse {
  authenticated: boolean;
  step_up_active: boolean;
  csrf_token: string;
  expires_at_ms: number;
  step_up_until_ms: number;
}

export interface StepUpFinishResponse {
  step_up_active: boolean;
  step_up_until_ms: number;
}

export interface StartAgyLoginResponse {
  job_id: string;
  authorize_url: string;
}

export interface StartOAuthResponse {
  authorize_url: string;
  state: string;
}

export type GoogleWorkspaceOAuthMode = 'web_callback' | 'paste_redirect';

export interface StartGoogleWorkspaceOAuthResponse {
  authorize_url: string;
  state: string;
  mode: GoogleWorkspaceOAuthMode;
}

export interface FinishOAuthResponse {
  ok: boolean;
  provider: string;
  expires_at_ms?: number;
}

export interface StartVpnLoginResponse {
  status: 'url' | 'already_connected';
  authorize_url?: string;
}

export interface PairStartResponse {
  ok: boolean;
  platform: 'whatsapp' | 'signal';
  job_id: string;
}

export type PairEvent =
  | { type: 'started'; platform: string }
  | { type: 'qr'; data: string }
  | { type: 'paired'; detail: string }
  | { type: 'error'; message: string }
  | { type: 'cancelled' }
  | { type: 'timeout' };

export interface TabletPairCodeResponse {
  code: string;
}

export interface StremioInstallUrlResponse {
  url: string;
}

export interface DeviceRecord {
  id: string;
  name: string;
  role: DeviceRole;
  platform?: string;
  cert_serial?: string;
  cert_fingerprint?: string;
  capabilities?: string[];
  online: boolean;
  locked: boolean;
  location_tag?: string;
  last_seen_at?: number;
  created_at: number;
  revoked_at?: number;
}

export interface EnrollTokenResponse {
  token: string;
  device_name: string;
  role: DeviceRole;
  expires_at_ms: number;
  ca_fingerprint: string;
}

export interface RevokeDeviceResponse {
  id: string;
  revoked: boolean;
}

export interface DeleteDeviceResponse {
  id: string;
  deleted: boolean;
}

export interface AuditEvent {
  id: number;
  created_at: number;
  actor: string;
  device_id?: string;
  turn_id?: number;
  event_type: string;
  summary: string;
  outcome: AuditOutcome;
  meta?: Record<string, unknown>;
}
