import { readdirSync, readFileSync, statSync } from 'node:fs';
import { join, resolve } from 'node:path';
import vm from 'node:vm';
import { describe, expect, it } from 'vitest';
import { isSafeHttpUrl, parseHashRoute } from './format';

const DASHBOARD_ROOT = resolve(process.cwd());
const SRC_DIR = join(DASHBOARD_ROOT, 'src');

function walkFiles(dir: string): string[] {
  const out: string[] = [];
  for (const entry of readdirSync(dir)) {
    const full = join(dir, entry);
    const st = statSync(full);
    if (st.isDirectory()) {
      out.push(...walkFiles(full));
    } else if (/\.(svelte|ts)$/.test(entry) && !entry.endsWith('.test.ts')) {
      out.push(full);
    }
  }
  return out;
}

describe('security invariants (SEC-2)', () => {
  it('forbids {@html}, localStorage, sessionStorage, eval, and new Function in dashboard/src', () => {
    const files = walkFiles(SRC_DIR);
    expect(files.length).toBeGreaterThan(5);

    const forbidden = [
      { name: '{@html', re: /\{@html\b/ },
      { name: 'localStorage', re: /\blocalStorage\b/ },
      { name: 'sessionStorage', re: /\bsessionStorage\b/ },
      { name: 'eval(', re: /\beval\s*\(/ },
      { name: 'new Function', re: /\bnew\s+Function\b/ },
    ];

    for (const file of files) {
      const content = readFileSync(file, 'utf8');
      for (const rule of forbidden) {
        expect(content, `${file} must not contain ${rule.name}`).not.toMatch(rule.re);
      }
    }
  });

  it('has zero inline scripts in dashboard/index.html', () => {
    const html = readFileSync(join(DASHBOARD_ROOT, 'index.html'), 'utf8');
    const scriptTags = html.match(/<script\b[^>]*>[\s\S]*?<\/script>/gi) ?? [];
    expect(scriptTags.length).toBeGreaterThan(0);
    for (const tag of scriptTags) {
      expect(tag).toMatch(/\bsrc="/);
      expect(tag).toMatch(/><\/script>$/);
    }
  });

  it('ensures public/sw.js never caches requests or registers a fetch handler', () => {
    const sw = readFileSync(join(DASHBOARD_ROOT, 'public', 'sw.js'), 'utf8');
    expect(sw).not.toMatch(/caches\.open/);
    expect(sw).not.toMatch(/\.put\s*\(/);
    expect(sw).not.toMatch(/addEventListener\s*\(\s*['"]fetch['"]/);
    expect(sw).toMatch(/addEventListener\s*\(\s*['"]push['"]/);
    expect(sw).toMatch(/addEventListener\s*\(\s*['"]notificationclick['"]/);
  });

  it('validates external links and hash routes safely', () => {
    expect(isSafeHttpUrl('https://gitlab.example.com/sign_in')).toBe(true);
    expect(isSafeHttpUrl('http://localhost:8080')).toBe(true);
    expect(isSafeHttpUrl('javascript:alert(1)')).toBe(false);
    expect(isSafeHttpUrl('data:text/html,<script>alert(1)</script>')).toBe(false);

    const parsed = parseHashRoute('#/connections?oauth=ok&provider=linear');
    expect(parsed.route).toBe('connections');
    expect(parsed.params.get('oauth')).toBe('ok');
    expect(parsed.params.get('provider')).toBe('linear');

    expect(parseHashRoute('#/unknown-route').route).toBe('threads');

    // Thread deep links from Web Push notifications.
    const deep = parseHashRoute('/#/threads/conv-123');
    expect(deep.route).toBe('threads');
    expect(deep.threadId).toBe('conv-123');

    const numericDeep = parseHashRoute('#/threads/42?focus=1');
    expect(numericDeep.route).toBe('threads');
    expect(numericDeep.threadId).toBe('42');
    expect(numericDeep.params.get('focus')).toBe('1');
  });

  it('sw.js sanitizeNotificationUrl rejects backslash, protocol-relative, cross-origin, and javascript URLs', () => {
    const swSource = readFileSync(join(DASHBOARD_ROOT, 'public', 'sw.js'), 'utf8');
    const context = vm.createContext({
      self: {
        location: { origin: 'https://hc.example.com' },
        addEventListener: () => {},
        skipWaiting: () => {},
        clients: { claim: () => Promise.resolve() },
      },
      URL,
    });
    vm.runInContext(swSource, context);
    const sanitize = context.sanitizeNotificationUrl as (raw: unknown) => string;
    expect(typeof sanitize).toBe('function');

    expect(sanitize('/\\evil.com')).toBe('/#/threads');
    expect(sanitize('\\/evil.com')).toBe('/#/threads');
    expect(sanitize('//evil.com')).toBe('/#/threads');
    expect(sanitize('//evil.com/path')).toBe('/#/threads');
    expect(sanitize('https://evil.com')).toBe('/#/threads');
    expect(sanitize('https://evil.com/#/threads/1')).toBe('/#/threads');
    expect(sanitize('javascript:alert(1)')).toBe('/#/threads');
    expect(sanitize('')).toBe('/#/threads');
    expect(sanitize(null)).toBe('/#/threads');
    expect(sanitize(123)).toBe('/#/threads');

    expect(sanitize('/#/threads/abc')).toBe('/#/threads/abc');
    expect(sanitize('/#/drafts')).toBe('/#/drafts');
    expect(sanitize('/#/connections?oauth=ok')).toBe('/#/connections?oauth=ok');
  });

  it('App.svelte strips ?bootstrap= via replaceState without assigning window.location.hash', () => {
    const appSrc = readFileSync(join(SRC_DIR, 'App.svelte'), 'utf8');
    expect(appSrc).not.toMatch(/window\.location\.hash\s*=/);
    expect(appSrc).toMatch(/window\.history\.replaceState/);
    expect(appSrc).toMatch(/searchParams\.get\(\s*['"]bootstrap['"]\s*\)/);
  });
});
