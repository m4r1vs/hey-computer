// Asks the prototype of the face and the wave for its numbers. The assets are the source of the apps; this only
// proves that the apps move as the prototype does.
//
//   node scripts/look/make.mjs check SITE      writes assets/face-check.json
//   node scripts/look/make.mjs outlines SITE   writes the outlines of the body into assets/face.json
//   node scripts/look/make.mjs violet SITE     prints the colors of "Needs your input" for assets/turn.json
//
// SITE is the folder of the decision site, which has kit/ and prototypes/. It is not in this repository.
import { readFileSync, writeFileSync } from 'node:fs';
import path from 'node:path';
import { serve, element, theme, times, at, matrixOf, IDENTITY } from './browser.mjs';

const [job, site] = process.argv.slice(2);
if (!site || !['check', 'outlines', 'violet'].includes(job)) { console.error('usage: make.mjs check|outlines|violet SITE'); process.exit(2); }
serve(path.resolve(site));
const assets = path.join(import.meta.dirname, '../../assets');
const kit = await import('/kit/kit.js');
const round = (value, digits = 4) => Array.isArray(value) ? value.map(one => round(one, digits)) : +(+value).toFixed(digits) + 0;
theme.colors = kit.PALETTES.rust.dark;

const jobs = {
  outlines() {
    const file = path.join(assets, 'face.json'), text = readFileSync(file, 'utf8');
    const names = ['cookie6', 'cookie7', 'cookie9', 'cookie12', 'pentagon', 'sunny'];
    const rows = names.map(name => `    "${name}": ${JSON.stringify(round([...kit.outline(name)]))}`).join(',\n');
    writeFileSync(file, text.replace(/"outlines": \{[^}]*\}/, `"outlines": {\n${rows}\n  }`));
  },
  async violet() {
    const { needsYou } = await import('/prototypes/_r2-colors.js');
    const hex = color => { const [r, g, b, a = 1] = color; return `#${[r, g, b, ...(a < 1 ? [a * 255] : [])].map(v => Math.round(v).toString(16).padStart(2, '0')).join('')}`; };
    for (const name of ['light', 'dark']) {
      const colors = needsYou('violet', { dark: name === 'dark', primary: kit.PALETTES.rust[name].primary, onPrimary: kit.PALETTES.rust[name]['on-primary'] });
      for (const [key, value] of Object.entries(colors)) if (typeof value === 'string' && /^(#|rgb)/.test(value)) console.log(name, key, hex(kit.parseColor(value)), value);
    }
  },
  check,
};
await jobs[job]();

// ---- The check file ------------------------------------------------------------------------------------------------

/** What a canvas wrote down about one face, moved by `place`. The units are those of the canvas. */
function readFace(log, place) {
  const eyes = [{}, {}];
  let body = null;
  const counts = { brow: 0, ring: 0, pupil: 0 };
  for (const item of log) {
    if (item.kind === 'body') { body = [0, 30, 60, 90, 120, 150, 180, 210].map(index => round(at(place, item.points[index]))); continue; }
    const index = counts[item.kind]++, m = times(place, item.m);
    if (item.kind === 'brow') {
      const [x] = kit.GLYPH.eyes[index];
      eyes[index].brow = round([at(m, [x, kit.GLYPH.browHeight]), at(m, [x + 300, kit.GLYPH.browHeight])].flat());
    } else {
      // Its middle, and how far it reaches along both of its own axes
      eyes[index][item.kind] = round([m[4], m[5], Math.hypot(m[0], m[1]) * item.r, Math.hypot(m[2], m[3]) * item.r]);
    }
  }
  return { body, eyes };
}

async function check() {
  const { paintFace2 } = await import('/prototypes/_r2-faces.js');
  const { createWaveBar } = await import('/prototypes/_r2-waves.js');
  const { createFace2 } = await import('/prototypes/_r2-faces.js');
  /** Steps of the clock one by one, so that what waits for a promise goes on as it does in a browser. */
  async function advance(m, seconds) {
    for (let left = Math.round(seconds * 120); left > 0; left--) { m.advance(1 / 120); await null; await null; await null; }
  }

  // ---- Springs: where each one is after so many seconds on its way from 0 to 1
  const springs = {};
  for (const [name, preset] of Object.entries(kit.FACE_SPRINGS)) springs[name] = [0.05, 0.1, 0.2, 0.4].map(t => round([t, kit.springAt(t, preset)], 5));

  // ---- From one outline to another: [from, to, progress, radii at 0, 45, 90, ... degrees]
  const morphs = [['cookie9', 'cookie12', 0], ['cookie9', 'sunny', 0.3], ['sunny', 'pentagon', 0.6], ['cookie6', 'cookie7', 1], ['cookie7', 'cookie9', 1.05]].map(([from, to, progress]) => {
    const radii = kit.morphOutline(kit.outline(from), kit.outline(to), progress);
    return { from, to, progress, radii: round([0, 30, 60, 90, 120, 150, 180, 210].map(index => radii[index]), 5) };
  });

  // ---- Single pictures of a face 1 wide around 0, 0
  const poses = [];
  const pose = given => {
    const ctx = element(1, 1).getContext();
    ctx.log = [];
    paintFace2(ctx, { style: 'glass', platform: 'linux', dark: true, cx: 0, cy: 0, size: 1, ...given });
    poses.push({ pose: given, face: readFace(ctx.log, IDENTITY) });
  };
  for (const mood of Object.keys(kit.MOODS)) pose({ mood });
  pose({ mood: 'calm', look: [0.8, -0.15] });
  pose({ mood: 'calm', look: [-0.2, 1.2], blink: 0.06 });
  pose({ mood: 'listening', level: 0.7, shape: 'cookie12' });
  pose({ mood: 'braced', press: 1, pressPoint: [0.2, 0.1], look: [0.2, 0.1], near: 0.9, shape: 'sunny' });
  pose({ mood: 'happy', pop: 0.5, spin: 0.1, shape: 'pentagon' });
  pose({ mood: 'calm', lid: 0.4, bodyScale: 0.5 });

  // ---- A face alone, without any chance in it: moods and looks follow each other before the last one has ended
  const m = kit.motion({ manual: true });
  const host = element(52, 52);
  const alone = createFace2(host, { style: 'glass', platform: 'linux', size: 52, shape: 'cookie9', idle: false, motion: m, seed: 11 });
  const told = [
    { at: 0.1, mood: 'reading', look: [0.9, 0.6] }, { at: 0.25, mood: 'listening', look: [0, 0], level: 0.8 }, { at: 0.5, level: 0.2 },
    { at: 0.7, mood: 'asking', look: [-0.8, -0.4] }, { at: 1, cue: 'nod' }, { at: 1.8, cue: 'cheer' },
  ];
  const samples = [];
  const face = { size: 52, shape: 'cookie9', told, samples };
  let now = 0;
  const until = async t => { await advance(m, t - now); now = t; };
  for (const event of [...told, { at: 1.2 }, { at: 2 }, { at: 2.6 }, { at: 4 }].sort((a, b) => a.at - b.at)) {
    await until(event.at);
    alone.refresh();
    samples.push({ at: event.at, face: readFace(alone.canvas.getContext().log, [0.5, 0, 0, 0.5, -39, -39]) });
    if (event.mood) alone.set({ mood: event.mood });
    if (event.level !== undefined) alone.set({ level: event.level });
    if (event.look) alone.lookAt({ dx: event.look[0], dy: event.look[1] });
    if (event.cue) alone.cue(event.cue);
  }

  // ---- The bar: what the wave, the walls and the diving face do
  const bars = [];
  async function film(given, script, times_) {
    const clock = kit.motion({ manual: true });
    const room = element(given.width, 400), bar = element(given.width, given.height);
    room.append(bar);
    const wave = createWaveBar(bar, {
      m: clock, platform: 'material', material: 'pool', dive: 'under', tone: 'neutral', shades: 'one', width: given.width, height: given.height,
      radius: given.height / 2, headroom: 300, seed: given.seed, button: given.button, ends: [14, 76],
      face: { create: createFace2, size: given.face, x: given.seat, options: { style: 'glass', platform: 'linux' } },
    });
    const actor = wave.face.el.parentNode, layer = actor.parentNode;
    const xs = [20, given.seat, given.seat + 1.05 * given.face, given.width / 2, given.width - 20].map(x => round(x, 2));
    const shots = [];
    let passed = 0, level = 0;
    const events = [...script.map(event => ({ ...event })), ...times_.map(t => ({ at: t, shot: true }))].sort((a, b) => a.at - b.at || (a.shot ? -1 : 1));
    for (const event of events) {
      for (; passed < Math.round(event.at * 120); passed++) { if (wave.face.state.base === 'listening' || level) wave.hear(level); await advance(clock, 1 / 120); }
      if (event.shot) {
        wave.draw();
        const place = matrixOf(actor.style.transform, given.face, given.face), { left, right } = wave.give;
        const [x, y] = at(place, [given.face / 2, given.face / 2]);
        shots.push({
          at: event.at, phase: wave.phase,
          // Where its middle is, and where its own x and y axes point to (a scale and a turn)
          face: round([x + parseFloat(layer.style.left), y + parseFloat(layer.style.top), ...place.slice(0, 4)], 3),
          surface: round(xs.map(at_ => wave.surfaceAt(at_)), 2), give: round([left, right], 2),
        });
      }
      if (event.state) wave.set({ state: event.state });
      if (event.step) wave.step();
      if (event.level !== undefined) level = event.level;
      if (event.line !== undefined) wave.setLine(event.line, event.line);
    }
    wave.destroy();
    bars.push({ ...given, script, xs, shots });
  }
  const linux = { width: 760, height: 80, face: 52, seat: 68, button: 720, seed: 11 };
  await film(linux, [{ at: 0.5, state: 'thinking' }, { at: 2.5, step: true }, { at: 4.5, state: 'answer' }],
    [0.25, 0.5, 0.55, 0.62, 0.7, 0.8, 0.9, 1, 1.1, 1.3, 1.6, 2, 2.5, 2.6, 2.8, 3.2, 4, 4.5, 4.6, 4.65, 4.75, 4.85, 4.95, 5.1, 5.4, 6]);
  await film(linux, [{ at: 0.5, state: 'listening' }, { at: 0.6, level: 0.8 }, { at: 1.4, level: 0 }, { at: 1.8, level: 0.5 }, { at: 2.4, state: 'thinking' }, { at: 2.6, state: 'stopped' }],
    [0.6, 0.9, 1.2, 1.4, 1.6, 2, 2.4, 2.7, 3.2, 3.6, 4, 5]);
  await film({ width: 388, height: 80, face: 52, seat: 68, button: 348, seed: 5 }, [{ at: 0.2, state: 'thinking' }, { at: 1.6, line: 120, state: 'question' }],
    [0.4, 0.7, 1, 1.4, 1.8, 2, 2.2, 2.6, 3]);
  await film({ width: 760, height: 88, face: 60, seat: 84, button: 716, seed: 7 }, [{ at: 0.2, state: 'typing' }, { at: 1, state: 'thinking' }, { at: 3, state: 'rest' }],
    [0.6, 1.2, 1.4, 1.6, 2, 2.6, 3.1, 3.3, 3.5, 4]);

  const lines = value => JSON.stringify(value);
  const list = values => `[\n    ${values.map(lines).join(',\n    ')}\n  ]`;
  const barText = bars.map(({ shots, ...rest }) => `{ ${JSON.stringify(rest).slice(1, -1)}, "shots": [\n      ${shots.map(lines).join(',\n      ')}\n    ] }`).join(',\n    ');
  writeFileSync(path.join(assets, 'face-check.json'), `{
  "springs": ${lines(springs)},
  "morphs": ${list(morphs)},
  "poses": ${list(poses)},
  "alone": { "size": ${face.size}, "shape": "${face.shape}", "told": ${lines(told)}, "samples": ${list(samples)} },
  "bars": [
    ${barText}
  ]
}
`);
}
