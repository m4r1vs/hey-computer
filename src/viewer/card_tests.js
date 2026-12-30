/* The checks of card_tests.rs. `runCardTests(fixtures)` gives a list of what is wrong. */
"use strict";

function runCardTests(fixtures) {
  const wrong = [];
  const cards = window.HCCards;
  let calls = [];
  let turn = 0;
  // Whether the daemon does what it is asked, or null for an answer that comes when a test gives it.
  let answer = true;
  const waiting = [];
  const same = (a, b) => JSON.stringify(a) === JSON.stringify(b);
  function check(about, got, wanted) {
    if (!same(got, wanted)) {
      wrong.push(`${about}: got ${JSON.stringify(got)}, wanted ${JSON.stringify(wanted)}`);
    }
  }
  function everything() {
    cards.host.prompt = (text) => calls.push(["prompt", text]);
    cards.host.compose = (text, hint) => calls.push(["compose", text, hint]);
    cards.host.send = (press) => {
      calls.push(["send", press.turnId, press.widgetId, press.control, press.values, press.rev, press.actionId]);
      const done = (ok, settled) =>
        cards.answered({ actionId: press.actionId, outcome: ok ? "done" : "failed", settled: settled !== false });
      if (answer === null) waiting.push(done);
      else done(answer);
      return true;
    };
  }
  const render = (view, options) =>
    cards.render({ id: "w", view }, Object.assign({ turnId: "turn " + (turn += 1) }, options));
  const counts = (root) => root.all((n) => n.has("hc-count")).map((n) => n.textContent);
  const controls = (root, name) => root.all((n) => n.dataset.control === name);
  const control = (root, name) => controls(root, name)[0];
  const sorted = (values) =>
    Object.fromEntries(Object.keys(values).sort().map((name) => [name, values[name]]));

  /* Does to an input what a person would. */
  function use(root, name, value) {
    const input = controls(root, name).find((n) => n.type !== "radio" || n.value === value);
    if (!input || input.disabled || input.has("hc-value")) return false;
    // A page holds it there.
    if (input.type === "range" && (value < Number(input.min) || value > Number(input.max))) return false;
    if (input.tagName === "select") {
      input.value = value;
      input.fire("change");
    } else if (input.type === "checkbox" || input.type === "radio") {
      input.checked = value === true || input.type === "radio";
      input.fire("change");
    } else {
      input.value = String(value);
      input.fire("input");
      input.fire("change");
    }
    return true;
  }

  /* The lines about changes, from the tree. */
  function said(view, values) {
    const lines = [];
    (function go(nodes) {
      for (const n of nodes || []) {
        if (n.name in values) {
          const option = (n.children || []).find((o) => o.value === values[n.name]);
          lines.push(`${n.label}: ${option ? option.label : values[n.name] + (n.unit ? " " + n.unit : "")}`);
        }
        go(n.children);
      }
    })(view.children);
    return lines;
  }

  /* What a card says of its inputs once they cannot be used any more: a tick stays one. */
  function inWords(view, values) {
    const found = Object.assign({}, values);
    (function go(nodes) {
      for (const n of nodes || []) {
        if (n.type !== "item" && n.name in values) {
          const value = values[n.name];
          const option = (n.children || []).find((o) => o.value === value);
          if (typeof value === "boolean") found[n.name] = JSON.parse(COPY_JSON).turn[value ? "yes" : "no"];
          else if (n.type === "stepper") found[n.name] = n.texts[value - n.min];
          else if (n.type === "slider") found[n.name] = `${value}${n.unit ? (n.unit === "%" ? "" : " ") + n.unit : ""}`;
          else found[n.name] = (option ? option.label : value) || "\u2013";
        } else if (n.type === "choice" || n.type === "field") {
          found[n.name] = "\u2013";
        }
        go(n.children);
      }
    })(view.children);
    return sorted(found);
  }

  /* What the inputs show. */
  function shown(root) {
    const values = {};
    for (const n of root.all((n) => n.has("hc-value"))) values[n.dataset.control] = n.textContent;
    for (const n of root.all((n) => n.tagName === "select")) {
      if (n.value !== undefined) values[n.dataset.control] = n.value;
    }
    for (const n of root.all((n) => n.tagName === "input")) {
      if (n.type === "checkbox") values[n.dataset.control] = n.checked;
      else if (n.type === "range") values[n.dataset.control] = Number(n.value);
      else if (n.type === "text") values[n.dataset.control] = n.value;
      else if (n.checked) values[n.dataset.control] = n.value;
    }
    return sorted(values);
  }

  /* The card's own words, in the order they stand in. */
  function texts(root) {
    const found = [];
    (function go(node) {
      if (["hc-spoken", "hc-count", "hc-code", "hc-card-state", "hc-slider-value", "hc-value", "hc-menu-value", "hc-field-send"].some((c) => node.has(c))) {
        return;
      }
      if (node.tagName === "img") found.push(node.alt);
      for (const child of node.childNodes) {
        if (child.tagName === "#text") found.push(child.data);
        else go(child);
      }
    })(root);
    return found;
  }

  everything();
  for (const [name, fixture] of Object.entries(fixtures)) {
    const view = fixture.view;
    let root;
    try {
      root = render(view);
    } catch (err) {
      wrong.push(`${name}: ${err}`);
      continue;
    }
    if (fixture.texts) check(`${name}: texts`, texts(root), fixture.texts);
    if (fixture.state) check(`${name}: state`, root.dataset.state, fixture.state);
    if (fixture.disabled) {
      const off = root.all((n) => n.dataset.unsupported !== undefined);
      const names = off.map((n) => n.dataset.control);
      const live = root.dataset.state === "active";
      if (live) check(`${name}: disabled`, names, fixture.disabled);
    }
    if (fixture.values) {
      check(`${name}: values`, sorted(cards.initialValues(cards.read(view, ""))), fixture.values);
      const live = root.dataset.state === "active";
      check(`${name}: shown`, shown(root), live ? fixture.values : inWords(view, fixture.values));
    }
    for (const [i, vector] of (fixture.vectors || []).entries()) {
      const at = `${name}: vector ${i}`;
      const touched = render(view);
      const used = Object.entries(vector.values).map(([key, value]) => use(touched, key, value));
      if (vector.refused) {
        check(at, used.includes(true), false);
        continue;
      }
      check(at, counts(touched), vector.counts);
      if (view.state === "active") {
        check(`${at}, shown`, shown(touched), sorted(Object.assign({}, fixture.values, vector.values)));
      }
    }
    // A replaced card can be read, also from point to point and from day to day, and its links work.
    const old = render(view, { superseded: true });
    for (const n of old.all((n) => (n.tagName === "input" || n.tagName === "button") && !n.has("hc-pick") && !n.has("hc-day"))) {
      check(`${name}: superseded ${n.dataset.control}`, n.disabled, true);
    }
    check(`${name}: links`, old.all((n) => n.tagName === "a").length, root.all((n) => n.tagName === "a").length);
  }

  // With a form as an older daemon sends it, and an input that acts, which is no longer in a card
  // that Computer wrote.
  const every = JSON.parse(JSON.stringify(fixtures["authored/every_element"].view));
  const named = (node, name) =>
    node.name === name ? node : (node.children || []).reduce((found, child) => found || named(child, name), null);
  named(every, "book").action = { type: "submit", text: "Book the trip to Lund." };
  named(every, "pack.2").action = { type: "compose", text: "Remind me tonight to export the slides for Lund." };

  // What a control does, with everything that the inputs hold.
  calls = [];
  let root = render(every, { turnId: "7" });
  control(root, "ask").fire("click");
  check("nothing changed", calls.pop(), ["compose", "For the Lund trip, change the hotel to", null]);
  use(root, "minutes", 30);
  use(root, "seat", "aisle");
  check("no action, no call", calls, []);
  control(root, "book").fire("click");
  control(root, "weather").fire("click");
  control(root, "ask").fire("click");
  const held = Object.assign({}, fixtures["authored/every_element"].values, { minutes: 30, seat: "aisle" });
  check("send", [...calls[0].slice(0, 4), sorted(calls[0][4])], ["send", "7", "w", "book", sorted(held)]);
  check("prompt and compose", calls.slice(1), [
    ["prompt", "Weather in Lund this weekend?"],
    ["compose", [
      "For the Lund trip, change the hotel to", "", JSON.parse(COPY_JSON).card.changes,
      ...said(every, { minutes: 30, seat: "aisle" })
    ].join("\n"), null]
  ]);
  calls = [];
  use(root, "pack.2", true);
  check("an item's action", calls, [["compose", [
    "Remind me tonight to export the slides for Lund.", "", JSON.parse(COPY_JSON).card.changes,
    ...said(every, { minutes: 30, seat: "aisle" })
  ].join("\n"), null]]);

  // A new render of the same card keeps what was changed. Another turn's card is another card.
  check("kept", shown(render(every, { turnId: "7" })), sorted(Object.assign(held, { "pack.2": true })));
  check("not another's", shown(render(every, { turnId: "8" })), fixtures["authored/every_element"].values);
  const changed = JSON.parse(JSON.stringify(every));
  const talk = changed.children.find((n) => n.title === "The talk").children;
  talk.find((n) => n.name === "minutes").value = 10;
  talk.find((n) => n.name === "seat").children.pop();
  const now = shown(render(changed, { turnId: "7" }));
  check("the card moved on", [now.minutes, now.seat, now["pack.2"]], [10, "window", true]);
  changed.state = "done";
  check("done", shown(render(changed, { turnId: "7" }))["pack.2"], false);

  const chip = (view, options) =>
    render(view, options).all((n) => n.has("hc-card-state")).map((n) => n.textContent);
  const words = JSON.parse(COPY_JSON).card;
  check("active says nothing", chip(every), []);
  check("done says so", chip(changed), [words.done]);
  check("replaced says so", chip(every, { superseded: true }), [words.superseded]);
  check("done is said first", chip(changed, { superseded: true }), [words.done]);
  check("an unknown state can be replaced", chip(fixtures["tolerant/state_number"].view, { superseded: true }), [words.superseded]);
  check("an unknown state is not called done", chip(fixtures["tolerant/state_number"].view), []);

  // Without a way to send, only what needs one is off.
  cards.host.send = null;
  root = render(every);
  check("no send", ["book", "weather", "ask", "minutes"].map((n) => control(root, n).disabled), [true, false, false, false]);
  root = render(fixtures["expand/hue_rooms"].view);
  check("no send, host actions", root.all((n) => n.tagName === "input").every((n) => n.disabled), true);
  everything();

  // Enter sends a field, but not while an input method composes, and never an empty one.
  calls = [];
  root = render(fixtures["expand/tasks_journal"].view);
  const field = control(root, "add");
  field.fire("keydown", { key: "Enter" });
  use(root, "add", "Buy stamps");
  field.fire("keydown", { key: "Enter", isComposing: true });
  check("nothing sent yet", calls, []);
  field.fire("keydown", { key: "Enter" });
  check("sent", [calls.length, calls[0][3], calls[0][4].add], [1, "add", "Buy stamps"]);

  // Text is text, wherever it stands, and a link is https or none.
  const evil = '<img src=x onerror="alert(1)">';
  root = render({
    title: evil, subtitle: evil, state: "active", group: evil, children: [
      { type: "item", title: evil, subtitle: evil, meta: evil, url: "javascript:alert(1)", name: "__proto__", checked: true },
      { type: "button", name: "b", label: evil, action: { type: "url", url: "http://example.org" } },
      { type: "button", name: "c", label: evil, action: { type: "url", url: "data:text/html,x" } },
      { type: "image", url: "file:///etc/passwd", alt: evil },
      { type: "text", text: evil }, { type: "badge", text: evil },
      { type: "code", lines: [[{ token: '"><b>', text: evil }]] },
      { type: "choice", name: "d", label: evil, children: [{ type: "option", value: evil, label: evil }] },
      { type: "field", name: "e", label: evil, value: evil },
      { type: "constructor", children: [{ type: "text", text: "in" }] }
    ]
  });
  const tags = [...new Set(root.all(() => true).map((n) => n.tagName))].sort();
  check("no element from text", tags.filter((t) => ["img", "b", "a", "script"].includes(t)), []);
  check("text is there", texts(root).filter((t) => t === evil).length, 13);
  check("unknown type", texts(root).includes("in"), true);

  // While the conversation answers, what sends a message waits. The cards stay the same elements.
  const page = document.documentElement;
  const off = (names) => names.map((n) => control(root, n).disabled);
  root = page.appendChild(render(every));
  check("nothing answers", off(["book", "weather", "ask", "map"].filter((n) => control(root, n))), [false, false, false, false]);
  cards.setBusy(true);
  check("answering", off(["book", "weather", "ask"]), [true, true, false]);
  check("drawn while answering", control(render(every), "weather").disabled, true);
  cards.setBusy(false);
  check("answered", off(["book", "weather", "ask"]), [false, false, false]);
  cards.host.send = null;
  root = page.appendChild(render(every));
  cards.setBusy(true);
  cards.setBusy(false);
  check("off for another reason", off(["book", "weather"]), [true, false]);
  everything();
  const plan = fixtures["expand/day_plan"].view;
  root = page.appendChild(render(plan));
  cards.setBusy(true);
  check("host actions that send", off(["confirm", "iterate", "task.0"]), [true, false, false]);
  calls = [];
  const reply = page.appendChild(render({ title: "R", state: "active", children: [
    { type: "field", name: "say", label: "Reply", value: "", action: { type: "submit", text: "Say it" } }] }));
  use(reply, "say", "Yes");
  control(reply, "say").fire("keydown", { key: "Enter" });
  check("written, not sent", [calls, control(reply, "say").value], [[], "Yes"]);
  cards.setBusy(false);
  page.replaceChildren();

  // An answer that goes on around a card leaves the card in the page: it is neither moved nor drawn
  // again, so a slider can be dragged and a text composed meanwhile.
  const block = (text) => {
    const node = document.createElement("div");
    node.textContent = text;
    return node;
  };
  const slot = (name) => {
    const node = document.createElement("div");
    node.className = "widget-slot";
    node.dataset.widgetSlot = name;
    return node;
  };
  const body = page.appendChild(document.createElement("div"));
  const wrap = page.appendChild(document.createElement("div"));
  const trip = { id: "trip", kind: "card", title: "Trip", view: every };
  const mount = (nodes, widgets, turnId) => {
    if (nodes) cards.replaceAround(body, nodes);
    window.HCWidgets.mountTurnWidgets(body, wrap, widgets, null, turnId || "9");
  };
  const inPage = () => page.all((n) => n.has("hc-card"));
  mount([block("one")], [trip]);
  check("no slot yet", wrap.childNodes.length, 1);
  mount([block("one"), slot("trip")], [trip]);
  const [tripCard] = inPage();
  check("in its slot", [tripCard.parentNode.dataset.widgetSlot, wrap.childNodes.length], ["trip", 0]);
  const slider = control(tripCard, "minutes");
  slider.focus();
  const moves = [tripCard.moves, tripCard.parentNode.moves];
  mount([block("one, longer"), block("two"), slot("trip"), block("three")], [trip]);
  mount([slot("other"), block("one"), slot("trip"), block("three"), block("four")], [trip]);
  check("the same card", [inPage().length, inPage()[0] === tripCard], [1, true]);
  check("never moved", [tripCard.moves, tripCard.parentNode.moves], moves);
  check("still has the focus", document.activeElement === slider, true);
  check("the text around it", body.childNodes.map((n) => n.dataset.widgetSlot || n.textContent),
    ["other", "one", "trip", "three", "four"]);

  // A card that says something else is drawn again. What was typed, the focus and the cursor stay.
  const remark = control(tripCard, "remark");
  use(tripCard, "remark", "Window seat");
  remark.focus();
  remark.setSelectionRange(3, 3);
  const moved = JSON.parse(JSON.stringify(every));
  moved.subtitle = "15 to 17 March";
  mount(null, [Object.assign({}, trip, { view: moved })]);
  const again = document.activeElement;
  check("drawn again", [inPage().length, inPage()[0] === tripCard], [1, false]);
  check("typed on", again && [again.dataset.control, again.value, again.selectionStart], ["remark", "Window seat", 3]);

  // Of a group only the newest can be used, and one that is replaced says so.
  const plans = (n) => ({ id: "p" + n, kind: "card", title: "Plan", view: plan });
  mount([], [plans(1)]);
  const states = () => inPage().map((n) => n.dataset.state);
  cards.syncGroups();
  check("one of a group", states(), ["active"]);
  mount([], [plans(1), plans(2)]);
  cards.syncGroups();
  check("two of a group", states(), ["superseded", "active"]);
  check("replaced has no buttons", controls(inPage()[0], "iterate"), []);
  mount([block("more")], [plans(1), plans(2)]);
  check("and stays so", states(), ["superseded", "active"]);

  // Its turn ended while the newer one was there already.
  const enacted = Object.assign(plans(1), { view: Object.assign({}, plan, { state: "done" }) });
  cards.replace("9", enacted);
  check("a replaced card is done", states(), ["done", "active"]);
  check("and still has none", controls(inPage()[0], "iterate"), []);
  const enactedCard = inPage()[0];
  cards.syncGroups();
  check("and is not drawn over and over", inPage()[0] === enactedCard, true);
  page.replaceChildren();

  // One drag is one action, also with answers that come at once.
  calls = [];
  root = render({ title: "S", state: "active", children: [
    { type: "slider", name: "s", label: "S", min: 0, max: 9, step: 1, value: 2, action: { type: "host", id: "x" } }] });
  use(root, "s", 7);
  check("one drag", calls.map((c) => c[4].s), [7]);

  // What a control was told to do is done once, and until there is an answer nothing starts a turn.
  answer = null;
  calls = [];
  const tasks = { id: "t", kind: "card", title: "T", rev: "r1", view: { title: "T", state: "active", children: [
    { type: "item", name: "hunk.0", checked: false, title: "Old address", action: { type: "host", id: "x" } },
    { type: "item", name: "hunk.1", checked: false, title: "New phone" },
    { type: "slider", name: "level", label: "Level", min: 0, max: 100, step: 5, value: 20, action: { type: "host", id: "x" } },
    { type: "field", name: "add", label: "Add", value: "", action: { type: "host", id: "x" } },
    { type: "button", name: "go", label: "Go", action: { type: "host", id: "x", sends: true } },
    { type: "button", name: "ask", label: "Ask", action: { type: "prompt", text: "Ask" } }
  ] } };
  const board = page.appendChild(document.createElement("div"));
  const deal = (widget) => {
    window.HCWidgets.mountTurnWidgets(null, board, [widget], null, "12");
    root = inPage()[0];
  };
  deal(tasks);
  const go = control(root, "go");
  go.fire("click");
  for (const handler of go.listeners.click) handler({});
  check("once", calls.map((c) => [c[1], c[2], c[3], c[5]]), [["12", "t", "go", "r1"]]);
  check("under way", off(["go", "ask", "hunk.0", "hunk.1"]), [true, true, true, true]);
  waiting.shift()(true);
  check("answered, not drawn again", [inPage()[0] === root, off(["go", "ask"])], [true, [false, false]]);

  // What the daemon refuses goes back. One drag is one action.
  calls = [];
  use(root, "level", 45);
  check("a drag", [calls.length, calls[0][4].level, off(["level", "go"])], [1, 45, [true, true]]);
  waiting.shift()(false);
  root = inPage()[0];
  check("back again", [shown(root).level, off(["level", "go"])], [20, [false, false]]);
  use(root, "add", "Stamps");
  control(root, "add").fire("keydown", { key: "Enter" });
  waiting.shift()(false);
  root = inPage()[0];
  check("a refused text stays", shown(root).add, "Stamps");
  control(root, "add").fire("keydown", { key: "Enter" });
  waiting.shift()(true);
  root = inPage()[0];
  check("a sent text goes", shown(root).add, "");

  // The daemon says how a card looks now. What the page knew of it before does not come back.
  const doneCard = JSON.parse(JSON.stringify(tasks));
  doneCard.view.state = "done";
  doneCard.rev = "r2";
  cards.replace(12, doneCard);
  check("replaced", [inPage().length, inPage()[0].dataset.state], [1, "done"]);
  root = inPage()[0];
  deal(doneCard);
  check("replaced once", inPage()[0] === root, true);
  cards.replace(13, tasks);
  check("not another turn's", inPage()[0].dataset.state, "done");
  deal(tasks);

  // A slider that is moved with the keyboard has the focus again for the next step, unless a person
  // went on to something else.
  for (const elsewhere of [false, true]) {
    control(root, "level").focus();
    use(root, "level", elsewhere ? 60 : 55);
    document.activeElement = elsewhere ? control(root, "add") : null;
    waiting.shift()(!elsewhere);
    root = inPage()[0];
    check("the focus", document.activeElement && document.activeElement.dataset.control, elsewhere ? "add" : "level");
  }

  // Two ticks at once: the answer to one does not undo the other, which is still under way.
  const both = JSON.parse(JSON.stringify(tasks));
  both.view.children[1].action = { type: "host", id: "x" };
  deal(both);
  use(root, "hunk.0", true);
  use(root, "hunk.1", true);
  waiting.shift()(true);
  const one = JSON.parse(JSON.stringify(both));
  one.view.children[0].checked = true;
  cards.replace(12, one);
  root = inPage()[0];
  check("two ticks", [shown(root)["hunk.0"], shown(root)["hunk.1"], off(["hunk.0", "hunk.1"])], [true, true, [false, true]]);
  waiting.shift()(false);
  root = inPage()[0];
  check("one refused", [shown(root)["hunk.0"], shown(root)["hunk.1"]], [true, false]);
  deal(tasks);

  // A tick is for what its row says, not for its place.
  use(root, "hunk.1", true);
  const next = JSON.parse(JSON.stringify(tasks));
  next.view.children[1].title = "Old phone";
  deal(next);
  check("another row", shown(root)["hunk.1"], false);
  use(root, "hunk.1", true);
  next.view.children[1].subtitle = "Kitchen";
  deal(JSON.parse(JSON.stringify(next)));
  check("a row that says more", shown(root)["hunk.1"], false);
  /* A drag, step by step: other things happen before it ends. */
  const drag = (name, ...values) => {
    const input = control(root, name);
    input.fire("pointerdown");
    for (const value of values) {
      input.value = String(value);
      input.fire("input");
    }
    return input;
  };
  const letGo = (input, moved) => {
    window.fire("pointerup");
    if (moved !== false) input.fire("change");
    while (later.length > 0) later.shift()();
  };
  const lamps = (rev, on, level, title) => ({ id: "l", kind: "card", title: "L", rev, view: { title: "L", state: "active", children: [
    { type: "toggle", name: "on", label: "Desk", checked: on, action: { type: "host", id: "x" } },
    { type: "slider", name: "level", label: title || "Shelf", min: 0, max: 100, step: 5, value: level, action: { type: "host", id: "x" } }
  ] } });

  // The answer to another control comes during a drag: the slider stays in the hand, and what it is
  // let go at is sent from the card as it is by then.
  for (const how of ["replaced", "mounted"]) {
    deal(lamps("r1", false, 20));
    calls = [];
    use(root, "on", true);
    let held = drag("level", 40);
    if (how === "replaced") cards.replace(12, lamps("r2", true, 20));
    else deal(lamps("r2", true, 20));
    waiting.shift()(true);
    check(`${how}: in the hand`, [inPage()[0] === root, held.isConnected, held.value], [true, true, "40"]);
    held.value = "60";
    held.fire("input");
    letGo(held);
    root = inPage()[0];
    check(`${how}: sent once`, calls.slice(1).map((c) => [c[3], c[4].level, c[4].on, c[5]]), [["level", 60, true, "r2"]]);
    check(`${how}: shown`, [shown(root).level, shown(root).on, held.isConnected], [60, true, false]);
    waiting.shift()(true);
  }
  // Also if the daemon knows another level by now. A slider for something else does not take over.
  deal(lamps("r1", false, 20));
  calls = [];
  let grip = drag("level", 60);
  cards.replace(12, lamps("r2", false, 30));
  letGo(grip);
  root = inPage()[0];
  check("another level", [calls.map((c) => [c[4].level, c[5]]), shown(root).level], [[[60, "r2"]], 60]);
  waiting.shift()(false);
  root = inPage()[0];
  check("refused", shown(root).level, 30);
  grip = drag("level", 60);
  cards.replace(12, lamps("r3", false, 30, "Door"));
  calls = [];
  letGo(grip);
  root = inPage()[0];
  check("another slider", [calls.map((c) => [c[4].level, c[5]]), shown(root).level], [[[60, "r2"]], 30]);
  waiting.shift()(false);
  // Let go where it was: there is no `change`, and the card is drawn all the same.
  root = inPage()[0];
  grip = drag("level", 30);
  cards.replace(12, lamps("r4", true, 30, "Door"));
  check("not yet", shown(inPage()[0]).on, false);
  letGo(grip, false);
  check("drawn when let go", shown(inPage()[0]).on, true);

  // Without a definite answer the same press has the same id, or the daemon would do it twice.
  deal(tasks);
  const enter = (text) => {
    use(root, "add", text);
    control(root, "add").fire("keydown", { key: "Enter" });
  };
  const ids = () => calls.map((c) => c[6]);
  calls = [];
  enter("Stamps");
  waiting.shift()(false, false);
  root = inPage()[0];
  enter("Stamps");
  waiting.shift()(true);
  root = inPage()[0];
  enter("Stamps");
  waiting.shift()(true);
  const [a1, a2, a3] = ids();
  check("the same press", [a1 === a2, a1 === a3], [true, false]);
  check("an id the daemon takes", /^[a-z0-9]{8,64}$/.test(a1), true);
  // What fails goes back to what was done last, which the card need not know. If the card says
  // something else by now, that holds.
  deal(lamps("r0", true, 40));
  deal(lamps("r1", false, 20));
  const presses = (...steps) => steps.map(function ([name, value, ok]) {
    use(root, name, value);
    waiting.shift()(ok);
    root = inPage()[0];
    return shown(root)[name];
  });
  check("switched", presses(["on", false, false], ["on", true, true], ["on", false, false], ["on", false, true], ["on", true, false]),
    [false, true, true, false, false]);
  check("moved", presses(["level", 50, true], ["level", 70, false], ["level", 20, true], ["level", 50, false]), [50, 50, 20, 20]);
  presses(["level", 60, true]);
  deal(lamps("r2", false, 30));
  check("moved elsewhere", presses(["level", 70, false]), [30]);
  // After "off" another "on" is a new one, also if nobody knows what became of the first, and of the
  // "off". What another control does in between changes nothing.
  for (const known of [true, false]) {
    deal(lamps("r0", true, 40));
    deal(lamps("r1", false, 20));
    calls = [];
    use(root, "on", true);
    waiting.shift()(false, false);
    root = inPage()[0];
    use(root, "level", 40);
    waiting.shift()(false);
    root = inPage()[0];
    use(root, "on", true);
    waiting.shift()(false, false);
    root = inPage()[0];
    use(root, "on", false);
    waiting.shift()(known, known);
    deal(lamps("r1", false, 20));
    use(root, "on", true);
    waiting.shift()(true);
    const [on1, , on2, off1, on3] = ids();
    check(`on, off, on (${known})`, [calls.map((c) => c[4].on), on1 === on2, new Set([on1, off1, on3]).size],
      [[true, false, true, false, true], true, 3]);
  }
  deal(tasks);
  cards.host.send = () => false;
  root = inPage()[0];
  enter("Tape");
  check("cannot be sent", [control(root, "add").value, off(["go"]), cards.starting()], ["Tape", [false], false]);
  everything();
  calls = [];

  // What goes along with an action cannot be changed until it is carried out: until the answer of the
  // daemon, and for the length of the turn that it started.
  deal(Object.assign({}, tasks, { id: "locks" }));
  const inputs = ["hunk.0", "hunk.1", "level", "add"];
  use(root, "hunk.1", true);
  use(root, "level", 45);
  check("a slider for itself", [off(inputs), cards.starting()], [[false, false, true, false], false]);
  waiting.shift()(true);
  control(root, "go").fire("click");
  check("confirmed", [off(inputs), cards.starting()], [[true, true, true, true], true]);
  cards.setBusy(true); // The page shows the turn before the control hears that it has started.
  waiting.shift()(true);
  check("its turn runs", [off(inputs), cards.starting()], [[true, true, true, true], false]);
  cards.replace(12, Object.assign({}, tasks, { id: "locks", rev: "r5" }));
  root = inPage()[0];
  check("drawn in its turn", off(inputs), [true, true, true, true]);
  cards.setBusy(false);
  check("its turn is over", [off(inputs), shown(root)["hunk.1"]], [[false, false, false, false], true]);
  control(root, "go").fire("click");
  waiting.shift()(false);
  check("not started", off(inputs), [false, false, false, false]);
  cards.setBusy(true);
  check("another turn runs", off(["hunk.1", "add"]), [false, false]);
  cards.setBusy(false);
  page.replaceChildren();
  answer = true;

  // No value is sent that is not shown.
  const odd = (node) => sorted(cards.initialValues(cards.read({ title: "O", state: "active", children: [node] }, "")));
  const level = (value, step) => odd({ type: "slider", name: "s", label: "S", min: 0, max: 100, step: step || 1, value }).s;
  check("levels", [level(145), level(-3), level(42, 5), level(99, 30)], [100, 0, 40, 90]);
  check("not offered", odd({ type: "choice", name: "c", label: "C", value: "x", children: [{ type: "option", value: "y", label: "Y" }] }), {});

  // Code says which of its lines go and come, and only known words become a class.
  root = render({ title: "C", state: "active", children: [
    { type: "diff", lines: [
      { runs: [{ text: "same" }] }, { op: "del", runs: [{ text: "old" }] },
      { op: "add", runs: [{ text: "n" }, { token: "kw", text: "ew" }] }, { op: evil, runs: [{ text: "odd" }] }] },
    { type: "code", lines: [[{ token: "hc-btn", text: "a" }, { token: "str", text: "b" }], [{ text: "c" }]] }
  ] });
  check("diff", root.all((n) => n.has("hc-diff-line")).map((n) => [n.tagName, n.textContent]),
    [["div", "same"], ["del", "old"], ["ins", "new"], ["div", "odd"]]);
  check("tokens", root.all((n) => n.tagName === "span" && /tk-/.test(n.className)).map((n) => n.className), ["tk-kw", "tk-str"]);
  const runs = JSON.parse(CODE_JSON);
  const inCode = render({ title: "C", state: "active", children: [
    { type: "code", lines: [Object.keys(runs).map((token) => ({ token, text: token }))] }
  ] });
  check("every token", inCode.all((n) => /^tk-/.test(n.className)).map((n) => n.className), Object.keys(runs).map((t) => "tk-" + t));
  check("code", root.all((n) => n.tagName === "pre").map((n) => n.textContent), ["ab\nc"]);
  for (const [name, fixture] of Object.entries(fixtures)) {
    for (const n of render(fixture.view).all(() => true)) {
      const styles = Object.values(n.style.values);
      if (n.attributes.style !== undefined || styles.some((v) => !/^[0-9.e-]+$/.test(v))) {
        wrong.push(`${name}: a style from the card on ${n.className}`);
      }
    }
  }

  // A count that a card begins with stands beside its title.
  root = render(fixtures["expand/hue_rooms"].view);
  const countAt = root.all((n) => n.has("hc-count"))[0].parentNode;
  check("a count of the card", [countAt.has("hc-card-header"), counts(root).length], [true, 1]);

  // Changes on a card go along with the next message, once, and never without saying so.
  page.replaceChildren();
  const plan1 = plans(11);
  const names = (n) => plan.children.flatMap(function find(c) { return c.name === n ? [c.title] : (c.children || []).flatMap(find); })[0];
  const [first0, second0] = ["task.0", "task.1"].map((n) => names(n));
  const was = fixtures["expand/day_plan"].values;
  const mark = (on) => (on ? "\u2713 " : "\u2717 ");
  let text = "";
  let isMessage = true;
  let resized = 0;
  const room = page.appendChild(document.createElement("div"));
  const chip2 = cards.changesChip({ text: () => text, wanted: () => isMessage, resized: () => { resized += 1; } });
  const face = () => (chip2.root.hidden ? null : [chip2.root.childNodes[0].textContent, chip2.root.childNodes[2].textContent]);
  const lay = (list) => {
    window.HCWidgets.mountTurnWidgets(null, room, list, null, "20");
    cards.syncGroups();
    root = inPage()[inPage().length - 1];
  };
  const line0 = mark(!was["task.0"]) + first0;
  const line1 = mark(!was["task.1"]) + second0;
  const many = (n) => words.changesChipMany.replace("{n}", n);
  lay([plan1]);
  chip2.sync();
  check("no change, no chip", [face(), chip2.take()], [null, ""]);
  use(root, "task.0", !was["task.0"]);
  check("one change", face(), [words.changesChipOne, line0]);
  use(root, "task.1", !was["task.1"]);
  check("two changes", [face(), resized], [[many(2), line0 + "\n" + line1], 2]);
  const redrawn = JSON.parse(JSON.stringify(plan1));
  redrawn.view.subtitle = "Later";
  lay([redrawn]);
  check("after a new render", face(), [many(2), line0 + "\n" + line1]);
  text = "Fine\n\n" + line0;
  chip2.sync();
  check("what stands in the text is not said twice", face(), [words.changesChipOne, line1]);
  isMessage = false;
  chip2.sync();
  check("an answer is no message", [face(), chip2.take()], [null, ""]);
  isMessage = true;
  chip2.sync();
  check("goes along", chip2.take(), words.changes + "\n" + line1);
  text = "";
  chip2.sync();
  check("said once", [face(), chip2.take()], [null, ""]);
  use(root, "task.0", was["task.0"]);
  check("changed back after it was said", face(), [words.changesChipOne, mark(was["task.0"]) + first0]);
  chip2.root.childNodes[1].fire("click");
  check("left out", [face(), shown(root)["task.0"], chip2.take()], [null, was["task.0"], ""]);
  use(root, "task.0", !was["task.0"]);
  use(root, "task.0", was["task.0"]);
  check("changed again", face(), [words.changesChipOne, mark(was["task.0"]) + first0]);

  // "Adjust in chat" puts the lines into the text. Whoever empties it has the chip again.
  cards.host.compose = (lines) => { text = lines; chip2.sync(); };
  lay([plans(12)]);
  use(root, "task.0", !was["task.0"]);
  control(root, "iterate").fire("click");
  check("in the text already", [text, face()], [words.changes + "\n" + line0, null]);
  text = "";
  chip2.sync();
  check("emptied", face(), [words.changesChipOne, line0]);
  text = words.changes + "\n" + line0 + " but not before noon";
  chip2.sync();
  check("written on", [face(), chip2.take()], [null, ""]);
  text = "";
  chip2.sync();
  check("sent with the text", face(), null);
  everything();

  // It goes with the card, whether that is replaced by a newer one, done or gone.
  const older = plans(13);
  lay([older]);
  use(root, "task.1", !was["task.1"]);
  check("before", face(), [words.changesChipOne, line1]);
  lay([older, plans(14)]);
  check("superseded", face(), null);
  lay([plans(15)]);
  use(root, "task.1", !was["task.1"]);
  cards.replace(20, Object.assign({}, plans(15), { view: Object.assign({}, plan, { state: "done" }) }));
  check("done", face(), null);
  lay([plans(16)]);
  use(root, "task.1", !was["task.1"]);
  lay([]);
  check("gone", face(), null);

  // What a confirmation has carried out goes along with no message.
  lay([Object.assign({}, tasks, { id: "t3" })]);
  use(root, "hunk.1", true);
  check("before it", face(), [words.changesChipOne, "\u2713 New phone"]);
  control(root, "go").fire("click");
  check("after it", face(), null);

  // A newer card without inputs does not hide the changes, and what has an action is no change.
  lay([plans(17), { id: "t", kind: "card", title: "T", view: { title: "T", state: "active", children: [] } }]);
  use(inPage()[0], "task.1", !was["task.1"]);
  check("not the last card", face(), [words.changesChipOne, line1]);
  const trip2 = { id: "trip2", kind: "card", title: "Trip", view: every };
  lay([plans(17), trip2]);
  use(root, "seat", "aisle");
  check("the newest first", face(), [words.changesChipOne, said(every, { seat: "aisle" })[0]]);
  chip2.take();
  chip2.sync();
  check("still to be said", face(), [words.changesChipOne, line1]);
  lay([Object.assign({}, tasks, { id: "t2" })]);
  use(root, "level", 45);
  use(root, "add", "Stamps");
  check("has an action", face(), null);
  page.replaceChildren();
  chip2.sync();

  // What follows each other is one group, whatever stands around it in the tree.
  const item = (title, more) => Object.assign({ type: "item", title }, more);
  const button = (name, more) =>
    Object.assign({ type: "button", name, label: name, action: { type: "prompt", text: name } }, more);
  const badge = (text) => ({ type: "badge", text });
  const drawn = (children, more) => render(Object.assign({ title: "G", state: "active", children }, more));
  const groups = (root) => root.all((n) => n.has("hc-card-body"))[0].childNodes
    .map((n) => [n.className.split(" ")[0], n.childNodes.length]);
  const slide = { type: "slider", name: "s", label: "S", min: 0, max: 4, step: 1, value: 2 };
  check("groups", groups(drawn([
    item("a"), { type: "toggle", name: "t", label: "T" }, slide, { type: "disclosure", title: "D", children: [] },
    { type: "list", children: [item("b"), item("c")] }, item("d"), item("e", { tone: "accent" }), item("f"),
    badge("x"), badge("y"), { type: "row", children: [badge("z"), button("p"), button("q")] }, button("r")
  ])), [["hc-rows", 4], ["hc-rows", 2], ["hc-rows", 1], ["hc-rows", 1], ["hc-rows", 1], ["hc-facts", 2],
    ["hc-facts", 1], ["hc-buttons", 2], ["hc-buttons", 1]]);
  root = drawn([item("a", { tone: "accent" }), { type: "list", children: [item("b", { tone: "accent" })] }]);
  check("one stands out", root.all((n) => n.has("hc-lit")).map((n) => n.tagName), ["div"]);
  check("where it can stand", drawn([slide]).all((n) => n.has("hc-mark")).map((n) => [n.has("hc-mark-on"), n.hidden]),
    [[true, false], [true, false], [false, true], [false, false]]);

  // In a row: badges below its words, its buttons side by side, and short points in place of rows.
  root = drawn([item("a", { subtitle: "s", meta: "m", children: [
    badge("x"), { type: "row", children: [badge("y")] }, item("p", { meta: "n" }), button("one"), button("two")
  ] })]);
  check("in a row", ["hc-item-facts", "hc-more"].map((c) => root.all((n) => n.has(c))[0].childNodes.length), [2, 2]);
  check("a point", root.all((n) => n.has("hc-point")).map((n) => n.textContent), ["pn"]);
  const looks = (root) => root.all((n) => n.has("hc-btn")).map((n) => n.dataset.look);
  check("one button of a row", looks(root), ["tonal", "text"]);
  const url = { type: "url", url: "https://example.com/" };
  root = drawn([button("a", { action: url, icon: "link" }), button("b", { tone: "accent", icon: "check" }), button("c", { tone: "accent" })]);
  check("one main button", looks(root), ["text", "filled", "tonal"]);
  check("a link is only words", root.all((n) => n.has("hc-btn")).map((n) => n.all((m) => m.tagName === "svg").length), [0, 1, 0]);

  // One of a few is a line of buttons with a place to break it, one of many is a menu.
  const choice = (...labels) => ({ type: "choice", name: "c", label: "C", value: labels[0],
    children: labels.map((label) => ({ type: "option", value: label, label })) });
  const line = (root) => root.all((n) => n.has("hc-options-line"))[0].childNodes.map((n) => n.textContent);
  check("in the middle", line(drawn([choice("Reading", "Dinner", "Movie night", "Wind down")])),
    ["Reading", "Dinner", "", "Movie night", "Wind down"]);
  check("the fuller first", line(drawn([choice("a", "b", "c")])), ["a", "b", "", "c"]);
  check("only one", line(drawn([choice("a")])), ["a"]);
  calls = [];
  root = drawn([Object.assign(choice("a", "b", "c", "d", "e", "f"), { action: { type: "prompt", text: "go" } })]);
  use(root, "c", "e");
  check("a menu", [control(root, "c").tagName, root.all((n) => n.has("hc-menu-value"))[0].textContent, calls],
    ["select", "e", [["prompt", "go"]]]);

  // Keys on a closed menu go through its choices. What it does waits for the one that is meant.
  const says = (root) => root.all((n) => n.has("hc-menu-value"))[0].textContent;
  const letters = ["a", "b", "c", "d", "e", "f"];
  const goes = { action: { type: "prompt", text: "go" } };
  const menuOf = (extra) => {
    calls = [];
    page.replaceChildren();
    const card = page.appendChild(drawn([Object.assign(choice(...letters), extra)]));
    return [card, control(card, "c")];
  };
  const step = (menu, key, value) => {
    menu.fire("keydown", { key });
    menu.value = value;
    menu.fire("change");
  };
  for (const [how, end] of [["Enter", (menu) => menu.fire("keydown", { key: "Enter" })], ["leaving", (menu) => menu.fire("blur")]]) {
    const [card, menu] = menuOf(goes);
    step(menu, "ArrowDown", "b");
    step(menu, "ArrowDown", "c");
    check(`${how}: on the way`, [says(card), calls], ["c", []]);
    end(menu);
    end(menu);
    check(`${how}: once`, [says(card), calls], ["c", [["prompt", "go"]]]);
  }
  let [menuCard, menu] = menuOf(goes);
  step(menu, "ArrowDown", "b");
  step(menu, "ArrowUp", "a");
  menu.fire("blur");
  check("there and back", [says(menuCard), calls], ["a", []]);
  step(menu, "b", "b");
  menu.fire("keydown", { key: "Escape" });
  menu.fire("blur");
  check("given up", [says(menuCard), menu.value, calls], ["a", "a", []]);
  step(menu, "ArrowDown", "b");
  menu.fire("keydown", { key: " " });
  check("opened", [says(menuCard), menu.value, calls], ["a", "a", []]);
  menu.value = "d";
  menu.fire("change");
  check("chosen in the open menu", [says(menuCard), calls], ["d", [["prompt", "go"]]]);

  [menuCard, menu] = menuOf(goes);
  step(menu, "ArrowDown", "b");
  const focused = document.activeElement;
  document.activeElement = menu;
  menu.fire("blur");
  check("another window in front", [says(menuCard), calls], ["b", []]);
  document.activeElement = focused;
  menu.fire("blur");
  check("and left later", [says(menuCard), calls], ["b", [["prompt", "go"]]]);

  // What cannot be sent is not shown: a menu can still be open, or a choice wait, when its row is locked.
  const chosenLate = (menu, value) => {
    menu.value = value;
    for (const handler of menu.listeners.change) handler({ type: "change" });
  };
  [menuCard, menu] = menuOf(goes);
  menu.fire("pointerdown");
  cards.setBusy(true);
  chosenLate(menu, "d");
  check("locked while open", [says(menuCard), menu.value, calls], ["a", "a", []]);
  cards.setBusy(false);
  step(menu, "ArrowDown", "b");
  cards.setBusy(true);
  check("locked while waiting", [says(menuCard), menu.value], ["a", "a"]);
  cards.setBusy(false);
  menu.fire("blur");
  check("nothing left to do", [says(menuCard), calls], ["a", []]);
  [menuCard, menu] = menuOf({});
  step(menu, "ArrowDown", "b");
  check("no action, no waiting", says(menuCard), "b");
  menu.disabled = true;
  chosenLate(menu, "d");
  check("locked without an action", [says(menuCard), menu.value], ["b", "b"]);

  // A document shows what is chosen.
  const marked = cards.staticCopy(menuCard).all((n) => n.tagName === "option" && n.getAttribute("selected") !== null);
  check("in a document", marked.map((n) => n.textContent), ["b"]);
  page.replaceChildren();

  // Never one tile alone in the last line, if that can be helped.
  const tiles = (count) => {
    const style = drawn([{ type: "grid", children: Array.from({ length: count }, () => item("a")) }])
      .all((n) => n.has("hc-cells"))[0].style.values;
    return [style["--most"], style["--fewer"]].join();
  };
  check("tiles", [1, 2, 3, 4, 5, 6, 7, 8, 9].map(tiles), ["1,1", "2,2", "3,3", "4,2", "3,3", "4,3", "4,4", "4,3", "3,3"]);

  // What a card with a cover shows is all that Rust says it does, each once.
  const degree = (value) => `${value}\u00b0`.replace("-", "\u2212");
  const numbers = (cover) => (cover.figures || []).map((f) => f.label + f.value + (f.unit ? "\u00a0" + f.unit : ""));
  const inHead = (root) => {
    const says = root.all((n) => n.has("hc-cover-words"))[0];
    return [
      says.all((n) => (/^(p|h3)$/.test(n.tagName) && !n.has("hc-spoken")) || n.has("hc-cover-figure")).map((n) => n.textContent),
      root.all((n) => n.tagName === "dl")[0].childNodes.map((n) => n.textContent)
    ];
  };
  const ofCover = (cover) => [
    [cover.over, cover.over_note, cover.figure, cover.title, cover.note].filter((text) => text !== undefined), numbers(cover)
  ];
  const picture = (root) => {
    const top = root.all((n) => n.has("hc-cover-top"))[0];
    return [top.dataset.picture, ...top.all((n) => n.tagName === "img").map((n) => n.src)];
  };
  const rowsOf = (root, name) => root.all((n) => n.has(name)).map((line) => line.childNodes.map((n) => n.textContent));
  const picks = (root) => root.all((n) => n.has("hc-pick"));
  const chosen = (root) => picks(root).flatMap((n, i) => (n.dataset.chosen === undefined ? [] : [i]));
  const designed = Object.entries(fixtures).filter(([, fixture]) => ((fixture.view.children || [])[0] || {}).type === "cover");
  check("covers", designed.length >= 12, true);
  for (const [name, { view }] of designed) {
    root = render(view);
    const [cover] = view.children;
    check(`${name}: the head`, inHead(root), ofCover(cover));
    check(`${name}: no other title`, [root.all((n) => n.has("hc-card-title")).length, root.attributes["aria-label"]], [0, view.title]);
    const [course] = view.children.filter((n) => n.type === "course");
    if (!course) continue;
    const temps = root.all((n) => n.has("hc-course-temps"))[0].childNodes.filter((n) => n.has("hc-column"));
    course.points.forEach(function (point, i) {
      const wanted = [point.high, point.low].filter((v) => v !== undefined).map(degree);
      check(`${name}: degrees ${i}`, temps[i].childNodes.map((n) => n.textContent).filter(Boolean), wanted.length ? wanted : ["\u2013"]);
      const said = picks(root)[i].textContent;
      for (const text of [point.label, ...wanted, point.amount_text, point.extra]) {
        if (text !== undefined) check(`${name}: point ${i} says ${text}`, said.includes(text), true);
      }
    });
    const rows = ["amount_text", "extra"].filter((key) => course.points.some((point) => point[key] !== undefined))
      .map((key) => course.points.map((point) => (point[key] === undefined ? "\u2013" : point[key])));
    check(`${name}: rows`, rowsOf(root, "hc-course-values").slice(0, rows.length), rows);
    course.points.forEach(function (point, i) {
      if (!point.cover) return;
      picks(root)[i].fire("click");
      check(`${name}: chosen ${i}`, [inHead(root), chosen(root)[0]], [ofCover(point.cover), i]);
    });
  }

  // Only what is known has a picture. Until a photo is there, and when it never comes, its scene is.
  const headed = (cover, more) => render({ title: "T", state: "active", children: [Object.assign({ type: "cover" }, cover), ...(more || [])] });
  check("a scene", picture(headed({ scene: "rain" })), ["scene", "scenes/rain.webp"]);
  check("no picture", [{}, { scene: "none" }, { scene: "../viewer" }, { url: "http://example.org/a.jpg" }].map((c) => picture(headed(c))),
    [["none"], ["none"], ["none"], ["none"]]);
  root = headed({ scene: "dusk", url: "https://example.org/a.jpg", alt: "A" });
  const pictures = (root) => root.all((n) => n.tagName === "img");
  const seen = (root) => [
    root.all((n) => n.has("hc-cover-top"))[0].dataset.picture,
    ...pictures(root).filter((n) => n.dataset.waits === undefined).map((n) => n.src)
  ];
  const letAllGo = () => { while (later.length) later.shift()(); };
  check("a photo on its way", seen(root), ["photo", "scenes/dusk.webp"]);
  cards.openAgain();
  pictures(root)[1].fire("error");
  check("a photo that is gone", picture(root), ["scene", "scenes/dusk.webp"]);
  pictures(root)[0].fire("error");
  check("and its scene too", picture(root), ["none"]);
  check("asked for once", picture(headed({ scene: "dusk", url: "https://example.org/a.jpg", alt: "A" })), ["none"]);
  cards.openAgain();
  root = headed({ scene: "dusk", url: "https://example.org/a.jpg", alt: "A" });
  const [standIn, photo] = pictures(root);
  photo.fire("load");
  letAllGo();
  check("a photo that is there", picture(root), ["photo", "https://example.org/a.jpg"]);
  standIn.fire("load");
  letAllGo();
  check("a scene that comes later", seen(root), ["photo", "https://example.org/a.jpg"]);
  // A photo of the vault is asked for by the card, and only where the page can.
  const vaulted = () => cards.render({ id: "soup", kind: "recipe", title: "T", rev: "9f2c",
    view: { title: "T", state: "active", children: [{ type: "cover", scene: "dusk", stored: true, alt: "Soup" }] } }, { turnId: "7" });
  const drawStored = vaulted();
  check("a photo that the page cannot get", picture(drawStored), ["scene", "scenes/dusk.webp"]);
  const askedFor = [];
  cards.host.storedUrl = (card) => { askedFor.push(card); return "hc://local/card?turn=7"; };
  let ofVault = vaulted();
  check("whose photo is asked for", [askedFor[0].turnId, askedFor[0].widgetId, askedFor[0].rev], ["7", "soup", "9f2c"]);
  pictures(ofVault)[1].fire("load");
  letAllGo();
  check("a photo of the vault", [picture(ofVault), pictures(ofVault)[0].alt], [["photo", "hc://local/card?turn=7"], "Soup"]);
  check("which no document has", pictures(cards.staticCopy(ofVault)).length, 0);
  ofVault = vaulted();
  pictures(ofVault).find((n) => n.dataset.stored !== undefined).fire("error");
  check("a photo that the vault has no more", picture(ofVault), ["scene", "scenes/dusk.webp"]);
  cards.openAgain();
  // Its room is there before it is, and if none comes the card is one without a picture.
  const plain = () => cards.render({ id: "stew", kind: "recipe", title: "T", rev: "9f2c",
    view: { title: "T", state: "active", children: [{ type: "cover", stored: true, title: "Soup" }] } }, { turnId: "7" });
  ofVault = plain();
  check("a photo of the vault on its way", [seen(ofVault), pictures(ofVault).length], [["photo"], 1]);
  pictures(ofVault)[0].fire("error");
  check("and none that comes", [picture(ofVault), pictures(ofVault).length], [["none"], 0]);
  check("also when the card is drawn again", seen(plain()), ["none"]);
  const { view } = askedFor[askedFor.length - 1];
  cards.openAgain();
  ofVault = plain();
  check("which is asked for again when the conversation is opened again, without room", [seen(ofVault), pictures(ofVault).length, askedFor[askedFor.length - 1].view - view], [["none"], 1, 1]);
  // Whoever has scrolled into the card reads on where they were.
  const head = ofVault.all((n) => n.has("hc-cover"))[0];
  const size = () => (picture(ofVault)[0] === "photo" ? 400 : 100);
  document.documentElement.appendChild(ofVault);
  head.getBoundingClientRect = () => ({ top: -20, bottom: size() - 20, height: size() });
  const { scrollY, scrollTo } = window;
  let wentTo = null;
  window.scrollY = 50;
  window.scrollTo = ({ top }) => { wentTo = top; };
  document.documentElement.scrollHeight = 5000;
  const [slow] = pictures(ofVault);
  slow.fire("load");
  letAllGo();
  check("one that comes after all, above what is read", [picture(ofVault)[0], wentTo], ["photo", 350]);
  wentTo = null;
  window.scrollY = 350;
  const inTime = plain();
  document.documentElement.appendChild(inTime);
  check("the next time it has its room", seen(inTime), ["photo"]);
  pictures(inTime)[0].fire("load");
  letAllGo();
  check("and moves nothing", [picture(inTime)[0], wentTo], ["photo", null]);
  inTime.remove();
  slow.fire("error");
  check("and one that goes above what is read", [picture(ofVault)[0], wentTo], ["none", 50]);
  Object.assign(window, { scrollY, scrollTo });
  delete document.documentElement.scrollHeight;
  ofVault.remove();
  cards.host.storedUrl = () => null;
  // A copy of a node has no `src` here.
  const inDocument = (root) => { const copy = cards.staticCopy(root); return [picture(copy).length, ...seen(copy)].slice(0, 2); };
  check("a photo in a document", inDocument(root), [2, "photo"]);
  check("one on its way", inDocument(headed({ scene: "dusk", url: "https://example.org/c.jpg", alt: "C" })), [2, "photo"]);
  root = headed({ url: "https://example.org/b.jpg", alt: "B" });
  check("a photo without a scene", seen(root), ["photo"]);
  pictures(root)[0].fire("load");
  check("and when it is there", seen(root), ["photo", "https://example.org/b.jpg"]);
  root = cards.staticCopy(headed({ scene: "rain", title: "Rain" }));
  check("in a document without the scenes", [picture(root), inHead(root)[0], root.all((n) => n.has("hc-cover-light"))[0].childNodes.length], [["none"], ["Rain"], 0]);

  // A point takes the place of the head, and the same point or the current one gives it back. Nobody is told.
  const week = fixtures["expand/weather_rain_week"].view;
  const covers = week.children.find((n) => n.type === "course").points.map((point) => point.cover);
  calls = [];
  root = render(week, { turnId: "week" });
  const at = () => [chosen(root), inHead(root)[0][1]];
  const home = [[0], week.children[0].over_note];
  check("the current point", at(), home);
  picks(root)[2].fire("click");
  check("another", at(), [[2], covers[2].over_note]);
  root = render(week, { turnId: "week" });
  check("drawn again", at(), [[2], covers[2].over_note]);
  picks(root)[2].fire("click");
  check("the same again", at(), home);
  picks(root)[4].fire("click");
  picks(root)[0].fire("click");
  check("back to the current one", at(), home);
  picks(root)[4].fire("click");
  const later2 = JSON.parse(JSON.stringify(week));
  later2.children.find((n) => n.type === "course").points[4].extra = "99";
  root = render(later2, { turnId: "week" });
  check("a point that says something else", at(), home);
  check("nobody is told", [calls, root.hcUntold()], [[], []]);
  const turnBox = page.appendChild(document.createElement("div"));
  const draw = (view) => window.HCWidgets.mountTurnWidgets(turnBox, turnBox, [{ id: "week", kind: "card", title: "Week", view }], null, "31");
  draw(week);
  const inBox = () => turnBox.all((n) => n.has("hc-card")).pop();
  const stops = () => [picks(inBox()).indexOf(document.activeElement), picks(inBox()).map((n) => n.tabIndex).slice(0, 3)];
  root = inBox();
  picks(root)[0].focus();
  picks(root)[0].fire("keydown", { key: "ArrowRight" });
  check("an arrow goes on", stops(), [1, [-1, 0, -1]]);
  draw(later2);
  check("drawn again, a point keeps the focus", [inBox() === root, stops()], [false, [1, [-1, 0, -1]]]);
  turnBox.remove();

  // From point to point as fast as one likes, there is one picture and its light, and it is the last one's.
  const lights = (root) => root.all((n) => n.tagName === "canvas");
  const made = document.createElement;
  document.createElement = function (tag) {
    const node = made(tag);
    if (tag === "canvas") node.getContext = () => ({ drawImage() {}, fillRect() {} });
    return node;
  };
  const storm = fixtures["expand/weather_storm_day"].view;
  const hours = storm.children.find((n) => n.type === "course").points;
  root = render(storm, { turnId: "storm" });
  pictures(root)[0].fire("load");
  check("one light for each theme", lights(root).length, 2);
  const all = new Set(pictures(root));
  for (let i = 0; i < 60; i++) {
    picks(root)[1 + (i * 5) % (hours.length - 1)].fire("click");
    pictures(root).forEach((img) => all.add(img));
    if (pictures(root).length > 2) check("one is seen and one is on its way", pictures(root).length, 2);
    if (i % 7 === 0) letAllGo();
  }
  for (const img of all) img.fire("load");
  letAllGo();
  const last = chosen(root)[0];
  const { scene } = last ? hours[last].cover : storm.children[0];
  check("after many", [seen(root), pictures(root).length, lights(root).length],
    scene ? [["scene", `scenes/${scene}.webp`], 1, 2] : [["none"], 0, 0]);
  check("a point without a picture keeps the room", (function () {
    const bare = JSON.parse(JSON.stringify(storm));
    delete bare.children.find((n) => n.type === "course").points[2].cover.scene;
    root = render(bare);
    picks(root)[2].fire("click");
    return [seen(root), root.all((n) => n.has("hc-cover-top"))[0].dataset.many];
  })(), [["none"], ""]);
  // One that was on its way out is wanted back before it is gone.
  root = render(week, { turnId: "back" });
  pictures(root)[0].fire("load");
  picks(root)[3].fire("click");
  pictures(root).pop().fire("load");
  picks(root)[3].fire("click");
  pictures(root).pop().fire("load");
  letAllGo();
  check("back at once", [seen(root), lights(root).length], [["scene", "scenes/rain.webp"], 2]);

  // What the cache has is there with its light, and nothing comes softly. The rest comes softly.
  const still = (root) => lights(root).map((n) => n.dataset.still !== undefined);
  check("from the network", still(root), [false, false]);
  const withCanvas = document.createElement;
  document.createElement = (tag) => Object.assign(withCanvas(tag), tag === "img" ? { complete: true, naturalWidth: 9 } : {});
  root = render(week, { turnId: "cache" });
  check("from the cache", [seen(root), still(root)], [["scene", "scenes/rain.webp"], [true, true]]);
  pictures(root)[0].fire("load");
  check("and not twice", lights(root).length, 2);
  root = headed({ scene: "dusk", url: "https://example.org/a.jpg", alt: "A" });
  check("a photo from the cache", [picture(root), still(root)], [["photo", "https://example.org/a.jpg"], [true, true]]);
  document.createElement = made;

  // The hours in the fold are about the same head as the days.
  const porto = fixtures["expand/weather_days_and_hours"].view;
  root = render(porto);
  picks(root)[1].fire("click");
  picks(root)[4].fire("click");
  check("one for both", [chosen(root), inHead(root)[0][1]], [[4], "Friday, 15:00"]);
  picks(root)[0].fire("click");
  check("and back for both", [chosen(root), inHead(root)[0][1]], [[0], porto.children[0].over_note]);

  // What is not known is a gap in the line and in the band, and never a 0.
  const course = (points, more) => headed({}, [Object.assign({ type: "course", points }, more)]);
  root = course([{ label: "a", high: 0, amount: 0 }, { label: "b", high: 2, amount: 500 }, { label: "c" }, { label: "d", high: 3, amount: 1000 }, { label: "e", high: 5 }]);
  const paths = (name) => root.all((n) => n.has(name) || n.attributes.class === name)[0].childNodes.map((n) => n.attributes.d);
  const ends = (d) => { const all = d.match(/-?[0-9.]+/g).map(Number); return [all[0], all[all.length - 2]]; };
  check("the line", paths("hc-course-line").map(ends), [[0.5, 1.5], [3.5, 4.5]]);
  check("the band", paths("hc-course-band").filter((d) => !d.endsWith("Z")).map(ends), [[0, 2], [3, 4]]);
  check("nothing to choose", picks(root).map((n) => n.tagName), ["span", "span", "span", "span", "span"]);
  // Highs in one line and lows in one, and between them the part that a day has of what the course spans.
  root = course([{ label: "a", low: 0, high: 10 }, { label: "b", low: 5, high: 5 }, { label: "c", high: 10 }, { label: "d", low: 0 }, { label: "e" }]);
  const daysOf = (root) => root.all((n) => n.has("hc-course-temps"))[0].childNodes.map((cell) => cell.childNodes
    .map((n) => [n.textContent, n.style.values["--y"], n.style.values["--h"]].filter((v) => v !== undefined && v !== "").join(" ")));
  check("days", daysOf(root), [
    ["10\u00b0 0", "21 64", "21 64", "0\u00b0 88"], ["5\u00b0 0", "21 64", "49 8", "5\u00b0 88"],
    ["10\u00b0 0", "21 64", "21 8"], ["21 64", "77 8", "0\u00b0 88"], ["\u2013"]
  ]);
  check("little change looks like little", daysOf(course([{ label: "a", low: 3, high: 4 }, { label: "b", low: 3, high: 3 }]))
    .map((cell) => cell[2]), ["43.4 19.2", "54.6 8"]);

  // A calm course is only numbers: no level line that looks like a slider, and no bars that are all alike.
  const marksOf = (root) => ["hc-dot", "hc-course-line", "hc-bar", "hc-course-band"]
    .filter((name) => root.all((n) => n.has(name) || n.attributes.class === name).length > 0);
  const hoursOf = (highs, amounts) => course(highs.map((high, i) => ({ label: String(i), high, amount: amounts[i], amount_text: "r" + i })));
  root = hoursOf([7, 7, 8], [75, 249, 30]);
  check("a calm evening", [marksOf(root), daysOf(root), rowsOf(root, "hc-course-values")],
    [[], [["7\u00b0 0"], ["7\u00b0 0"], ["8\u00b0 0"]], [["r0", "r1", "r2"]]]);
  check("one hour", marksOf(hoursOf([7], [75])), []);
  check("two degrees", marksOf(hoursOf([7, 8, 9], [75, 249, 30])), ["hc-dot", "hc-course-line"]);
  check("a millimeter in an hour", marksOf(hoursOf([7, 7, 7], [75, 250, 30])), ["hc-course-band"]);
  check("dry", marksOf(hoursOf([7, 7, 7], [0, 0, 0])), ["hc-course-band"]);
  const dayOf = (amount) => marksOf(course([{ label: "a", low: 7, high: 7, amount }, { label: "b", low: 7, high: 7, amount: 0 }]));
  check("a millimeter in a day", [dayOf(99), dayOf(100), dayOf(0)], [[], ["hc-bar"], ["hc-bar"]]);
  const perOf = (per, amount) => marksOf(course([{ label: "a", high: 7, amount }, { label: "b", high: 7, amount: 0 }], { per }));
  check("days with one number each", [perOf("day", 100), perOf("hour", 100), perOf("hour", 250), perOf("year", 250)],
    [["hc-bar"], [], ["hc-course-band"], ["hc-course-band"]]);

  // No figure is alone in a line: three in one or none, five are three and two.
  const figuresOf = (...labels) => {
    const list = headed({ figures: labels.map((label) => ({ label, value: "1" })) }).all((n) => n.tagName === "dl")[0];
    const [most, two] = ["--most", "--need-of-two"].map((name) => Number(list.style.values[name]));
    return [most, two < 9999, new Set(list.childNodes.map((n, i) => (i % most) + ":" + n.style.values["--own"])).size === most];
  };
  check("figures in lines", [["a"], ["a", "bb"], ["a", "bb", "cccc"], ["a", "bb", "c", "d"], ["a", "bb", "c", "dddd", "e"], ["a", "b", "c", "d", "e", "f"], ["a", "b", "c", "d", "e", "f", "g"]]
    .map((labels) => figuresOf(...labels)),
  [[1, false, true], [2, false, true], [3, false, true], [4, true, true], [3, false, true], [3, true, true], [4, false, true]]);

  // What the head could say is not in the text of the page, and a document does not have it.
  const uneven = JSON.parse(JSON.stringify(fixtures["expand/weather_rain_week"].view));
  uneven.children[0].figures = [];
  root = render(uneven);
  const unseen = (root) => root.all((n) => n.has("hc-unseen"));
  check("room for the others", [unseen(root).length > 2, unseen(root).map((n) => n.textContent).join("")], [true, ""]);
  check("not in a document", unseen(cards.staticCopy(root)).length, 0);
  check("no room without a choice", unseen(render(fixtures["expand/recipe_bread"].view)).length, 0);
  // Which columns have words where only each second has room: always the marked one, and the same ones whichever
  // of these is pressed. The point that belongs to a column goes with it, so that no empty place can be pressed.
  const hour = (i) => ({ label: String(6 + i), high: 7, cover: { title: "At " + i } });
  root = course(Array.from({ length: 18 }, (_, i) => hour(i)), { current: 3 });
  const everyOf = (n) => Number(n.style.values["--every"]);
  const shownIn = (name) => root.all((n) => n.has(name))[0].childNodes.filter((n) => n.style.values["--every"])
    .flatMap((n, i) => (everyOf(n) > 1 ? [i] : []));
  const seconds = [1, 3, 5, 7, 9, 11, 13, 15, 17];
  check("each second hour", ["hc-course-labels", "hc-course-temps", "hc-points"].map(shownIn), [seconds, seconds, seconds]);
  picks(root)[9].fire("click");
  check("after another", [chosen(root), shownIn("hc-course-labels"), shownIn("hc-points")], [[9], seconds, seconds]);
  check("the marked one has words on the smallest card", everyOf(root.all((n) => n.has("hc-points"))[0].childNodes[9]), 99);

  root = course([{ label: "a", extra: "1" }, { label: "b", sky: "a new one" }], { extra_label: "E" });
  check("rows without a value", ["hc-course-temps", "hc-course-skies", "hc-course-bars"].map((c) => rowsOf(root, c).length), [0, 0, 0]);
  check("no course", texts(headed({ title: "T" }, [{ type: "course", points: [], children: [{ type: "text", text: "old" }] }])).pop(), "old");
  const every13 = Object.keys({ sun: 1, partly: 1, cloud: 1, fog: 1, drizzle: 1, rain: 1, downpour: 1, sleet: 1, snow: 1, thunder: 1, wind: 1, night: 1, partly_night: 1 });
  root = course(every13.map((sky) => ({ label: sky, sky })));
  check("every sky", rowsOf(root, "hc-course-skies")[0].length, 13);
  check("each is drawn", root.all((n) => n.attributes.class === "hc-sky").map((n) => n.childNodes.length > 1), every13.map(() => true));

  // A stepper picks from what there is, and its number is a change like any other.
  const bread = fixtures["expand/recipe_bread"].view;
  const flour = (root) => root.all((n) => n.has("hc-item-portion")).map((n) => n.textContent);
  const flat = (nodes) => nodes.flatMap((n) => [n, ...flat(n.children || [])]);
  const parts = flat(bread.children).filter((n) => n.portion).map((n) => n.portion);
  const wantedAt = (at) => parts.map(({ of, amounts, units }) => {
    const i = of ? at : 0;
    return amounts[i] + (units && units[i] ? "\u00a0" + units[i] : "");
  });
  const [loaves] = flat(bread.children).filter((n) => n.type === "stepper");
  root = render(bread, { turnId: "bread" });
  const steps = () => root.all((n) => n.has("hc-step-btn"));
  const loavesNow = () => root.all((n) => n.has("hc-stepper-value"))[0].textContent;
  check("as it is", [flour(root), loavesNow(), steps().map((n) => n.disabled)], [wantedAt(0), loaves.texts[0], [true, false]]);
  steps()[1].fire("click");
  steps()[1].fire("click");
  check("three", [flour(root), loavesNow(), steps().map((n) => n.disabled)], [wantedAt(2), loaves.texts[2], [false, false]]);
  check("a change", root.hcUntold().map((change) => change.line), [`${loaves.label}: ${loaves.texts[2]}`]);
  use(root, "servings", 12);
  check("with the keys", [flour(root), loavesNow(), steps().map((n) => n.disabled)], [wantedAt(11), loaves.texts[11], [false, true]]);
  check("drawn again", flour(render(bread, { turnId: "bread" })), wantedAt(11));
  check("no meta beside a portion", root.all((n) => n.has("hc-portions")).flatMap((n) => n.all((m) => m.has("hc-item-meta"))).length, 0);
  check("steps", root.all((n) => n.has("hc-step-number")).map((n) => n.textContent), ["1", "2", "3", "4", "5", "6", "7", "8", "9"]);
  const doneBread = Object.assign({}, bread, { state: "done" });
  check("done", [render(doneBread).all((n) => n.has("hc-step-btn")).length, shown(render(doneBread)).servings], [0, loaves.texts[0]]);
  check("an older stepper", texts(headed({}, [{ type: "stepper", name: "s", label: "S", value: 1, min: 1, max: 3, texts: ["1"], children: [{ type: "text", text: "old" }] }])).pop(), "old");

  // The way of a branch is drawn as far as it has come: up to the first stop that holds it up.
  const tracked = (track, more) => headed(Object.assign({ title: "T", track }, more));
  const wayOf = (root) => root.all((n) => n.has("hc-way"))[0];
  const kindsOf = (root) => wayOf(root).all((n) => n.attributes["data-kind"] && n.attributes["data-to"] !== "down")
    .map((n) => n.attributes["data-kind"][0]).join("");
  const stopsOf = (root) => wayOf(root).all((n) => n.has("hc-way-stop")).map((n) => n.dataset.state);
  const endOf = (root) => wayOf(root).all((n) => n.has("hc-way-end"))[0].childNodes[0].attributes["data-state"];
  const saysOfWay = (root) => wayOf(root).all((n) => n.has("hc-spoken")).map((n) => n.textContent);
  const stop = (label, state, value) => ({ label, state, value });
  const passed = [stop("Ticket", "plain", "In review"), stop("Checks", "done", "12 of 12")];
  root = tracked({ into: "release/2.1", state: "open", stops: [...passed, stop("Review", "bad", "1 of 2"), stop("Threads", "open")] });
  check("the stops", [stopsOf(root), endOf(root)], [["plain", "done", "bad", "open"], "open"]);
  check("held up", kindsOf(root), "ppppppaaaa");
  check("one sentence", saysOfWay(root), [`Ticket In review, Checks 12 of 12, ${JSON.parse(COPY_JSON).card.bad}: Review 1 of 2, Threads, release/2.1`]);
  check("what is drawn is not read", wayOf(root).childNodes[1].attributes["aria-hidden"], "true");
  check("nothing holds it", ["now", "done", "open", "bad"].map((state) => kindsOf(tracked({ state, stops: passed }))),
    ["pppppp", "pppppp", "ppppaa", "ppppaa"]);
  root = tracked({ state: "now", stops: [stop("Checks", "warn", "2 warnings"), stop("Review", "done")] });
  check("a warning is passed, and said", [stopsOf(root), kindsOf(root), saysOfWay(root)],
    [["warn", "done"], "pppppp", [`${JSON.parse(COPY_JSON).card.warn}: Checks 2 warnings, Review`]]);
  check("an end that only warns is none", endOf(tracked({ state: "warn", stops: passed })), "open");
  check("a draft", kindsOf(tracked({ state: "open", draft: true, stops: passed })), "ddddaa");
  check("no stops", [{}, { state: "done" }, { stops: "x" }].map((track) => kindsOf(tracked(track))), ["ppaa", "pppp", "ppaa"]);
  root = tracked({ into: 4, state: "queued", draft: "yes", stops: [null, 3, { label: "" }, { label: "A", state: "skipped", value: 1 }, stop("B", "done")] });
  check("words that are not known", [stopsOf(root), endOf(root), saysOfWay(root), kindsOf(root)], [["plain", "done"], "open", ["A, B"], "ppppaa"]);
  check("no track", [null, 1, "x", []].map((track) => Boolean(wayOf(tracked(track)))), [false, false, false, false]);
  check("instead of a picture", picture(tracked({}, { scene: "rain", url: "https://example.org/a.jpg" })), ["none"]);
  const needsOf = (stops) => Number(wayOf(tracked({ stops })).style.values["--needs"]);
  check("room for the words", [needsOf([]), needsOf([stop("Checks", "done")]), needsOf(passed) > 0,
    needsOf([...passed, ...passed]) > 2 * needsOf(passed), needsOf([stop("A name that has no room below any stop", "now"), ...passed])],
  [0, 0, true, true, 9999]);
  root = tracked({ into: "<b>main</b>", stops: [stop("<img src=x>", "done", "<i>1</i>")] }, { over: "<u>x</u>" });
  check("only text", [saysOfWay(root), root.all((n) => ["B", "I", "U", "IMG", "b", "i", "u", "img"].includes(n.tagName)).length],
    [["<img src=x> <i>1</i>, <b>main</b>"], 0]);
  check("the whole title", root.all((n) => n.has("hc-cover-where"))[0].title, "<u>x</u>");
  // It comes in once, and a copy for a document does not at all.
  const once = { title: "T", state: "active", children: [{ type: "cover", title: "T", track: { stops: passed } }] };
  const comes = (root) => wayOf(root).dataset.comes !== undefined;
  const realNow = Date.now;
  let clock = 1000;
  Date.now = () => clock;
  const sameTurn = { turnId: "a way" };
  root = render(once, sameTurn);
  check("it comes in", [comes(root), comes(cards.staticCopy(root))], [true, false]);
  clock += 200;
  root = render(once, sameTurn);
  check("and goes on", [comes(root), wayOf(root).childNodes[1].style.values["--at"]], [true, "-200"]);
  clock += 5000;
  check("but only once", comes(render(once, sameTurn)), false);
  Date.now = realNow;

  // The hours: where everything is, as shares of the width.
  const hoursIn = (hours, more) => headed(Object.assign({ figure: "10:30", hours }, more));
  const havingClass = (root, name) => root.all((n) => n.has(name));
  const shares = (node, ...names) => names.map((name) => Number(node.style.values["--" + name]));
  const spansOf = (root) => havingClass(root, "hc-hours-span");
  const span = (from, to, more) => Object.assign({ from, to }, more);
  root = hoursIn({ from: 600, to: 1200, now: 900, now_text: "15:00", ticks: [{ at: 600, text: "10" }, { at: 1200, text: "20" }, { at: 1300, text: "x" }], rows: [{ spans: [
    span(480, 720), span(720, 900, { lane: 1, lanes: 2, look: "clear", faint: true }), span(900, 1300, { look: "way" }), span(960, 1080, { look: "new", open: true }),
    span(0, 600), span(1200, 1260), span(700, 650), span(780, 840, { look: "free", title: "1 h" })
  ] }] });
  check("cut off at the edge", spansOf(root).map((n) => [...shares(n, "from", "to"), n.dataset.before !== undefined, n.dataset.after !== undefined]),
    [[0, 0.2, true, false], [0.2, 0.5, false, false], [0.5, 1, false, true], [0.6, 0.8, false, true]]);
  check("how they look", spansOf(root).map((n) => n.dataset.look), ["solid", "clear", "way", "solid"]);
  check("in its lane", shares(spansOf(root)[1], "lane", "lanes"), [1, 2]);
  check("over", spansOf(root).map((n) => n.dataset.faint !== undefined), [false, true, false, false]);
  const toldOf = (hours) => [havingClass(hoursIn(hours), "hc-hours-now").length, havingClass(hoursIn(hours), "hc-hours-tick").map((n) => n.textContent)];
  check("now is not in these hours", [599, 1201].map((now) => toldOf({ from: 600, to: 1200, now, now_text: "x", rows: [{ spans: [span(700, 800)] }] })), [[0, []], [0, []]]);
  root = hoursIn({ from: 0, to: 9, now: 3, rows: [{ label: "Mon" }, { label: "Tue", today: true }, { label: "Wed" }] });
  check("today", havingClass(root, "hc-hours-row").map((n) => [n.dataset.today !== undefined, havingClass(n, "hc-hours-now").length]), [[false, 0], [true, 1], [false, 0]]);
  root = hoursIn({ from: 600, to: 1200, now: 900, now_text: "15:00", ticks: [{ at: 600, text: "10" }, { at: 1200, text: "20" }], rows: [{ spans: [span(700, 800)] }] });
  check("now, and the hours", [shares(havingClass(root, "hc-hours-now")[0], "from"), havingClass(root, "hc-hours-tick").map((n) => n.textContent)], [[0.5], ["10", "20", "15:00"]]);
  check("for the eye only", [havingClass(root, "hc-hours-rows")[0], havingClass(root, "hc-hours-ticks")[0]].map((n) => n.attributes["aria-hidden"]), ["true", "true"]);
  const areaOf = (root) => havingClass(root, "hc-cover-top")[0].attributes["data-area"];
  check("on an area", [picture(root), areaOf(root), picture(hoursIn({ from: 0, to: 9 }, { scene: "sun" })), areaOf(tracked({})), areaOf(headed({ title: "T" }))],
    [["none"], "", ["none"], "", undefined]);
  const drawnHours = (hours) => havingClass(hoursIn(hours), "hc-hours").length;
  check("no axis for nothing", [drawnHours({ from: 0, to: 9 }), drawnHours({ from: 0, to: 9, rows: [{ spans: [] }] }), drawnHours({ from: 9, to: 9, rows: [{ spans: [span(1, 2)] }] }),
    drawnHours({ from: 0, to: 9, rows: [{}, {}] }), drawnHours({ from: 0, to: 9, rows: [{}], panes: [{ first: 0, last: 0, title: "P" }] })], [0, 0, 0, 1, 1]);
  root = hoursIn({ from: 0, to: 4320, rows: [{ spans: [span(0, 9)] }] });
  check("midnights of some days", havingClass(root, "hc-hours-midnight").map((n) => shares(n, "from")[0]), [0.3333, 0.6667]);
  root = hoursIn({ from: 0, to: 100, rows: [{}, {}, {}], panes: [{ first: 0, last: 2, title: "A", begins: false }, { first: 1, last: 9, title: "B", look: "clear", ends: false }, { first: 5, last: 6, title: "C" }] });
  check("whole days", havingClass(root, "hc-hours-pane").map((n) => [...shares(n, "first", "count", "level"), n.dataset.look, n.dataset.before !== undefined, n.dataset.after !== undefined]),
    [[0, 3, 0, "solid", true, false], [1, 2, 1, "clear", false, true]]);

  // What the rule of the stylesheet makes of the shares of a title, on a track of so many sp. Whether a web view
  // reads the rule as this does, and whether the words are as wide as they are said to be, is not tested.
  const titleRule = Object.fromEntries(CARD_CSS.match(/\n\.hc-hours-title \{([^}]*opacity[^}]*)\}/)[1].split(";")
    .map((line) => line.split(/:(.*)/s).map((part) => part.trim())).filter(([name]) => name));
  const isShown = (node, track) => {
    const given = Object.assign({}, titleRule, node.style.values, { "--track": track, "--sp": 1 });
    const inFull = (text) => String(text).replace(/var\((--[a-z-]+)\)/g, (_, name) => `(${inFull(given[name])})`);
    const sum = inFull(titleRule.opacity).replace(/calc/g, "").replace(/max|sign/g, "Math.$&");
    return new Function(`return ${sum}`)() === 1;
  };
  const dayButtons = (root) => havingClass(root, "hc-day");
  const titlesAt = (row, track, more) => havingClass(hoursIn(Object.assign({ from: 0, to: 1000, rows: [row, {}] }, more)), "hc-hours-title")
    .filter((n) => isShown(n, track)).map((n) => n.dataset.at + " " + n.dataset.text);
  check("beside an entry where there is room", [
    titlesAt({ spans: [span(100, 200, { title: "Board" })] }, 300),
    titlesAt({ spans: [span(800, 990, { title: "Board" })] }, 300),
    titlesAt({ spans: [span(100, 200, { title: "Board" }), span(210, 990)] }, 300),
    titlesAt({ spans: [span(100, 200, { title: "Board" }), span(700, 990, { title: "Lunch" })] }, 300),
    titlesAt({ spans: [span(100, 200, { title: "Board" }), span(400, 990, { title: "Lunch" })] }, 300),
    titlesAt({ aside: "Easter", spans: [span(300, 400)] }, 300),
    titlesAt({ aside: "Easter", spans: [span(300, 990)] }, 300),
    titlesAt({ aside: "Easter", spans: [span(10, 990)] }, 300)
  ], [["right Board"], ["left Board"], [], ["right Board", "left Lunch"], ["right Board"], ["end Easter"], ["start Easter"], []]);
  check("two that end together have one place", titlesAt({ spans: [span(100, 200, { title: "Board", lanes: 2 }), span(150, 200, { title: "Lunch", lane: 1, lanes: 2 })] }, 300), ["right Board"]);
  check("not over what takes the whole day", titlesAt({ spans: [span(400, 990, { title: "Lunch" })] }, 200, { panes: [{ first: 0, last: 1, title: "Porto" }] }), ["pane Porto"]);
  check("not over the time that it is", titlesAt({ today: true, spans: [span(100, 200, { title: "Board" })] }, 300, { now: 250 }), []);
  root = hoursIn({ from: 0, to: 1000, rows: [{ aside: "Easter", spans: [span(100, 200, { title: "Board" })] }, {}], panes: [{ first: 0, last: 1, title: "Porto" }] });
  check("no title is there twice for a search", havingClass(root, "hc-hours-title").map((n) => n.textContent).join(""), "");
  check("what a day without a page says", havingClass(dayButtons(root)[0], "hc-spoken")[0].textContent, "Porto, Easter, Board");
  check("whole days say it once", [0, 3].map((day) => titlesAt({ spans: day ? [span(day, 900)] : [] }, 300, { panes: [{ first: 0, last: 1, title: "Porto" }] })), [["pane Porto"], ["pane Porto"]]);

  // Each day of a week, which nobody is told either.
  const dayAt = (root) => dayButtons(root).flatMap((n, i) => (n.dataset.chosen === undefined ? [] : [i]));
  const pageOf = (root) => [dayAt(root), texts(havingClass(root, "hc-pages")[0])[0]];
  const weekPlan = fixtures["expand/calendar_week"].view;
  const headingOf = (i) => weekPlan.children.find((n) => n.type === "pages").pages[i].children[0].title;
  calls = [];
  root = render(weekPlan, { turnId: "plan" });
  const important = [[], headingOf(7)];
  check("what matters first", pageOf(root), important);
  check("seven days", dayButtons(root).map((n) => n.tabIndex), [0, -1, -1, -1, -1, -1, -1]);
  const planned = weekPlan.children.find((n) => n.type === "pages").pages[2].children
    .flatMap((n) => [n, ...(n.children || [])]).find((n) => n.type === "agenda").entries;
  check("what a day says", dayButtons(root)[2].attributes["aria-label"].split(", "),
    [...headingOf(2).split(", "), ...planned.filter((entry) => !["free", "way"].includes(entry.look)).map((entry) => entry.title)]);
  // All of a week can be cancelled, and its days are there to be read all the same.
  const cancelled = JSON.parse(JSON.stringify(weekPlan));
  for (const row of cancelled.children[0].hours.rows) row.spans = [];
  cancelled.children[0].hours.panes = [];
  check("a week of nothing that stands", dayButtons(render(cancelled, { turnId: "cancelled" })).filter((n) => n.type === "button").length, 7);
  dayButtons(root)[2].fire("click");
  check("a day", [pageOf(root), dayButtons(root)[2].attributes["aria-pressed"]], [[[2], headingOf(2)], "true"]);
  check("and its row", havingClass(root, "hc-hours-row").map((n) => n.dataset.chosen !== undefined), [0, 1, 2, 3, 4, 5, 6].map((i) => i === 2));
  const planCopy = cards.staticCopy(root);
  check("a document has all days", havingClass(planCopy, "hc-pages")[0].childNodes.map((n) => texts(n)[0]), [7, 0, 1, 2, 3, 4, 5, 6].map(headingOf));
  check("and nothing to choose", [planCopy.all((n) => n.tagName === "button").length, planCopy.all((n) => n.dataset.chosen !== undefined).length,
    dayButtons(planCopy).map((n) => n.tagName + " " + n.textContent.startsWith(headingOf(dayButtons(planCopy).indexOf(n))))], [0, 0, Array(7).fill("span true")]);
  check("and the card stays", pageOf(root), [[2], headingOf(2)]);
  root = render(weekPlan, { turnId: "plan" });
  check("drawn again, the day stays", pageOf(root), [[2], headingOf(2)]);
  const replacedPlan = render(weekPlan, { turnId: "old plan", superseded: true });
  dayButtons(replacedPlan)[4].fire("click");
  check("replaced, it can be read", pageOf(replacedPlan), [[4], headingOf(4)]);
  dayButtons(root)[2].fire("click");
  check("the same day again", pageOf(root), important);
  dayButtons(root)[2].fire("click");
  const otherPlan = JSON.parse(JSON.stringify(weekPlan));
  otherPlan.children[0].hours.rows[2].note = "99";
  check("another day in its place", pageOf(render(otherPlan, { turnId: "plan" })), important);
  check("only on this page", [calls, root.hcUntold()], [[], []]);
  check("the whole name of a day", dayButtons(root)[5].attributes["aria-label"].startsWith(headingOf(5)), true);
  const planBox = page.appendChild(document.createElement("div"));
  root = planBox.appendChild(render(weekPlan, { turnId: "keys" }));
  const dayNow = () => dayButtons(root).indexOf(document.activeElement);
  dayButtons(root)[0].focus();
  for (const key of ["ArrowDown", "ArrowDown", "ArrowUp", "ArrowRight"]) dayButtons(root)[dayNow()].fire("keydown", { key });
  check("with the arrows", [dayNow(), dayButtons(root).map((n) => n.tabIndex).slice(0, 3)], [1, [-1, 0, -1]]);
  dayButtons(root)[1].fire("keydown", { key: "End" });
  check("to the last", dayNow(), 6);
  const stopsAt = () => dayButtons(root).flatMap((n, i) => (n.tabIndex === 0 ? [i] : []));
  dayButtons(root)[6].fire("click");
  dayButtons(root)[6].fire("click");
  check("back, and still on the day", [pageOf(root), dayNow(), stopsAt()], [important, 6, [6]]);
  dayButtons(root)[6].fire("click");
  let stopped = 0;
  const escape = () => dayButtons(root)[6].fire("keydown", { key: "Escape", stopPropagation: () => { stopped += 1; } });
  escape();
  check("Escape goes back first", [pageOf(root), dayNow(), stopped], [important, 6, 1]);
  escape();
  check("then it leaves the card, and the window stays", [dayNow(), stopped], [-1, 2]);
  planBox.remove();
  check("nothing to choose in an empty week", dayButtons(render(fixtures["expand/calendar_week_empty"].view)).map((n) => n.tagName), Array(7).fill("span"));

  // What a card has on its other pages counts, and works when it is there.
  const paged = (more) => ({ title: "T", state: "active", children: [
    { type: "cover", hours: { from: 0, to: 9, rows: [{ label: "Mon" }, { label: "Tue" }] } },
    Object.assign({ type: "pages", current: 0, pages: [{ children: [{ type: "text", text: "one" }] },
      { children: [{ type: "toggle", name: "t", label: "T", checked: false }] }], children: [{ type: "text", text: "old" }] }, more)
  ] });
  root = render(paged(), { turnId: "paged" });
  dayButtons(root)[1].fire("click");
  use(root, "t", true);
  root = render(paged(), { turnId: "paged" });
  check("a page keeps what was done on it", [shown(root), root.hcUntold().length], [{ t: true }, 1]);
  // What was on a page that is gone is not written any more, and what is on this one is.
  const buttonOf = (name, more) => Object.assign({ type: "button", name, label: name, tone: "accent", action: { type: "prompt", text: name } }, more);
  const onPages = (...pages) => ({ title: "T", state: "active", children: [
    { type: "toggle", name: "t", label: "T", checked: false },
    { type: "cover", hours: { from: 0, to: 9, rows: pages.map((_, i) => ({ label: "Day " + i })) } },
    { type: "pages", current: 0, pages: pages.map((children) => ({ children })) }
  ] });
  const countOf = { type: "count", of: "t", label: "done" };
  const countView = onPages([countOf], [countOf], [countOf]);
  countView.children.unshift(countView.children.splice(1, 1)[0]);
  root = render(countView, { turnId: "counted" });
  const [countBefore, onFirst] = [counts(root), havingClass(root, "hc-count")[0]];
  dayButtons(root)[1].fire("click");
  check("a count on another page", counts(root), countBefore);
  use(root, "t", true);
  check("goes on, and the old one does not", [same(counts(root), countBefore), [onFirst.textContent]], [false, countBefore]);
  const drawnForCopy = havingClass(root, "hc-pages")[0].hcAll();
  const inCopy = drawnForCopy.map((page) => counts(page));
  use(root, "t", false);
  check("nor what was drawn for a document", [counts(root), drawnForCopy.map((page) => counts(page))], [countBefore, inCopy]);
  const looksOn = (root) => root.all((n) => n.tagName === "button" && n.dataset.look !== undefined).map((n) => n.dataset.control + " " + n.dataset.look);
  const buttonView = onPages([{ type: "text", text: "x" }], [buttonOf("a")], [buttonOf("b"), buttonOf("c")]);
  buttonView.children.shift();
  root = render(buttonView, { turnId: "weights" });
  const weights = [looksOn(root)];
  for (const day of [1, 2]) {
    dayButtons(root)[day].fire("click");
    weights.push(looksOn(root));
  }
  check("the button with the most weight on each page", weights, [[], ["a filled"], ["b filled", "c tonal"]]);
  buttonView.children.push(buttonOf("all"));
  root = render(buttonView, { turnId: "weights 2" });
  dayButtons(root)[1].fire("click");
  check("or that of the card", looksOn(root), ["a tonal", "all filled"]);
  check("pages that are none", [{ pages: [] }, { pages: 4 }, { current: 9 }, { current: "1" }]
    .map((more) => texts(havingClass(render(paged(more)), "hc-card-body")[0])), [["old"], ["old"], ["one"], ["one"]]);

  // An agenda with its buttons, and who comes.
  root = headed({}, [{ type: "agenda", entries: [
    { title: "<b>Call</b>", when: "9:00", when_note: "9:15", url: "https://example.org/x", faint: true, notes: [{ text: "late", tone: "warn" }, 4],
      button: { type: "button", name: "join", label: "Join", icon: "video", action: { type: "url", url: "https://example.org/a" } } },
    { title: "Ask", lane: 2, look: "clear", button: { type: "button", name: "ask2", label: "Ask", action: { type: "prompt", text: "Go" } } },
    { title: "free", look: "free" }, { when: "10:00" }, { title: "Bad", url: "http://example.org", button: { type: "text", text: "x" }, journey: true }
  ], children: [{ type: "text", text: "old" }] }]);
  check("entries", texts(havingClass(root, "hc-agenda")[0]), ["9:00", "9:15", "<b>Call</b>", "late", "Ask", "free", "Bad"]);
  check("their looks", havingClass(root, "hc-entry").map((n) => [n.dataset.look, n.dataset.beside !== undefined, n.dataset.journey !== undefined]),
    [["solid", false, false], ["clear", true, false], ["free", false, false], ["solid", false, true]]);
  check("their links", root.all((n) => n.tagName === "a").map((n) => [n.href, n.attributes["aria-label"] || ""]), [["https://example.org/x", ""], ["https://example.org/a", "Join"]]);
  check("over in the agenda", havingClass(root, "hc-entry").map((n) => n.dataset.faint !== undefined), [true, false, false, false]);
  const [note] = havingClass(root, "hc-entry-told");
  check("a note with its tone", [note.dataset.tone, havingClass(note, "hc-spoken").length, note.all((n) => n.tagName === "svg").length], ["warn", 1, 1]);
  calls = [];
  control(root, "ask2").fire("click");
  check("a button of an entry", calls, [["prompt", "Go"]]);
  const entriesWith = (options) => render({ title: "T", state: "active", children: [{ type: "agenda", entries: [
    { title: "Call", button: buttonOf("url", { action: { type: "url", url: "https://example.org/a" } }) },
    { title: "Mail", button: buttonOf("write", { action: { type: "compose", text: "Late" } }) },
    { title: "Ask", button: buttonOf("go") }] }] }, options);
  const lookOf = (root) => root.all((n) => n.dataset.look !== undefined && n.dataset.control !== undefined).map((n) => n.dataset.control + " " + n.dataset.look);
  check("buttons of entries are light", lookOf(entriesWith()), ["url text", "write text", "go text"]);
  check("replaced, only a link is left", lookOf(entriesWith({ superseded: true })), ["url text"]);
  check("an agenda that is none", texts(headed({}, [{ type: "agenda", entries: "x", children: [{ type: "text", text: "old" }] }])).pop(), "old");
  root = headed({}, [{ type: "people", groups: [{ label: "Yes", answer: "yes", people: [{ name: "Ida", initials: "I", note: "host" }, {}], more: "+ 2" }, { label: "New", answer: "later" }] }]);
  check("people", [texts(havingClass(root, "hc-people")[0]), havingClass(root, "hc-people-group").map((n) => n.dataset.answer)], [["Yes", "I", "Ida", "host", "+ 2", "New"], ["yes", "open"]]);

  // Of a time or of some days, the sign between is in the middle of the digits.
  const partsOf = (figure) => havingClass(headed({ figure }), "hc-cover-figure")[0].childNodes.map((n) => n.className.slice(9) + " " + n.textContent);
  check("large shares", ["10:30", "5\u20139", "-7\u00b0"].map(partsOf),
    [["digits 10", "colon :", "digits 30"], ["digits 5", "dash \u2013", "digits 9"], ["minus \u2212", "digits 7", "sign \u00b0"]]);

  // A word that cannot be broken takes the room that the words at the end of a row would have.
  const fitsOf = (title) => havingClass(render({ title: "T", children: [{ type: "item", title, meta: "main" }] }), "hc-item-meta")[0].dataset.fits;
  check("beside a long word", ["Branch", "feature/zones", "feature/tariff_zones", "feature/fahrpreisberechnung", "feature/new_fahrpreisberechnung_2027", "feature/new_fahrpreisberechnung_uebergangstarife_2027_final", "a branch with many words"].map(fitsOf),
    ["always", "large", "phone", "narrow", "wide", "never", "always"]);

  // A title with a letter that Reforma has not is in one other font, not in two.
  const titleOf = (title) => headed({ title }).all((n) => n.has("hc-cover-title"))[0];
  const isSans = (title) => titleOf(title).dataset.sans !== undefined;
  check("in Reforma", ["Großes Frühstück \u2192 3 \u00d7 \u20ac5 \ud83c\udf4b\ufe0f", "Œuf à la coque, Łódź".slice(0, 14), "Cre\u0300me bru\u0302le\u0301e", "Žižka"].map(isSans),
    [false, false, false, false]);
  check("in the sans", ["Łódź", "Iğdır", "Dvořák", "Pięć", "Őr", "Ελλάδα", "\u5bff\u53f8", "g\u0306"].map(isSans), Array(8).fill(true));
  check("wider letters", [titleOf("Dvorak"), titleOf("Dvořák")].map((n) => Number(n.style.values["--chars"]).toFixed(1)), ["6.0", "7.2"]);

  // Any value at all is a card.
  for (const view of [undefined, null, 1, "x", [], {}, { children: [[], null, { type: 3 }] },
    { title: 5, children: { type: "text" } },
    { children: [{ type: "slider", name: "s", label: "S", min: 5, max: 5, step: 0, value: 9 }] },
    { children: [{ type: "progress", value: 5, max: 0 }, { type: "count", of: "x", label: "y" }] },
    { children: [{ type: "item", title: "a", name: "a", checked: "yes", action: 4, portion: { of: "x", amounts: [] } }] },
    { children: [{ type: "cover", figure: 3, hours: { from: 0, to: 9, now: "x", ticks: {}, rows: [null, { spans: 3 }, { label: 4, aside: [], spans: [null, { from: 1, to: 2, lane: -1, lanes: 0, title: {} }] }], panes: [1, {}] } }] },
    { children: [{ type: "pages", pages: [null, 1, { children: 4 }], current: -1 }, { type: "agenda", entries: [null, 3, {}] }, { type: "people", groups: [{ label: "x", people: 4 }] }] },
    { children: [{ type: "cover", hours: { from: -5, to: 1e9, rows: [{ spans: [{ from: -1e9, to: 1e9, lanes: 1e9, lane: 1e9 }] }] } }, { type: "pages", pages: [{ children: [{ type: "pages", pages: [{}] }] }] }] },
    { children: [{ type: "cover", over: 1, track: { stops: {}, into: [], state: {} } }] },
    { children: [{ type: "cover", figures: [null, { label: 1 }], title: "" }, { type: "course", points: [{}, null, { low: "a", cover: 3 }], current: 9 }] },
    { children: [{ type: "list", numbered: true, children: [{ type: "text", text: "x" }] }, { type: "split", children: [] }] }]) {
    try {
      render(view);
    } catch (err) {
      wrong.push(`${JSON.stringify(view)}: ${err}`);
    }
  }
  let deep = { type: "text", text: "bottom" };
  for (let i = 0; i < 20000; i += 1) deep = { type: "section", children: [deep] };
  root = render({ title: "D", state: "active", children: [deep] });
  check("too deep", [texts(root).length, root.all((n) => n.has("hc-section")).length], [2, 24]);
  const wide = Array.from({ length: 9000 }, () => ({ type: "text", text: "t" }));
  check("too many", texts(render({ title: "W", state: "active", children: wide })).length, 3002);
  return wrong;
}
