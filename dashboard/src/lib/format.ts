export type RouteKey =
  | 'connections'
  | 'threads'
  | 'coding'
  | 'memory'
  | 'schedules'
  | 'drafts'
  | 'devices';

const VALID_ROUTES = new Set<RouteKey>([
  'connections',
  'threads',
  'coding',
  'memory',
  'schedules',
  'drafts',
  'devices',
]);

export interface ParsedRoute {
  route: RouteKey;
  threadId?: string;
  params: URLSearchParams;
}

export function parseHashRoute(hash: string): ParsedRoute {
  const cleaned = hash.replace(/^\/?#\/?/, '');
  const [rawPath, rawQuery = ''] = cleaned.split('?');
  const segments = (rawPath || '').split('/').filter(Boolean);
  const firstSegment = (segments[0] ?? '') as RouteKey;
  const route: RouteKey = VALID_ROUTES.has(firstSegment) ? firstSegment : 'threads';
  let threadId: string | undefined;
  if (route === 'threads' && segments.length >= 2) {
    try {
      const decoded = decodeURIComponent(segments[1]).trim();
      if (decoded) {
        threadId = decoded;
      }
    } catch {
      const raw = segments[1].trim();
      if (raw) {
        threadId = raw;
      }
    }
  }
  return {
    route,
    ...(threadId ? { threadId } : {}),
    params: new URLSearchParams(rawQuery),
  };
}

export function isSafeHttpUrl(raw: string | undefined | null): raw is string {
  if (!raw) return false;
  try {
    const u = new URL(raw);
    return u.protocol === 'https:' || u.protocol === 'http:';
  } catch {
    return false;
  }
}

export function formatRelativeTime(ms: number | undefined | null, nowMs = Date.now()): string {
  if (!ms || ms <= 0) return 'never';
  const diffSec = Math.round((nowMs - ms) / 1000);
  if (diffSec < 0) {
    return `in ${formatDurationSeconds(-diffSec)}`;
  }
  if (diffSec < 5) return 'just now';
  if (diffSec < 60) return `${diffSec}s ago`;
  const min = Math.floor(diffSec / 60);
  if (min < 60) return `${min}m ago`;
  const hr = Math.floor(min / 60);
  if (hr < 24) return `${hr}h ago`;
  const days = Math.floor(hr / 24);
  return `${days}d ago`;
}

export function formatDurationSeconds(totalSeconds: number): string {
  const s = Math.max(0, Math.floor(totalSeconds));
  if (s < 60) return `${s}s`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m}m ${s % 60}s`;
  const h = Math.floor(m / 60);
  if (h < 24) return `${h}h ${m % 60}m`;
  const d = Math.floor(h / 24);
  return `${d}d ${h % 24}h`;
}

export function formatExpiryCountdown(expiresAtMs: number | undefined | null, nowMs = Date.now()): string | null {
  if (!expiresAtMs) return null;
  const remSec = Math.floor((expiresAtMs - nowMs) / 1000);
  if (remSec <= 0) return 'Expired';
  return `Expires in ${formatDurationSeconds(remSec)}`;
}

export function formatTimestamp(ms: number | undefined | null): string {
  if (!ms || ms <= 0) return '—';
  try {
    return new Date(ms).toLocaleString(undefined, {
      month: 'short',
      day: 'numeric',
      hour: '2-digit',
      minute: '2-digit',
      second: '2-digit',
    });
  } catch {
    return String(ms);
  }
}

export function truncateText(text: string, max = 140): string {
  if (text.length <= max) return text;
  return `${text.slice(0, Math.max(0, max - 1))}…`;
}

export function shortFingerprint(fp: string | undefined | null): string {
  if (!fp) return '—';
  const clean = fp.trim();
  if (clean.length <= 16) return clean;
  return `${clean.slice(0, 8)}…${clean.slice(-8)}`;
}
