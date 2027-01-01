// Makes the two sounds of the voice: assets/sounds/listen.wav, when the microphone runs, and sent.wav, when the
// words are on their way. Both are two soft notes a fourth apart, up for the first and down for the second, so
// that one answers the other.
//
//   node scripts/look/sounds.mjs
import { mkdirSync, writeFileSync } from 'node:fs';
import path from 'node:path';

const RATE = 48000, SECONDS = 0.17, LOUD = 0.11;
const D = 587.33, G = 783.99;

/** One note like a drop: it slides up to its pitch, starts within 6 ms and rings out. */
function note(t, start, pitch) {
  const s = t - start;
  if (s < 0) return 0;
  // The turns so far of a pitch that begins 12 % lower
  const turns = pitch * (s - 0.12 * 0.012 * (1 - Math.exp(-s / 0.012)));
  const shape = Math.min(1, s / 0.006) * Math.exp(-s / 0.032);
  return shape * (Math.sin(2 * Math.PI * turns) + 0.18 * Math.exp(-s / 0.012) * Math.sin(4 * Math.PI * turns));
}

function wav(pitches) {
  const count = Math.round(RATE * SECONDS), file = Buffer.alloc(44 + 2 * count);
  file.write('RIFF', 0); file.writeUInt32LE(36 + 2 * count, 4); file.write('WAVEfmt ', 8);
  file.writeUInt32LE(16, 16); file.writeUInt16LE(1, 20); file.writeUInt16LE(1, 22);
  file.writeUInt32LE(RATE, 24); file.writeUInt32LE(2 * RATE, 28); file.writeUInt16LE(2, 32); file.writeUInt16LE(16, 34);
  file.write('data', 36); file.writeUInt32LE(2 * count, 40);
  for (let i = 0; i < count; i++) {
    const t = i / RATE;
    // It ends at nothing, or there is a click
    const out = Math.min(1, (SECONDS - t) / 0.03);
    file.writeInt16LE(Math.round(32767 * LOUD * out * (note(t, 0, pitches[0]) + note(t, 0.055, pitches[1]))), 44 + 2 * i);
  }
  return file;
}

const folder = path.join(import.meta.dirname, '../../assets/sounds');
mkdirSync(folder, { recursive: true });
writeFileSync(path.join(folder, 'listen.wav'), wav([D, G]));
writeFileSync(path.join(folder, 'sent.wav'), wav([G, D]));
