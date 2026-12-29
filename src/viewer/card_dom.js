/* As much of a page as `HCCards` in assets/widgets.js needs, for a script engine without one.
   There is no `innerHTML` here on purpose: a renderer that used it would fail. */
"use strict";

class FakeNode {
  constructor(tag) {
    this.tagName = tag;
    this.childNodes = [];
    this.parentNode = null;
    this.attributes = Object.create(null);
    this.dataset = {};
    this.listeners = {};
    this.disabled = false;
    this.className = "";
    const style = {};
    this.style = { setProperty: (name, value) => { style[name] = value; }, values: style };
  }
  appendChild(child) {
    return this.insertBefore(child, null);
  }
  insertBefore(child, next) {
    child.remove();
    const at = next ? this.childNodes.indexOf(next) : this.childNodes.length;
    if (at === -1) throw new Error("not a child");
    this.childNodes.splice(at, 0, child);
    child.parentNode = this;
    child.moves = (child.moves || 0) + 1;
    return child;
  }
  remove() {
    if (!this.parentNode) return;
    this.parentNode.childNodes.splice(this.parentNode.childNodes.indexOf(this), 1);
    this.parentNode = null;
    // As in a page: what leaves it loses the focus.
    if (document.activeElement && !document.activeElement.isConnected) document.activeElement = null;
  }
  replaceWith(other) {
    this.parentNode.insertBefore(other, this);
    this.remove();
  }
  replaceChildren(...children) {
    for (const child of [...this.childNodes]) child.remove();
    for (const child of children) this.appendChild(child);
  }
  // Nothing has a size here.
  getBoundingClientRect() {
    return { top: 0, bottom: 0, height: 0 };
  }
  get nextSibling() {
    return this.parentNode.childNodes[this.parentNode.childNodes.indexOf(this) + 1] || null;
  }
  get isConnected() {
    return this === document.documentElement || Boolean(this.parentNode && this.parentNode.isConnected);
  }
  get classList() {
    return {
      toggle: (name, on) => {
        const others = this.className.split(" ").filter((n) => n && n !== name);
        this.className = (on ? [...others, name] : others).join(" ");
      }
    };
  }
  closest(selector) {
    return this.matches(selector) ? this : this.parentNode && this.parentNode.closest(selector);
  }
  /* `tag`, `.class`, `[data-name]`, the last two together, and one of these inside of another. */
  matches(selector) {
    if (/^[a-z]/.test(selector)) return this.tagName === selector;
    const names = selector.match(/[.[][a-z-]+/g).map((part) => [part[0], part.slice(1)]);
    return names.every(([sign, name]) =>
      sign === "." ? this.has(name) : this.getAttribute(name) !== null);
  }
  querySelectorAll(selector) {
    const [outer, inner] = selector.split(" ");
    if (!inner) return this.all((n) => n.matches(outer));
    return this.all((n) => n.matches(inner) && n.parentNode.closest(outer));
  }
  blur() {
    if (document.activeElement === this) document.activeElement = null;
  }
  focus() {
    if (!this.isConnected || this.disabled || document.activeElement === this) return;
    document.activeElement = this;
    this.fire("focus");
  }
  setSelectionRange(start, end) {
    this.selectionStart = start;
    this.selectionEnd = end;
  }
  get firstChild() {
    return this.childNodes[0] || null;
  }
  set innerHTML(_) {
    throw new Error("innerHTML is not to be used");
  }
  get textContent() {
    return this.tagName === "#text" ? this.data : this.childNodes.map((n) => n.textContent).join("");
  }
  set textContent(text) {
    this.replaceChildren(document.createTextNode(text));
  }
  setAttribute(name, value) {
    this.attributes[name] = String(value);
  }
  getAttribute(name) {
    const key = name.replace(/^data-/, "").replace(/-(.)/g, (_, c) => c.toUpperCase());
    if (name.startsWith("data-") && key in this.dataset) return this.dataset[key];
    return name in this.attributes ? this.attributes[name] : null;
  }
  toggleAttribute(name, on) {
    if (on) this.setAttribute(name, "");
    else delete this.attributes[name];
  }
  /* As in a page, without what a person did to an input since it was made. */
  cloneNode() {
    const copy = this.tagName === "#text" ? document.createTextNode(this.data) : new FakeNode(this.tagName);
    copy.className = this.className;
    Object.assign(copy.attributes, this.attributes);
    Object.assign(copy.dataset, this.dataset);
    for (const child of this.childNodes) copy.appendChild(child.cloneNode());
    return copy;
  }
  /* Of an option. */
  get selected() {
    const menu = this.closest("select");
    return Boolean(menu) && menu.value === this.value;
  }
  addEventListener(type, handler) {
    (this.listeners[type] = this.listeners[type] || []).push(handler);
  }
  /* Like a person's: nothing happens on what is disabled. */
  fire(type, event) {
    if (this.disabled) return;
    for (const handler of this.listeners[type] || []) {
      handler(Object.assign({ type, preventDefault() {} }, event));
    }
  }
  has(name) {
    return this.className.split(" ").includes(name);
  }
  all(test) {
    const found = [];
    for (const child of this.childNodes) {
      if (child.tagName !== "#text" && test(child)) found.push(child);
      found.push(...child.all(test));
    }
    return found;
  }
}

const document = {
  documentElement: new FakeNode("html"),
  createElement: (tag) => new FakeNode(tag),
  createElementNS: (_, tag) => new FakeNode(tag),
  createTextNode: (text) => {
    const node = new FakeNode("#text");
    node.data = String(text);
    return node;
  },
  getElementById: (id) => (id === "hc-copy" ? { textContent: COPY_JSON } : null),
  querySelector: () => null,
  querySelectorAll: (selector) => document.documentElement.querySelectorAll(selector),
  activeElement: null
};
const window = new FakeNode("window");
/* What `setTimeout` was given, for a test to call. */
const later = [];
globalThis.setTimeout = (callback) => later.push(callback);
if (typeof crypto === "undefined") {
  globalThis.crypto = { getRandomValues: (bytes) => bytes.map(() => Math.floor(Math.random() * 256)) };
}
if (typeof console === "undefined") globalThis.console = { error() {} };
/* JavaScriptCore on its own has no URL. This takes what the cards ask of it. */
if (typeof URL === "undefined") {
  globalThis.URL = class {
    constructor(raw) {
      const parts = /^\s*([a-z][a-z0-9+.-]*):\/\/[^\s]+$/i.exec(raw) || /^\s*([a-z][a-z0-9+.-]*):/i.exec(raw);
      if (!parts) throw new TypeError("not a URL");
      this.protocol = parts[1].toLowerCase() + ":";
      this.href = raw;
    }
  };
}
