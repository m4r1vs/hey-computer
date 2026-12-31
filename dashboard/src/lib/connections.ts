import { isSafeHttpUrl } from './format';
import type { IntegrationStatus } from './types';

export type ResolvedConnectionAction =
  | { kind: 'agy_login' }
  | { kind: 'claude_token' }
  | { kind: 'oauth'; provider: 'google_workspace' | 'linear' | 'spotify' }
  | { kind: 'google_workspace_oauth' }
  | { kind: 'spotify_credentials' }
  | { kind: 'qr_pair'; platform: 'whatsapp' | 'signal' }
  | { kind: 'tablet_code' }
  | { kind: 'tablet_register'; registerUrl: string | null }
  | { kind: 'vpn_login' }
  | { kind: 'stremio_install' }
  | { kind: 'guided_help' }
  | { kind: 'external_link'; url: string }
  | { kind: 'none' };

export function actionButtonLabel(item: IntegrationStatus): string {
  switch (item.action_kind) {
    case 'agy_login':
      return item.state === 'ok' ? 'Re-authenticate' : 'Login (No-Browser)';
    case 'claude_token':
      return 'Update Token';
    case 'oauth':
      if (item.id === 'linear') {
        return item.state === 'ok' ? 'Reconnect' : 'Connect Linear';
      }
      return item.state === 'ok' ? 'Reconnect OAuth' : 'Connect OAuth';
    case 'google_workspace_oauth':
      return 'Add / Reconnect Account';
    case 'spotify_credentials':
      return item.state === 'ok' ? 'Update Credentials' : 'Upload Credentials';
    case 'qr_pair':
      return 'Pair via QR';
    case 'tablet_code':
      return 'Generate Pair Code';
    case 'tablet_register':
      return item.state === 'ok' ? 'Re-register Device' : 'Register Device';
    case 'vpn_login':
      return item.state === 'ok' ? 'Refresh SSO Session' : 'Sign In (NetBird SSO)';
    case 'stremio_install':
      return 'Add to Stremio';
    case 'guided_help':
      return 'Setup Guide';
    case 'external_link':
      return 'Open Sign-In';
    case 'none':
    default:
      return '';
  }
}

export function shouldShowGuideButton(item: IntegrationStatus): boolean {
  return Boolean(item.guide && item.action_kind !== 'guided_help');
}

export function resolveConnectionAction(item: IntegrationStatus): ResolvedConnectionAction {
  switch (item.action_kind) {
    case 'agy_login':
      return { kind: 'agy_login' };
    case 'claude_token':
      return { kind: 'claude_token' };
    case 'oauth':
      if (item.id === 'google_workspace' || item.id === 'linear' || item.id === 'spotify') {
        return { kind: 'oauth', provider: item.id };
      }
      return { kind: 'none' };
    case 'google_workspace_oauth':
      return { kind: 'google_workspace_oauth' };
    case 'spotify_credentials':
      return { kind: 'spotify_credentials' };
    case 'qr_pair':
      if (item.id === 'whatsapp' || item.id === 'signal') {
        return { kind: 'qr_pair', platform: item.id };
      }
      return { kind: 'none' };
    case 'tablet_code':
      return { kind: 'tablet_code' };
    case 'tablet_register':
      return {
        kind: 'tablet_register',
        registerUrl: isSafeHttpUrl(item.action_url) ? item.action_url : null,
      };
    case 'vpn_login':
      return { kind: 'vpn_login' };
    case 'stremio_install':
      return { kind: 'stremio_install' };
    case 'guided_help':
      return item.guide ? { kind: 'guided_help' } : { kind: 'none' };
    case 'external_link':
      return isSafeHttpUrl(item.action_url)
        ? { kind: 'external_link', url: item.action_url }
        : { kind: 'none' };
    case 'none':
    default:
      return { kind: 'none' };
  }
}

/** The link that opens Stremio with its install dialog for an add-on. */
export function stremioInstallLink(manifestUrl: string): string | null {
  return /^https:\/\/[^\s/]+\/\S*manifest\.json$/.test(manifestUrl)
    ? manifestUrl.replace(/^https:/, 'stremio:')
    : null;
}

export function parseGoogleWorkspacePasteInput(
  rawInput: string,
  pendingState: string
): { callbackUrl?: string; code?: string; state: string } {
  const trimmed = rawInput.trim();
  if (/^https?:\/\//i.test(trimmed)) {
    return { callbackUrl: trimmed, state: pendingState };
  }
  return { code: trimmed, state: pendingState };
}
