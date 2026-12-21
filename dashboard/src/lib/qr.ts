import QRCode from 'qrcode';

export interface QrMatrix {
  size: number;
  modules: boolean[];
}

/**
 * Generates a pure boolean QR code matrix so components can render crisp
 * accessible SVG `<rect>` elements without raw HTML injection.
 */
export function createQrMatrix(text: string): QrMatrix {
  const input = text.trim();
  if (!input) {
    throw new Error('QR code input must be non-empty');
  }
  const qr = QRCode.create(input, { errorCorrectionLevel: 'M' });
  const size = qr.modules.size;
  const data = qr.modules.data;
  const modules = new Array<boolean>(size * size);
  for (let i = 0; i < size * size; i += 1) {
    modules[i] = Boolean(data[i]);
  }
  return { size, modules };
}

export function isQrDark(matrix: QrMatrix, row: number, col: number): boolean {
  if (row < 0 || col < 0 || row >= matrix.size || col >= matrix.size) {
    return false;
  }
  return matrix.modules[row * matrix.size + col] === true;
}
