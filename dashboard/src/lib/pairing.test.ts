import { describe, expect, it } from 'vitest';
import { enrollCommand, pairingLink } from './pairing';

const ORIGIN = 'https://hc.example.com';
const TOKEN = 'made-up_token-0123456789abcdefghijklmnopqrs';

describe('pairing.ts', () => {
  it('carries the token in the fragment and nothing else', () => {
    const link = pairingLink(ORIGIN, TOKEN);
    expect(link).toBe(`https://hc.example.com/pair#t=${TOKEN}`);

    const url = new URL(link);
    expect(url.pathname).toBe('/pair');
    expect(url.search).toBe('');
    expect([...new URLSearchParams(url.hash.slice(1))]).toEqual([['t', TOKEN]]);
  });

  it('keeps an unexpected token from adding a second key', () => {
    const url = new URL(pairingLink(ORIGIN, 'a&s=b#c'));
    expect([...new URLSearchParams(url.hash.slice(1))]).toEqual([['t', 'a&s=b#c']]);
  });

  it('prints only options that `hey-computer enroll` has', () => {
    expect(enrollCommand(ORIGIN, TOKEN)).toBe(
      `hey-computer enroll --url https://hc.example.com --token ${TOKEN}`
    );
  });
});
