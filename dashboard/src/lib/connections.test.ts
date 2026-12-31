import { describe, expect, it } from 'vitest';
import {
  actionButtonLabel,
  parseGoogleWorkspacePasteInput,
  resolveConnectionAction,
  shouldShowGuideButton,
  stremioInstallLink,
} from './connections';
import type { IntegrationGuide, IntegrationStatus } from './types';

const SAMPLE_GUIDE: IntegrationGuide = {
  title: 'Sample Guide',
  summary: 'Follow these steps.',
  steps: [{ title: 'Step 1', command: 'echo ok' }],
};

function makeItem(overrides: Partial<IntegrationStatus>): IntegrationStatus {
  return {
    id: 'agy',
    name: 'Test',
    state: 'auth_required',
    summary: 'Needs attention',
    action_kind: 'none',
    last_checked_ms: Date.now(),
    ...overrides,
  };
}

describe('connections.ts (integrations action mapping)', () => {
  it('maps every integration to its expected self-service action and label', () => {
    const cases: Array<{
      item: IntegrationStatus;
      expectedAction: ReturnType<typeof resolveConnectionAction>;
      expectedLabel: string;
    }> = [
      {
        item: makeItem({ id: 'agy', action_kind: 'agy_login', state: 'auth_required' }),
        expectedAction: { kind: 'agy_login' },
        expectedLabel: 'Login (No-Browser)',
      },
      {
        item: makeItem({ id: 'claude', action_kind: 'claude_token', state: 'ok' }),
        expectedAction: { kind: 'claude_token' },
        expectedLabel: 'Update Token',
      },
      {
        item: makeItem({
          id: 'google_workspace',
          action_kind: 'google_workspace_oauth',
          state: 'warn',
        }),
        expectedAction: { kind: 'google_workspace_oauth' },
        expectedLabel: 'Add / Reconnect Account',
      },
      {
        item: makeItem({ id: 'linear', action_kind: 'oauth', state: 'auth_required' }),
        expectedAction: { kind: 'oauth', provider: 'linear' },
        expectedLabel: 'Connect Linear',
      },
      {
        item: makeItem({
          id: 'spotify',
          action_kind: 'spotify_credentials',
          state: 'auth_required',
        }),
        expectedAction: { kind: 'spotify_credentials' },
        expectedLabel: 'Upload Credentials',
      },
      {
        item: makeItem({ id: 'whatsapp', action_kind: 'qr_pair', state: 'auth_required' }),
        expectedAction: { kind: 'qr_pair', platform: 'whatsapp' },
        expectedLabel: 'Pair via QR',
      },
      {
        item: makeItem({ id: 'signal', action_kind: 'qr_pair', state: 'ok' }),
        expectedAction: { kind: 'qr_pair', platform: 'signal' },
        expectedLabel: 'Pair via QR',
      },
      {
        item: makeItem({
          id: 'tablet',
          action_kind: 'tablet_register',
          action_url: 'https://connect.example.com/device',
          state: 'auth_required',
        }),
        expectedAction: {
          kind: 'tablet_register',
          registerUrl: 'https://connect.example.com/device',
        },
        expectedLabel: 'Register Device',
      },
      {
        item: makeItem({
          id: 'vpn_gitlab',
          action_kind: 'vpn_login',
          state: 'offline',
          guide: SAMPLE_GUIDE,
        }),
        expectedAction: { kind: 'vpn_login' },
        expectedLabel: 'Sign In (NetBird SSO)',
      },
      {
        item: makeItem({
          id: 'obsidian',
          action_kind: 'guided_help',
          state: 'auth_required',
          guide: SAMPLE_GUIDE,
        }),
        expectedAction: { kind: 'guided_help' },
        expectedLabel: 'Setup Guide',
      },
      {
        item: makeItem({
          id: 'mcp_slack',
          action_kind: 'guided_help',
          state: 'ok',
          guide: SAMPLE_GUIDE,
        }),
        expectedAction: { kind: 'guided_help' },
        expectedLabel: 'Setup Guide',
      },
      {
        item: makeItem({
          id: 'stremio',
          action_kind: 'guided_help',
          state: 'auth_required',
          guide: SAMPLE_GUIDE,
        }),
        expectedAction: { kind: 'guided_help' },
        expectedLabel: 'Setup Guide',
      },
    ];

    expect(cases).toHaveLength(12);
    for (const c of cases) {
      expect(resolveConnectionAction(c.item)).toEqual(c.expectedAction);
      expect(actionButtonLabel(c.item)).toBe(c.expectedLabel);
    }
  });

  it('rejects unsafe javascript: URLs and handles healthy reconnect labels & Guide button visibility', () => {
    const badTablet = makeItem({
      id: 'tablet',
      action_kind: 'tablet_register',
      action_url: 'javascript:alert(1)',
    });
    expect(resolveConnectionAction(badTablet)).toEqual({
      kind: 'tablet_register',
      registerUrl: null,
    });

    const badExt = makeItem({
      id: 'vpn_gitlab',
      action_kind: 'external_link',
      action_url: 'javascript:alert(1)',
    });
    expect(resolveConnectionAction(badExt)).toEqual({ kind: 'none' });

    const healthyLinear = makeItem({ id: 'linear', action_kind: 'oauth', state: 'ok' });
    expect(actionButtonLabel(healthyLinear)).toBe('Reconnect');

    const healthyGw = makeItem({
      id: 'google_workspace',
      action_kind: 'google_workspace_oauth',
      state: 'ok',
      guide: SAMPLE_GUIDE,
    });
    expect(actionButtonLabel(healthyGw)).toBe('Add / Reconnect Account');
    expect(shouldShowGuideButton(healthyGw)).toBe(true);

    const guidedObsidian = makeItem({
      id: 'obsidian',
      action_kind: 'guided_help',
      guide: SAMPLE_GUIDE,
    });
    expect(shouldShowGuideButton(guidedObsidian)).toBe(false);
  });

  it('offers to add the watchlist to Stremio, with the guide next to it', () => {
    const missing = makeItem({
      id: 'stremio',
      action_kind: 'stremio_install',
      state: 'warn',
      guide: SAMPLE_GUIDE,
    });
    expect(resolveConnectionAction(missing)).toEqual({ kind: 'stremio_install' });
    expect(actionButtonLabel(missing)).toBe('Add to Stremio');
    expect(shouldShowGuideButton(missing)).toBe(true);
    expect(stremioInstallLink('https://watchlist.example/token/manifest.json')).toBe(
      'stremio://watchlist.example/token/manifest.json'
    );
    expect(stremioInstallLink('javascript:alert(1)//manifest.json')).toBeNull();
    expect(stremioInstallLink('https://watchlist.example/token')).toBeNull();
  });

  it('parses Google Workspace Desktop paste input as callback_url or raw code', () => {
    expect(
      parseGoogleWorkspacePasteInput(
        '  http://127.0.0.1:18766/oauth2callback?code=abc&state=st1  ',
        'st1'
      )
    ).toEqual({
      callbackUrl: 'http://127.0.0.1:18766/oauth2callback?code=abc&state=st1',
      state: 'st1',
    });

    expect(parseGoogleWorkspacePasteInput('  RAW_CODE_123  ', 'st1')).toEqual({
      code: 'RAW_CODE_123',
      state: 'st1',
    });
  });
});
