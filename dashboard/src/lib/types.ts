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
  | 'mcp_slack';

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

export interface VapidKeyResponse {
  enabled: boolean;
  public_key: string | null;
}

export interface PushTestResponse {
  ok: boolean;
  delivered: number;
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

export interface NodeCapabilities {
  gather_context: boolean;
  present: boolean;
  dismiss: boolean;
  clipboard_copy: boolean;
  open_url: boolean;
  open_viewer: boolean;
  exec: boolean;
  tts: boolean;
  coding: boolean;
}

export interface HostSummary {
  device_id: string;
  name: string;
  platform: string;
  location_tag: string;
  online: boolean;
  locked: boolean;
  idle_secs: number;
  active_window_hint?: string;
  capabilities: NodeCapabilities;
  last_seen_at_ms: number;
}

export type Lane = 'thread' | 'automated' | 'caller' | 'restricted';

export type TurnStatus =
  | 'queued'
  | 'running'
  | 'needs_attention'
  | 'completed'
  | 'suppressed'
  | 'failed'
  | 'cancelled';

export type TurnOrigin =
  | 'cli'
  | 'voice'
  | 'typed'
  | 'schedule'
  | 'schedule_script'
  | 'distill';

export type QuestionKind = 'yes_no' | 'open';

export interface PendingQuestion {
  question: string;
  kind: QuestionKind;
  asked_at_ms: number;
}

export interface StatusNote {
  at_ms: number;
  kind: 'status' | 'narration' | 'question';
  text: string;
  answer?: string;
}

export interface WidgetSpec {
  id: string;
  kind: string;
  title: string;
  data?: unknown;
}

export interface HistoryActiveThread {
  id: number;
  conversation_id: number;
  lane: Lane;
  status: TurnStatus;
  profile?: string;
  project_slug?: string;
  created_at_ms: number;
  started_at_ms?: number;
  elapsed_secs: number;
  title: string;
  request: string;
  origin: TurnOrigin;
  root_origin?: TurnOrigin;
  schedule_id?: number;
  schedule_name?: string;
  latest_status?: string;
  pending_question?: PendingQuestion;
}

export interface HistoryItem {
  id: number;
  conversation_id: number;
  turn_count: number;
  lane: Lane;
  status: TurnStatus;
  origin: TurnOrigin;
  root_origin?: TurnOrigin;
  profile?: string;
  schedule_id?: number;
  schedule_name?: string;
  created_at_ms: number;
  created_local: string;
  created_date: string;
  relative_time: string;
  title: string;
  request_preview: string;
  answer_preview: string;
  widget_count: number;
  has_answer: boolean;
  error_preview?: string;
  project_slug?: string;
}

export interface TurnRecord {
  id: number;
  lane: Lane;
  status: TurnStatus;
  profile?: string;
  session_id?: string;
  conversation_id: number;
  created_at_ms: number;
  started_at_ms?: number;
  finished_at_ms?: number;
  request: string;
  answer: string;
  denied?: string[];
  fail_reason?: string;
  error_message?: string;
  suppressed_token?: string;
  widgets?: WidgetSpec[];
  origin?: TurnOrigin;
  schedule_id?: number;
  hidden?: boolean;
  caller?: string;
  project_slug?: string;
  status_notes?: StatusNote[];
  pending_question?: PendingQuestion;
  tool_icons?: string[];
  origin_device_id?: string;
  origin_host?: string;
  origin_platform?: string;
  origin_location?: string;
}

export type DiscoveredSessionStatus =
  | 'running'
  | 'idle'
  | 'background'
  | 'handed_off'
  | 'needs_attention'
  | 'stopped'
  | 'failed';

export interface ManagedSessionMeta {
  id: string;
  owner: 'orchestrator' | 'user';
  status: string;
  project_slug?: string;
  last_summary?: string;
  handback_requested?: boolean;
}

export interface DiscoveredCodingSession {
  cli: 'claude' | 'agy' | string;
  session_id: string;
  title: string;
  cwd: string;
  status: DiscoveredSessionStatus;
  is_live: boolean;
  is_background_job?: boolean;
  bg_job_id?: string;
  pid?: number;
  tmux_session_name?: string;
  tmux_window_name?: string;
  tmux_pane_id?: string;
  updated_at_ms: number;
  project_slug?: string;
  managed?: ManagedSessionMeta;
  target_host: string;
  target_host_name?: string;
  sandbox_id?: string;
}

export interface ReadOnlyMemoryFile {
  path: string;
  content: string;
  chars: number;
}

export interface MemorySnapshot {
  read_only: ReadOnlyMemoryFile[];
  target_file: string;
  target_content: string;
  target_used_chars: number;
  target_max_chars: number;
  combined_used_chars: number;
  max_chars: number;
}

export type FailureDeliver = 'notify' | 'log' | 'silent';

export interface ScheduleRecord {
  id: number;
  name: string;
  enabled: boolean;
  managed?: boolean;
  schedule_spec: string;
  prompt?: string;
  profile?: string;
  script?: string;
  no_agent: boolean;
  suppress_token?: string;
  failure_deliver: FailureDeliver;
  max_runs?: number;
  expires_at?: number;
  run_count: number;
  consecutive_failures: number;
  next_run_at?: number;
  last_run_at?: number;
  last_status?: string;
  last_error?: string;
  created_at: number;
  updated_at: number;
}

export type DraftStatus = 'pending' | 'consumed' | 'dismissed' | 'expired';

export type DraftAction = 'copy' | 'paste' | 'edit' | 'dismiss';

export interface DraftCheckpoint {
  id: number;
  turn_id?: number;
  token: string;
  channel: string;
  app_name: string;
  sender: string;
  chat_target?: string;
  source_notif_id?: number;
  window_class?: string;
  context_note?: string;
  draft_text?: string;
  status: DraftStatus;
  consumed_action?: DraftAction;
  created_at_ms: number;
  expires_at_ms: number;
  consumed_at_ms?: number;
}

export type DashboardEvent =
  | 'threads_changed'
  | 'health_changed'
  | 'devices_changed'
  | 'drafts_changed'
  | 'audit_appended'
  | 'coding_changed'
  | 'schedules_changed'
  | 'memory_changed';

export type RpcRequest =
  | { type: 'status' }
  | {
      type: 'ask';
      text: string;
      wait?: boolean;
      new?: boolean;
      profile?: string;
      reply_to?: number;
      interrupt?: boolean;
      stream?: boolean;
      source?: 'cli' | 'voice' | 'typed';
      project?: string;
    }
  | { type: 'attach'; conversation_id: number }
  | { type: 'answer_question'; conversation_id: number; answer: string }
  | { type: 'cancel'; id?: number; keep_coding?: boolean }
  | {
      type: 'history_feed';
      limit?: number;
      lane?: Lane;
      include_failed?: boolean;
      query?: string;
    }
  | { type: 'conversation_get'; id: number; include_hidden?: boolean; limit?: number }
  | {
      type: 'coding_list';
      limit?: number;
      query?: string;
      include_terminal?: boolean;
      target?: string;
    }
  | {
      type: 'coding_start';
      cli?: string;
      cwd?: string;
      prompt: string;
      project_slug?: string;
      title?: string;
      model?: string;
      target?: string;
      repo?: string;
    }
  | { type: 'coding_output'; id: string; tail?: number }
  | { type: 'coding_send'; id: string; prompt: string }
  | { type: 'coding_answer'; id: string; action?: string; text?: string }
  | { type: 'coding_takeover'; id: string }
  | { type: 'coding_handback'; id: string; prompt?: string }
  | { type: 'coding_stop'; id: string }
  | { type: 'memory_inspect' }
  | { type: 'memory_write'; content: string }
  | { type: 'memory_append'; section?: string; text: string }
  | { type: 'schedule_list'; include_disabled?: boolean }
  | { type: 'schedule_get'; target: string; recent_turns_limit?: number }
  | {
      type: 'schedule_add';
      name: string;
      schedule_spec: string;
      prompt?: string;
      profile?: string;
      script?: string;
      no_agent?: boolean;
      suppress_token?: string;
      failure_deliver?: FailureDeliver;
      max_runs?: number;
      expires_at?: number;
    }
  | { type: 'schedule_set_enabled'; target: string; enabled: boolean }
  | { type: 'schedule_run'; target: string }
  | { type: 'schedule_remove'; target: string }
  | { type: 'draft_list'; include_all?: boolean; limit?: number }
  | { type: 'draft_get'; target: string }
  | { type: 'draft_resume'; token: string; action: DraftAction }
  | { type: 'host_list' };

export type RpcReply =
  | { type: 'accepted'; id: number }
  | { type: 'chunk'; id: number; text: string }
  | { type: 'progress'; id: number; status: string }
  | { type: 'widget'; id: number; widget: WidgetSpec }
  | { type: 'reset'; id: number }
  | {
      type: 'answer';
      id: number;
      text: string;
      denied?: string[];
      suppressed?: boolean;
      widgets?: WidgetSpec[];
      conversation_id?: number;
      profile?: string;
      project_slug?: string;
      status_notes?: StatusNote[];
    }
  | {
      type: 'thread_snapshot';
      conversation_id: number;
      turn_id: number;
      status: string;
      request: string;
      text_so_far: string;
      progress?: string;
      status_notes?: StatusNote[];
      pending_question?: PendingQuestion;
    }
  | { type: 'status_note'; id: number; note: StatusNote }
  | { type: 'question'; id: number; conversation_id: number; question: PendingQuestion }
  | { type: 'question_cleared'; id: number; conversation_id: number; answer: string }
  | { type: 'failed'; id: number; reason: string; message: string }
  | { type: 'cancelled'; id: number | null }
  | { type: 'ok'; message: string }
  | {
      type: 'history_feed';
      now_ms: number;
      items: HistoryItem[];
      active_threads: HistoryActiveThread[];
    }
  | { type: 'conversation'; turns: TurnRecord[] }
  | { type: 'coding_list'; sessions: DiscoveredCodingSession[]; warnings?: string[] }
  | { type: 'coding_output'; text: string; last_output_path?: string; truncated?: boolean }
  | { type: 'coding_result'; payload: Record<string, unknown> }
  | { type: 'memory_snapshot'; snapshot: MemorySnapshot }
  | { type: 'memory_written'; bytes_written: number; total_chars: number; max_chars: number }
  | { type: 'schedule_list'; schedules: ScheduleRecord[] }
  | { type: 'schedule_detail'; schedule: ScheduleRecord | null; recent_turns?: TurnRecord[] }
  | { type: 'schedule'; schedule: ScheduleRecord }
  | { type: 'draft_list'; drafts: DraftCheckpoint[] }
  | { type: 'draft'; draft: DraftCheckpoint | null }
  | {
      type: 'draft_resumed';
      id: number;
      turn_id?: number;
      action: DraftAction;
      status: string;
      message?: string;
    }
  | { type: 'host_list'; hosts: HostSummary[] }
  | { type: 'error'; message: string };

export type WsClientFrame =
  | { op: 'request'; req_id: string; request: RpcRequest }
  | { op: 'cancel_request'; req_id: string }
  | { op: 'ping'; ts_ms?: number };

export type WsServerFrame =
  | { op: 'hello'; protocol_version: number; device_id?: string; role?: DeviceRole }
  | { op: 'reply'; req_id: string; reply: RpcReply }
  | { op: 'done'; req_id: string }
  | { op: 'pong'; ts_ms?: number }
  | { op: 'error'; req_id?: string; message: string }
  | { op: 'dashboard_event'; event: DashboardEvent };

export type PtyServerControl =
  | { op: 'exit'; code: number }
  | { op: 'error'; message: string };
