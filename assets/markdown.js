/* ==========================================================================
   Hey Computer - one part of an answer, in the macOS app.

   Swift runs this in a content world of its own (Sources/Markdown). The page's
   policy allows no script at all, so nothing in an answer can run, and nothing in
   the page's own world can see this one or its message handler. Of a click, the
   page tells Swift what is shown there. Swift compares that with the HTML that it
   gave, and goes by the latter.
   ========================================================================== */
(function () {
  "use strict";

  /* As in viewer.js. */
  const READING_HEADING =
    /\b(news|headlines|reading|reads|articles|essays|digest|nachrichten|lekt[uü]re|leseliste|artikel)\b/i;

  /* The empty element that has the bottom margin of each kind of block. */
  const LEADS = {
    heading: ["p"] /* Never: no part ends with a heading. */,
    paragraph: ["p"],
    rule: ["hr"],
    list: ["ul"],
    quote: ["blockquote"],
    callout: ["aside", "callout"],
    details: ["div", "md-details"],
    code: ["div", "code-block"],
    table: ["div", "table-scroll"],
    math: ["div", "math-display"],
    footnote: ["div", "footnote-definition", "p"]
  };

  const SCROLLERS = ".code-body > pre, .table-scroll, .math-display";

  const card = document.createElement("article");
  card.className = "turn-card";
  const body = document.createElement("div");
  body.className = "turn-body";
  const content = document.createElement("div");
  body.appendChild(content);
  card.appendChild(body);
  document.body.replaceChildren(card);

  let generation = 0;
  let part = null;
  let state = { details: {}, runs: {}, remarkable: {}, notes: {} };
  let look = {};
  let reportedHeight = -1;
  /* The buttons we added, each with its link. One that an answer brought along is
     none of them. */
  let sendButtons = new Map();
  /* What the reader unfolded or folded, until Swift has heard of it. */
  let toggled = new Map();
  /* What each <details> was last set to by us, to tell the reader's clicks. */
  let known = new WeakMap();
  /* How far each scroller is moved sideways, by its place in the part. */
  let pans = {};
  /* Whether other pages show other stretches, and what of the part they have. */
  let isStretch = false;
  let elsewhere = [];

  function post(type, more) {
    window.webkit.messageHandlers.markdown.postMessage(
      Object.assign({ type: type, generation: generation }, more)
    );
  }

  function el(tag, className, text) {
    const node = document.createElement(tag);
    if (className) node.className = className;
    if (text !== undefined) node.textContent = text;
    return node;
  }

  /* ------------------------------------------------------------------------
     Height
     ------------------------------------------------------------------------ */

  /* Down to the last border, without the margin below it: that belongs to the
     space between this part and the next. */
  function contentHeight() {
    let last = content.lastElementChild;
    while (last && last.getBoundingClientRect().height === 0) {
      last = last.previousElementSibling;
    }
    if (!last) return 0;
    return Math.max(0, last.getBoundingClientRect().bottom - content.getBoundingClientRect().top);
  }

  function reportHeight(always) {
    if (!part) return;
    const height = contentHeight();
    if (!always && Math.abs(height - reportedHeight) < 0.01) return;
    reportedHeight = height;
    post("height", { height: height });
  }

  /* ------------------------------------------------------------------------
     Content
     ------------------------------------------------------------------------ */
  function leadFor(kind) {
    const spec = LEADS[kind];
    if (!spec) return null;
    const lead = el(spec[0], spec[1]);
    if (spec[2]) lead.appendChild(el(spec[2]));
    lead.classList.add("hc-lead");
    lead.setAttribute("aria-hidden", "true");
    return lead;
  }

  function all(selector) {
    return Array.from(content.querySelectorAll(selector));
  }

  function setContent() {
    content.className =
      "markdown-content" + (part.isFirst ? "" : " markdown-content-cont");
    card.classList.toggle("always-drop-cap", Boolean(part.hasDropCap));
    content.innerHTML = part.html;
    const lead = part.after ? leadFor(part.after) : null;
    if (lead) content.prepend(lead);
    sendButtons.clear();

    all("a.disarmed-image, a").forEach(function (a) {
      const text = (a.textContent || "").trim();
      if (/^\[?image:/i.test(text)) {
        a.classList.add("disarmed-image");
        a.title = "Image not shown. Click to open it in the browser.";
      }
    });
    all("img").forEach(function (img) {
      if (img.complete && img.naturalWidth === 0) replaceBrokenImage(img);
    });
    if (look.remarkable) addRemarkableButtons();
    applyPans();
  }

  function applyPans() {
    if (Object.keys(pans).length === 0) return;
    all(SCROLLERS).forEach(function (scroller, index) {
      if (pans[index] !== undefined) scroller.scrollLeft = pans[index];
    });
  }

  /* Each page has all of the part. What lies wholly outside of it can neither
     get the focus nor be read aloud. What the edge cuts is read in both pages, as
     the other one may be gone. */
  function hideElsewhere() {
    const hidden = [];
    const bottom = window.innerHeight;
    (function visit(nodes) {
      nodes.forEach(function (node) {
        const box = node.getBoundingClientRect();
        if (box.height === 0) return;
        if (box.bottom <= 0 || box.top >= bottom) {
          hidden.push(node);
        } else if (box.top < 0 || box.bottom > bottom) {
          visit(Array.from(node.children));
        }
      });
    })(isStretch && part ? Array.from(content.children) : []);
    elsewhere.forEach(function (node) {
      node.inert = false;
    });
    hidden.forEach(function (node) {
      node.inert = true;
    });
    elsewhere = hidden;
  }

  function applyState() {
    all("details.md-details").forEach(function (details, index) {
      const number = part.detailsBefore + index;
      if (toggled.has(number) && toggled.get(number) === state.details[number]) {
        toggled.delete(number);
      }
      const open = toggled.has(number) ? toggled.get(number) : state.details[number];
      if (open !== undefined) details.open = open;
      known.set(details, details.open);
    });
    all(".code-block").forEach(function (block) {
      showRun(block, state.runs[block.dataset.codeIndex]);
      showNote(block, state.notes[block.dataset.codeIndex]);
    });
    sendButtons.forEach(function (_, button) {
      showSendState(button, state.remarkable[button.dataset.url]);
    });
  }

  function replaceBrokenImage(img) {
    const src = (img.getAttribute("src") || "").trim();
    let label = (img.getAttribute("alt") || "").trim();
    if (!label && src) {
      label = src.split(/[?#]/)[0].split("/").pop();
      try {
        label = decodeURIComponent(label);
      } catch (_) {
        /* As it is. */
      }
    }
    const chip = el("span", "hc-img-fallback");
    const words = label ? "Image unavailable: " + label : "Image unavailable";
    chip.setAttribute("role", "img");
    chip.setAttribute("aria-label", words);
    chip.append(el("span", "", "🖼"), el("span", "", words));
    if (src) chip.title = src;
    img.replaceWith(chip);
  }

  /* ------------------------------------------------------------------------
     The button beside each link of a reading list, as in viewer.js
     ------------------------------------------------------------------------ */
  function addRemarkableButtons() {
    let open = (part.headings || []).map(function (heading) {
      return { level: heading.level, isReading: READING_HEADING.test(heading.text) };
    });
    all("h1, h2, h3, h4, h5, h6, ul, ol").forEach(function (node) {
      if (/^H[1-6]$/.test(node.tagName)) {
        const level = Number(node.tagName.charAt(1));
        open = open.filter(function (heading) {
          return heading.level < level;
        });
        open.push({ level: level, isReading: READING_HEADING.test(node.textContent || "") });
        return;
      }
      if (!open.some(function (heading) { return heading.isReading; })) return;
      Array.from(node.children).forEach(function (item) {
        if (item.tagName !== "LI") return;
        const seen = new Set();
        item.querySelectorAll("a[href]").forEach(function (a) {
          const href = (a.getAttribute("href") || "").trim();
          if (
            a.closest("li") !== item ||
            a.classList.contains("disarmed-image") ||
            !/^https?:\/\//i.test(href) ||
            seen.has(href)
          ) {
            return;
          }
          seen.add(href);
          let anchor = a;
          const parent = a.parentNode;
          if (
            /^(STRONG|B|EM|I)$/.test(parent.tagName) &&
            parent.children.length === 1 &&
            parent.textContent.trim() === a.textContent.trim()
          ) {
            anchor = parent;
          }
          anchor.after(remarkableButton(href, a.textContent.trim()));
        });
      });
    });
  }

  function remarkableButton(url, title) {
    const button = el("button", "remarkable-send-btn");
    button.type = "button";
    button.dataset.url = url;
    button.setAttribute("aria-label", "Read on reMarkable" + (title ? ": " + title : ""));
    button.append(tabletIcon(), el("span", "remarkable-send-label", "reMarkable"));
    sendButtons.set(button, { href: url, text: title });
    return button;
  }

  function tabletIcon() {
    const ns = "http://www.w3.org/2000/svg";
    const svg = document.createElementNS(ns, "svg");
    const attributes = {
      viewBox: "0 0 16 16",
      width: "11",
      height: "11",
      fill: "none",
      stroke: "currentColor",
      "stroke-width": "1.45",
      "stroke-linecap": "round",
      "stroke-linejoin": "round",
      "aria-hidden": "true"
    };
    Object.keys(attributes).forEach(function (name) {
      svg.setAttribute(name, attributes[name]);
    });
    svg.classList.add("remarkable-send-icon");
    const path = document.createElementNS(ns, "path");
    path.setAttribute(
      "d",
      "M4.1 1.75h7.8a1.6 1.6 0 0 1 1.6 1.6v9.3a1.6 1.6 0 0 1-1.6 1.6H4.1a1.6 1.6 0 0 1-1.6-1.6v-9.3a1.6 1.6 0 0 1 1.6-1.6ZM5.25 5h5.5M5.25 7.8h5.5M5.25 10.6H8.6"
    );
    svg.appendChild(path);
    return svg;
  }

  function showSendState(button, sent) {
    const status = sent ? sent.status : "idle";
    const message = sent && sent.message ? sent.message : "";
    const directory = look.remarkableDir ? " (" + look.remarkableDir + ")" : "";
    const words = {
      idle: ["reMarkable", "Read on reMarkable" + directory],
      sending: ["Sending…", "Sending article to reMarkable" + directory + "…"],
      sent: ["Sent ✓", message || "Sent to reMarkable" + directory],
      error: ["Failed", (message ? message + ". " : "") + "Click to try again."]
    }[status];
    button.dataset.state = status;
    button.disabled = status === "sending" || status === "sent";
    button.setAttribute("aria-busy", String(status === "sending"));
    button.lastElementChild.textContent = words[0];
    button.title = words[1];
  }

  /* ------------------------------------------------------------------------
     The output of a code block, as in viewer.js
     ------------------------------------------------------------------------ */
  function durationLabel(ms) {
    return ms < 1000 ? Math.round(ms) + " ms" : (ms / 1000).toFixed(1) + " s";
  }

  function showRun(block, run) {
    const out = block.querySelector(".code-output");
    if (!out) return;
    block.classList.toggle("is-running", Boolean(run && run.status === "running"));
    out.hidden = !run;
    if (!run) {
      out.replaceChildren();
      return;
    }
    const head = el("div", "code-output-header");
    const status = el("div", "code-output-status");
    head.appendChild(status);
    if (run.status === "running") {
      const lang = block.dataset.lang || "snippet";
      status.appendChild(el("span", "exit-badge is-running", "◌ Running " + lang + "…"));
      out.replaceChildren(head);
      return;
    }

    const ok = run.status === "exit" && run.exitCode === 0;
    const badge =
      run.status === "exit"
        ? (ok ? "✓" : "✗") + " exit " + run.exitCode
        : { denied: "⊘ denied", timedOut: "⊘ timed out", cancelled: "⊘ cancelled" }[run.status];
    status.appendChild(el("span", "exit-badge " + (ok ? "is-ok" : "is-err"), badge));
    if (typeof run.durationMs === "number") {
      status.appendChild(el("span", "duration-label", durationLabel(run.durationMs)));
    }
    const actions = el("div", "code-output-actions");
    const ask = el("button", "w-btn hc-ask", "Ask Follow-up with Output");
    ask.type = "button";
    ask.dataset.action = "ask";
    const dismiss = el("button", "w-btn", "×");
    dismiss.type = "button";
    dismiss.dataset.action = "dismiss";
    dismiss.title = "Hide output";
    dismiss.setAttribute("aria-label", "Hide code output");
    actions.append(ask, dismiss);
    head.appendChild(actions);

    const text = el("pre", "code-output-body");
    if (run.stdout) text.append(run.stdout);
    if (run.stderr) text.append(el("span", "code-output-stderr", run.stderr));
    if (!run.stdout && !run.stderr) {
      text.append(
        { denied: "Execution denied.", timedOut: "Command timed out." }[run.status] ||
          look.noOutput ||
          ""
      );
    }
    out.replaceChildren(head, text);
  }

  function showNote(block, text) {
    const note = block.querySelector(".hc-note");
    if (note && note.textContent === text) return;
    if (note) note.remove();
    if (!text) return;
    const next = el("div", "code-output hc-note", text);
    next.setAttribute("role", "status");
    block.appendChild(next);
  }

  /* ------------------------------------------------------------------------
     What the reader does. Only real clicks and keys count.
     ------------------------------------------------------------------------ */
  function onClick(event) {
    if (!event.isTrusted || !(event.target instanceof Element)) return;
    const button = event.target.closest("button");
    if (button && content.contains(button)) {
      const block = button.closest(".code-block");
      if (sendButtons.has(button)) {
        post("link", Object.assign({ use: "send" }, sendButtons.get(button)));
      } else if (block) {
        const code = block.querySelector(".code-body code");
        post("code", {
          button: { "copy-code": "copy", "run-code": "run" }[button.dataset.action] || button.dataset.action,
          number: Number(block.dataset.codeIndex),
          shown: code ? code.textContent : ""
        });
      }
      return;
    }
    const link = event.target.closest("a[href^='#']");
    if (link) {
      event.preventDefault();
      post("link", { use: "follow", href: link.getAttribute("href"), text: link.textContent.trim() });
    }
  }

  function showCopied(button) {
    button.textContent = "Copied ✓";
    setTimeout(function () {
      button.textContent = "Copy";
    }, 1400);
  }

  function onToggle(event) {
    const details = event.target;
    const index = all("details.md-details").indexOf(details);
    if (index < 0 || known.get(details) === details.open) return;
    known.set(details, details.open);
    applyPans();
    const number = part.detailsBefore + index;
    toggled.set(number, details.open);
    post("details", { number: number, open: details.open });
  }

  function onScroll(event) {
    const scroller = event.target;
    if (scroller === document) {
      /* The view is as high as what it shows. Something in it got the focus. */
      window.scrollTo(0, 0);
      return;
    }
    const index = scroller instanceof Element ? all(SCROLLERS).indexOf(scroller) : -1;
    if (index < 0 || Math.abs((pans[index] || 0) - scroller.scrollLeft) < 1) return;
    pans[index] = scroller.scrollLeft;
    post("pan", { index: index, left: Math.max(0, scroller.scrollLeft) });
  }

  document.addEventListener("click", onClick, true);
  document.addEventListener("toggle", onToggle, true);
  document.addEventListener("scroll", onScroll, true);
  document.addEventListener(
    "error",
    function (event) {
      if (event.target instanceof HTMLImageElement && content.contains(event.target)) {
        replaceBrokenImage(event.target);
      }
    },
    true
  );
  new ResizeObserver(function () {
    reportHeight(false);
    hideElsewhere();
  }).observe(content);
  window.addEventListener("resize", hideElsewhere);

  /* ------------------------------------------------------------------------
     What Swift calls
     ------------------------------------------------------------------------ */
  function applyLook(next) {
    const root = document.documentElement;
    const theme = next.isDark ? "dark" : "light";
    root.dataset.theme = theme;
    root.dataset.systemDark = String(next.isDark);
    root.dataset.resolvedTheme = theme;
    root.style.setProperty("--primary-color", next.primaryRgb);
    root.style.setProperty("--secondary-color", next.secondaryRgb);
    root.style.setProperty("--on-primary-color", next.onPrimaryHex);
    root.style.setProperty("--on-accent-color", next.onPrimaryHex);
    document.body.classList.toggle("drop-cap-enabled", next.dropCap);
  }

  window.hcMarkdown = {
    look: function (next) {
      const again = part && Boolean(look.remarkable) !== Boolean(next.remarkable);
      look = next;
      applyLook(next);
      if (again) setContent();
      if (part) {
        applyState();
        reportHeight(false);
      }
    },

    /* A new generation is another part, or this one on another page: the view
       is unseen until the page says that it has painted. */
    show: async function (next) {
      const isNew = next.generation !== generation;
      generation = next.generation;
      if (isNew) {
        toggled = new Map();
        reportedHeight = -1;
        pans = next.pans;
        window.scrollTo(0, 0);
      }
      isStretch = next.isStretch;
      document.documentElement.style.setProperty("--hc-offset", next.offset + "px");
      const isChanged = isNew || !part || JSON.stringify(part) !== JSON.stringify(next.part);
      part = next.part;
      state = Object.assign({ notes: next.notes }, next.state);
      try {
        if (isChanged) setContent();
        applyState();
      } catch (error) {
        /* The text is there, and only a page that says so is made visible. */
        console.error(error);
      }
      reportHeight(true);
      hideElsewhere();
      if (!isNew) return;
      /* Laid out above, so the fonts in use are being loaded by now. */
      await document.fonts.ready;
      if (generation !== next.generation) return;
      reportHeight(false);
      requestAnimationFrame(function () {
        requestAnimationFrame(function () {
          if (generation !== next.generation) return;
          /* A view that has just come into its place can have had another width above. If this is the
             width that was last painted, the observer below sees no change. */
          reportHeight(false);
          post("painted");
        });
      });
    },

    pan: function (index, left) {
      const scroller = all(SCROLLERS)[index];
      pans[index] = left;
      if (scroller) scroller.scrollLeft = left;
    },

    stretch: function (next) {
      isStretch = next;
      hideElsewhere();
    },

    copied: function (number) {
      all(".code-block").forEach(function (block) {
        if (Number(block.dataset.codeIndex) !== number) return;
        const button = block.querySelector("[data-action='copy-code']");
        if (button) showCopied(button);
      });
    },

    footnote: function (label) {
      const note = document.getElementById(label);
      if (!note || !note.classList.contains("footnote-definition")) return null;
      const box = note.getBoundingClientRect();
      const origin = content.getBoundingClientRect();
      return [box.left - origin.left, box.top - origin.top, box.width, box.height];
    },

    /** Where the words are that were found, which are selected. */
    selected: function () {
      const selection = getSelection();
      if (!selection.rangeCount || selection.isCollapsed) return null;
      const box = selection.getRangeAt(0).getBoundingClientRect();
      const origin = content.getBoundingClientRect();
      return [box.left - origin.left, box.top - origin.top, box.width, box.height];
    }
  };

  function announce() {
    document.fonts
      .load('16px "Euler Math"')
      .catch(function () {})
      .then(function () {
        post("ready");
      });
  }
  if (document.readyState === "complete") announce();
  else window.addEventListener("load", announce, { once: true });
})();
