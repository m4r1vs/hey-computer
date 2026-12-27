// What CanvasParityTests needs to run assets/canvas.js in JavaScriptCore without a page: a stand-in
// for the DOM and for turn.js, and what canvas.js shows in the words of ConversationSequence.shown.
// The test defines __COPY_JSON before this file and __hc, the parts of canvas.js, after it.
function makeClassList(node) {
  return {
    add: function () { for (var i = 0; i < arguments.length; i++) { var c = arguments[i]; if (!this.contains(c)) node.className = (node.className + " " + c).trim(); } },
    remove: function () { var a = Array.prototype.slice.call(arguments); node.className = node.className.split(/\s+/).filter(function (c) { return a.indexOf(c) === -1; }).join(" "); },
    toggle: function (c, f) { var has = this.contains(c); var want = f === undefined ? !has : Boolean(f); if (want) this.add(c); else this.remove(c); return want; },
    contains: function (c) { return node.className.split(/\s+/).indexOf(c) !== -1; }
  };
}
function makeEl(tag) {
  var node = {
    tagName: String(tag).toUpperCase(), className: "", dataset: {}, children: [], parentNode: null,
    hidden: false, style: { setProperty: function () {}, removeProperty: function () {} },
    textContent: "", innerHTML: "", attrs: {}, id: "",
    appendChild: function (c) { if (c.parentNode) c.remove(); this.children.push(c); c.parentNode = this; return c; },
    append: function () { for (var i = 0; i < arguments.length; i++) this.appendChild(arguments[i]); },
    insertBefore: function (c, ref) { if (c.parentNode) c.remove(); var i = this.children.indexOf(ref); if (i < 0) this.children.push(c); else this.children.splice(i, 0, c); c.parentNode = this; return c; },
    replaceChildren: function () { this.children.forEach(function (c) { c.parentNode = null; }); this.children = []; for (var i = 0; i < arguments.length; i++) this.appendChild(arguments[i]); },
    remove: function () { if (!this.parentNode) return; var i = this.parentNode.children.indexOf(this); if (i >= 0) this.parentNode.children.splice(i, 1); this.parentNode = null; },
    replaceWith: function (other) { var p = this.parentNode; if (!p) return; var i = p.children.indexOf(this); if (other.parentNode) other.remove(); i = p.children.indexOf(this); p.children[i] = other; other.parentNode = p; this.parentNode = null; },
    matches: function (sel) { return sel.charAt(0) === "." && sel.indexOf(" ") === -1 && this.className.split(/\s+/).indexOf(sel.slice(1)) !== -1; },
    querySelectorAll: function (sel) { var out = []; (function walk(n) { n.children.forEach(function (c) { if (c.matches(sel)) out.push(c); walk(c); }); })(this); return out; },
    querySelector: function (sel) { return this.querySelectorAll(sel)[0] || null; },
    addEventListener: function () {}, removeEventListener: function () {},
    setAttribute: function (k, v) { this.attrs[k] = String(v); }, getAttribute: function (k) { return k in this.attrs ? this.attrs[k] : null; },
    hasAttribute: function (k) { return k in this.attrs; }, removeAttribute: function (k) { delete this.attrs[k]; },
    scrollIntoView: function () {}, focus: function () {}, blur: function () {},
    getBoundingClientRect: function () { return { top: 0, left: 0, width: 0, height: 0, bottom: 0, right: 0 }; },
    contains: function (o) { var n = o; while (n) { if (n === this) return true; n = n.parentNode; } return false; }
  };
  node.classList = makeClassList(node);
  Object.defineProperty(node, "isConnected", { get: function () { var n = this; while (n.parentNode) n = n.parentNode; return n === document.documentElement; } });
  Object.defineProperty(node, "parentElement", { get: function () { return this.parentNode; } });
  Object.defineProperty(node, "firstChild", { get: function () { return this.children[0] || null; } });
  return node;
}
var document = {
  readyState: "loading", _listeners: {},
  createElement: makeEl, createElementNS: function (ns, t) { return makeEl(t); },
  createTextNode: function (t) { var n = makeEl("#text"); n.textContent = t; return n; },
  createDocumentFragment: function () { return makeEl("#fragment"); },
  addEventListener: function (t, fn) { this._listeners[t] = fn; },
  getElementById: function (id) { if (id === "hc-copy") return { textContent: __COPY_JSON }; return null; },
  querySelector: function (s) { return this.documentElement.querySelector(s); },
  querySelectorAll: function (s) { return this.documentElement.querySelectorAll(s); },
  activeElement: null
};
document.documentElement = makeEl("html"); document.documentElement.scrollHeight = 0;
document.body = makeEl("body"); document.body.scrollHeight = 0; document.documentElement.appendChild(document.body);
var window = globalThis;
window.scrollY = 0; window.innerHeight = 800;
window.scrollTo = function () {}; window.addEventListener = function () {};
window.matchMedia = function () { return { matches: false, addEventListener: function () {} }; };
var __raf = [];
function requestAnimationFrame(fn) { __raf.push(fn); return __raf.length; }
function cancelAnimationFrame(id) { __raf[id - 1] = null; }
function __flushRaf() { var q = __raf; __raf = []; q.forEach(function (f) { if (f) f(0); }); }
function ResizeObserver() { this.observe = function () {}; }
var __errors = [];
var console = { error: function () { __errors.push(Array.prototype.join.call(arguments, " ")); }, log: function () {}, warn: function () {} };
var __posted = [];
window.heyComputer = { post: function (m) { __posted.push(m); }, onMessage: function (fn) { window.__deliver = fn; } };
var __words = JSON.parse(__COPY_JSON).turn;
window.HCTurn = {
  words: __words,
  createPrompt: function (t) { var e = makeEl("div"); e.className = "hc-prompt"; return { el: e, setText: function () {} }; },
  createProgress: function (o) {
    var e = makeEl("div"); e.className = "hc-progress";
    var p = { el: e, running: Boolean(o.running), label: o.label, notes: (o.notes || []).length,
      setLabel: function (l) { p.label = l; }, setNotes: function (n) { p.notes = (n || []).length; },
      finish: function () { p.running = false; }, isOpen: function () { return false; } };
    e.__progress = p; return p;
  },
  createQuestion: function () { var e = makeEl("div"); e.className = "hc-question"; return e; },
  createNotice: function (kind, title, detail) { var e = makeEl("div"); e.className = "hc-notice"; e.__notice = [kind, title, detail]; return e; },
  createCancelled: function (m) { var e = makeEl("div"); e.className = "hc-cancelled"; e.__notice = ["cancelled", m]; return e; },
  unlockQuestions: function () {}, leaveOutWave: function () {}
};

// ConversationSequence.nowMs
Date.now = function () { return 1000; };
function __boot() {
  document.readyState = "complete";
  if (document._listeners.DOMContentLoaded) document._listeners.DOMContentLoaded();
}

function isEmptyValue(v) {
  return v === null || v === undefined || v === false || v === 0 || v === "" || (Array.isArray(v) && v.length === 0);
}
function record(pairs, keep) {
  var o = {};
  pairs.forEach(function (p) { if ((keep && keep.indexOf(p[0]) >= 0) || !isEmptyValue(p[1])) o[p[0]] = p[1]; });
  return o;
}
function projectTurn(t) {
  var q = t.pendingQuestion;
  return record([
    ["id", String(t.id)], ["turnId", t.turnId], ["localId", t.localId], ["conversationId", t.conversationId],
    ["status", t.status], ["origin", t.origin],
    ["prompt", t.prompt && !__hc.shouldHide(t) ? __hc.cleanPrompt(t.prompt) : ""],
    ["profile", t.profile], ["badge", t.badge], ["projectSlug", t.projectSlug], ["createdAt", t.createdAt],
    ["markdown", t.markdown], ["html", t.html], ["wordCount", t.wordCount], ["durationMs", t.durationMs],
    ["widgets", (t.widgets || []).map(function (w) { return String(w.id); })],
    ["steps", (t.statusNotes || []).map(function (n) { return record([["kind", n.kind], ["text", n.text], ["answer", n.answer], ["atMs", n.at_ms]]); })],
    ["question", q ? record([["question", q.question], ["kind", q.kind], ["options", q.options], ["askedAtMs", q.asked_at_ms]]) : null],
    ["queued", (t.queuedMessages || []).map(function (m) { return record([["from", m.from], ["text", m.text], ["atMs", m.at_ms]]); })],
    ["error", t.errorMessage], ["denied", t.denied], ["morningBrief", t.isMorningBrief], ["dropCap", t.dropCapHint]
  ]);
}
function projectAll() {
  var root = {};
  var th = __hc.state.thread;
  if (th) {
    root.thread = record([["id", th.id], ["title", th.title], ["badge", th.badge], ["createdAt", th.createdAt],
      ["projectSlug", th.projectSlug], ["activeConversationId", th.activeConversationId], ["dropCap", th.dropCapHint]]);
  }
  var shown = [];
  var cards = [];
  __hc.column().children.forEach(function (c) {
    if (c.__turn) { shown.push({ turn: projectTurn(c.__turn) }); cards.push(c); }
    else if (c.__bannerTurn) {
      shown.push({ notice: record([["cancelled", c.__bannerTurn.status === "cancelled"], ["message", c.__bannerTurn.errorMessage]]) });
      cards.push(c);
    }
  });
  var s = __hc.stream();
  if (s) {
    var idx = -1;
    cards.forEach(function (c, i) { if (c.__turn === s.turn) idx = i; });
    var pr = idx >= 0 ? cards[idx].querySelector(".hc-progress") : null;
    root.live = record([["item", idx], ["conversationId", s.conversationId], ["label", pr ? pr.__progress.label : "?"]], ["item"]);
  }
  root.items = shown;
  return root;
}
function __run(events) {
  JSON.parse(events).forEach(function (ev) { __hc.dispatch(ev); __flushRaf(); });
  return JSON.stringify(projectAll());
}
