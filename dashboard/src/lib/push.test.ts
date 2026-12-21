import { describe, expect, it } from 'vitest';
import { bytesToBase64url } from './api';
import { urlBase64ToUint8Array } from './push';

describe('push.ts', () => {
  it('decodes a 65-byte uncompressed P-256 VAPID public key accurately', () => {
    const keyBytes = new Uint8Array(65);
    keyBytes[0] = 0x04; // Uncompressed SEC1 point prefix
    for (let i = 1; i < 65; i += 1) {
      // Deterministic pattern that exercises '-' and '_' in base64url
      keyBytes[i] = (i * 37 + 190) & 0xff;
    }

    const vapidB64Url = bytesToBase64url(keyBytes);
    expect(vapidB64Url).not.toContain('=');
    expect(vapidB64Url).toMatch(/[-_]/);

    const decoded = urlBase64ToUint8Array(vapidB64Url);
    expect(decoded).toBeInstanceOf(Uint8Array);
    expect(decoded.byteLength).toBe(65);
    expect(decoded[0]).toBe(0x04);
    expect(Array.from(decoded)).toEqual(Array.from(keyBytes));
  });
});
