import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest';
import {
  ApiError,
  apiFetch,
  base64urlToBytes,
  bytesToBase64url,
  finishGoogleWorkspaceOAuth,
  getCsrfToken,
  getIntegrationsHealth,
  registerTabletDevice,
  rpc,
  saveSpotifyCredentials,
  setCsrfToken,
  setStepUpActiveListener,
  setStepUpHandler,
  setUnauthenticatedHandler,
  startGoogleWorkspaceOAuth,
  startVpnGitlabLogin,
} from './api';

function jsonResponse(status: number, body: unknown): Response {
  return new Response(JSON.stringify(body), {
    status,
    headers: { 'Content-Type': 'application/json' },
  });
}

describe('api.ts', () => {
  const originalFetch = globalThis.fetch;

  beforeEach(() => {
    setCsrfToken('csrf-test-token-123');
    setStepUpHandler(null);
    setUnauthenticatedHandler(null);
    setStepUpActiveListener(null);
  });

  afterEach(() => {
    globalThis.fetch = originalFetch;
    setCsrfToken(null);
    setStepUpHandler(null);
    setUnauthenticatedHandler(null);
    setStepUpActiveListener(null);
    vi.restoreAllMocks();
  });

  it('omits X-HC-CSRF on GET and attaches it on POST and DELETE', async () => {
    const seenHeaders: Array<{ method: string; csrf: string | null; creds: string | undefined }> =
      [];

    globalThis.fetch = vi.fn(async (_input: RequestInfo | URL, init?: RequestInit) => {
      const headers = new Headers(init?.headers);
      seenHeaders.push({
        method: init?.method ?? 'GET',
        csrf: headers.get('X-HC-CSRF'),
        creds: init?.credentials,
      });
      return jsonResponse(200, { ok: true });
    }) as typeof fetch;

    await apiFetch('/api/v1/devices', { method: 'GET' });
    await apiFetch('/api/v1/devices/dev-1/revoke', { method: 'POST' });
    await apiFetch('/api/v1/push/subscribe', {
      method: 'DELETE',
      body: JSON.stringify({ endpoint: 'https://push.example.com/1' }),
    });

    expect(seenHeaders).toEqual([
      { method: 'GET', csrf: null, creds: 'same-origin' },
      { method: 'POST', csrf: 'csrf-test-token-123', creds: 'same-origin' },
      { method: 'DELETE', csrf: 'csrf-test-token-123', creds: 'same-origin' },
    ]);
  });

  it('detects 403 step_up_required, invokes step-up callback, and retries once', async () => {
    let calls = 0;
    globalThis.fetch = vi.fn(async () => {
      calls += 1;
      if (calls === 1) {
        return jsonResponse(403, {
          type: 'error',
          message: 'step_up_required: fresh passkey step-up verification required',
        });
      }
      return jsonResponse(200, { token: 'enroll-tok-1' });
    }) as typeof fetch;

    const stepUp = vi.fn(async () => true);
    setStepUpHandler(stepUp);

    const res = await apiFetch<{ token: string }>('/api/v1/devices/enroll-token', {
      method: 'POST',
      body: JSON.stringify({ name: 'workstation-a', role: 'host_node', capabilities: [] }),
    });

    expect(stepUp).toHaveBeenCalledTimes(1);
    expect(calls).toBe(2);
    expect(res.token).toBe('enroll-tok-1');
  });

  it('does not retry more than once if retry still returns 403 step-up', async () => {
    let calls = 0;
    globalThis.fetch = vi.fn(async () => {
      calls += 1;
      return jsonResponse(403, {
        type: 'error',
        message: 'fresh passkey step-up verification required',
      });
    }) as typeof fetch;

    const stepUp = vi.fn(async () => true);
    setStepUpHandler(stepUp);

    await expect(
      apiFetch('/api/v1/integrations/claude/token', {
        method: 'POST',
        body: JSON.stringify({ token: 'x' }),
      })
    ).rejects.toMatchObject({ status: 403, stepUpRequired: true });

    expect(stepUp).toHaveBeenCalledTimes(1);
    expect(calls).toBe(2);
  });

  it('detects step-up error replies on /api/v1/rpc and retries once', async () => {
    let calls = 0;
    globalThis.fetch = vi.fn(async () => {
      calls += 1;
      if (calls === 1) {
        return jsonResponse(200, {
          type: 'error',
          message: 'mutating coding RPC requires fresh passkey step-up authentication',
        });
      }
      return jsonResponse(200, { type: 'ok', message: 'stopped' });
    }) as typeof fetch;

    const stepUp = vi.fn(async () => true);
    setStepUpHandler(stepUp);

    const reply = await rpc({ type: 'coding_stop', id: 'cs-1' });
    expect(stepUp).toHaveBeenCalledTimes(1);
    expect(calls).toBe(2);
    expect(reply).toEqual({ type: 'ok', message: 'stopped' });
  });

  it('clears in-memory CSRF token and triggers unauthenticated handler on 401', async () => {
    globalThis.fetch = vi.fn(async () =>
      jsonResponse(401, { type: 'error', message: 'authentication required' })
    ) as typeof fetch;

    const onUnauth = vi.fn();
    const onStepUpState = vi.fn();
    setUnauthenticatedHandler(onUnauth);
    setStepUpActiveListener(onStepUpState);

    await expect(apiFetch('/api/v1/devices')).rejects.toBeInstanceOf(ApiError);
    expect(getCsrfToken()).toBeNull();
    expect(onUnauth).toHaveBeenCalledTimes(1);
    expect(onStepUpState).toHaveBeenCalledWith(false);
  });

  it('round-trips base64url bytes without padding', () => {
    const original = new Uint8Array([0, 1, 2, 251, 252, 253, 254, 255]);
    const encoded = bytesToBase64url(original);
    expect(encoded).not.toContain('+');
    expect(encoded).not.toContain('/');
    expect(encoded).not.toContain('=');
    const decoded = base64urlToBytes(encoded);
    expect(Array.from(decoded)).toEqual(Array.from(original));
  });

  it('calls self-service integration endpoints with CSRF and ?refresh=1 support', async () => {
    const calls: Array<{ url: string; method: string; csrf: string | null; body?: string }> = [];
    globalThis.fetch = vi.fn(async (input: RequestInfo | URL, init?: RequestInit) => {
      const headers = new Headers(init?.headers);
      calls.push({
        url: String(input),
        method: init?.method ?? 'GET',
        csrf: headers.get('X-HC-CSRF'),
        body: typeof init?.body === 'string' ? init.body : undefined,
      });
      return jsonResponse(200, { ok: true, integrations: [], status: 'already_connected' });
    }) as typeof fetch;

    await getIntegrationsHealth();
    await getIntegrationsHealth(true);
    await startGoogleWorkspaceOAuth('user@example.com');
    await finishGoogleWorkspaceOAuth({
      callbackUrl: 'http://127.0.0.1:18766/oauth2callback?code=c1&state=s1',
      state: 's1',
    });
    await saveSpotifyCredentials('{"username":"u","auth_type":1,"auth_data":"abc"}');
    await registerTabletDevice('ABCDEFGH');
    await startVpnGitlabLogin();

    expect(calls).toEqual([
      { url: '/api/v1/integrations/health', method: 'GET', csrf: null, body: undefined },
      { url: '/api/v1/integrations/health?refresh=1', method: 'GET', csrf: null, body: undefined },
      {
        url: '/api/v1/integrations/google-workspace/oauth/start',
        method: 'POST',
        csrf: 'csrf-test-token-123',
        body: JSON.stringify({ login_hint: 'user@example.com' }),
      },
      {
        url: '/api/v1/integrations/google-workspace/oauth/finish',
        method: 'POST',
        csrf: 'csrf-test-token-123',
        body: JSON.stringify({
          callback_url: 'http://127.0.0.1:18766/oauth2callback?code=c1&state=s1',
          state: 's1',
        }),
      },
      {
        url: '/api/v1/integrations/spotify/credentials',
        method: 'POST',
        csrf: 'csrf-test-token-123',
        body: JSON.stringify({
          credentials_json: '{"username":"u","auth_type":1,"auth_data":"abc"}',
        }),
      },
      {
        url: '/api/v1/integrations/tablet/register',
        method: 'POST',
        csrf: 'csrf-test-token-123',
        body: JSON.stringify({ code: 'ABCDEFGH' }),
      },
      {
        url: '/api/v1/integrations/vpn-gitlab/login/start',
        method: 'POST',
        csrf: 'csrf-test-token-123',
        body: undefined,
      },
    ]);
  });
});
