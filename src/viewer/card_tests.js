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
    // A replaced card can be read, and its links work.
    const old = render(view, { superseded: true });
    for (const n of old.all((n) => n.tagName === "input" || n.tagName === "button")) {
      check(`${name}: superseded ${n.dataset.control}`, n.disabled, true);
    }
    check(`${name}: links`, old.all((n) => n.tagName === "a").length, root.all((n) => n.tagName === "a").length);
  }

  const every = fixtures["authored/every_element"].view;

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
    ["prompt", "What will the weather be in Lund this weekend?"],
    ["compose", [
      "For the Lund trip, change the hotel to", "", JSON.parse(COPY_JSON).card.changes,
      ...said(every, { minutes: 30, seat: "aisle" })
    ].join("\n"), null]
  ]);
  calls = [];
  use(root, "pack.2", true);
  check("an item's action", calls, [["prompt", "Remind me tonight to export the slides for Lund."]]);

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

  // Any value at all is a card.
  for (const view of [undefined, null, 1, "x", [], {}, { children: [[], null, { type: 3 }] },
    { title: 5, children: { type: "text" } },
    { children: [{ type: "slider", name: "s", label: "S", min: 5, max: 5, step: 0, value: 9 }] },
    { children: [{ type: "progress", value: 5, max: 0 }, { type: "count", of: "x", label: "y" }] },
    { children: [{ type: "item", title: "a", name: "a", checked: "yes", action: 4 }] }]) {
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
