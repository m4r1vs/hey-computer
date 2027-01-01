// Just enough of a browser to run the prototype of the face and the wave in Node and to read off what it draws.
// Nothing is painted: a canvas writes down where each thing of the face would be.
import { registerHooks } from 'node:module';
import { pathToFileURL } from 'node:url';
import path from 'node:path';

/** The prototypes import the kit by its place on their site. */
export function serve(site) {
  registerHooks({
    resolve(name, context, next) {
      if (name.startsWith('/kit/') || name.startsWith('/prototypes/')) return next(pathToFileURL(path.join(site, name)).href, context);
      return next(name, context);
    },
    load(url, context, next) {
      return next(url, url.startsWith(pathToFileURL(path.resolve(site)).href) ? { ...context, format: 'module' } : context);
    },
  });
}

const RAD = Math.PI / 180;
export const IDENTITY = [1, 0, 0, 1, 0, 0];
/** First `b`, then `a`. */
export const times = (a, b) => [
  a[0] * b[0] + a[2] * b[1], a[1] * b[0] + a[3] * b[1],
  a[0] * b[2] + a[2] * b[3], a[1] * b[2] + a[3] * b[3],
  a[0] * b[4] + a[2] * b[5] + a[4], a[1] * b[4] + a[3] * b[5] + a[5],
];
export const at = (m, [x, y]) => [m[0] * x + m[2] * y + m[4], m[1] * x + m[3] * y + m[5]];
export const turnBy = angle => [Math.cos(angle), Math.sin(angle), -Math.sin(angle), Math.cos(angle), 0, 0];

class Context {
  constructor(canvas) { this.canvas = canvas; this.m = IDENTITY; this.stack = []; this.log = []; this.controls = []; this.arcs = []; }
  save() { this.stack.push(this.m); }
  restore() { this.m = this.stack.pop() || IDENTITY; }
  setTransform(...m) { this.m = m; }
  translate(x, y) { this.m = times(this.m, [1, 0, 0, 1, x, y]); }
  scale(x, y) { this.m = times(this.m, [x, 0, 0, y, 0, 0]); }
  rotate(angle) { this.m = times(this.m, turnBy(angle)); }
  clearRect() { this.log = []; }
  beginPath() { this.controls = []; this.arcs = []; }
  moveTo() {}
  lineTo() {}
  closePath() {}
  quadraticCurveTo(x, y) { this.controls.push(at(this.m, [x, y])); }
  arc(x, y, r) { this.arcs.push({ m: times(this.m, [1, 0, 0, 1, x, y]), r }); }
  ellipse() {}
  fill(path) {
    if (path && path.d) this.log.push({ kind: 'brow', m: this.m });
    else if (this.controls.length) this.log.push({ kind: 'body', points: this.controls });
    else if (this.arcs.length) this.log.push({ kind: 'pupil', ...this.arcs[0] });
  }
  stroke() { if (this.arcs.length) this.log.push({ kind: 'ring', ...this.arcs[0] }); }
  clip() {}
  drawImage() {}
  fillRect() {}
  getImageData() { return { data: [0, 0, 0, 0] }; }
  createImageData(w, h) { return { data: new Uint8ClampedArray(4 * w * h), width: w, height: h }; }
}

/** What holds for every element: the colors of one theme. */
export const theme = { colors: {}, name: 'dark', palette: 'rust' };

class Element {
  constructor(width = 0, height = 0) {
    this.style = { setProperty: (name, value) => { this.style[name] = value; }, removeProperty: name => { delete this.style[name]; } };
    this.dataset = {}; this.children = []; this.parentNode = null; this.size = [width, height]; this.width = 1; this.height = 1;
    this.classList = { add() {}, remove() {}, toggle() {}, contains: () => false };
  }
  get parentElement() { return this.parentNode; }
  get offsetWidth() { return this.size[0]; }
  get offsetHeight() { return this.size[1]; }
  get clientWidth() { return this.size[0]; }
  setAttribute() {}
  append(...children) { for (const child of children) { child.parentNode = this; this.children.push(child); } }
  appendChild(child) { this.append(child); }
  prepend(child) { this.append(child); }
  after(child) { this.parentNode.append(child); }
  insertBefore(child) { this.append(child); }
  remove() {}
  closest() { return { dataset: { theme: theme.name, palette: theme.palette } }; }
  addEventListener() {}
  removeEventListener() {}
  getContext() { return this.context || (this.context = new Context(this)); }
  /** Only the face is ever asked for its place. */
  getBoundingClientRect() {
    const wide = parseFloat(this.style.width) || this.size[0], high = parseFloat(this.style.height) || this.size[1];
    const place = this.parentNode && this.parentNode.style.transform ? matrixOf(this.parentNode.style.transform, wide, high) : IDENTITY;
    const layer = this.parentNode && this.parentNode.parentNode ? this.parentNode.parentNode.style : {};
    const [x, y] = at(place, [wide / 2, high / 2]);
    return { left: x - wide / 2 + (parseFloat(layer.left) || 0), top: y - high / 2 + (parseFloat(layer.top) || 0), width: wide, height: high };
  }
}
export const element = (width, height) => new Element(width, height);

/** translate() rotate() scale() of an element of that size, around its middle. */
export function matrixOf(text, width, height) {
  const numbers = text.match(/-?[\d.]+(?:e-?\d+)?/g).map(Number);
  const [x, y, angle, sx, sy] = numbers;
  const middle = [1, 0, 0, 1, width / 2, height / 2], back = [1, 0, 0, 1, -width / 2, -height / 2];
  return [[1, 0, 0, 1, x, y], middle, turnBy(angle * RAD), [sx, 0, 0, sy, 0, 0], back].reduce(times);
}

globalThis.Element = Element;
globalThis.HTMLCanvasElement = class {};
globalThis.Path2D = class { constructor(d) { this.d = d; } };
globalThis.ResizeObserver = globalThis.MutationObserver = class { observe() {} disconnect() {} };
globalThis.window = { addEventListener() {}, removeEventListener() {}, devicePixelRatio: 2 };
globalThis.document = { createElement: () => new Element(), documentElement: new Element(), addEventListener() {}, hidden: false };
globalThis.getComputedStyle = () => ({ backgroundColor: '#000000', color: '#ffffff', getPropertyValue: key => theme.colors[key.replace(/^--md-|^--/, '')] || '' });
