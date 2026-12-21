import type {
  AuditEvent,
  AuthStatusResponse,
  DeviceRecord,
  DeviceRole,
  EnrollTokenResponse,
  FinishOAuthResponse,
  IntegrationsHealthResponse,
  LoginFinishResponse,
  PairStartResponse,
  PushTestResponse,
  RegisterFinishResponse,
  RevokeDeviceResponse,
  RpcReply,
  RpcRequest,
  StartAgyLoginResponse,
  StartGoogleWorkspaceOAuthResponse,
  StartOAuthResponse,
  StartVpnLoginResponse,
  StepUpFinishResponse,
  TabletPairCodeResponse,
  VapidKeyResponse,
  WebAuthnStartResponse,
} from './types';

export type StepUpHandler = () => Promise<boolean>;
export type UnauthenticatedHandler = () => void;
export type StepUpActiveListener = (active: boolean) => void;
export type StepUpUntilListener = (untilMs: number | null) => void;

const MUTATING_METHODS = new Set(['POST', 'PUT', 'PATCH', 'DELETE']);

// Strictly in-memory CSRF token and step-up deadline; never persisted in web storage.
let inMemoryCsrfToken: string | null = null;
let inMemoryStepUpUntilMs: number | null = null;
let stepUpHandler: StepUpHandler | null = null;
let unauthenticatedHandler: UnauthenticatedHandler | null = null;
let stepUpActiveListener: StepUpActiveListener | null = null;
let stepUpUntilListener: StepUpUntilListener | null = null;
let inflightStepUp: Promise<boolean> | null = null;

export class ApiError extends Error {
  readonly status: number;
  readonly stepUpRequired: boolean;

  constructor(status: number, message: string, stepUpRequired = false) {
    super(message);
    this.name = 'ApiError';
    this.status = status;
    this.stepUpRequired = stepUpRequired;
  }
}

export function setCsrfToken(token: string | null): void {
  inMemoryCsrfToken = token && token.trim() ? token.trim() : null;
}

export function getCsrfToken(): string | null {
  return inMemoryCsrfToken;
}

export function setStepUpHandler(handler: StepUpHandler | null): void {
  stepUpHandler = handler;
}

export function setUnauthenticatedHandler(handler: UnauthenticatedHandler | null): void {
  unauthenticatedHandler = handler;
}

export function setStepUpActiveListener(listener: StepUpActiveListener | null): void {
  stepUpActiveListener = listener;
}

export function setStepUpUntilListener(listener: StepUpUntilListener | null): void {
  stepUpUntilListener = listener;
}

export function getStepUpUntilMs(): number | null {
  return inMemoryStepUpUntilMs;
}

function updateStepUpState(active: boolean, untilMs: number | null): void {
  inMemoryStepUpUntilMs = active && typeof untilMs === 'number' && untilMs > 0 ? untilMs : null;
  stepUpActiveListener?.(active);
  stepUpUntilListener?.(inMemoryStepUpUntilMs);
}

export function isStepUpErrorMessage(message: string): boolean {
  const lower = message.toLowerCase();
  return lower.includes('step-up') || lower.includes('step_up');
}

async function runCoalescedStepUp(): Promise<boolean> {
  if (!stepUpHandler) return false;
  if (!inflightStepUp) {
    inflightStepUp = stepUpHandler().finally(() => {
      inflightStepUp = null;
    });
  }
  return inflightStepUp;
}

export async function ensureStepUp(currentlyActive: boolean): Promise<boolean> {
  if (currentlyActive) return true;
  return runCoalescedStepUp();
}

export interface ApiFetchOptions extends RequestInit {
  allowStepUpRetry?: boolean;
}

export async function apiFetch<T>(path: string, options: ApiFetchOptions = {}): Promise<T> {
  const { allowStepUpRetry = true, headers: rawHeaders, ...rest } = options;
  const method = (rest.method ?? 'GET').toUpperCase();
  const headers = new Headers(rawHeaders);

  if (MUTATING_METHODS.has(method) && inMemoryCsrfToken) {
    headers.set('X-HC-CSRF', inMemoryCsrfToken);
  }
  if (typeof rest.body === 'string' && !headers.has('Content-Type')) {
    headers.set('Content-Type', 'application/json');
  }

  const response = await fetch(path, {
    ...rest,
    method,
    headers,
    credentials: 'same-origin',
    cache: 'no-store',
  });

  const text = await response.text();
  let parsed: unknown = null;
  if (text.length > 0) {
    try {
      parsed = JSON.parse(text);
    } catch {
      parsed = null;
    }
  }

  const extractMessage = (): string => {
    if (
      parsed &&
      typeof parsed === 'object' &&
      'message' in parsed &&
      typeof (parsed as { message: unknown }).message === 'string'
    ) {
      return (parsed as { message: string }).message;
    }
    return response.statusText || `HTTP ${response.status}`;
  };

  if (response.status === 401) {
    setCsrfToken(null);
    updateStepUpState(false, null);
    unauthenticatedHandler?.();
    throw new ApiError(401, extractMessage(), false);
  }

  if (response.status === 403) {
    const msg = extractMessage();
    const needsStepUp = isStepUpErrorMessage(msg);
    if (needsStepUp && allowStepUpRetry && stepUpHandler) {
      updateStepUpState(false, null);
      const verified = await runCoalescedStepUp();
      if (verified) {
        return apiFetch<T>(path, { ...options, allowStepUpRetry: false });
      }
    }
    throw new ApiError(403, msg, needsStepUp);
  }

  if (!response.ok) {
    throw new ApiError(response.status, extractMessage(), false);
  }

  return parsed as T;
}

export async function rpc<T extends RpcReply = RpcReply>(
  request: RpcRequest,
  opts: { allowStepUpRetry?: boolean } = {}
): Promise<T> {
  const { allowStepUpRetry = true } = opts;
  const reply = await apiFetch<RpcReply>('/api/v1/rpc', {
    method: 'POST',
    body: JSON.stringify(request),
    allowStepUpRetry,
  });
  if (reply.type === 'error') {
    const needsStepUp = isStepUpErrorMessage(reply.message);
    if (needsStepUp && allowStepUpRetry && stepUpHandler) {
      updateStepUpState(false, null);
      const verified = await runCoalescedStepUp();
      if (verified) {
        return rpc<T>(request, { allowStepUpRetry: false });
      }
    }
    throw new ApiError(needsStepUp ? 403 : 400, reply.message, needsStepUp);
  }
  return reply as T;
}

// ---------------------------------------------------------------------------
// Base64url & WebAuthn ceremony helpers
// ---------------------------------------------------------------------------

export function base64urlToBytes(b64url: string): Uint8Array<ArrayBuffer> {
  const clean = b64url.trim().replace(/-/g, '+').replace(/_/g, '/');
  const padLen = (4 - (clean.length % 4)) % 4;
  const padded = clean + '='.repeat(padLen);
  const binary = atob(padded);
  const buf = new ArrayBuffer(binary.length);
  const out = new Uint8Array(buf);
  for (let i = 0; i < binary.length; i += 1) {
    out[i] = binary.charCodeAt(i);
  }
  return out;
}

export function bytesToBase64url(input: ArrayBuffer | Uint8Array): string {
  const bytes = input instanceof Uint8Array ? input : new Uint8Array(input);
  let binary = '';
  for (let i = 0; i < bytes.length; i += 1) {
    binary += String.fromCharCode(bytes[i]);
  }
  return btoa(binary).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/g, '');
}

interface CredentialDescriptorJson {
  id: string;
  type: PublicKeyCredentialType;
  transports?: AuthenticatorTransport[];
}

export interface RegisterCredentialPayload {
  id: string;
  rawId: string;
  type: string;
  response: {
    attestationObject: string;
    clientDataJSON: string;
    transports?: AuthenticatorTransport[];
  };
  extensions: AuthenticationExtensionsClientOutputs;
}

export interface AuthCredentialPayload {
  id: string;
  rawId: string;
  type: string;
  response: {
    authenticatorData: string;
    clientDataJSON: string;
    signature: string;
    userHandle: string | null;
  };
  extensions: AuthenticationExtensionsClientOutputs;
}

export async function webauthnCreate(
  optionsJson: Record<string, unknown>
): Promise<RegisterCredentialPayload> {
  if (!navigator.credentials || typeof navigator.credentials.create !== 'function') {
    throw new Error('Passkeys (WebAuthn) are not supported by this browser.');
  }
  const rawPk = (optionsJson.publicKey ?? optionsJson) as Record<string, unknown>;
  const rawUser = rawPk.user as Record<string, unknown>;
  const rawExclude = Array.isArray(rawPk.excludeCredentials)
    ? (rawPk.excludeCredentials as CredentialDescriptorJson[])
    : undefined;

  const publicKey: PublicKeyCredentialCreationOptions = {
    ...(rawPk as unknown as PublicKeyCredentialCreationOptions),
    challenge: base64urlToBytes(String(rawPk.challenge)),
    user: {
      ...(rawUser as unknown as PublicKeyCredentialUserEntity),
      id: base64urlToBytes(String(rawUser.id)),
    },
    excludeCredentials: rawExclude?.map((c) => ({
      ...c,
      id: base64urlToBytes(c.id),
    })),
  };

  const cred = (await navigator.credentials.create({ publicKey })) as PublicKeyCredential | null;
  if (!cred) {
    throw new Error('Passkey registration was cancelled.');
  }
  const resp = cred.response as AuthenticatorAttestationResponse;
  const transports =
    typeof resp.getTransports === 'function'
      ? (resp.getTransports() as AuthenticatorTransport[])
      : undefined;

  return {
    id: cred.id,
    rawId: bytesToBase64url(cred.rawId),
    type: cred.type,
    response: {
      attestationObject: bytesToBase64url(resp.attestationObject),
      clientDataJSON: bytesToBase64url(resp.clientDataJSON),
      ...(transports && transports.length > 0 ? { transports } : {}),
    },
    extensions: cred.getClientExtensionResults(),
  };
}

export async function webauthnGet(
  optionsJson: Record<string, unknown>
): Promise<AuthCredentialPayload> {
  if (!navigator.credentials || typeof navigator.credentials.get !== 'function') {
    throw new Error('Passkeys (WebAuthn) are not supported by this browser.');
  }
  const rawPk = (optionsJson.publicKey ?? optionsJson) as Record<string, unknown>;
  const rawAllow = Array.isArray(rawPk.allowCredentials)
    ? (rawPk.allowCredentials as CredentialDescriptorJson[])
    : undefined;

  const publicKey: PublicKeyCredentialRequestOptions = {
    ...(rawPk as unknown as PublicKeyCredentialRequestOptions),
    challenge: base64urlToBytes(String(rawPk.challenge)),
    allowCredentials: rawAllow?.map((c) => ({
      ...c,
      id: base64urlToBytes(c.id),
    })),
  };

  const cred = (await navigator.credentials.get({ publicKey })) as PublicKeyCredential | null;
  if (!cred) {
    throw new Error('Passkey verification was cancelled.');
  }
  const resp = cred.response as AuthenticatorAssertionResponse;

  return {
    id: cred.id,
    rawId: bytesToBase64url(cred.rawId),
    type: cred.type,
    response: {
      authenticatorData: bytesToBase64url(resp.authenticatorData),
      clientDataJSON: bytesToBase64url(resp.clientDataJSON),
      signature: bytesToBase64url(resp.signature),
      userHandle: resp.userHandle ? bytesToBase64url(resp.userHandle) : null,
    },
    extensions: cred.getClientExtensionResults(),
  };
}

// ---------------------------------------------------------------------------
// Auth API
// ---------------------------------------------------------------------------

export async function getAuthStatus(): Promise<AuthStatusResponse> {
  const status = await apiFetch<AuthStatusResponse>('/api/v1/auth/status', {
    method: 'GET',
    allowStepUpRetry: false,
  });
  setCsrfToken(status.csrf_token ?? null);
  updateStepUpState(status.step_up_active, status.step_up_until_ms ?? null);
  return status;
}

export async function performPasskeyRegistration(params: {
  bootstrapToken?: string;
  label?: string;
}): Promise<RegisterFinishResponse> {
  const body: Record<string, string> = {};
  if (params.bootstrapToken?.trim()) body.bootstrap_token = params.bootstrapToken.trim();
  if (params.label?.trim()) body.label = params.label.trim();

  const start = await apiFetch<WebAuthnStartResponse>('/api/v1/auth/register/start', {
    method: 'POST',
    body: JSON.stringify(body),
    allowStepUpRetry: !params.bootstrapToken,
  });
  const credential = await webauthnCreate(start.options);
  return apiFetch<RegisterFinishResponse>('/api/v1/auth/register/finish', {
    method: 'POST',
    body: JSON.stringify({
      challenge_id: start.challenge_id,
      credential,
    }),
    allowStepUpRetry: false,
  });
}

export async function performPasskeyLogin(): Promise<LoginFinishResponse> {
  const start = await apiFetch<WebAuthnStartResponse>('/api/v1/auth/login/start', {
    method: 'POST',
    allowStepUpRetry: false,
  });
  const credential = await webauthnGet(start.options);
  const finished = await apiFetch<LoginFinishResponse>('/api/v1/auth/login/finish', {
    method: 'POST',
    body: JSON.stringify({
      challenge_id: start.challenge_id,
      credential,
    }),
    allowStepUpRetry: false,
  });
  setCsrfToken(finished.csrf_token);
  updateStepUpState(finished.step_up_active, finished.step_up_until_ms);
  return finished;
}

export async function performPasskeyStepUp(): Promise<StepUpFinishResponse> {
  const start = await apiFetch<WebAuthnStartResponse>('/api/v1/auth/step-up/start', {
    method: 'POST',
    allowStepUpRetry: false,
  });
  const credential = await webauthnGet(start.options);
  const finished = await apiFetch<StepUpFinishResponse>('/api/v1/auth/step-up/finish', {
    method: 'POST',
    body: JSON.stringify({
      challenge_id: start.challenge_id,
      credential,
    }),
    allowStepUpRetry: false,
  });
  updateStepUpState(finished.step_up_active, finished.step_up_until_ms);
  return finished;
}

export async function logout(): Promise<void> {
  try {
    await apiFetch<{ ok: boolean }>('/api/v1/auth/logout', {
      method: 'POST',
      allowStepUpRetry: false,
    });
  } finally {
    setCsrfToken(null);
    updateStepUpState(false, null);
  }
}

// ---------------------------------------------------------------------------
// Integrations & Pairing API
// ---------------------------------------------------------------------------

export function getIntegrationsHealth(refresh = false): Promise<IntegrationsHealthResponse> {
  const path = refresh ? '/api/v1/integrations/health?refresh=1' : '/api/v1/integrations/health';
  return apiFetch<IntegrationsHealthResponse>(path);
}

export function startGoogleWorkspaceOAuth(
  loginHint?: string
): Promise<StartGoogleWorkspaceOAuthResponse> {
  const trimmed = loginHint?.trim();
  const body = trimmed ? { login_hint: trimmed } : {};
  return apiFetch<StartGoogleWorkspaceOAuthResponse>(
    '/api/v1/integrations/google-workspace/oauth/start',
    {
      method: 'POST',
      body: JSON.stringify(body),
    }
  );
}

export function finishGoogleWorkspaceOAuth(params: {
  callbackUrl?: string;
  code?: string;
  state?: string;
}): Promise<FinishOAuthResponse> {
  const body: Record<string, string> = {};
  if (params.callbackUrl?.trim()) body.callback_url = params.callbackUrl.trim();
  if (params.code?.trim()) body.code = params.code.trim();
  if (params.state?.trim()) body.state = params.state.trim();
  return apiFetch<FinishOAuthResponse>('/api/v1/integrations/google-workspace/oauth/finish', {
    method: 'POST',
    body: JSON.stringify(body),
  });
}

export function saveSpotifyCredentials(credentialsJson: string): Promise<{ ok: boolean }> {
  return apiFetch<{ ok: boolean }>('/api/v1/integrations/spotify/credentials', {
    method: 'POST',
    body: JSON.stringify({ credentials_json: credentialsJson }),
  });
}

export function registerTabletDevice(code: string): Promise<{ ok: boolean }> {
  return apiFetch<{ ok: boolean }>('/api/v1/integrations/tablet/register', {
    method: 'POST',
    body: JSON.stringify({ code }),
  });
}

export function startVpnGitlabLogin(): Promise<StartVpnLoginResponse> {
  return apiFetch<StartVpnLoginResponse>('/api/v1/integrations/vpn-gitlab/login/start', {
    method: 'POST',
  });
}

export function startAgyLogin(): Promise<StartAgyLoginResponse> {
  return apiFetch<StartAgyLoginResponse>('/api/v1/integrations/agy/login/start', {
    method: 'POST',
  });
}

export function finishAgyLogin(code: string): Promise<{ ok: boolean }> {
  return apiFetch<{ ok: boolean }>('/api/v1/integrations/agy/login/finish', {
    method: 'POST',
    body: JSON.stringify({ code }),
  });
}

export function cancelAgyLogin(
  opts: { allowStepUpRetry?: boolean } = {}
): Promise<{ ok: boolean; cancelled: boolean }> {
  return apiFetch<{ ok: boolean; cancelled: boolean }>('/api/v1/integrations/agy/login/cancel', {
    method: 'POST',
    allowStepUpRetry: opts.allowStepUpRetry ?? false,
  });
}

export function saveClaudeToken(token: string): Promise<{ ok: boolean }> {
  return apiFetch<{ ok: boolean }>('/api/v1/integrations/claude/token', {
    method: 'POST',
    body: JSON.stringify({ token }),
  });
}

export function startPlatformPair(platform: 'whatsapp' | 'signal'): Promise<PairStartResponse> {
  return apiFetch<PairStartResponse>(`/api/v1/integrations/${platform}/pair/start`, {
    method: 'POST',
  });
}

export function cancelPlatformPair(
  platform: 'whatsapp' | 'signal',
  opts: { allowStepUpRetry?: boolean } = {}
): Promise<{ platform: string; cancelled: boolean }> {
  return apiFetch<{ platform: string; cancelled: boolean }>(
    `/api/v1/integrations/${platform}/pair/cancel`,
    { method: 'POST', allowStepUpRetry: opts.allowStepUpRetry ?? false }
  );
}

export function generateTabletPairCode(): Promise<TabletPairCodeResponse> {
  return apiFetch<TabletPairCodeResponse>('/api/v1/integrations/tablet/pair-code', {
    method: 'POST',
  });
}

export function startOAuth(
  provider: 'google_workspace' | 'linear' | 'spotify'
): Promise<StartOAuthResponse> {
  return apiFetch<StartOAuthResponse>(`/api/v1/oauth/${provider}/start`, {
    method: 'POST',
  });
}

// ---------------------------------------------------------------------------
// Devices & Audit API
// ---------------------------------------------------------------------------

export function listDevices(): Promise<DeviceRecord[]> {
  return apiFetch<DeviceRecord[]>('/api/v1/devices');
}

export function createEnrollToken(params: {
  name: string;
  role: DeviceRole;
  capabilities: string[];
  ttl_secs?: number;
}): Promise<EnrollTokenResponse> {
  return apiFetch<EnrollTokenResponse>('/api/v1/devices/enroll-token', {
    method: 'POST',
    body: JSON.stringify(params),
  });
}

export function revokeDevice(id: string): Promise<RevokeDeviceResponse> {
  return apiFetch<RevokeDeviceResponse>(`/api/v1/devices/${encodeURIComponent(id)}/revoke`, {
    method: 'POST',
  });
}

export function listAudit(limit = 150): Promise<AuditEvent[]> {
  return apiFetch<AuditEvent[]>(`/api/v1/audit?limit=${encodeURIComponent(String(limit))}`);
}

// ---------------------------------------------------------------------------
// Web Push API
// ---------------------------------------------------------------------------

export function getVapidKey(): Promise<VapidKeyResponse> {
  return apiFetch<VapidKeyResponse>('/api/v1/push/vapid-key');
}

export function subscribePushServer(params: {
  endpoint: string;
  keys: { p256dh: string; auth: string };
  label: string;
}): Promise<{ ok: boolean }> {
  return apiFetch<{ ok: boolean }>('/api/v1/push/subscribe', {
    method: 'POST',
    body: JSON.stringify(params),
  });
}

export function unsubscribePushServer(endpoint: string): Promise<{ ok: boolean; deleted: boolean }> {
  return apiFetch<{ ok: boolean; deleted: boolean }>('/api/v1/push/subscribe', {
    method: 'DELETE',
    body: JSON.stringify({ endpoint }),
  });
}

export function sendTestPush(): Promise<PushTestResponse> {
  return apiFetch<PushTestResponse>('/api/v1/push/test', {
    method: 'POST',
  });
}
