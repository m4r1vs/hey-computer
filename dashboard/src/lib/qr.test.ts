import { describe, expect, it } from 'vitest';
import { createQrMatrix, isQrDark } from './qr';

describe('qr.ts', () => {
  it('generates a valid square boolean matrix for Signal linking URIs', () => {
    const uri = 'sgnl://linkdevice?uuid=sample-uuid-1234&pub_key=BExamplePublicKeyBase64Value';
    const matrix = createQrMatrix(uri);

    expect(matrix.size).toBeGreaterThanOrEqual(21);
    expect(matrix.modules.length).toBe(matrix.size * matrix.size);
    const darkCount = matrix.modules.filter(Boolean).length;
    expect(darkCount).toBeGreaterThan(20);
    expect(darkCount).toBeLessThan(matrix.modules.length);

    // Top-left finder pattern corner (0,0) is always dark in standard QR codes.
    expect(isQrDark(matrix, 0, 0)).toBe(true);
    expect(isQrDark(matrix, -1, 0)).toBe(false);
    expect(isQrDark(matrix, matrix.size, 0)).toBe(false);
  });

  it('generates a valid square boolean matrix for WhatsApp QR payloads', () => {
    const waQr = '2@sampleRefPayload,sampleNoiseKey,sampleIdentityKey,sampleAdvKey';
    const matrix = createQrMatrix(waQr);

    expect(matrix.size).toBeGreaterThanOrEqual(25);
    expect(matrix.modules.length).toBe(matrix.size * matrix.size);
    expect(isQrDark(matrix, 0, 0)).toBe(true);
  });

  it('rejects empty QR payloads', () => {
    expect(() => createQrMatrix('   ')).toThrow();
  });
});
