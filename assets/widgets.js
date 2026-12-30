/* ==========================================================================
   Hey Computer: places the cards of an answer (`mountTurnWidgets`). The renderers
   per kind are only for a card without a `view`, from an older daemon; the others
   are drawn by HCCards, below.
   Exports: window.HCWidgets = { renderWidget(widget), mountTurnWidgets(...) }
   ========================================================================== */

(function () {
  "use strict";

  // Central self-pruning event registries so re-rendering threads/widgets never
  // leaks detached DOM trees or permanent `window.addEventListener` closures.
  const widgetAckSubscribers = new Set();
  const widgetErrorSubscribers = new Set();
  const customWidgetFrames = new Set();

  function ensureBootPayload() {
    if (window.__HC_BOOT__ && typeof window.__HC_BOOT__ === "object") {
      return window.__HC_BOOT__;
    }
    const node = document.getElementById("hc-boot-data");
    if (node && node.textContent) {
      try {
        window.__HC_BOOT__ = JSON.parse(node.textContent);
        return window.__HC_BOOT__;
      } catch (err) {
        console.error("[hc-widgets] failed to parse hc-boot-data", err);
      }
    }
    return {};
  }

  ensureBootPayload();

  const WIDGET_CSP_NONCE = (function readWidgetCspNonce() {
    const meta = document.querySelector('meta[http-equiv="Content-Security-Policy"]');
    const content = meta ? String(meta.getAttribute("content") || "") : "";
    const match = content.match(/'nonce-([A-Za-z0-9+/_=-]+)'/);
    return match ? match[1] : "";
  })();

  const CUSTOM_WIDGET_MIN_HEIGHT = 48;
  const CUSTOM_WIDGET_MAX_HEIGHT = 2400;
  const CUSTOM_WIDGET_MAX_PROMPT_CHARS = 8192;

  const THEME_CSS_VARS = [
    "--bg-color",
    "--secondary-bg-color",
    "--tertiary-bg-color",
    "--hover-bg-color",
    "--primary-text-color",
    "--secondary-text-color",
    "--muted-text-color",
    "--primary-color",
    "--on-primary-color",
    "--tk-fg",
    "--tk-comment",
    "--tk-kw",
    "--tk-decl",
    "--tk-num",
    "--tk-op",
    "--tk-type",
    "--tk-prim",
    "--tk-str",
    "--tk-fn",
    "--tk-const",
    "--tk-meta",
    "--tk-module",
    "--tk-del",
    "--tk-title",
    "--tk-strong",
    "--tk-em",
    "--font-sans",
    "--fg",
    "--fg-muted",
    "--paper",
    "--bg-2",
    "--border",
    "--accent",
    "--red",
    "--card-border",
    "--card-border-strong",
    "--hairline-border",
    "--shadow-soft",
    "--shadow-float",
    "--shadow-modal"
  ];

  function collectThemeSnapshot() {
    const root = document.documentElement;
    const cs = window.getComputedStyle(root);
    const vars = {};
    for (let i = 0; i < THEME_CSS_VARS.length; i++) {
      const name = THEME_CSS_VARS[i];
      const val = cs.getPropertyValue(name);
      if (val && val.trim()) {
        vars[name] = val.trim();
      }
    }
    if (vars["--bg-color"] && !vars["--bg"]) {
      vars["--bg"] = "rgb(" + vars["--bg-color"] + ")";
    }
    const colorScheme = (cs.getPropertyValue("color-scheme") || "").trim() || "light dark";
    const attrs = {
      "data-theme": root.getAttribute("data-theme") || "auto",
      "data-system-dark": root.getAttribute("data-system-dark") || "",
      "data-resolved-theme":
        root.getAttribute("data-resolved-theme") ||
        (colorScheme.indexOf("dark") !== -1 ? "dark" : "light")
    };
    return {
      vars: vars,
      attrs: attrs,
      className: String(root.className || ""),
      colorScheme: colorScheme
    };
  }

  function broadcastThemeToCustomWidgets() {
    if (customWidgetFrames.size === 0) return;
    const snap = collectThemeSnapshot();
    const payload = {
      type: "hc_widget_theme",
      vars: snap.vars,
      attrs: snap.attrs,
      className: snap.className,
      colorScheme: snap.colorScheme
    };
    for (const entry of Array.from(customWidgetFrames)) {
      if (!entry.iframe || !entry.iframe.isConnected) {
        customWidgetFrames.delete(entry);
        continue;
      }
      try {
        if (entry.iframe.contentWindow) {
          entry.iframe.contentWindow.postMessage(payload, "*");
        }
      } catch (_) {}
    }
  }

  if (typeof MutationObserver === "function" && document.documentElement) {
    const themeObserver = new MutationObserver(function () {
      broadcastThemeToCustomWidgets();
    });
    themeObserver.observe(document.documentElement, {
      attributes: true,
      attributeFilter: ["data-theme", "data-system-dark", "data-resolved-theme", "class", "style"]
    });
  }
  if (typeof window.matchMedia === "function") {
    const darkMq = window.matchMedia("(prefers-color-scheme: dark)");
    if (darkMq && typeof darkMq.addEventListener === "function") {
      darkMq.addEventListener("change", broadcastThemeToCustomWidgets);
    }
  }

  window.addEventListener("message", function (ev) {
    // Sandboxed iframe without allow-same-origin always has opaque origin "null".
    if (ev.origin !== "null") return;
    const msg = ev.data;
    if (!msg || typeof msg !== "object") return;
    for (const entry of Array.from(customWidgetFrames)) {
      if (!entry.iframe || !entry.iframe.isConnected) {
        customWidgetFrames.delete(entry);
        continue;
      }
      if (ev.source !== entry.iframe.contentWindow) continue;
      try {
        entry.onMessage(msg);
      } catch (err) {
        console.error("[hc-widgets] custom widget bridge error", err);
      }
      return;
    }
  });

  function onWidgetAck(card, handler) {
    widgetAckSubscribers.add({ card: card, handler: handler });
  }

  function onWidgetError(card, handler) {
    widgetErrorSubscribers.add({ card: card, handler: handler });
  }

  window.addEventListener("hc:widget_ack", function (ev) {
    for (const sub of Array.from(widgetAckSubscribers)) {
      if (!sub.card || !sub.card.isConnected) {
        widgetAckSubscribers.delete(sub);
        continue;
      }
      try {
        sub.handler(ev);
      } catch (err) {
        console.error("[hc-widgets] widget_ack handler error", err);
      }
    }
  });

  window.addEventListener("hc:widget-error", function (ev) {
    for (const sub of Array.from(widgetErrorSubscribers)) {
      if (!sub.card || !sub.card.isConnected) {
        widgetErrorSubscribers.delete(sub);
        continue;
      }
      try {
        sub.handler(ev);
      } catch (err) {
        console.error("[hc-widgets] widget-error handler error", err);
      }
    }
  });

  function el(tag, className, text) {
    const node = document.createElement(tag);
    if (className) node.className = className;
    if (text !== undefined && text !== null) node.textContent = String(text);
    return node;
  }

  function triggerPrompt(text, opts) {
    const merged = Object.assign(
      { hidePrompt: true, skipDayPlanDelta: true },
      opts && typeof opts === "object" ? opts : {}
    );
    if (typeof window.sendPrompt === "function") {
      window.sendPrompt(text, merged);
      return;
    }
    if (window.heyComputer && typeof window.heyComputer.sendPrompt === "function") {
      window.heyComputer.sendPrompt(text, merged);
    }
  }

  function hostPost(msg) {
    const hc = window.heyComputer;
    if (hc && typeof hc.post === "function") {
      hc.post(msg);
      return true;
    }
    if (
      window.webkit &&
      window.webkit.messageHandlers &&
      window.webkit.messageHandlers.hc &&
      typeof window.webkit.messageHandlers.hc.postMessage === "function"
    ) {
      window.webkit.messageHandlers.hc.postMessage(JSON.stringify(msg));
      return true;
    }
    return false;
  }

  function emitWidgetAction(widgetKind, action, payload) {
    const hc = window.heyComputer;
    if (hc && typeof hc.widgetAction === "function") {
      hc.widgetAction({
        widgetKind: widgetKind,
        action: action,
        payload: payload || {}
      });
      return;
    }
    hostPost({
      type: "widget_action",
      widgetKind: widgetKind,
      action: action,
      payload: payload || {}
    });
  }

  function saveJournalTask(markdownLine, mode, journalPath) {
    const hc = window.heyComputer;
    if (hc && typeof hc.saveToVault === "function") {
      hc.saveToVault({
        markdown: markdownLine,
        mode: mode || "prepend_task",
        title: journalPath || "Journal Task"
      });
      return;
    }
    hostPost({
      type: "save_vault",
      markdown: markdownLine,
      mode: mode || "prepend_task",
      title: journalPath || "Journal Task"
    });
  }

  /* Single-line low-clutter widget shell */
  function buildWidgetShell(widget, rightMetaText) {
    const kind = widget.kind || widget.type || "unknown";
    const card = el("section", "hc-widget hc-widget-" + kind);
    if (widget.id) card.dataset.widgetId = String(widget.id);

    const header = el("header", "widget-header");
    header.appendChild(el("h3", "widget-title", widget.title || "Widget"));

    const headerRight = el("div", "widget-header-right");
    if (rightMetaText) {
      headerRight.appendChild(el("span", "", rightMetaText));
    }
    header.appendChild(headerRight);

    const body = el("div", "widget-body");
    card.appendChild(header);
    card.appendChild(body);

    return { card: card, header: header, headerRight: headerRight, body: body };
  }

  /* ------------------------------------------------------------------------
     1. calendar_agenda — Flat Hairline Timeline + Hover Actions
     ------------------------------------------------------------------------ */
  function renderCalendarAgenda(widget, data) {
    const events = Array.isArray(data.events) ? data.events : [];
    const shell = buildWidgetShell(widget, data.timezone || "");

    const conflictNote = data.conflictNote || data.conflict_note;
    if (conflictNote) {
      const banner = el("div", "agenda-conflict-banner");
      banner.appendChild(el("span", "", "⚠ " + conflictNote));
      const resolveBtn = el("button", "w-btn", "Resolve");
      resolveBtn.type = "button";
      resolveBtn.addEventListener("click", function () {
        triggerPrompt(
          "Propose a schedule adjustment to resolve this calendar conflict: " + conflictNote
        );
      });
      banner.appendChild(resolveBtn);
      shell.body.appendChild(banner);
    }

    const list = el("div", "agenda-list");

    events.forEach(function (ev) {
      const cal = ev.calendar === "personal" ? "personal" : "work";
      const status = ev.status || "confirmed";
      const row = el("div", "w-row agenda-item");
      row.dataset.calendar = cal;
      row.dataset.status = status;

      const bar = el("div", "agenda-bar");

      const timeCol = el("div", "agenda-time-col");
      timeCol.appendChild(
        el("span", "", (ev.start || "—") + (ev.end ? "–" + ev.end : ""))
      );
      timeCol.appendChild(
        el("span", "agenda-cal-label", status !== "confirmed" ? cal + " · " + status : cal)
      );

      const main = el("div", "agenda-main");
      const titleRow = el("div", "agenda-title-row");
      const titleLeft = el("div", "agenda-title-left");
      titleLeft.appendChild(el("span", "agenda-event-title", ev.title || "Untitled event"));

      const meetUrl = ev.meetUrl || ev.meet_url;
      if (meetUrl) {
        const meetLink = el("a", "meet-chip", "Join Meet ↗");
        meetLink.href = meetUrl;
        meetLink.target = "_blank";
        meetLink.rel = "noopener noreferrer";
        titleLeft.appendChild(meetLink);
      }

      const actions = el("div", "row-hover-actions");
      const prepBtn = el("button", "w-btn", "Prep Brief");
      prepBtn.type = "button";
      prepBtn.addEventListener("click", function () {
        triggerPrompt(
          "Prepare a concise briefing and talking points for \"" +
            (ev.title || "meeting") +
            "\" (" +
            (ev.start || "") +
            "–" +
            (ev.end || "") +
            ")."
        );
      });

      const bufferBtn = el("button", "w-btn", "+15m Buffer");
      bufferBtn.type = "button";
      bufferBtn.addEventListener("click", function () {
        triggerPrompt(
          "Add a 15-minute transition buffer after \"" +
            (ev.title || "meeting") +
            "\" at " +
            (ev.end || ev.start || "its end time") +
            " and check for conflicts."
        );
      });

      actions.appendChild(prepBtn);
      actions.appendChild(bufferBtn);
      titleRow.appendChild(titleLeft);
      titleRow.appendChild(actions);
      main.appendChild(titleRow);

      const subParts = [];
      if (ev.location) subParts.push(ev.location);
      const attendees = Array.isArray(ev.attendees) ? ev.attendees : [];
      const attNames = attendees
        .map(function (a) { return typeof a === "string" ? a : (a.name || a.email || ""); })
        .filter(Boolean);
      if (attNames.length > 0) subParts.push(attNames.join(", "));
      if (subParts.length > 0) {
        main.appendChild(el("div", "agenda-subline", subParts.join(" · ")));
      }

      const travelNote = ev.travelNote || ev.travel_note;
      if (travelNote) {
        main.appendChild(el("div", "agenda-travel-note", "↳ " + travelNote));
      }

      row.appendChild(bar);
      row.appendChild(timeCol);
      row.appendChild(main);
      list.appendChild(row);
    });

    shell.body.appendChild(list);
    return shell.card;
  }

  /* ------------------------------------------------------------------------
     2. transit_board — Flat Station Board + Hover Remind
     ------------------------------------------------------------------------ */
  function detectLineCategory(route) {
    const raw = String(route.category || "").toUpperCase();
    if (raw === "U" || raw === "S" || raw === "ICE" || raw === "REGIO") return raw;
    const line = String(route.line || "").toUpperCase();
    if (line.startsWith("ICE") || line.startsWith("IC")) return "ICE";
    if (line.startsWith("U")) return "U";
    if (line.startsWith("S")) return "S";
    if (line.startsWith("RE") || line.startsWith("RB")) return "REGIO";
    return "OTHER";
  }

  function formatPlatform(platform) {
    if (!platform) return "";
    const s = String(platform).trim();
    if (/^(pl\.|gl\.|platform|gleis|track)/i.test(s)) return s;
    return "Pl. " + s;
  }

  function renderTransitBoard(widget, data) {
    const origin = data.origin || "Origin";
    const destination = data.destination || "Destination";
    const routes = Array.isArray(data.routes) ? data.routes : [];

    const shell = buildWidgetShell(widget, "");
    const updatedSpan = el(
      "span",
      "",
      "Updated " + (data.updatedAt || data.updated_at || "live")
    );
    const refreshBtn = el("button", "w-btn w-btn-ghost", "↻ Refresh");
    refreshBtn.type = "button";
    refreshBtn.addEventListener("click", function () {
      const now = new Date();
      const hh = String(now.getHours()).padStart(2, "0");
      const mm = String(now.getMinutes()).padStart(2, "0");
      const ss = String(now.getSeconds()).padStart(2, "0");
      updatedSpan.textContent = "Updated " + hh + ":" + mm + ":" + ss;
      emitWidgetAction("transit_board", "refresh", {
        origin: origin,
        destination: destination
      });
    });

    shell.headerRight.appendChild(updatedSpan);
    shell.headerRight.appendChild(refreshBtn);

    const list = el("div", "");

    routes.forEach(function (route) {
      const row = el("div", "w-row transit-row");
      const main = el("div", "transit-row-main");

      const left = el("div", "transit-left");
      const badge = el("span", "line-badge", route.line || "—");
      badge.dataset.cat = detectLineCategory(route);

      const timesText =
        (route.departure || "—") +
        (route.arrival ? " → " + route.arrival : "") +
        (route.duration ? " (" + route.duration + ")" : "");
      left.appendChild(badge);
      left.appendChild(el("span", "transit-times", timesText));
      if (route.direction) {
        left.appendChild(el("span", "w-muted", "→ " + route.direction));
      }

      const right = el("div", "transit-right");
      const hoverActions = el("div", "row-hover-actions");
      const remindBtn = el("button", "w-btn", "Remind 10m Before");
      remindBtn.type = "button";
      remindBtn.addEventListener("click", function () {
        triggerPrompt(
          "Schedule a timed reminder 10 minutes before the " +
            (route.departure || "") +
            " " +
            (route.line || "train") +
            " departure from " +
            origin +
            " to " +
            destination +
            "."
        );
      });
      hoverActions.appendChild(remindBtn);
      right.appendChild(hoverActions);

      const plat = formatPlatform(route.platform);
      if (plat) right.appendChild(el("span", "w-muted", plat));

      const delay = Number(
        route.delayMins !== undefined ? route.delayMins : (route.delay_mins || 0)
      );
      let delayLabel = "On time";
      let delayClass = "delay-pill is-ontime";
      if (delay < 0) {
        delayLabel = delay + " min";
      } else if (delay >= 4) {
        delayLabel = "+" + delay + " min";
        delayClass = "delay-pill is-delayed";
      } else if (delay > 0) {
        delayLabel = "+" + delay + " min";
        delayClass = "delay-pill is-minor";
      }
      right.appendChild(el("span", delayClass, delayLabel));

      main.appendChild(left);
      main.appendChild(right);
      row.appendChild(main);

      const stops = Array.isArray(route.stops) ? route.stops : [];
      const statusNote = route.statusNote || route.status_note || "";
      let stopsDrawer = null;

      if (statusNote || stops.length > 0) {
        const subrow = el("div", "transit-subrow");
        subrow.appendChild(el("span", "", statusNote));

        if (stops.length > 0) {
          stopsDrawer = el("div", "transit-stops");
          stopsDrawer.hidden = true;
          stops.forEach(function (stop) {
            const stopText =
              typeof stop === "string"
                ? stop
                : (stop.time ? stop.time + " " : "") + (stop.name || "");
            stopsDrawer.appendChild(el("span", "transit-stop-chip", stopText));
          });

          const stopsBtn = el("button", "w-btn w-btn-ghost", "▾ " + stops.length + " stops");
          stopsBtn.type = "button";
          stopsBtn.addEventListener("click", function () {
            const nextHidden = !stopsDrawer.hidden;
            stopsDrawer.hidden = nextHidden;
            stopsBtn.textContent = (nextHidden ? "▾ " : "▴ ") + stops.length + " stops";
          });
          subrow.appendChild(stopsBtn);
        }

        row.appendChild(subrow);
        if (stopsDrawer) row.appendChild(stopsDrawer);
      }

      list.appendChild(row);
    });

    shell.body.appendChild(list);
    return shell.card;
  }

  /* ------------------------------------------------------------------------
     3. tasks_journal — Hairline Two-Column Vault Note + Google Tasks
     ------------------------------------------------------------------------ */
  function defaultTodayJournalPath() {
    if (
      window.__HC_BOOT__ &&
      typeof window.__HC_BOOT__.todayJournalPath === "string" &&
      window.__HC_BOOT__.todayJournalPath
    ) {
      return window.__HC_BOOT__.todayJournalPath;
    }
    const now = new Date();
    const y = String(now.getFullYear());
    const m = String(now.getMonth() + 1).padStart(2, "0");
    const d = String(now.getDate()).padStart(2, "0");
    return "Journal/" + y + "-" + m + "-" + d + ".md";
  }

  function renderTasksJournal(widget, data) {
    const journalPath = data.journalPath || data.journal_path || defaultTodayJournalPath();
    const journalTasks = (Array.isArray(data.journalTasks) ? data.journalTasks : []).map(
      function (t, i) {
        return {
          id: t.id || "jt-" + i,
          text: t.text || "",
          done: Boolean(t.done),
          tag: t.tag || ""
        };
      }
    );
    const datedTasks = (Array.isArray(data.datedTasks) ? data.datedTasks : []).map(
      function (t, i) {
        return {
          id: t.id || "dt-" + i,
          text: t.text || "",
          due: t.due || "",
          done: Boolean(t.done),
          list: t.list || ""
        };
      }
    );

    const shell = buildWidgetShell(widget, journalPath);
    const grid = el("div", "tasks-grid");

    /* Left Column: Vault Daily Note */
    const vaultPane = el("div", "tasks-pane");
    const vaultHeader = el("div", "tasks-pane-header");
    vaultHeader.appendChild(el("span", "tasks-pane-title", "Vault Daily Note"));
    const vaultCount = el("span", "", "");
    vaultHeader.appendChild(vaultCount);
    vaultPane.appendChild(vaultHeader);

    const vaultList = el("div", "task-items");

    function updateVaultCount() {
      const done = journalTasks.filter(function (t) { return t.done; }).length;
      vaultCount.textContent = done + "/" + journalTasks.length;
    }

    function createJournalRow(item) {
      const row = el("div", "task-row" + (item.done ? " is-done" : ""));
      const label = el("label", "task-label");
      const cb = document.createElement("input");
      cb.type = "checkbox";
      cb.checked = item.done;
      cb.addEventListener("change", function () {
        item.done = cb.checked;
        row.classList.toggle("is-done", item.done);
        updateVaultCount();
        emitWidgetAction("tasks_journal", "toggle_journal_task", {
          id: item.id,
          text: item.text,
          done: item.done,
          journalPath: journalPath
        });
      });

      label.appendChild(cb);
      label.appendChild(el("span", "task-text", item.text));
      row.appendChild(label);

      if (item.tag) {
        const tagText = String(item.tag).startsWith("#") ? item.tag : "#" + item.tag;
        row.appendChild(el("span", "task-tag", tagText));
      }
      return row;
    }

    journalTasks.forEach(function (item) {
      vaultList.appendChild(createJournalRow(item));
    });
    updateVaultCount();
    vaultPane.appendChild(vaultList);

    const quickForm = el("form", "journal-quick-add");
    const quickInput = el("input", "journal-input");
    quickInput.type = "text";
    quickInput.placeholder = "+ Quick Add to Journal…";
    quickInput.addEventListener("keydown", function (ev) {
      if (ev.key === "Escape") {
        ev.preventDefault();
        ev.stopPropagation();
        quickInput.blur();
      }
    });
    const quickBtn = el("button", "w-btn w-btn-primary", "Add");
    quickBtn.type = "submit";

    quickForm.addEventListener("submit", function (ev) {
      ev.preventDefault();
      const text = quickInput.value.trim();
      if (!text) return;
      const newItem = {
        id: "jt-new-" + Date.now(),
        text: text,
        done: false,
        tag: ""
      };
      journalTasks.unshift(newItem);
      vaultList.insertBefore(createJournalRow(newItem), vaultList.firstChild);
      updateVaultCount();
      quickInput.value = "";
      saveJournalTask("- [ ] " + text, "prepend_task", journalPath);
    });

    quickForm.appendChild(quickInput);
    quickForm.appendChild(quickBtn);
    vaultPane.appendChild(quickForm);

    /* Right Column: Dated Google Tasks */
    const gtasksPane = el("div", "tasks-pane");
    const gtasksHeader = el("div", "tasks-pane-header");
    gtasksHeader.appendChild(el("span", "tasks-pane-title", "Google Tasks"));
    const gtasksCount = el("span", "", "");
    gtasksHeader.appendChild(gtasksCount);
    gtasksPane.appendChild(gtasksHeader);

    const gtasksList = el("div", "task-items");

    function updateGtasksCount() {
      const open = datedTasks.filter(function (t) { return !t.done; }).length;
      gtasksCount.textContent = open + " open";
    }

    datedTasks.forEach(function (item) {
      const row = el("div", "task-row" + (item.done ? " is-done" : ""));
      const label = el("label", "task-label");
      const cb = document.createElement("input");
      cb.type = "checkbox";
      cb.checked = item.done;
      cb.addEventListener("change", function () {
        item.done = cb.checked;
        row.classList.toggle("is-done", item.done);
        updateGtasksCount();
        emitWidgetAction("tasks_journal", "toggle_dated_task", {
          id: item.id,
          text: item.text,
          done: item.done
        });
      });

      label.appendChild(cb);
      label.appendChild(el("span", "task-text", item.text));
      row.appendChild(label);

      if (item.due) {
        row.appendChild(el("span", "due-chip", item.due));
      }
      gtasksList.appendChild(row);
    });
    updateGtasksCount();
    gtasksPane.appendChild(gtasksList);

    grid.appendChild(vaultPane);
    grid.appendChild(gtasksPane);
    shell.body.appendChild(grid);
    return shell.card;
  }

  /* ------------------------------------------------------------------------
     4. dev_triage — Flat Linear Issues & GitLab Merge Requests
     ------------------------------------------------------------------------ */
  function normalizeStageStatus(raw) {
    const s = String(raw || "").toLowerCase();
    if (s === "passed" || s === "success" || s === "ok") return { key: "passed", sym: "✓" };
    if (s === "failed" || s === "error") return { key: "failed", sym: "✗" };
    if (s === "running" || s === "pending") return { key: "running", sym: "◌" };
    return { key: "other", sym: "–" };
  }

  function formatMrIid(iid) {
    const s = String(iid || "").trim();
    if (!s) return "!—";
    return s.startsWith("!") ? s : "!" + s;
  }

  function renderDevTriage(widget, data) {
    const issues = Array.isArray(data.issues) ? data.issues : [];
    const mergeRequests = Array.isArray(data.mergeRequests || data.merge_requests)
      ? (data.mergeRequests || data.merge_requests)
      : [];

    const shell = buildWidgetShell(
      widget,
      issues.length + " issues · " + mergeRequests.length + " MRs"
    );

    const issuesSec = el("div", "triage-section");
    issuesSec.appendChild(el("div", "triage-section-label", "Linear Issues"));

    issues.forEach(function (issue) {
      const row = el("div", "w-row issue-row");
      const top = el("div", "issue-top");
      const idGroup = el("div", "issue-id-group");

      const prioDot = el("span", "prio-dot");
      prioDot.dataset.prio = String(issue.priority || "medium").toLowerCase();
      prioDot.title = "Priority: " + (issue.priority || "medium");
      idGroup.appendChild(prioDot);

      const ident = issue.url
        ? el("a", "issue-ident", issue.identifier || issue.id)
        : el("span", "issue-ident", issue.identifier || issue.id);
      if (issue.url) {
        ident.href = issue.url;
        ident.target = "_blank";
        ident.rel = "noopener noreferrer";
      }
      idGroup.appendChild(ident);
      idGroup.appendChild(el("span", "issue-title", issue.title || ""));

      const rightGroup = el("div", "transit-right");
      const hoverActions = el("div", "row-hover-actions");
      const statusLabel = el("span", "w-pill", issue.status || "Todo");

      const sumBtn = el("button", "w-btn", "Summarize");
      sumBtn.type = "button";
      sumBtn.addEventListener("click", function () {
        triggerPrompt(
          "Summarize Linear issue " +
            (issue.identifier || issue.id) +
            " (\"" +
            (issue.title || "") +
            "\") including recent comments and acceptance criteria."
        );
      });

      const moveBtn = el("button", "w-btn", "Move to Review");
      moveBtn.type = "button";
      moveBtn.addEventListener("click", function () {
        statusLabel.textContent = "In Review";
        emitWidgetAction("dev_triage", "move_issue_review", {
          identifier: issue.identifier || issue.id,
          title: issue.title || ""
        });
      });

      hoverActions.appendChild(sumBtn);
      hoverActions.appendChild(moveBtn);
      rightGroup.appendChild(hoverActions);
      rightGroup.appendChild(statusLabel);

      top.appendChild(idGroup);
      top.appendChild(rightGroup);
      row.appendChild(top);

      const metaParts = [];
      if (issue.project) metaParts.push(issue.project);
      if (issue.assignee) {
        metaParts.push(
          String(issue.assignee).indexOf("@") !== -1
            ? String(issue.assignee)
            : "@" + issue.assignee
        );
      }
      if (metaParts.length > 0) {
        row.appendChild(el("div", "issue-bottom", metaParts.join(" · ")));
      }

      issuesSec.appendChild(row);
    });

    const mrSec = el("div", "triage-section");
    mrSec.appendChild(el("div", "triage-section-label", "GitLab Merge Requests"));

    mergeRequests.forEach(function (mr) {
      const row = el("div", "w-row mr-row");
      const top = el("div", "mr-top");
      const idGroup = el("div", "issue-id-group");
      const iidLabel = formatMrIid(mr.iid || mr.id);

      const iidNode = mr.url
        ? el("a", "mr-iid", iidLabel)
        : el("span", "mr-iid", iidLabel);
      if (mr.url) {
        iidNode.href = mr.url;
        iidNode.target = "_blank";
        iidNode.rel = "noopener noreferrer";
      }
      if (mr.repo) idGroup.appendChild(el("span", "w-muted", mr.repo));
      idGroup.appendChild(iidNode);
      idGroup.appendChild(el("span", "mr-title", mr.title || ""));
      top.appendChild(idGroup);

      if (mr.approvals !== undefined && mr.approvals !== null) {
        const appLabel =
          typeof mr.approvals === "number"
            ? "✓ " + mr.approvals
            : "✓ " + String(mr.approvals);
        top.appendChild(el("span", "w-muted", appLabel));
      }
      row.appendChild(top);

      const bottom = el("div", "mr-bottom");
      const srcBranch = mr.sourceBranch || mr.source_branch || "feature";
      const tgtBranch = mr.targetBranch || mr.target_branch || "main";
      bottom.appendChild(el("span", "", srcBranch + " → " + tgtBranch));

      const pipeline = mr.pipeline || {};
      const stages = Array.isArray(pipeline.stages) ? pipeline.stages : [];
      const stagesWrap = el("div", "pipeline-stages");

      stages.forEach(function (st) {
        const norm = normalizeStageStatus(st.status);
        const sp = el("span", "stage-pill", (st.name || "stage") + " " + norm.sym);
        sp.dataset.status = norm.key;
        stagesWrap.appendChild(sp);
      });

      const failedJob = pipeline.failedJob || pipeline.failed_job;
      let failureDrawer = null;

      if (failedJob) {
        const toggleLogBtn = el(
          "button",
          "w-btn w-btn-danger",
          "▴ " + (failedJob.name || "Failed job")
        );
        toggleLogBtn.type = "button";

        failureDrawer = el("div", "ci-failure-drawer");
        failureDrawer.appendChild(el("pre", "ci-log-snippet", failedJob.snippet || ""));

        const diagBtn = el("button", "w-btn w-btn-primary", "Diagnose CI Failure");
        diagBtn.type = "button";
        diagBtn.addEventListener("click", function () {
          triggerPrompt(
            "Diagnose the failing GitLab CI job \"" +
              (failedJob.name || "test") +
              "\" on MR " +
              iidLabel +
              " (" +
              srcBranch +
              " → " +
              tgtBranch +
              ") and propose a fix:\n\n```\n" +
              (failedJob.snippet || "") +
              "\n```"
          );
        });
        failureDrawer.appendChild(diagBtn);

        toggleLogBtn.addEventListener("click", function () {
          const nextHidden = !failureDrawer.hidden;
          failureDrawer.hidden = nextHidden;
          toggleLogBtn.textContent =
            (nextHidden ? "▾ " : "▴ ") + (failedJob.name || "Failed job");
        });
        stagesWrap.appendChild(toggleLogBtn);
      }

      bottom.appendChild(stagesWrap);
      row.appendChild(bottom);
      if (failureDrawer) row.appendChild(failureDrawer);
      mrSec.appendChild(row);
    });

    shell.body.appendChild(issuesSec);
    shell.body.appendChild(mrSec);
    return shell.card;
  }

  /* ------------------------------------------------------------------------
     5. hue_rooms — Philips Hue Room Control
     ------------------------------------------------------------------------ */
  function mirekLabel(mirek) {
    const m = Number(mirek) || 310;
    if (m <= 265) return { label: "Cool", mirek: m, hex: "#8ECAE6" };
    if (m <= 345) return { label: "Neutral", mirek: m, hex: "#E9C46A" };
    return { label: "Warm", mirek: m, hex: "#F4A261" };
  }

  function nextMirekStop(mirek) {
    const m = Number(mirek) || 310;
    if (m <= 265) return 320;
    if (m <= 345) return 410;
    return 235;
  }

  function applyScenePreset(sceneName, rooms) {
    const name = String(sceneName || "").toLowerCase();
    rooms.forEach(function (r, idx) {
      if (name === "all off") {
        r.on = false;
        r.brightness = 0;
      } else if (name === "focus") {
        r.on = true;
        r.brightness = idx === 0 ? 90 : idx === 1 ? 62 : 45;
        r.tempMirek = idx === 0 ? 235 : 275;
      } else if (name === "warm paper") {
        r.on = true;
        r.brightness = idx === 0 ? 76 : idx === 1 ? 65 : 38;
        r.tempMirek = 355;
      } else if (name === "evening relax") {
        r.on = idx !== 2;
        r.brightness = r.on ? (idx === 1 ? 52 : 34) : 0;
        r.tempMirek = 415;
      } else if (name === "nightlight") {
        r.on = idx === 1 || idx === 3;
        r.brightness = r.on ? 12 : 0;
        r.tempMirek = 450;
      } else {
        r.on = true;
        r.brightness = Math.max(30, r.brightness || 60);
      }
    });
  }

  function renderHueRooms(widget, data) {
    const scenes = Array.isArray(data.scenes) && data.scenes.length
      ? data.scenes
      : ["Focus", "Warm Paper", "Evening Relax", "Nightlight", "All Off"];
    let activeScene = data.activeScene || data.active_scene || scenes[0];

    const rooms = (Array.isArray(data.rooms) ? data.rooms : []).map(function (r, idx) {
      return {
        id: r.id || "room-" + idx,
        name: r.name || "Room " + (idx + 1),
        on: Boolean(r.on),
        brightness: Number(r.brightness || 0),
        tempMirek: Number(r.tempMirek || r.temp_mirek || 320),
        accentHex: r.accentHex || r.accent_hex || "#D0A215"
      };
    });

    const shell = buildWidgetShell(widget, "");
    const summarySpan = el("span", "", "");
    shell.headerRight.appendChild(summarySpan);

    const scenesBar = el("div", "hue-scenes-bar");
    const roomDomRefs = [];

    function refreshSummary() {
      const active = rooms.filter(function (r) { return r.on && r.brightness > 0; });
      const avg = active.length
        ? Math.round(
            active.reduce(function (acc, r) { return acc + r.brightness; }, 0) / active.length
          )
        : 0;
      summarySpan.textContent =
        active.length + "/" + rooms.length + " on" + (active.length ? " · " + avg + "%" : "");
    }

    function syncRoomCard(ref) {
      const r = ref.room;
      const isLit = r.on && r.brightness > 0;
      const warmth = mirekLabel(r.tempMirek);
      ref.card.classList.toggle("is-off", !isLit);
      ref.card.style.setProperty("--room-accent", r.accentHex || warmth.hex);
      ref.switchBtn.setAttribute("aria-checked", isLit ? "true" : "false");
      ref.slider.value = String(isLit ? r.brightness : 0);
      ref.pct.textContent = isLit ? r.brightness + "%" : "Off";
      ref.tempBtn.textContent = warmth.label + " · " + r.tempMirek + "M";
      refreshSummary();
    }

    scenes.forEach(function (scene) {
      const pill = el(
        "button",
        "hue-scene-pill" + (scene === activeScene ? " is-active" : ""),
        scene
      );
      pill.type = "button";
      pill.addEventListener("click", function () {
        activeScene = scene;
        Array.prototype.forEach.call(scenesBar.children, function (c) {
          c.classList.remove("is-active");
        });
        pill.classList.add("is-active");
        applyScenePreset(scene, rooms);
        roomDomRefs.forEach(syncRoomCard);
        emitWidgetAction("hue_rooms", "activate_scene", {
          scene: scene,
          room: data.room || null,
          rooms: rooms.map(function (r) { return r.name; })
        });
      });
      scenesBar.appendChild(pill);
    });

    const grid = el("div", "hue-rooms-grid");

    rooms.forEach(function (room) {
      const card = el("div", "hue-room-card");
      const top = el("div", "hue-room-top");
      const nameWrap = el("div", "hue-room-name-wrap");
      nameWrap.appendChild(el("span", "hue-swatch"));
      nameWrap.appendChild(el("span", "hue-room-name", room.name));

      const switchBtn = el("button", "hue-switch");
      switchBtn.type = "button";
      switchBtn.setAttribute("role", "switch");
      switchBtn.title = "Toggle " + room.name;

      top.appendChild(nameWrap);
      top.appendChild(switchBtn);

      const sliderRow = el("div", "hue-slider-row");
      const slider = el("input", "hue-slider");
      slider.type = "range";
      slider.min = "0";
      slider.max = "100";
      const pct = el("span", "hue-pct", "");
      sliderRow.appendChild(slider);
      sliderRow.appendChild(pct);

      const bottom = el("div", "hue-room-bottom");
      bottom.appendChild(el("span", "", "Warmth"));
      const tempBtn = el("button", "temp-pill", "");
      tempBtn.type = "button";
      bottom.appendChild(tempBtn);

      card.appendChild(top);
      card.appendChild(sliderRow);
      card.appendChild(bottom);
      grid.appendChild(card);

      const ref = {
        room: room,
        card: card,
        switchBtn: switchBtn,
        slider: slider,
        pct: pct,
        tempBtn: tempBtn
      };
      roomDomRefs.push(ref);
      syncRoomCard(ref);

      switchBtn.addEventListener("click", function () {
        room.on = !(room.on && room.brightness > 0);
        if (room.on && room.brightness === 0) room.brightness = 65;
        syncRoomCard(ref);
        emitWidgetAction("hue_rooms", "toggle_room", {
          room: room.name,
          roomName: room.name,
          roomId: room.id,
          on: room.on,
          brightness: room.brightness
        });
      });

      slider.addEventListener("input", function () {
        const val = Number(slider.value);
        room.brightness = val;
        room.on = val > 0;
        syncRoomCard(ref);
      });

      slider.addEventListener("change", function () {
        emitWidgetAction("hue_rooms", "set_brightness", {
          room: room.name,
          roomName: room.name,
          roomId: room.id,
          on: room.on,
          brightness: room.brightness
        });
      });

      tempBtn.addEventListener("click", function () {
        room.tempMirek = nextMirekStop(room.tempMirek);
        syncRoomCard(ref);
        emitWidgetAction("hue_rooms", "set_temp", {
          room: room.name,
          roomName: room.name,
          roomId: room.id,
          tempMirek: room.tempMirek
        });
      });
    });

    shell.body.appendChild(scenesBar);
    shell.body.appendChild(grid);
    return shell.card;
  }

  /* ------------------------------------------------------------------------
     6. distill_diff — Periodic Memory & Skill Distillation Review (#30)
     ------------------------------------------------------------------------ */
  function renderDistillDiff(widget, data) {
    const usedChars = Number(data.memoryUsedChars || data.memory_used_chars || 2410);
    const maxChars = Number(data.memoryMaxChars || data.memory_max_chars || 4000);
    const targetFile =
      data.targetFile || data.target_file || "$XDG_STATE_HOME/hey-computer/memory.md";
    const skippedTurns = Number(
      data.skippedScheduledTurns !== undefined
        ? data.skippedScheduledTurns
        : (data.skipped_scheduled_turns || 0)
    );
    const hunks = (Array.isArray(data.memoryHunks || data.memory_hunks)
      ? (data.memoryHunks || data.memory_hunks)
      : []
    ).map(function (h, idx) {
      return {
        id: h.id || "hunk-" + idx,
        kind: String(h.kind || "add").toLowerCase(),
        section: h.section || "Memory",
        before: h.before || "",
        after: h.after || "",
        reason: h.reason || "",
        accepted: true
      };
    });

    const skillDraft = data.skillDraft || data.skill_draft || null;
    let includeSkill = Boolean(skillDraft);

    const shell = buildWidgetShell(
      widget,
      skippedTurns > 0 ? skippedTurns + " scheduled turns skipped" : targetFile
    );

    const meterBox = el("div", "distill-meter-box");
    const meterTop = el("div", "distill-meter-top");
    const meterLabel = el("span", "", "");
    const meterProjected = el("span", "w-muted", "");
    meterTop.appendChild(meterLabel);
    meterTop.appendChild(meterProjected);

    const barTrack = el("div", "distill-bar-track");
    const barFill = el("div", "distill-bar-fill");
    barTrack.appendChild(barFill);
    meterBox.appendChild(meterTop);
    meterBox.appendChild(barTrack);
    shell.body.appendChild(meterBox);

    const hunksContainer = el("div", "");
    const footerSummary = el("span", "", "");

    function updateDistillMetrics() {
      let delta = 0;
      let acceptedCount = 0;
      hunks.forEach(function (h) {
        if (h.accepted) {
          acceptedCount += 1;
          delta += (h.after ? h.after.length : 0) - (h.before ? h.before.length : 0);
        }
      });
      const projected = Math.max(0, usedChars + delta);
      const basePct = Math.min(100, Math.round((usedChars / maxChars) * 100));
      const projPct = Math.min(100, Math.round((projected / maxChars) * 100));

      meterLabel.textContent =
        "MEMORY: " +
        usedChars.toLocaleString() +
        " / " +
        maxChars.toLocaleString() +
        " chars · " +
        basePct +
        "%";
      const sign = delta >= 0 ? "+" : "";
      meterProjected.textContent =
        "→ " + projected.toLocaleString() + " chars (" + sign + delta + ")";
      barFill.style.width = projPct + "%";

      footerSummary.textContent =
        acceptedCount +
        "/" +
        hunks.length +
        " hunks" +
        (skillDraft ? (includeSkill ? " + 1 skill draft" : "") : "") +
        " selected";
    }

    hunks.forEach(function (hunk) {
      const row = el("div", "w-row distill-hunk");
      const head = el("div", "distill-hunk-head");
      const left = el("div", "transit-right");

      const badge = el("span", "hunk-kind-badge", hunk.kind);
      badge.dataset.kind = hunk.kind;
      left.appendChild(badge);
      left.appendChild(el("strong", "", hunk.section));

      const toggleBtn = el("button", "w-btn w-btn-primary", "✓ Accept");
      toggleBtn.type = "button";
      toggleBtn.addEventListener("click", function () {
        hunk.accepted = !hunk.accepted;
        row.classList.toggle("is-skipped", !hunk.accepted);
        toggleBtn.className = hunk.accepted ? "w-btn w-btn-primary" : "w-btn";
        toggleBtn.textContent = hunk.accepted ? "✓ Accept" : "Skipped";
        updateDistillMetrics();
      });

      head.appendChild(left);
      head.appendChild(toggleBtn);
      row.appendChild(head);

      const diffLines = el("div", "distill-diff-lines");
      if (hunk.before) {
        String(hunk.before)
          .split("\n")
          .forEach(function (ln) {
            diffLines.appendChild(el("div", "diff-line is-del", "- " + ln));
          });
      }
      if (hunk.after) {
        String(hunk.after)
          .split("\n")
          .forEach(function (ln) {
            diffLines.appendChild(el("div", "diff-line is-add", "+ " + ln));
          });
      }
      row.appendChild(diffLines);

      if (hunk.reason) {
        row.appendChild(el("div", "distill-reason", hunk.reason));
      }

      hunksContainer.appendChild(row);
    });
    shell.body.appendChild(hunksContainer);

    if (skillDraft) {
      const skillBox = el("div", "skill-draft-box");
      const skillTop = el("div", "issue-top");
      const skillInfo = el("div", "issue-id-group");
      skillInfo.appendChild(
        el("strong", "", skillDraft.path || ("skills/" + (skillDraft.name || "draft") + "/SKILL.md"))
      );
      skillInfo.appendChild(
        el("span", "w-pill", (skillDraft.occurrences || 3) + "× repeated")
      );

      const skillControls = el("div", "transit-right");
      const previewPre = el(
        "pre",
        "skill-draft-preview",
        skillDraft.previewMarkdown || skillDraft.preview_markdown || ""
      );
      previewPre.hidden = true;

      const previewBtn = el("button", "w-btn w-btn-ghost", "▾ Preview SKILL.md");
      previewBtn.type = "button";
      previewBtn.addEventListener("click", function () {
        previewPre.hidden = !previewPre.hidden;
        previewBtn.textContent = previewPre.hidden ? "▾ Preview SKILL.md" : "▴ Hide SKILL.md";
      });

      const includeToggle = el("button", "w-btn w-btn-primary", "✓ Include");
      includeToggle.type = "button";
      includeToggle.addEventListener("click", function () {
        includeSkill = !includeSkill;
        includeToggle.className = includeSkill ? "w-btn w-btn-primary" : "w-btn";
        includeToggle.textContent = includeSkill ? "✓ Include" : "Skipped";
        updateDistillMetrics();
      });

      skillControls.appendChild(previewBtn);
      skillControls.appendChild(includeToggle);
      skillTop.appendChild(skillInfo);
      skillTop.appendChild(skillControls);
      skillBox.appendChild(skillTop);

      if (skillDraft.summary) {
        skillBox.appendChild(el("div", "w-muted", skillDraft.summary));
      }
      skillBox.appendChild(previewPre);
      shell.body.appendChild(skillBox);
    }

    updateDistillMetrics();

    const footer = el("footer", "widget-footer");
    footer.appendChild(footerSummary);
    const approveBtn = el("button", "w-btn w-btn-primary", "Approve Selected Changes");
    approveBtn.type = "button";
    approveBtn.addEventListener("click", function () {
      const acceptedHunks = hunks.filter(function (h) { return h.accepted; });
      const acceptedIds = acceptedHunks.map(function (h) { return h.id; });
      approveBtn.disabled = true;
      approveBtn.textContent = "Applying…";
      emitWidgetAction("distill_diff", "approve_changes", {
        widgetId: widget.id || null,
        targetFile: targetFile,
        acceptedHunks: acceptedIds,
        hunks: acceptedHunks,
        memoryHunks: hunks,
        includeSkill: includeSkill,
        skillDraft: skillDraft,
        skillPath: skillDraft ? skillDraft.path : null
      });
    });
    onWidgetAck(shell.card, function (ev) {
      const d = ev && ev.detail ? ev.detail : {};
      if (d.widgetKind === "distill_diff" && d.action === "approve_changes") {
        if (d.ok === false) {
          approveBtn.disabled = false;
          approveBtn.textContent = "Approve Selected Changes";
        } else {
          approveBtn.disabled = true;
          approveBtn.textContent = "Approved ✓";
        }
      }
    });
    footer.appendChild(approveBtn);
    shell.card.appendChild(footer);

    return shell.card;
  }

  /* ------------------------------------------------------------------------
     6b. day_plan — Interactive Morning Brief & Day Plan Card
     ------------------------------------------------------------------------ */
  function dayPlanPlural(n, singular, plural) {
    return n + " " + (n === 1 ? singular : plural);
  }

  function formatChannelBadge(rawChannel) {
    const lower = String(rawChannel || "").trim().toLowerCase();
    if (lower === "whatsapp" || lower === "wa") return { key: "whatsapp", label: "WhatsApp" };
    if (lower === "signal") return { key: "signal", label: "Signal" };
    if (lower === "gmail" || lower === "mail" || lower === "email") {
      return { key: "gmail", label: lower === "gmail" ? "Gmail" : "Mail" };
    }
    if (lower === "slack") return { key: "slack", label: "Slack" };
    return { key: "other", label: rawChannel ? String(rawChannel) : "Message" };
  }

  function formatNudgeKind(rawKind) {
    const lower = String(rawKind || "unanswered").trim().toLowerCase();
    if (
      lower === "promised_followup" ||
      lower === "promised-followup" ||
      lower === "promised" ||
      lower === "open_loop"
    ) {
      return { key: "promised_followup", label: "Promised follow-up" };
    }
    if (lower === "follow_up" || lower === "followup" || lower === "follow-up") {
      return { key: "follow_up", label: "Follow up" };
    }
    if (lower === "outreach" || lower === "check_in" || lower === "check-in" || lower === "proactive") {
      return { key: "outreach", label: "Reach out" };
    }
    if (lower === "urgent") {
      return { key: "urgent", label: "Urgent" };
    }
    return { key: "unanswered", label: "Unanswered" };
  }

  function formatTaskSourceLabel(rawSource) {
    const lower = String(rawSource || "").trim().toLowerCase();
    if (lower === "gitlab") return "GitLab";
    if (lower === "linear") return "Linear";
    if (lower === "vault" || lower === "obsidian") return "Vault";
    if (lower === "gtasks" || lower === "google_tasks" || lower === "google-tasks") return "GTasks";
    if (lower === "personal") return "Personal";
    return rawSource ? String(rawSource) : "";
  }

  function getKnownActivatedDayPlanDates() {
    const set = new Set();
    const list = window.__HC_ACTIVATED_DAY_PLAN_DATES__;
    if (Array.isArray(list)) {
      list.forEach(function (d) {
        if (typeof d === "string" && d.trim()) set.add(d.trim());
      });
    }
    return set;
  }

  function renderDayPlan(widget, data) {
    const widgetId = widget.id ? String(widget.id) : ("day-plan-" + Date.now());
    const planDate = String(data.date || "").trim();
    const rawMode = String(data.mode || "workday").trim().toLowerCase();
    const isDayOff = rawMode === "day_off" || rawMode === "day-off" || rawMode === "dayoff";
    const modeKey = isDayOff ? "day_off" : "workday";
    const modeLabel = isDayOff ? "Day Off" : "Workday";
    const modeDetail = String(data.modeDetail || data.mode_detail || "").trim();
    const initialStatus = String(data.status || "proposed").trim().toLowerCase();
    const roterFaden = String(data.roterFaden || data.roter_faden || "").trim();

    const rawNudges = Array.isArray(data.replyNudges || data.reply_nudges)
      ? (data.replyNudges || data.reply_nudges)
      : [];
    const replyNudges = rawNudges.map(function (n, idx) {
      const sel = n.selected !== false;
      return {
        id: String(n.id || ("r" + (idx + 1))),
        channel: String(n.channel || ""),
        sender: String(n.sender || "Contact"),
        location: String(n.location || ""),
        age: String(n.age || ""),
        kind: String(n.kind || "unanswered"),
        summary: String(n.summary || ""),
        quote: String(n.quote || ""),
        selected: sel,
        initialSelected: sel
      };
    });

    const rawTasks = Array.isArray(data.tasks) ? data.tasks : [];
    const tasks = rawTasks.map(function (t, idx) {
      const sel = t.selected !== false;
      return {
        id: String(t.id || ("t" + (idx + 1))),
        title: String(t.title || ""),
        source: String(t.source || ""),
        ref: String(t.ref || ""),
        priority: String(t.priority || "medium"),
        destination: String(t.destination || ""),
        due: t.due ? String(t.due) : "",
        selected: sel,
        initialSelected: sel,
        subtasks: Array.isArray(t.subtasks)
          ? t.subtasks.map(function (s) { return String(s || "").trim(); }).filter(Boolean)
          : []
      };
    });

    const rawBlocks = Array.isArray(data.calendarBlocks || data.calendar_blocks)
      ? (data.calendarBlocks || data.calendar_blocks)
      : [];
    const calendarBlocks = rawBlocks.map(function (b, idx) {
      const sel = b.selected !== false;
      const cal = String(b.calendar || (isDayOff ? "personal" : "work")).toLowerCase() === "personal"
        ? "personal"
        : "work";
      return {
        id: String(b.id || ("b" + (idx + 1))),
        start: String(b.start || ""),
        end: String(b.end || ""),
        title: String(b.title || "Focus Block"),
        calendar: cal,
        transparency: String(b.transparency || (cal === "work" ? "opaque" : "")),
        taskRef: b.taskRef || b.task_ref || null,
        note: b.note ? String(b.note) : "",
        selected: sel,
        initialSelected: sel
      };
    });

    const rawDailyNote = data.dailyNote || data.daily_note || null;
    const dailyNote = rawDailyNote && typeof rawDailyNote === "object"
      ? {
          enabled: rawDailyNote.enabled !== false,
          initialEnabled: rawDailyNote.enabled !== false,
          path: String(rawDailyNote.path || defaultTodayJournalPath()),
          writeDayPlan:
            (rawDailyNote.writeDayPlan !== undefined
              ? rawDailyNote.writeDayPlan
              : rawDailyNote.write_day_plan) !== false,
          syncTodos:
            (rawDailyNote.syncTodos !== undefined
              ? rawDailyNote.syncTodos
              : rawDailyNote.sync_todos) !== false
        }
      : null;

    const rawPreDaily = data.preDailySync || data.pre_daily_sync || null;
    const preDailySync = rawPreDaily && typeof rawPreDaily === "object" && !isDayOff
      ? {
          enabled: rawPreDaily.enabled !== false,
          initialEnabled: rawPreDaily.enabled !== false,
          label: String(rawPreDaily.label || "Anchor StandUp brief on this Roter Faden")
        }
      : null;

    const rawCheckins = Array.isArray(data.checkins) ? data.checkins : [];
    const checkins = rawCheckins.map(function (c, idx) {
      const sel = c.selected !== false;
      return {
        id: String(c.id || ("c" + (idx + 1))),
        time: String(c.time || ""),
        label: String(c.label || "Check-in"),
        reason: String(c.reason || ""),
        selected: sel,
        initialSelected: sel
      };
    });

    const hasActivatablePlan =
      tasks.length > 0 ||
      calendarBlocks.length > 0 ||
      Boolean(dailyNote) ||
      Boolean(preDailySync) ||
      checkins.length > 0;

    const shell = buildWidgetShell(widget, "");
    shell.card.dataset.widgetId = widgetId;
    if (planDate && hasActivatablePlan) shell.card.dataset.dayPlanDate = planDate;

    /* Header left: title + mode pill */
    const titleWrap = el("div", "dp-header-left");
    shell.header.replaceChild(titleWrap, shell.header.firstChild);
    titleWrap.appendChild(el("h3", "widget-title", widget.title || "Day Plan"));

    const modePill = el(
      "span",
      "dp-mode-pill",
      modeDetail ? modeLabel + " · " + modeDetail : modeLabel
    );
    modePill.dataset.mode = modeKey;
    titleWrap.appendChild(modePill);

    /* Header right: live counter + status badge */
    const headerCounter = el("span", "dp-live-counter", "");
    const statusBadge = el("span", "dp-status-pill", "");
    statusBadge.hidden = true;
    shell.headerRight.appendChild(headerCounter);
    shell.headerRight.appendChild(statusBadge);

    const allCheckboxes = [];
    const draftButtons = [];

    /* Roter Faden banner */
    if (roterFaden) {
      const rfBox = el("div", "dp-roter-faden");
      rfBox.appendChild(el("div", "dp-roter-faden-label", "Roter Faden"));
      rfBox.appendChild(el("p", "dp-roter-faden-text", roterFaden));
      shell.body.appendChild(rfBox);
    }

    const sectionCounters = {};

    function computeLiveCountsText() {
      const parts = [];
      if (replyNudges.length > 0) {
        const c = replyNudges.filter(function (n) { return n.selected; }).length;
        parts.push(dayPlanPlural(c, "reply", "replies"));
      }
      if (tasks.length > 0) {
        const c = tasks.filter(function (t) { return t.selected; }).length;
        parts.push(dayPlanPlural(c, "task", "tasks"));
      }
      if (calendarBlocks.length > 0) {
        const c = calendarBlocks.filter(function (b) { return b.selected; }).length;
        parts.push(dayPlanPlural(c, "block", "blocks"));
      }
      if (checkins.length > 0) {
        const c = checkins.filter(function (ci) { return ci.selected; }).length;
        parts.push(dayPlanPlural(c, "check-in", "check-ins"));
      }
      return parts.join(" · ");
    }

    const footerSummary = el("span", "dp-footer-summary", "");

    function refreshCounts() {
      const text = computeLiveCountsText();
      headerCounter.textContent = text;
      footerSummary.textContent = text || "No items selected";
      if (sectionCounters.nudges) {
        if (hasActivatablePlan) {
          const c = replyNudges.filter(function (n) { return n.selected; }).length;
          sectionCounters.nudges.textContent = c + "/" + replyNudges.length;
        } else {
          sectionCounters.nudges.textContent = String(replyNudges.length);
        }
      }
      if (sectionCounters.tasks) {
        const c = tasks.filter(function (t) { return t.selected; }).length;
        sectionCounters.tasks.textContent = c + "/" + tasks.length;
      }
      if (sectionCounters.blocks) {
        const c = calendarBlocks.filter(function (b) { return b.selected; }).length;
        sectionCounters.blocks.textContent = c + "/" + calendarBlocks.length;
      }
    }

    function makeSection(title, counterKey) {
      const sec = el("div", "dp-section");
      const head = el("div", "dp-section-header");
      head.appendChild(el("span", "dp-section-label", title));
      if (counterKey) {
        const cnt = el("span", "w-muted", "");
        sectionCounters[counterKey] = cnt;
        head.appendChild(cnt);
      }
      sec.appendChild(head);
      return sec;
    }

    /* Section 1: Reply Nudges */
    if (replyNudges.length > 0) {
      const sec = makeSection("Reply Nudges", "nudges");
      replyNudges.forEach(function (nudge) {
        const skipped = hasActivatablePlan && !nudge.selected;
        const row = el("div", "w-row dp-row dp-nudge-row" + (skipped ? " is-skipped" : ""));
        let cb = null;
        if (hasActivatablePlan) {
          cb = document.createElement("input");
          cb.type = "checkbox";
          cb.className = "dp-checkbox";
          cb.checked = nudge.selected;
          cb.setAttribute("aria-label", "Include reply nudge for " + nudge.sender);
          cb.addEventListener("change", function () {
            nudge.selected = cb.checked;
            row.classList.toggle("is-skipped", !nudge.selected);
            refreshCounts();
          });
          allCheckboxes.push(cb);
        }

        const content = el("div", "dp-row-main");
        const top = el("div", "dp-nudge-top");
        const meta = el("div", "dp-nudge-meta");

        const ch = formatChannelBadge(nudge.channel);
        const chBadge = el("span", "dp-channel-badge", ch.label);
        chBadge.dataset.channel = ch.key;
        meta.appendChild(chBadge);

        meta.appendChild(el("strong", "dp-sender", nudge.sender));
        if (nudge.location) {
          meta.appendChild(el("span", "w-muted", nudge.location));
        }
        if (nudge.age) {
          meta.appendChild(el("span", "w-muted", "· " + nudge.age));
        }

        const kindInfo = formatNudgeKind(nudge.kind);
        const kindPill = el("span", "dp-nudge-kind", kindInfo.label);
        kindPill.dataset.kind = kindInfo.key;
        meta.appendChild(kindPill);

        const draftLabel =
          kindInfo.key === "outreach" || kindInfo.key === "follow_up"
            ? "Draft Message"
            : "Draft Reply";
        const draftBtn = el("button", "w-btn dp-draft-btn", draftLabel);
        draftBtn.type = "button";
        draftBtn.title = "Draft a read-only message via fast profile (never auto-sends)";
        draftBtn.addEventListener("click", function () {
          const prevLabel = draftBtn.textContent;
          draftBtn.textContent = "Drafting…";
          emitWidgetAction("day_plan", "draft_reply", {
            widgetId: widgetId,
            date: planDate || null,
            id: nudge.id,
            channel: nudge.channel,
            sender: nudge.sender,
            location: nudge.location || null,
            age: nudge.age || null,
            kind: nudge.kind,
            summary: nudge.summary,
            quote: nudge.quote || null
          });
          setTimeout(function () {
            if (draftBtn.textContent === "Drafting…") {
              draftBtn.textContent = prevLabel;
            }
          }, 2400);
        });
        draftButtons.push(draftBtn);

        top.appendChild(meta);
        top.appendChild(draftBtn);
        content.appendChild(top);

        if (nudge.summary) {
          content.appendChild(el("div", "dp-nudge-summary", nudge.summary));
        }
        if (nudge.quote) {
          content.appendChild(el("div", "dp-nudge-quote", "“" + nudge.quote + "”"));
        }

        if (cb) row.appendChild(cb);
        row.appendChild(content);
        sec.appendChild(row);
      });
      shell.body.appendChild(sec);
    }

    /* Section 2: Priorities & Sub-TODOs */
    if (tasks.length > 0) {
      const sec = makeSection("Priorities & Tasks", "tasks");
      tasks.forEach(function (task) {
        const row = el("div", "w-row dp-row dp-task-row" + (task.selected ? "" : " is-skipped"));
        const cb = document.createElement("input");
        cb.type = "checkbox";
        cb.className = "dp-checkbox";
        cb.checked = task.selected;
        cb.setAttribute("aria-label", "Include task " + task.title);
        cb.addEventListener("change", function () {
          task.selected = cb.checked;
          row.classList.toggle("is-skipped", !task.selected);
          refreshCounts();
        });
        allCheckboxes.push(cb);

        const content = el("div", "dp-row-main");
        const head = el("div", "dp-task-head");
        const titleLeft = el("div", "dp-task-title-group");

        const dot = el("span", "prio-dot");
        dot.dataset.prio = String(task.priority || "medium").toLowerCase();
        dot.title = "Priority: " + (task.priority || "medium");
        titleLeft.appendChild(dot);
        titleLeft.appendChild(el("span", "dp-task-title", task.title));
        head.appendChild(titleLeft);

        const pills = el("div", "dp-task-pills");
        if (task.ref) {
          pills.appendChild(el("span", "w-pill dp-ref-pill", task.ref));
        }
        const srcLabel = formatTaskSourceLabel(task.source);
        if (srcLabel) {
          pills.appendChild(el("span", "w-pill", srcLabel));
        }
        if (task.due) {
          pills.appendChild(el("span", "due-chip", task.due));
        }
        if (pills.childNodes.length > 0) {
          head.appendChild(pills);
        }
        content.appendChild(head);

        if (task.subtasks.length > 0) {
          const ul = el("ul", "dp-subtasks");
          task.subtasks.forEach(function (st) {
            ul.appendChild(el("li", "", st));
          });
          content.appendChild(ul);
        }

        row.appendChild(cb);
        row.appendChild(content);
        sec.appendChild(row);
      });
      shell.body.appendChild(sec);
    }

    /* Section 3: Proposed Calendar Blocks */
    if (calendarBlocks.length > 0) {
      const sec = makeSection("Proposed Calendar Blocks", "blocks");
      const list = el("div", "agenda-list");
      calendarBlocks.forEach(function (block) {
        const row = el(
          "div",
          "w-row agenda-item dp-block-row" + (block.selected ? "" : " is-skipped")
        );
        row.dataset.calendar = block.calendar;

        const cb = document.createElement("input");
        cb.type = "checkbox";
        cb.className = "dp-checkbox";
        cb.checked = block.selected;
        cb.setAttribute("aria-label", "Include calendar block " + block.title);
        cb.addEventListener("change", function () {
          block.selected = cb.checked;
          row.classList.toggle("is-skipped", !block.selected);
          refreshCounts();
        });
        allCheckboxes.push(cb);

        const bar = el("div", "agenda-bar");

        const timeCol = el("div", "agenda-time-col");
        timeCol.appendChild(
          el("span", "", (block.start || "—") + (block.end ? "–" + block.end : ""))
        );
        const isBusy = String(block.transparency || "").toLowerCase() === "opaque";
        timeCol.appendChild(
          el("span", "agenda-cal-label", isBusy ? block.calendar + " · busy" : block.calendar)
        );

        const main = el("div", "agenda-main");
        const titleRow = el("div", "agenda-title-row");
        const titleLeft = el("div", "agenda-title-left");
        titleLeft.appendChild(el("span", "agenda-event-title", block.title));
        titleRow.appendChild(titleLeft);
        main.appendChild(titleRow);

        if (block.note) {
          main.appendChild(el("div", "agenda-subline", block.note));
        }

        row.appendChild(cb);
        row.appendChild(bar);
        row.appendChild(timeCol);
        row.appendChild(main);
        list.appendChild(row);
      });
      sec.appendChild(list);
      shell.body.appendChild(sec);
    }

    /* Section 4: Daily Setup & Dynamic Check-ins (omitted when unused) */
    if (dailyNote || preDailySync || checkins.length > 0) {
      const sec = makeSection("Daily Setup & Check-ins", null);

      if (dailyNote) {
        const row = el("div", "w-row dp-row dp-setup-row" + (dailyNote.enabled ? "" : " is-skipped"));
        const cb = document.createElement("input");
        cb.type = "checkbox";
        cb.className = "dp-checkbox";
        cb.checked = dailyNote.enabled;
        cb.setAttribute("aria-label", "Sync daily note");
        cb.addEventListener("change", function () {
          dailyNote.enabled = cb.checked;
          row.classList.toggle("is-skipped", !dailyNote.enabled);
          refreshCounts();
        });
        allCheckboxes.push(cb);

        const main = el("div", "dp-row-main dp-setup-main");
        const descParts = [];
        if (dailyNote.writeDayPlan) descParts.push("Write ## Day Plan");
        if (dailyNote.syncTodos) descParts.push("sync top-level - [ ] tasks");
        const labelText = descParts.length > 0
          ? descParts.join(" & ")
          : "Update daily note";
        main.appendChild(el("span", "dp-setup-title", labelText));
        if (dailyNote.path) {
          main.appendChild(el("span", "w-pill", dailyNote.path));
        }
        row.appendChild(cb);
        row.appendChild(main);
        sec.appendChild(row);
      }

      if (preDailySync) {
        const row = el(
          "div",
          "w-row dp-row dp-setup-row" + (preDailySync.enabled ? "" : " is-skipped")
        );
        const cb = document.createElement("input");
        cb.type = "checkbox";
        cb.className = "dp-checkbox";
        cb.checked = preDailySync.enabled;
        cb.setAttribute("aria-label", "Sync pre-daily StandUp brief");
        cb.addEventListener("change", function () {
          preDailySync.enabled = cb.checked;
          row.classList.toggle("is-skipped", !preDailySync.enabled);
          refreshCounts();
        });
        allCheckboxes.push(cb);

        const main = el("div", "dp-row-main dp-setup-main");
        main.appendChild(el("span", "dp-setup-title", preDailySync.label));
        main.appendChild(el("span", "w-pill", "pre-daily"));
        row.appendChild(cb);
        row.appendChild(main);
        sec.appendChild(row);
      }

      checkins.forEach(function (ci) {
        const row = el("div", "w-row dp-row dp-setup-row" + (ci.selected ? "" : " is-skipped"));
        const cb = document.createElement("input");
        cb.type = "checkbox";
        cb.className = "dp-checkbox";
        cb.checked = ci.selected;
        cb.setAttribute("aria-label", "Schedule check-in " + ci.label);
        cb.addEventListener("change", function () {
          ci.selected = cb.checked;
          row.classList.toggle("is-skipped", !ci.selected);
          refreshCounts();
        });
        allCheckboxes.push(cb);

        const main = el("div", "dp-row-main dp-checkin-main");
        if (ci.time) {
          main.appendChild(el("span", "dp-checkin-time", ci.time));
        }
        main.appendChild(el("strong", "dp-setup-title", ci.label));
        if (ci.reason) {
          main.appendChild(el("span", "dp-checkin-reason", "— " + ci.reason));
        }
        row.appendChild(cb);
        row.appendChild(main);
        sec.appendChild(row);
      });

      shell.body.appendChild(sec);
    }

    refreshCounts();

    if (!hasActivatablePlan) {
      return shell.card;
    }

    /* Footer */
    const footer = el("footer", "widget-footer dp-footer");
    footer.appendChild(footerSummary);

    const footerActions = el("div", "dp-footer-actions");
    const iterateBtn = el("button", "w-btn w-btn-ghost", "Iterate in Chat");
    iterateBtn.type = "button";
    iterateBtn.addEventListener("click", function () {
      const hint =
        "Adjust blocks, tasks, or check-ins… (your checkbox toggles are sent automatically)";
      if (window.HCViewer && typeof window.HCViewer.focusComposer === "function") {
        window.HCViewer.focusComposer(hint);
      } else {
        const input = document.querySelector(".composer-textarea");
        if (input) {
          input.placeholder = hint;
          input.focus();
        }
      }
    });

    const confirmBtn = el("button", "w-btn w-btn-primary", "Confirm & Activate Plan");
    confirmBtn.type = "button";

    function buildLivePayload() {
      return {
        widgetId: widgetId,
        date: planDate || null,
        mode: modeKey,
        modeDetail: modeDetail || null,
        roterFaden: roterFaden,
        replyNudges: replyNudges.map(function (n) {
          return {
            id: n.id,
            channel: n.channel,
            sender: n.sender,
            location: n.location || null,
            age: n.age || null,
            kind: n.kind,
            summary: n.summary,
            quote: n.quote || null,
            selected: n.selected
          };
        }),
        tasks: tasks.map(function (t) {
          return {
            id: t.id,
            title: t.title,
            source: t.source || null,
            ref: t.ref || null,
            priority: t.priority,
            destination: t.destination || null,
            due: t.due || null,
            selected: t.selected,
            subtasks: t.subtasks.slice()
          };
        }),
        calendarBlocks: calendarBlocks.map(function (b) {
          return {
            id: b.id,
            start: b.start,
            end: b.end,
            title: b.title,
            calendar: b.calendar,
            transparency: b.transparency || null,
            taskRef: b.taskRef,
            note: b.note || null,
            selected: b.selected
          };
        }),
        dailyNote: dailyNote
          ? {
              enabled: dailyNote.enabled,
              path: dailyNote.path,
              writeDayPlan: dailyNote.writeDayPlan,
              syncTodos: dailyNote.syncTodos
            }
          : null,
        preDailySync: preDailySync
          ? {
              enabled: preDailySync.enabled,
              label: preDailySync.label
            }
          : null,
        checkins: checkins.map(function (ci) {
          return {
            id: ci.id,
            time: ci.time,
            label: ci.label,
            reason: ci.reason || null,
            selected: ci.selected
          };
        })
      };
    }

    let cardState = initialStatus === "activated" ? "activated" : "proposed";
    let isActivating = false;

    function applyVisualState(nextState, isMutedOlder) {
      cardState = nextState;
      const isActivated = nextState === "activated";
      const isSuperseded = nextState === "superseded";
      const locked = isActivated || isSuperseded;

      shell.card.classList.toggle("is-activated", isActivated);
      shell.card.classList.toggle("is-superseded", isSuperseded || Boolean(isMutedOlder));
      shell.card.classList.toggle("is-activating", isActivating);

      allCheckboxes.forEach(function (cb) {
        cb.disabled = locked || isActivating;
      });
      draftButtons.forEach(function (btn) {
        btn.disabled = isSuperseded || Boolean(isMutedOlder);
      });

      if (isActivated) {
        headerCounter.hidden = true;
        statusBadge.hidden = false;
        statusBadge.className = "dp-status-pill is-activated";
        statusBadge.textContent = "Plan Activated ✓";
        iterateBtn.hidden = true;
        confirmBtn.disabled = true;
        confirmBtn.textContent = "Plan Activated ✓";
        confirmBtn.className = "w-btn dp-btn-activated";
      } else if (isSuperseded) {
        headerCounter.hidden = true;
        statusBadge.hidden = false;
        statusBadge.className = "dp-status-pill is-superseded";
        statusBadge.textContent = "Superseded by revision";
        iterateBtn.hidden = true;
        confirmBtn.disabled = true;
        confirmBtn.textContent = "Superseded by revision";
        confirmBtn.className = "w-btn";
      } else {
        headerCounter.hidden = false;
        statusBadge.hidden = true;
        iterateBtn.hidden = false;
        iterateBtn.disabled = isActivating;
        confirmBtn.disabled = isActivating;
        confirmBtn.textContent = isActivating ? "Activating…" : "Confirm & Activate Plan";
        confirmBtn.className = "w-btn w-btn-primary";
      }
    }

    confirmBtn.addEventListener("click", function () {
      if (cardState !== "proposed" || isActivating) return;
      isActivating = true;
      applyVisualState("proposed", false);
      emitWidgetAction("day_plan", "confirm_plan", buildLivePayload());
    });

    onWidgetAck(shell.card, function (ev) {
      const d = ev && ev.detail ? ev.detail : {};
      if (d.widgetKind !== "day_plan" || d.action !== "confirm_plan") return;
      const ackId = d.widgetId ? String(d.widgetId) : null;
      if (ackId && ackId !== widgetId) return;
      isActivating = false;
      if (d.ok === false) {
        applyVisualState("proposed", false);
      } else {
        if (planDate) {
          const dates = getKnownActivatedDayPlanDates();
          dates.add(planDate);
          window.__HC_ACTIVATED_DAY_PLAN_DATES__ = Array.from(dates);
        }
        applyVisualState("activated", false);
        syncDayPlanStates(window.__HC_ACTIVATED_DAY_PLAN_DATES__);
      }
    });

    footerActions.appendChild(iterateBtn);
    footerActions.appendChild(confirmBtn);
    footer.appendChild(footerActions);
    shell.card.appendChild(footer);

    function computeDelta() {
      if (cardState !== "proposed" || isActivating) return null;
      const unchecked = [];
      const checked = [];

      replyNudges.forEach(function (n) {
        if (n.selected !== n.initialSelected) {
          const tag = 'reply "' + n.sender + '"';
          (n.selected ? checked : unchecked).push(tag);
        }
      });
      tasks.forEach(function (t) {
        if (t.selected !== t.initialSelected) {
          const tag = 'task "' + (t.ref ? t.ref + " " : "") + t.title + '"';
          (t.selected ? checked : unchecked).push(tag);
        }
      });
      calendarBlocks.forEach(function (b) {
        if (b.selected !== b.initialSelected) {
          const range = b.start && b.end ? b.start + "–" + b.end + " " : "";
          const tag = 'block "' + range + b.title + '"';
          (b.selected ? checked : unchecked).push(tag);
        }
      });
      if (dailyNote && dailyNote.enabled !== dailyNote.initialEnabled) {
        (dailyNote.enabled ? checked : unchecked).push("daily note sync");
      }
      if (preDailySync && preDailySync.enabled !== preDailySync.initialEnabled) {
        (preDailySync.enabled ? checked : unchecked).push("pre-daily sync");
      }
      checkins.forEach(function (ci) {
        if (ci.selected !== ci.initialSelected) {
          const tag = 'check-in "' + (ci.time ? ci.time + " " : "") + ci.label + '"';
          (ci.selected ? checked : unchecked).push(tag);
        }
      });

      if (unchecked.length === 0 && checked.length === 0) return null;
      const parts = [];
      if (unchecked.length > 0) parts.push("unchecked: " + unchecked.join(", "));
      if (checked.length > 0) parts.push("checked: " + checked.join(", "));
      return {
        widgetId: widgetId,
        date: planDate || null,
        unchecked: unchecked,
        checked: checked,
        text: "[Live Day Plan UI selections: " + parts.join("; ") + "]"
      };
    }

    shell.card.__hcDayPlanCtrl = {
      widgetId: widgetId,
      date: planDate,
      initialStatus: initialStatus,
      getState: function () { return cardState; },
      applyVisualState: applyVisualState,
      computeDelta: computeDelta
    };

    // Initial state check against known activated dates
    const knownDates = getKnownActivatedDayPlanDates();
    if (initialStatus === "activated" || (planDate && knownDates.has(planDate))) {
      applyVisualState("activated", false);
    } else {
      applyVisualState("proposed", false);
    }

    return shell.card;
  }

  function syncDayPlanStates(activatedDatesList) {
    // Called whenever the turns of the page have changed.
    if (window.HCCards) window.HCCards.syncGroups();
    const activatedDates = getKnownActivatedDayPlanDates();
    if (Array.isArray(activatedDatesList)) {
      activatedDatesList.forEach(function (d) {
        if (typeof d === "string" && d.trim()) activatedDates.add(d.trim());
      });
      window.__HC_ACTIVATED_DAY_PLAN_DATES__ = Array.from(activatedDates);
    }

    const cards = Array.prototype.slice.call(
      document.querySelectorAll(".hc-widget-day_plan")
    );
    if (cards.length === 0) return;

    // Track whether any newer card has status=activated (globally or per date).
    let hasActivatedCard = false;
    cards.forEach(function (card) {
      const ctrl = card.__hcDayPlanCtrl;
      if (!ctrl) return;
      if (ctrl.initialStatus === "activated" || ctrl.getState() === "activated") {
        hasActivatedCard = true;
        if (ctrl.date) activatedDates.add(ctrl.date);
      }
    });

    cards.forEach(function (card, idx) {
      const ctrl = card.__hcDayPlanCtrl;
      if (!ctrl) return;
      const isLatest = idx === cards.length - 1;
      const dateActivated = Boolean(ctrl.date && activatedDates.has(ctrl.date));
      const selfActivated =
        ctrl.initialStatus === "activated" ||
        ctrl.getState() === "activated" ||
        dateActivated;

      if (selfActivated) {
        ctrl.applyVisualState("activated", !isLatest);
      } else if (!isLatest) {
        if (hasActivatedCard) {
          ctrl.applyVisualState("activated", true);
        } else {
          ctrl.applyVisualState("superseded", true);
        }
      } else {
        ctrl.applyVisualState("proposed", false);
      }
    });
  }

  function getActiveDayPlanDelta() {
    const cards = Array.prototype.slice.call(
      document.querySelectorAll(".hc-widget-day_plan")
    );
    for (let i = cards.length - 1; i >= 0; i -= 1) {
      const ctrl = cards[i].__hcDayPlanCtrl;
      if (ctrl && ctrl.getState() === "proposed") {
        return ctrl.computeDelta();
      }
    }
    return null;
  }

  /* ------------------------------------------------------------------------
     6c. album_of_the_day — Bandcamp Album of the Day + Instant Play
     ------------------------------------------------------------------------ */
  function aotdSafeHttpUrl(raw) {
    const s = raw ? String(raw).trim() : "";
    return s.startsWith("https://") || s.startsWith("http://") ? s : "";
  }

  function aotdInitials(artist, album) {
    const src = (artist || album || "♫").trim();
    const parts = src.split(/\s+/).filter(Boolean);
    if (parts.length >= 2) {
      return (parts[0][0] + parts[1][0]).toUpperCase();
    }
    return src.slice(0, 2).toUpperCase();
  }

  function renderAlbumOfTheDay(widget, data) {
    const widgetId = widget.id ? String(widget.id) : "";
    const shell = buildWidgetShell(
      {
        id: widgetId,
        kind: "album_of_the_day",
        title: widget.title || "Album of the Day"
      },
      ""
    );

    const footer = el("footer", "widget-footer aotd-footer");
    shell.card.appendChild(footer);

    const currentData = Object.assign({}, data && typeof data === "object" ? data : {});
    let isPlaying = false;
    let playedRecently = false;
    let playResetTimer = null;

    function addExternalLink(parent, href, label) {
      const link = el("a", "meet-chip", label);
      link.href = href;
      link.target = "_blank";
      link.rel = "noopener noreferrer";
      parent.appendChild(link);
    }

    function renderCardContent() {
      const artist = String(currentData.artist || "Unknown Artist");
      const album = String(currentData.album || currentData.title || "Album of the Day");
      const genre = String(currentData.genre || "").trim();
      const location = String(currentData.location || "").trim();
      const pitch = String(currentData.pitch || "").trim();
      const bandcampUrl = aotdSafeHttpUrl(currentData.bandcampUrl || currentData.bandcamp_url);
      const reviewUrl = aotdSafeHttpUrl(currentData.reviewUrl || currentData.review_url);
      const artUrl = aotdSafeHttpUrl(currentData.artUrl || currentData.art_url);
      const spotifyUrl = aotdSafeHttpUrl(currentData.spotifyUrl || currentData.spotify_url);
      const spotifyId = String(currentData.spotifyId || currentData.spotify_id || "").trim();
      const spotifyStatus = String(
        currentData.spotifyStatus || currentData.spotify_status || ""
      ).trim();
      const canPlaySpotify = Boolean(spotifyId) && spotifyStatus !== "unavailable";

      shell.headerRight.textContent = "";
      if (genre) {
        shell.headerRight.appendChild(el("span", "w-pill", genre));
      }

      shell.body.textContent = "";
      const bodyGrid = el("div", "aotd-body");

      const coverWrap = el("div", "aotd-cover-wrap");
      const fallback = el("div", "aotd-cover-fallback");
      fallback.appendChild(el("span", "aotd-cover-glyph", "♫"));
      fallback.appendChild(el("span", "", aotdInitials(artist, album)));
      coverWrap.appendChild(fallback);
      if (artUrl) {
        const img = document.createElement("img");
        img.className = "aotd-cover";
        img.alt = artist + " — " + album;
        img.loading = "lazy";
        img.decoding = "async";
        img.addEventListener("error", function () {
          img.hidden = true;
        });
        img.src = artUrl;
        coverWrap.appendChild(img);
      }
      bodyGrid.appendChild(coverWrap);

      const meta = el("div", "aotd-meta");
      meta.appendChild(el("div", "aotd-album-title", album));

      const artistLine = el("div", "aotd-artist-line");
      artistLine.appendChild(el("span", "aotd-artist-name", artist));
      if (location) {
        artistLine.appendChild(el("span", "", "· " + location));
      }
      meta.appendChild(artistLine);

      if (pitch) {
        meta.appendChild(el("p", "aotd-pitch", pitch));
      }
      bodyGrid.appendChild(meta);
      shell.body.appendChild(bodyGrid);

      footer.textContent = "";
      const links = el("div", "aotd-links");
      if (bandcampUrl) addExternalLink(links, bandcampUrl, "Bandcamp ↗");
      if (reviewUrl) addExternalLink(links, reviewUrl, "Review ↗");
      if (spotifyUrl && canPlaySpotify) {
        addExternalLink(links, spotifyUrl, "Spotify ↗");
      }
      footer.appendChild(links);

      const actions = el("div", "aotd-actions");

      if (canPlaySpotify) {
        const playLabel = isPlaying
          ? "Starting…"
          : (playedRecently ? "Playing ✓" : "▶ Play on Spotify");
        const playBtn = el("button", "w-btn w-btn-primary", playLabel);
        playBtn.type = "button";
        playBtn.disabled = isPlaying;
        playBtn.addEventListener("click", function () {
          if (isPlaying) return;
          isPlaying = true;
          playedRecently = false;
          renderCardContent();
          emitWidgetAction("album_of_the_day", "play_spotify", {
            widgetId: widgetId || null,
            spotifyId: spotifyId,
            artist: artist,
            album: album
          });
        });
        actions.appendChild(playBtn);
      } else if (bandcampUrl || reviewUrl) {
        const openBtn = el("a", "w-btn w-btn-primary", "Open on Bandcamp ↗");
        openBtn.href = bandcampUrl || reviewUrl;
        openBtn.target = "_blank";
        openBtn.rel = "noopener noreferrer";
        actions.appendChild(openBtn);
      }

      footer.appendChild(actions);
    }

    renderCardContent();

    onWidgetAck(shell.card, function (ev) {
      const d = ev && ev.detail ? ev.detail : {};
      if (d.widgetKind !== "album_of_the_day") return;
      const ackId = d.widgetId ? String(d.widgetId) : null;
      if (ackId && widgetId && ackId !== widgetId) return;

      if (d.action === "play_spotify") {
        isPlaying = false;
        playedRecently = d.ok !== false;
        if (playResetTimer) {
          clearTimeout(playResetTimer);
          playResetTimer = null;
        }
        renderCardContent();
        if (playedRecently) {
          playResetTimer = setTimeout(function () {
            playedRecently = false;
            if (shell.card.isConnected) renderCardContent();
          }, 2500);
        }
      }
    });

    return shell.card;
  }

  /* ------------------------------------------------------------------------
     7. custom_html — Sandboxed iframe show_widget + Save as Template… + Error Boundary
     ------------------------------------------------------------------------ */
  function escapeHtmlAttr(str) {
    return String(str || "")
      .replace(/&/g, "&amp;")
      .replace(/"/g, "&quot;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;");
  }

  function sanitizeCssValue(val) {
    return String(val || "").replace(/<\/style/gi, "").replace(/[;\r\n]/g, " ");
  }

  function buildCustomWidgetThemeCss(snap) {
    const lines = [":root {"];
    if (snap.colorScheme) {
      lines.push("  color-scheme: " + sanitizeCssValue(snap.colorScheme) + ";");
    }
    const keys = Object.keys(snap.vars || {});
    for (let i = 0; i < keys.length; i++) {
      const k = keys[i];
      if (!k.startsWith("--")) continue;
      lines.push("  " + k + ": " + sanitizeCssValue(snap.vars[k]) + ";");
    }
    lines.push("}");
    lines.push(
      "*, *::before, *::after { box-sizing: border-box; }",
      "html, body { margin: 0; padding: 0; background: transparent; height: auto !important; min-height: 0; overflow-x: auto; overflow-y: hidden; }",
      "body { font-family: var(--font-sans, monospace); font-size: 0.88rem; line-height: 1.55; color: var(--fg, rgb(var(--primary-text-color, 16, 15, 15))); }",
      "svg, img, canvas { max-width: 100%; height: auto; }",
      "a { color: rgb(var(--primary-color)); }"
    );
    return lines.join("\n");
  }

  function buildCustomWidgetBridgeScript() {
    return [
      "(function () {",
      '  "use strict";',
      "  const PARENT = window.parent;",
      "  const MIN_HEIGHT = " + CUSTOM_WIDGET_MIN_HEIGHT + ";",
      "  const MAX_HEIGHT = " + CUSTOM_WIDGET_MAX_HEIGHT + ";",
      "  const MAX_PROMPT_CHARS = " + CUSTOM_WIDGET_MAX_PROMPT_CHARS + ";",
      "  let lastHeight = 0;",
      "  let resizeRaf = 0;",
      "  let inTrustedClick = false;",
      "",
      "  function postError(detail) {",
      "    try {",
      "      PARENT.postMessage({",
      '        type: "hc_widget_error",',
      '        message: String((detail && detail.message) || "Uncaught widget error").slice(0, 1000),',
      '        source: String((detail && detail.source) || "widget").slice(0, 200),',
      '        line: typeof (detail && detail.line) === "number" ? detail.line : 0,',
      '        column: typeof (detail && detail.column) === "number" ? detail.column : 0,',
      '        stack: String((detail && detail.stack) || "").slice(0, 4000)',
      '      }, "*");',
      "    } catch (_) {}",
      "  }",
      "",
      '  window.addEventListener("error", function (ev) {',
      "    const err = ev && ev.error;",
      "    postError({",
      '      message: (ev && ev.message) || (err && err.message) || "Uncaught widget error",',
      '      source: (ev && ev.filename) || "widget",',
      "      line: ev && ev.lineno,",
      "      column: ev && ev.colno,",
      '      stack: err && err.stack ? err.stack : ""',
      "    });",
      "  });",
      "",
      '  window.addEventListener("unhandledrejection", function (ev) {',
      "    const reason = ev && ev.reason;",
      "    postError({",
      '      message: (reason && reason.message) ? reason.message : String(reason || "Unhandled promise rejection"),',
      '      source: "promise",',
      "      line: 0,",
      "      column: 0,",
      '      stack: reason && reason.stack ? reason.stack : ""',
      "    });",
      "  });",
      "",
      "  function isUserActivated() {",
      "    if (inTrustedClick) return true;",
      "    try {",
      "      if (navigator.userActivation && navigator.userActivation.isActive) return true;",
      "    } catch (_) {}",
      "    return false;",
      "  }",
      "",
      "  function sendPromptImpl(promptText) {",
      "    if (!isUserActivated()) return false;",
      '    const text = typeof promptText === "string" ? promptText.trim() : "";',
      "    if (!text) return false;",
      "    try {",
      "      PARENT.postMessage({",
      '        type: "hc_widget_prompt",',
      "        prompt: text.slice(0, MAX_PROMPT_CHARS),",
      "        userActivated: true",
      '      }, "*");',
      "      return true;",
      "    } catch (_) {",
      "      return false;",
      "    }",
      "  }",
      "",
      '  Object.defineProperty(window, "sendPrompt", {',
      "    value: sendPromptImpl,",
      "    writable: false,",
      "    configurable: false",
      "  });",
      "",
      '  document.addEventListener("click", function (ev) {',
      "    if (!ev || !ev.isTrusted) return;",
      "    inTrustedClick = true;",
      "    try {",
      "      const target = ev.target && ev.target.closest",
      '        ? ev.target.closest("[data-send-prompt], [data-prompt]")',
      "        : null;",
      "      if (target) {",
      '        const promptText = target.getAttribute("data-send-prompt") || target.getAttribute("data-prompt");',
      "        if (promptText) sendPromptImpl(promptText);",
      "      }",
      "    } finally {",
      "      inTrustedClick = false;",
      "    }",
      "  }, true);",
      "",
      "  function measureHeight() {",
      "    const body = document.body;",
      "    if (!body) return MIN_HEIGHT;",
      "    const rect = body.getBoundingClientRect ? body.getBoundingClientRect() : { height: 0 };",
      "    const h = Math.max(body.scrollHeight || 0, body.offsetHeight || 0, Math.ceil(rect.height || 0));",
      "    return Math.max(MIN_HEIGHT, Math.min(MAX_HEIGHT, Math.ceil(h)));",
      "  }",
      "",
      "  function sendHeight() {",
      "    resizeRaf = 0;",
      "    const h = measureHeight();",
      "    if (h !== lastHeight) {",
      "      lastHeight = h;",
      "      try {",
      '        PARENT.postMessage({ type: "hc_widget_resize", height: h }, "*");',
      "      } catch (_) {}",
      "    }",
      "  }",
      "",
      "  function scheduleResize() {",
      "    if (resizeRaf) return;",
      "    resizeRaf = requestAnimationFrame(sendHeight);",
      "  }",
      "",
      '  window.addEventListener("message", function (ev) {',
      "    if (ev.source !== PARENT) return;",
      "    const msg = ev.data;",
      '    if (!msg || typeof msg !== "object" || msg.type !== "hc_widget_theme") return;',
      "    const root = document.documentElement;",
      '    if (msg.attrs && typeof msg.attrs === "object") {',
      '      ["data-theme", "data-system-dark", "data-resolved-theme"].forEach(function (k) {',
      '        if (typeof msg.attrs[k] === "string" && msg.attrs[k]) {',
      "          root.setAttribute(k, msg.attrs[k]);",
      "        } else {",
      "          root.removeAttribute(k);",
      "        }",
      "      });",
      "    }",
      '    if (typeof msg.className === "string") {',
      "      root.className = msg.className;",
      "    }",
      '    if (typeof msg.colorScheme === "string" && msg.colorScheme) {',
      "      root.style.colorScheme = msg.colorScheme;",
      "    }",
      '    if (msg.vars && typeof msg.vars === "object") {',
      "      Object.keys(msg.vars).forEach(function (k) {",
      '        if (k.startsWith("--") && typeof msg.vars[k] === "string") {',
      "          root.style.setProperty(k, msg.vars[k]);",
      "        }",
      "      });",
      "    }",
      "    scheduleResize();",
      "  });",
      "",
      '  document.addEventListener("DOMContentLoaded", function () {',
      "    scheduleResize();",
      "    setTimeout(scheduleResize, 60);",
      '    if (typeof ResizeObserver === "function" && document.body) {',
      "      new ResizeObserver(scheduleResize).observe(document.body);",
      "    }",
      '    if (typeof MutationObserver === "function" && document.body) {',
      "      new MutationObserver(scheduleResize).observe(document.body, {",
      "        childList: true,",
      "        subtree: true,",
      "        attributes: true,",
      "        characterData: true",
      "      });",
      "    }",
      "  });",
      '  window.addEventListener("load", scheduleResize);',
      "})();"
    ].join("\n");
  }

  function buildCustomWidgetSrcdoc(rawHtml, snap) {
    let headHtml = "";
    let bodyHtml = "";
    const source = String(rawHtml || "");
    if (typeof DOMParser === "function") {
      const parsed = new DOMParser().parseFromString(source, "text/html");
      Array.prototype.slice
        .call(parsed.querySelectorAll('base, meta[http-equiv="content-security-policy" i]'))
        .forEach(function (node) {
          if (node.parentNode) node.parentNode.removeChild(node);
        });
      Array.prototype.slice.call(parsed.querySelectorAll("script")).forEach(function (scriptEl) {
        if (scriptEl.hasAttribute("src")) {
          if (scriptEl.parentNode) scriptEl.parentNode.removeChild(scriptEl);
          return;
        }
        if (WIDGET_CSP_NONCE) {
          scriptEl.setAttribute("nonce", WIDGET_CSP_NONCE);
        }
      });
      headHtml = parsed.head ? parsed.head.innerHTML : "";
      bodyHtml = parsed.body ? parsed.body.innerHTML : "";
    } else {
      bodyHtml = source;
    }

    const nonceAttr = WIDGET_CSP_NONCE
      ? ' nonce="' + escapeHtmlAttr(WIDGET_CSP_NONCE) + '"'
      : "";
    const themeAttr = escapeHtmlAttr(snap.attrs["data-theme"] || "auto");
    const sysDarkAttr = snap.attrs["data-system-dark"]
      ? ' data-system-dark="' + escapeHtmlAttr(snap.attrs["data-system-dark"]) + '"'
      : "";
    const resolvedAttr = escapeHtmlAttr(snap.attrs["data-resolved-theme"] || "light");
    const classAttr = snap.className
      ? ' class="' + escapeHtmlAttr(snap.className) + '"'
      : "";

    return (
      "<!doctype html>\n" +
      '<html lang="en" data-theme="' +
      themeAttr +
      '"' +
      sysDarkAttr +
      ' data-resolved-theme="' +
      resolvedAttr +
      '"' +
      classAttr +
      ">\n<head>\n" +
      '  <meta charset="utf-8">\n' +
      '  <meta name="viewport" content="width=device-width, initial-scale=1">\n' +
      '  <style id="hc-widget-theme">\n' +
      buildCustomWidgetThemeCss(snap) +
      "\n  </style>\n" +
      "  <script" +
      nonceAttr +
      ">\n" +
      buildCustomWidgetBridgeScript() +
      "\n  </script>\n" +
      headHtml +
      "\n</head>\n<body>\n" +
      bodyHtml +
      "\n</body>\n</html>\n"
    );
  }

  function renderCustomHtml(widget, data) {
    const shell = buildWidgetShell(widget, "");

    const saveTemplateBtn = el("button", "w-btn w-btn-ghost", "Save as Template…");
    saveTemplateBtn.type = "button";
    saveTemplateBtn.title = "Draft a reusable SKILL.md + HTML template from this widget";
    saveTemplateBtn.addEventListener("click", function () {
      triggerPrompt(
        'Save the "' + (widget.title || "Custom Widget") + '" widget as a reusable skill template.'
      );
    });
    shell.headerRight.appendChild(saveTemplateBtn);

    const host = el("div", "show-widget-host");
    const iframe = document.createElement("iframe");
    iframe.className = "show-widget-frame";
    // Strictly sandbox untrusted custom_html: allow-scripts ONLY (never allow-same-origin).
    iframe.setAttribute("sandbox", "allow-scripts");
    iframe.setAttribute("referrerpolicy", "no-referrer");
    iframe.setAttribute("title", widget.title || "Custom Widget");
    host.appendChild(iframe);
    shell.body.appendChild(host);

    const errBanner = el("div", "widget-error-banner");
    errBanner.hidden = true;
    const errTitleRow = el("div", "widget-error-title");
    const errHeading = el("span", "", "⚠ Uncaught Widget JS Error");
    const errBtnGroup = el("div", "transit-right");
    const reportBtn = el("button", "w-btn w-btn-danger", "Report Error to Session");
    reportBtn.type = "button";
    const dismissBtn = el("button", "w-btn", "Dismiss");
    dismissBtn.type = "button";
    errBtnGroup.appendChild(reportBtn);
    errBtnGroup.appendChild(dismissBtn);
    errTitleRow.appendChild(errHeading);
    errTitleRow.appendChild(errBtnGroup);

    const errStack = el("pre", "widget-error-stack", "");
    errBanner.appendChild(errTitleRow);
    errBanner.appendChild(errStack);
    shell.body.appendChild(errBanner);

    let lastErrorReport = "";

    function surfaceWidgetError(detail) {
      const message = (detail && (detail.message || detail.reason)) || "Uncaught widget error";
      const file = (detail && (detail.source || detail.filename)) || "widget";
      const line = detail && (detail.line || detail.lineno);
      const col = detail && (detail.column || detail.colno);
      const loc = line
        ? " (" + file + ":" + line + (col ? ":" + col : "") + ")"
        : "";
      const stack = detail && detail.stack ? "\n" + detail.stack : "";
      lastErrorReport = message + loc + stack;
      errHeading.textContent = "⚠ Widget JS Error · " + message;
      errStack.textContent = lastErrorReport.trim();
      errBanner.hidden = false;
    }

    reportBtn.addEventListener("click", function () {
      triggerPrompt(
        'A show_widget component ("' +
          (widget.title || "custom_html") +
          '") threw an uncaught JavaScript error. Diagnose and regenerate the widget:\n\n```\n' +
          lastErrorReport +
          "\n```"
      );
    });

    dismissBtn.addEventListener("click", function () {
      errBanner.hidden = true;
    });

    onWidgetError(shell.card, function (ev) {
      surfaceWidgetError(ev.detail || {});
    });

    // Strict postMessage bridge for this iframe only: resize, errors, and
    // click-gated sendPrompt. Never exposes run_code, widgetAction, or heyComputer.
    customWidgetFrames.add({
      iframe: iframe,
      onMessage: function (msg) {
        if (msg.type === "hc_widget_resize") {
          const rawH = Number(msg.height);
          if (Number.isFinite(rawH)) {
            const clamped = Math.max(
              CUSTOM_WIDGET_MIN_HEIGHT,
              Math.min(CUSTOM_WIDGET_MAX_HEIGHT, Math.ceil(rawH))
            );
            iframe.style.height = clamped + "px";
          }
          return;
        }
        if (msg.type === "hc_widget_error") {
          surfaceWidgetError({
            message: String(msg.message || "Uncaught widget error").slice(0, 1000),
            source: String(msg.source || "widget").slice(0, 200),
            line: typeof msg.line === "number" ? msg.line : 0,
            column: typeof msg.column === "number" ? msg.column : 0,
            stack: String(msg.stack || "").slice(0, 4000)
          });
          return;
        }
        if (msg.type === "hc_widget_prompt") {
          if (msg.userActivated !== true) return;
          if (typeof msg.prompt !== "string") return;
          if (
            navigator.userActivation &&
            typeof navigator.userActivation.isActive === "boolean" &&
            !navigator.userActivation.isActive
          ) {
            return;
          }
          const promptText = msg.prompt.trim().slice(0, CUSTOM_WIDGET_MAX_PROMPT_CHARS);
          if (promptText) {
            triggerPrompt(promptText);
          }
        }
      }
    });

    try {
      iframe.srcdoc = buildCustomWidgetSrcdoc(data.html || "", collectThemeSnapshot());
    } catch (err) {
      surfaceWidgetError({
        message: err && err.message ? err.message : String(err),
        stack: err && err.stack ? err.stack : ""
      });
    }

    return shell.card;
  }

  /* ------------------------------------------------------------------------
     8. skill_template_draft — Save Reusable Widget Template as Skill
     ------------------------------------------------------------------------ */
  function renderSkillTemplateDraft(widget, data) {
    const skillName = data.skillName || data.skill_name || "custom-widget";
    const skillDir =
      data.skillDir ||
      data.skill_dir ||
      ("$XDG_CONFIG_HOME/hey-computer/skills/" + skillName);
    const skillPath = skillDir.endsWith("SKILL.md") ? skillDir : (skillDir + "/SKILL.md");
    const description = data.description || "Reusable parameterized show_widget skill template.";
    const slots = Array.isArray(data.slots) ? data.slots : [];
    const skillMarkdown = data.skillMarkdown || data.skill_markdown || "";
    const templateHtml = data.templateHtml || data.template_html || "";

    const draftWidget = {
      id: widget.id,
      kind: "skill_template_draft",
      title: widget.title || ("Skill Template · " + skillName)
    };
    const shell = buildWidgetShell(draftWidget, skillPath);

    shell.body.appendChild(el("div", "", description));

    if (slots.length > 0) {
      const slotsRow = el("div", "template-slots-row");
      slotsRow.appendChild(el("span", "w-muted", "Slots:"));
      slots.forEach(function (slot) {
        const name = typeof slot === "string" ? slot : (slot.name || slot.key || "slot");
        const clean = name.indexOf("{{") !== -1 ? name : "{{" + name + "}}";
        slotsRow.appendChild(el("span", "slot-pill", clean));
      });
      shell.body.appendChild(slotsRow);
    }

    const tabsRow = el("div", "template-tabs");
    const previewPre = el("pre", "template-preview-pre", skillMarkdown);
    previewPre.hidden = true;
    let activeTab = null;

    function selectTab(tabKey, content, btn) {
      if (activeTab === tabKey && !previewPre.hidden) {
        previewPre.hidden = true;
        activeTab = null;
        Array.prototype.forEach.call(tabsRow.children, function (b) {
          b.classList.remove("w-btn-primary");
        });
        return;
      }
      activeTab = tabKey;
      previewPre.textContent = content || "(empty)";
      previewPre.hidden = false;
      Array.prototype.forEach.call(tabsRow.children, function (b) {
        b.classList.toggle("w-btn-primary", b === btn);
      });
    }

    const skillTabBtn = el("button", "w-btn", "▾ SKILL.md");
    skillTabBtn.type = "button";
    skillTabBtn.addEventListener("click", function () {
      selectTab("skill", skillMarkdown, skillTabBtn);
    });

    const htmlTabBtn = el("button", "w-btn", "▾ template.html");
    htmlTabBtn.type = "button";
    htmlTabBtn.addEventListener("click", function () {
      selectTab("html", templateHtml, htmlTabBtn);
    });

    tabsRow.appendChild(skillTabBtn);
    tabsRow.appendChild(htmlTabBtn);
    shell.body.appendChild(tabsRow);
    shell.body.appendChild(previewPre);

    const footer = el("footer", "widget-footer");
    footer.appendChild(el("span", "", "Reviewed manually before writing skill files"));

    const saveBtn = el("button", "w-btn w-btn-primary", "Save Skill Template");
    saveBtn.type = "button";
    saveBtn.dataset.saveSkillBtn = skillName;
    saveBtn.addEventListener("click", function () {
      const posted = hostPost({
        type: "save_skill_template",
        skillName: skillName,
        skillDir: skillDir,
        skillMarkdown: skillMarkdown,
        templateHtml: templateHtml
      });
      if (!posted && typeof window.__hcDispatch === "function") {
        window.__hcDispatch({
          type: "skill_template_saved",
          saved: false,
          previewOnly: true,
          skillName: skillName,
          path: skillPath,
          preview: skillMarkdown + "\n\n<!-- template.html -->\n" + templateHtml
        });
      }
    });

    footer.appendChild(saveBtn);
    shell.card.appendChild(footer);
    return shell.card;
  }

  /* ------------------------------------------------------------------------
     Public Entry Point
     ------------------------------------------------------------------------ */
  function renderWidget(widget) {
    if (!widget || typeof widget !== "object") {
      return el("div", "hc-widget");
    }
    const kind = widget.kind || widget.type || "custom_html";
    const data = widget.data || widget.payload || widget;

    switch (kind) {
      case "calendar_agenda":
        return renderCalendarAgenda(widget, data);
      case "transit_board":
        return renderTransitBoard(widget, data);
      case "tasks_journal":
        return renderTasksJournal(widget, data);
      case "dev_triage":
        return renderDevTriage(widget, data);
      case "hue_rooms":
        return renderHueRooms(widget, data);
      case "distill_diff":
        return renderDistillDiff(widget, data);
      case "day_plan":
        return renderDayPlan(widget, data);
      case "album_of_the_day":
        return renderAlbumOfTheDay(widget, data);
      case "custom_html":
      case "show_widget":
        return renderCustomHtml(widget, data);
      case "skill_template_draft":
        return renderSkillTemplateDraft(widget, data);
      default: {
        const fallback = buildWidgetShell(widget, kind);
        fallback.body.appendChild(el("pre", "vault-preview-pre", JSON.stringify(data, null, 2)));
        return fallback.card;
      }
    }
  }

  /* A page that has said what a card may do gets the cards of `HCCards`. */
  function isCard(widget) {
    const cards = window.HCCards;
    return Boolean(cards && cards.host.prompt && widget.view);
  }

  /*
   * Puts the widgets of a turn into their slots, and those without one into `widgetsWrap`. This is
   * done again with every piece of an answer that arrives, so a card that has not changed stays
   * the same element, at its place.
   */
  function mountTurnWidgets(bodyEl, widgetsWrap, widgets, onError, turnId) {
    const slots = bodyEl
      ? Array.prototype.slice.call(bodyEl.querySelectorAll(".widget-slot[data-widget-slot]"))
      : [];
    const content = new Map(slots.map((slot) => [slot, []]));
    if (widgetsWrap) content.set(widgetsWrap, []);
    const failed = [];

    const claimed = new Set();
    function claimSlotFor(widget) {
      // The name that Computer wrote, where the id had to be another one.
      const wName = widget ? widget.slot || widget.id : "";
      const wId = wName ? String(wName).trim().toLowerCase() : "";
      const wKind = widget && (widget.kind || widget.type)
        ? String(widget.kind || widget.type).trim().toLowerCase()
        : "";
      if (wId) {
        for (let i = 0; i < slots.length; i++) {
          if (claimed.has(slots[i])) continue;
          const ref = String(slots[i].getAttribute("data-widget-slot") || "").trim().toLowerCase();
          if (ref === wId) {
            claimed.add(slots[i]);
            return slots[i];
          }
        }
      }
      if (wKind) {
        for (let i = 0; i < slots.length; i++) {
          if (claimed.has(slots[i])) continue;
          const ref = String(slots[i].getAttribute("data-widget-slot") || "").trim().toLowerCase();
          if (ref === wKind) {
            claimed.add(slots[i]);
            return slots[i];
          }
        }
      }
      return null;
    }

    (Array.isArray(widgets) ? widgets : []).forEach(function (w) {
      if (!w) return;
      const container = claimSlotFor(w) || widgetsWrap;
      if (!container) return;
      try {
        const node = isCard(w) ? window.HCCards.keep(widgetsWrap, w, turnId) : renderWidget(w);
        if (node) content.get(container).push(node);
      } catch (err) {
        failed.push([w, err, container]);
      }
    });

    content.forEach(function (nodes, container) {
      if (window.HCCards) window.HCCards.fill(container, nodes);
      else container.replaceChildren.apply(container, nodes);
      if (container !== widgetsWrap) container.classList.toggle("is-filled", nodes.length > 0);
    });
    failed.forEach(function (failure) {
      if (typeof onError === "function") onError(failure[0], failure[1], failure[2]);
      else console.error("[hc-widgets] failed to render widget", failure[1]);
    });
  }

  window.HCWidgets = {
    renderWidget: renderWidget,
    mountTurnWidgets: mountTurnWidgets,
    getActiveDayPlanDelta: getActiveDayPlanDelta,
    syncDayPlanStates: syncDayPlanStates
  };
})();

/* ==========================================================================
   Cards: draws `widget.view`, the tree of `src/widget/tree.rs`, in Material 3
   Expressive. Exports: window.HCCards.

   - The tree comes from a daemon that may be newer than this file, and its text
     from Computer. So reading it (`readCard`) never fails: an unknown element
     gives its children, an unknown tone or icon none, an unknown action a
     control that is disabled. Text goes into the page only through
     `textContent` and properties, never as markup.
   - `src/widget/values.rs` is the reference for values and counts. The fixtures
     in `tests/fixtures/widgets` hold this file to it.
   - What a control does is up to the page (`HCCards.host`). A host that has no
     `send` cannot carry out `submit` and host actions, so those are disabled.
   - What a person changed or opened is kept by turn and card, because a page
     that streams an answer draws its cards again and again.
   - A card that begins with a `cover` has a surface of its own, with the picture
     as its head. The scenes are files beside this one (`HCCards.host.sceneUrl`).
     A track or the hours of a calendar stand on an area of the theme's color
     instead, and with neither the words stand on the card itself.
     A point of a `course` puts its own cover there, and a row of the hours its
     own page of `pages` below. Nobody is told of either.
   The look is in viewer.css under "Cards".
   ========================================================================== */

(function () {
  "use strict";

  /* A tree of the daemon has at most 1,000 elements, 8 deep. This is only so
     that a wrong one cannot hold up the page. */
  const MAX_NODES = 3000;
  const MAX_DEPTH = 24;
  const MAX_FIELD_CHARS = 2000;
  const MAX_KEPT_STATES = 200;
  const SVG_NS = "http://www.w3.org/2000/svg";

  const TONES = ["accent", "good", "warn", "bad"];
  /* The files of `assets/scenes`. */
  const SCENES = [
    "sun", "partly", "fog", "rain", "storm", "snow", "dusk", "night", "drizzle", "gale", "fog_night", "snow_sun",
    "snow_night", "cloud", "cloud_night", "rain_night"
  ];
  /* `plain` is only a place on the way, with nothing to pass. */
  const STOP_STATES = ["plain", "done", "warn", "now", "bad", "open"];
  const LOOKS = ["solid", "clear", "way", "free"];
  const ANSWERS = ["yes", "maybe", "no", "open"];
  /* Reforma has the letters of Western Europe only. A word with one letter of another font looks broken, so a
     large title with one that is missing is in the font of the system as a whole. */
  const NOT_IN_REFORMA = /(?![A-Za-z\u00aa\u00b5\u00ba\u00c0-\u00ff\u0131\u0141\u0142\u0152\u0153\u0160\u0161\u0174-\u0178\u017d\u017e\u0192\u02c6\u02c7\u03a9\u03c0\u1e80-\u1e85\u1ef2\u1ef3])\p{L}/u;
  const TOKENS = [
    "fg", "comment", "kw", "decl", "num", "op", "type", "prim", "str", "fn", "const", "meta", "module", "del",
    "title", "strong", "em"
  ];

  /* Material Icons, the rounded ones, as the Android app has them. From Google, under the Apache License 2.0. */
  const ICONS = {
    calendar: "M16 13h-3c-0.55 0-1 0.45-1 1v3c0 0.55 0.45 1 1 1h3c0.55 0 1-0.45 1-1v-3c0-0.55-0.45-1-1-1zM16 3v1L8 4L8 3c0-0.55-0.45-1-1-1s-1 0.45-1 1v1L5 4c-1.11 0-1.99 0.9-1.99 2L3 20c0 1.1 0.89 2 2 2h14c1.1 0 2-0.9 2-2L21 6c0-1.1-0.9-2-2-2h-1L18 3c0-0.55-0.45-1-1-1s-1 0.45-1 1zM18 20L6 20c-0.55 0-1-0.45-1-1L5 9h14v10c0 0.55-0.45 1-1 1z",
    clock: "M11.99 2C6.47 2 2 6.48 2 12s4.47 10 9.99 10C17.52 22 22 17.52 22 12S17.52 2 11.99 2zM12 20c-4.42 0-8-3.58-8-8s3.58-8 8-8s8 3.58 8 8s-3.58 8-8 8zM11.78 7h-0.06c-0.4 0-0.72 0.32-0.72 0.72v4.72c0 0.35 0.18 0.68 0.49 0.86l4.15 2.49c0.34 0.2 0.78 0.1 0.98-0.24c0.21-0.34 0.1-0.79-0.25-0.99l-3.87-2.3L12.5 7.72c0-0.4-0.32-0.72-0.72-0.72z",
    place: "M12 2c-4.2 0-8 3.22-8 8.2c0 3.18 2.45 6.92 7.34 11.23c0.38 0.33 0.95 0.33 1.33 0C17.55 17.12 20 13.38 20 10.2C20 5.22 16.2 2 12 2zM12 12c-1.1 0-2-0.9-2-2c0-1.1 0.9-2 2-2c1.1 0 2 0.9 2 2C14 11.1 13.1 12 12 12z",
    person: "M12 12c2.21 0 4-1.79 4-4s-1.79-4-4-4s-4 1.79-4 4s1.79 4 4 4zM12 14c-2.67 0-8 1.34-8 4v1c0 0.55 0.45 1 1 1h14c0.55 0 1-0.45 1-1v-1c0-2.66-5.33-4-8-4z",
    chat: "M20 2L4 2c-1.1 0-1.99 0.9-1.99 2L2 22l4-4h14c1.1 0 2-0.9 2-2L22 4c0-1.1-0.9-2-2-2zM7 9h10c0.55 0 1 0.45 1 1s-0.45 1-1 1L7 11c-0.55 0-1-0.45-1-1s0.45-1 1-1zM13 14L7 14c-0.55 0-1-0.45-1-1s0.45-1 1-1h6c0.55 0 1 0.45 1 1s-0.45 1-1 1zM17 8L7 8c-0.55 0-1-0.45-1-1s0.45-1 1-1h10c0.55 0 1 0.45 1 1s-0.45 1-1 1z",
    mail: "M20 4L4 4c-1.1 0-2 0.9-2 2v12c0 1.1 0.9 2 2 2h16c1.1 0 2-0.9 2-2L22 6c0-1.1-0.9-2-2-2zM19.6 8.25l-6.54 4.09c-0.65 0.41-1.47 0.41-2.12 0L4.4 8.25c-0.25-0.16-0.4-0.43-0.4-0.72c0-0.67 0.73-1.07 1.3-0.72L12 11l6.7-4.19c0.57-0.35 1.3 0.05 1.3 0.72c0 0.29-0.15 0.56-0.4 0.72z",
    video: "M17 10.5V7c0-0.55-0.45-1-1-1H4c-0.55 0-1 0.45-1 1v10c0 0.55 0.45 1 1 1h12c0.55 0 1-0.45 1-1v-3.5l2.29 2.29c0.63 0.63 1.71 0.18 1.71-0.71V8.91c0-0.89-1.08-1.34-1.71-0.71L17 10.5z",
    train: "M12 2c-4 0-8 0.5-8 4v9.5C4 17.43 5.57 19 7.5 19l-1.15 1.15c-0.31 0.31-0.09 0.85 0.36 0.85L7.8 21c0.13 0 0.26-0.05 0.35-0.15L10 19h4l1.85 1.85c0.09 0.09 0.22 0.15 0.35 0.15h1.09c0.45 0 0.67-0.54 0.35-0.85L16.5 19c1.93 0 3.5-1.57 3.5-3.5L20 6c0-3.5-4-4-8-4zM7.5 17c-0.83 0-1.5-0.67-1.5-1.5S6.67 14 7.5 14s1.5 0.67 1.5 1.5S8.33 17 7.5 17zM11 10L6 10L6 6h5v4zM16.5 17c-0.83 0-1.5-0.67-1.5-1.5s0.67-1.5 1.5-1.5s1.5 0.67 1.5 1.5s-0.67 1.5-1.5 1.5zM18 10h-5L13 6h5v4z",
    bus: "M4 16c0 0.88 0.39 1.67 1 2.22v1.28c0 0.83 0.67 1.5 1.5 1.5S8 20.33 8 19.5L8 19h8v0.5c0 0.82 0.67 1.5 1.5 1.5c0.82 0 1.5-0.67 1.5-1.5v-1.28c0.61-0.55 1-1.34 1-2.22L20 6c0-3.5-3.58-4-8-4s-8 0.5-8 4v10zM7.5 17c-0.83 0-1.5-0.67-1.5-1.5S6.67 14 7.5 14s1.5 0.67 1.5 1.5S8.33 17 7.5 17zM16.5 17c-0.83 0-1.5-0.67-1.5-1.5s0.67-1.5 1.5-1.5s1.5 0.67 1.5 1.5s-0.67 1.5-1.5 1.5zM18 11L6 11L6 6h12v5z",
    task: "M21.29 5.89l-10 10c-0.39 0.39-1.02 0.39-1.41 0l-2.83-2.83c-0.39-0.39-0.39-1.02 0-1.41l0 0c0.39-0.39 1.02-0.39 1.41 0l2.12 2.12l9.29-9.29c0.39-0.39 1.02-0.39 1.41 0l0 0C21.68 4.87 21.68 5.5 21.29 5.89zM15.77 2.74c-1.69-0.69-3.61-0.93-5.61-0.57C6.09 2.9 2.84 6.18 2.15 10.25C1.01 17 6.63 22.78 13.34 21.91c3.96-0.51 7.28-3.46 8.32-7.31c0.4-1.47 0.44-2.89 0.21-4.22c-0.13-0.8-1.12-1.11-1.7-0.54v0c-0.23 0.23-0.33 0.57-0.27 0.89c0.22 1.33 0.12 2.75-0.52 4.26c-1.16 2.71-3.68 4.7-6.61 4.97c-5.1 0.47-9.33-3.85-8.7-8.98c0.43-3.54 3.28-6.42 6.81-6.91c1.73-0.24 3.37 0.09 4.77 0.81c0.39 0.2 0.86 0.13 1.17-0.18l0 0c0.48-0.48 0.36-1.29-0.24-1.6C16.31 2.98 16.04 2.85 15.77 2.74z",
    check: "M9 16.17L5.53 12.7c-0.39-0.39-1.02-0.39-1.41 0c-0.39 0.39-0.39 1.02 0 1.41l4.18 4.18c0.39 0.39 1.02 0.39 1.41 0L20.29 7.71c0.39-0.39 0.39-1.02 0-1.41c-0.39-0.39-1.02-0.39-1.41 0L9 16.17z",
    warning: "M4.47 21h15.06c1.54 0 2.5-1.67 1.73-3L13.73 4.99c-0.77-1.33-2.69-1.33-3.46 0L2.74 18c-0.77 1.33 0.19 3 1.73 3zM12 14c-0.55 0-1-0.45-1-1v-2c0-0.55 0.45-1 1-1s1 0.45 1 1v2c0 0.55-0.45 1-1 1zM13 18h-2v-2h2v2z",
    error: "M12 2C6.48 2 2 6.48 2 12s4.48 10 10 10s10-4.48 10-10S17.52 2 12 2zM12 13c-0.55 0-1-0.45-1-1L11 8c0-0.55 0.45-1 1-1s1 0.45 1 1v4c0 0.55-0.45 1-1 1zM13 17h-2v-2h2v2z",
    info: "M12 2C6.48 2 2 6.48 2 12s4.48 10 10 10s10-4.48 10-10S17.52 2 12 2zM12 17c-0.55 0-1-0.45-1-1v-4c0-0.55 0.45-1 1-1s1 0.45 1 1v4c0 0.55-0.45 1-1 1zM13 9h-2L11 7h2v2z",
    light: "M12 22c1.1 0 2-0.9 2-2h-4C10 21.1 10.9 22 12 22zM9 19h6c0.55 0 1-0.45 1-1v0c0-0.55-0.45-1-1-1H9c-0.55 0-1 0.45-1 1v0C8 18.55 8.45 19 9 19zM12 2C7.86 2 4.5 5.36 4.5 9.5c0 3.82 2.66 5.86 3.77 6.5h7.46c1.11-0.64 3.77-2.68 3.77-6.5C19.5 5.36 16.14 2 12 2z",
    music: "M12 5v8.55c-0.94-0.54-2.1-0.75-3.33-0.32c-1.34 0.48-2.37 1.67-2.61 3.07c-0.46 2.74 1.86 5.08 4.59 4.65c1.96-0.31 3.35-2.11 3.35-4.1V7h2c1.1 0 2-0.9 2-2s-0.9-2-2-2h-2c-1.1 0-2 0.9-2 2z",
    play: "M8 6.82v10.36c0 0.79 0.87 1.27 1.54 0.84l8.14-5.18c0.62-0.39 0.62-1.29 0-1.69L9.54 5.98C8.87 5.55 8 6.03 8 6.82z",
    link: "M17 7h-3c-0.55 0-1 0.45-1 1s0.45 1 1 1h3c1.65 0 3 1.35 3 3s-1.35 3-3 3h-3c-0.55 0-1 0.45-1 1c0 0.55 0.45 1 1 1h3c2.76 0 5-2.24 5-5S19.76 7 17 7zM8 12c0 0.55 0.45 1 1 1h6c0.55 0 1-0.45 1-1s-0.45-1-1-1H9C8.45 11 8 11.45 8 12zM10 15H7c-1.65 0-3-1.35-3-3s1.35-3 3-3h3c0.55 0 1-0.45 1-1s-0.45-1-1-1H7c-2.76 0-5 2.24-5 5s2.24 5 5 5h3c0.55 0 1-0.45 1-1C11 15.45 10.55 15 10 15z",
    code: "M8.7 15.9L4.8 12l3.9-3.9c0.39-0.39 0.39-1.01 0-1.4c-0.39-0.39-1.01-0.39-1.4 0l-4.59 4.59c-0.39 0.39-0.39 1.02 0 1.41l4.59 4.6c0.39 0.39 1.01 0.39 1.4 0c0.39-0.39 0.39-1.01 0-1.4zM15.3 15.9l3.9-3.9l-3.9-3.9c-0.39-0.39-0.39-1.01 0-1.4c0.39-0.39 1.01-0.39 1.4 0l4.59 4.59c0.39 0.39 0.39 1.02 0 1.41l-4.59 4.6c-0.39 0.39-1.01 0.39-1.4 0c-0.39-0.39-0.39-1.01 0-1.4z",
    branch: "M17 11h3c1.11 0 2-0.9 2-2V5c0-1.11-0.9-2-2-2h-3c-1.11 0-2 0.9-2 2v1H9.01V5c0-1.11-0.9-2-2-2H4C2.9 3 2 3.9 2 5v4c0 1.11 0.9 2 2 2h3c1.11 0 2-0.9 2-2V8H11v7.01c0 1.65 1.34 2.99 2.99 2.99H15v1c0 1.11 0.9 2 2 2h3c1.11 0 2-0.9 2-2v-4c0-1.11-0.9-2-2-2h-3c-1.11 0-2 0.9-2 2v1h-1.01C13.45 16 13 15.55 13 15.01V8h2v1C15 10.1 15.9 11 17 11z",
    memory: "M13 8.57c-0.79 0-1.43 0.64-1.43 1.43s0.64 1.43 1.43 1.43s1.43-0.64 1.43-1.43S13.79 8.57 13 8.57zM13.21 3c-3.84-0.11-7 2.87-7.19 6.64L4.1 12.2C3.85 12.53 4.09 13 4.5 13H6v3c0 1.1 0.9 2 2 2h1v2c0 0.55 0.45 1 1 1h5c0.55 0 1-0.45 1-1v-3.68c2.44-1.16 4.1-3.68 4-6.58C19.86 6.12 16.82 3.11 13.21 3zM16 10c0 0.13-0.01 0.26-0.02 0.39l0.83 0.66c0.08 0.06 0.1 0.16 0.05 0.25l-0.8 1.39c-0.05 0.09-0.16 0.12-0.24 0.09l-0.99-0.4c-0.21 0.16-0.43 0.29-0.67 0.39L14 13.83c-0.01 0.1-0.1 0.17-0.2 0.17h-1.6c-0.1 0-0.18-0.07-0.2-0.17l-0.15-1.06c-0.25-0.1-0.47-0.23-0.68-0.39l-0.99 0.4c-0.09 0.03-0.2 0-0.25-0.09l-0.8-1.39c-0.05-0.08-0.03-0.19 0.05-0.25l0.84-0.66C10.01 10.26 10 10.13 10 10c0-0.13 0.02-0.27 0.04-0.39L9.19 8.95c-0.08-0.06-0.1-0.16-0.05-0.26l0.8-1.38c0.05-0.09 0.15-0.12 0.24-0.09l1 0.4c0.2-0.15 0.43-0.29 0.67-0.39l0.15-1.06C12.02 6.07 12.1 6 12.2 6h1.6c0.1 0 0.18 0.07 0.2 0.17l0.15 1.06c0.24 0.1 0.46 0.23 0.67 0.39l1-0.4c0.09-0.03 0.2 0 0.24 0.09l0.8 1.38c0.05 0.09 0.03 0.2-0.05 0.26l-0.85 0.66C15.99 9.73 16 9.86 16 10z",
    note: "M19 3H4.99C3.89 3 3 3.9 3 5l0.01 14c0 1.1 0.89 2 1.99 2h10l6-6V5C21 3.9 20.1 3 19 3zM8 8h8c0.55 0 1 0.45 1 1v0c0 0.55-0.45 1-1 1H8c-0.55 0-1-0.45-1-1v0C7 8.45 7.45 8 8 8zM11 14H8c-0.55 0-1-0.45-1-1v0c0-0.55 0.45-1 1-1h3c0.55 0 1 0.45 1 1v0C12 13.55 11.55 14 11 14zM14 19.5V15c0-0.55 0.45-1 1-1h4.5L14 19.5z",
    way: "M13.5 5.5c1.1 0 2-.9 2-2s-.9-2-2-2-2 .9-2 2 .9 2 2 2zM9.8 8.9L7.24 21.81c-.13.61.35 1.19.98 1.19h.08c.47 0 .87-.32.98-.78L10.9 15l2.1 2v5c0 .55.45 1 1 1s1-.45 1-1v-5.64c0-.55-.22-1.07-.62-1.45L12.9 13.5l.6-3c1.07 1.24 2.62 2.13 4.36 2.41.6.09 1.14-.39 1.14-1 0-.49-.36-.9-.85-.98-1.52-.25-2.78-1.15-3.45-2.33l-1-1.6c-.56-.89-1.68-1.25-2.65-.84L7.22 7.78C6.48 8.1 6 8.82 6 9.63V12c0 .55.45 1 1 1s1-.45 1-1V9.6l1.8-.7",
    bike: "M15.5 5.5c1.1 0 2-.9 2-2s-.9-2-2-2-2 .9-2 2 .9 2 2 2zM5 12c-2.8 0-5 2.2-5 5s2.2 5 5 5 5-2.2 5-5-2.2-5-5-5zm0 8.5c-1.9 0-3.5-1.6-3.5-3.5s1.6-3.5 3.5-3.5 3.5 1.6 3.5 3.5-1.6 3.5-3.5 3.5zm5.8-10l2.4-2.4.8.8c1.06 1.06 2.38 1.78 3.96 2.02.6.09 1.14-.39 1.14-1 0-.49-.37-.91-.85-.99-1.11-.18-2.02-.71-2.75-1.43l-1.9-1.9c-.5-.4-1-.6-1.6-.6s-1.1.2-1.4.6L7.8 8.4c-.4.4-.6.9-.6 1.4 0 .6.2 1.1.6 1.4L11 14v4c0 .55.45 1 1 1s1-.45 1-1v-4.4c0-.52-.2-1.01-.55-1.38L10.8 10.5zM19 12c-2.8 0-5 2.2-5 5s2.2 5 5 5 5-2.2 5-5-2.2-5-5-5zm0 8.5c-1.9 0-3.5-1.6-3.5-3.5s1.6-3.5 3.5-3.5 3.5 1.6 3.5 3.5-1.6 3.5-3.5 3.5z",
    car: "M18.92 6.01C18.72 5.42 18.16 5 17.5 5h-11c-.66 0-1.21.42-1.42 1.01l-1.97 5.67c-.07.21-.11.43-.11.66v7.16c0 .83.67 1.5 1.5 1.5S6 20.33 6 19.5V19h12v.5c0 .82.67 1.5 1.5 1.5.82 0 1.5-.67 1.5-1.5v-7.16c0-.22-.04-.45-.11-.66l-1.97-5.67zM6.5 16c-.83 0-1.5-.67-1.5-1.5S5.67 13 6.5 13s1.5.67 1.5 1.5S7.33 16 6.5 16zm11 0c-.83 0-1.5-.67-1.5-1.5s.67-1.5 1.5-1.5 1.5.67 1.5 1.5-.67 1.5-1.5 1.5zM5 11l1.27-3.82c.14-.4.52-.68.95-.68h9.56c.43 0 .81.28.95.68L19 11H5z",
    plane: "M21 14.58c0-.36-.19-.69-.49-.89L13 9V3.5c0-.83-.67-1.5-1.5-1.5S10 2.67 10 3.5V9l-7.51 4.69c-.3.19-.49.53-.49.89 0 .7.68 1.21 1.36 1L10 13.5V19l-1.8 1.35c-.13.09-.2.24-.2.4v.59c0 .33.32.57.64.48L11.5 21l2.86.82c.32.09.64-.15.64-.48v-.59c0-.16-.07-.31-.2-.4L13 19v-5.5l6.64 2.08c.68.21 1.36-.3 1.36-1z",
    again: "M7 7h10v1.79c0 .45.54.67.85.35l2.79-2.79c.2-.2.2-.51 0-.71l-2.79-2.79c-.31-.31-.85-.09-.85.36V5H6c-.55 0-1 .45-1 1v4c0 .55.45 1 1 1s1-.45 1-1V7zm10 10H7v-1.79c0-.45-.54-.67-.85-.35l-2.79 2.79c-.2.2-.2.51 0 .71l2.79 2.79c.31.31.85.09.85-.36V19h11c.55 0 1-.45 1-1v-4c0-.55-.45-1-1-1s-1 .45-1 1v3z",
    globe: "M12 2C6.48 2 2 6.48 2 12s4.48 10 10 10 10-4.48 10-10S17.52 2 12 2zm-1 17.93c-3.95-.49-7-3.85-7-7.93 0-.62.08-1.21.21-1.79L9 15v1c0 1.1.9 2 2 2v1.93zm6.9-2.54c-.26-.81-1-1.39-1.9-1.39h-1v-3c0-.55-.45-1-1-1H8v-2h2c.55 0 1-.45 1-1V7h2c1.1 0 2-.9 2-2v-.41c2.93 1.19 5 4.06 5 7.41 0 2.08-.8 3.97-2.1 5.39z"
  };
  const CHECK_CIRCLE = "M12 2C6.48 2 2 6.48 2 12s4.48 10 10 10s10-4.48 10-10S17.52 2 12 2zM9.29 16.29L5.7 12.7c-0.39-0.39-0.39-1.02 0-1.41c0.39-0.39 1.02-0.39 1.41 0L10 14.17l6.88-6.88c0.39-0.39 1.02-0.39 1.41 0c0.39 0.39 0.39 1.02 0 1.41l-7.59 7.59c-0.38 0.39-1.02 0.39-1.41 0z";
  const EXCLAMATION = "M12 3c-1.1 0-2 .9-2 2v8c0 1.1.9 2 2 2s2-.9 2-2V5c0-1.1-.9-2-2-2zM12 19m-2 0a2 2 0 1 0 4 0a2 2 0 1 0 -4 0z";
  const UNFOLD = "M12 5.83l2.46 2.46c0.39 0.39 1.02 0.39 1.41 0c0.39-0.39 0.39-1.02 0-1.41L12.7 3.7c-0.39-0.39-1.02-0.39-1.41 0L8.12 6.88c-0.39 0.39-0.39 1.02 0 1.41c0.39 0.39 1.02 0.39 1.41 0L12 5.83zM12 18.17l-2.46-2.46c-0.39-0.39-1.02-0.39-1.41 0c-0.39 0.39-0.39 1.02 0 1.41l3.17 3.18c0.39 0.39 1.02 0.39 1.41 0l3.17-3.17c0.39-0.39 0.39-1.02 0-1.41c-0.39-0.39-1.02-0.39-1.41 0L12 18.17z";
  const HISTORY = "M13.26 3C8.17 2.86 4 6.95 4 12L2.21 12c-0.45 0-0.67 0.54-0.35 0.85l2.79 2.8c0.2 0.2 0.51 0.2 0.71 0l2.79-2.8c0.31-0.31 0.09-0.85-0.36-0.85L6 12c0-3.9 3.18-7.05 7.1-7c3.72 0.05 6.85 3.18 6.9 6.9c0.05 3.91-3.1 7.1-7 7.1c-1.61 0-3.1-0.55-4.28-1.48c-0.4-0.31-0.96-0.28-1.32 0.08c-0.42 0.42-0.39 1.13 0.08 1.49C9 20.29 10.91 21 13 21c5.05 0 9.14-4.17 9-9.26c-0.13-4.69-4.05-8.61-8.74-8.74zM12.75 8c-0.41 0-0.75 0.34-0.75 0.75v3.68c0 0.35 0.19 0.68 0.49 0.86l3.12 1.85c0.36 0.21 0.82 0.09 1.03-0.26c0.21-0.36 0.09-0.82-0.26-1.03l-2.88-1.71v-3.4c0-0.4-0.34-0.74-0.75-0.74z";
  const CHEVRON = "M15.88 9.29L12 13.17L8.12 9.29c-0.39-0.39-1.02-0.39-1.41 0c-0.39 0.39-0.39 1.02 0 1.41l4.59 4.59c0.39 0.39 1.02 0.39 1.41 0l4.59-4.59c0.39-0.39 0.39-1.02 0-1.41c-0.39-0.38-1.03-0.39-1.42 0z";
  const OPEN = "M18 19H6c-0.55 0-1-0.45-1-1V6c0-0.55 0.45-1 1-1h5c0.55 0 1-0.45 1-1s-0.45-1-1-1H5c-1.11 0-2 0.9-2 2v14c0 1.1 0.9 2 2 2h14c1.1 0 2-0.9 2-2v-6c0-0.55-0.45-1-1-1s-1 0.45-1 1v5c0 0.55-0.45 1-1 1zM14 4c0 0.55 0.45 1 1 1h2.59l-9.13 9.13c-0.39 0.39-0.39 1.02 0 1.41c0.39 0.39 1.02 0.39 1.41 0L19 6.41V9c0 0.55 0.45 1 1 1s1-0.45 1-1V4c0-0.55-0.45-1-1-1h-5c-0.55 0-1 0.45-1 1z";
  const CLOSE = "M18.3 5.7a1 1 0 0 0-1.4 0L12 10.6 7.1 5.7a1 1 0 0 0-1.4 1.4l4.9 4.9-4.9 4.9a1 1 0 0 0 1.4 1.4l4.9-4.9 4.9 4.9a1 1 0 0 0 1.4-1.4L13.4 12l4.9-4.9a1 1 0 0 0 0-1.4z";

  /* An `amount` is in thousandths of at least 4 mm for an hour and 10 mm for a day (`FULL_HOUR_MM` and
     `FULL_DAY_MM` in `src/widget/kinds/weather.rs`). Below these, 1 mm each, all bars would be alike. */
  const TINY_IN_AN_HOUR = 250;
  const TINY_IN_A_DAY = 100;

  /* In minutes. */
  const DAY = 1440;

  /* The addresses of pictures that this page has had, and what did not come. */
  const loaded = new Set();
  const broken = new Set();
  /* The photos that did not come when they were last asked for. */
  const gone = new Set();
  /* How often a conversation was opened. */
  let view = 0;

  /* For a conversation that is opened: a photo of the vault can be there again by now, or be another one. */
  function openAgain() {
    view += 1;
    broken.clear();
  }
  const MINUS = "M5 11h14c0.55 0 1 0.45 1 1s-0.45 1-1 1H5c-0.55 0-1-0.45-1-1s0.45-1 1-1z";
  const PLUS = "M11 5c0-0.55 0.45-1 1-1s1 0.45 1 1v6h6c0.55 0 1 0.45 1 1s-0.45 1-1 1h-6v6c0 0.55-0.45 1-1 1s-1-0.45-1-1v-6H5c-0.55 0-1-0.45-1-1s0.45-1 1-1h6V5z";

  const TONE_ICONS = { good: CHECK_CIRCLE, warn: ICONS.warning, bad: ICONS.error };

  const ALL_COPY = (function readCopy() {
    const node = document.getElementById("hc-copy");
    try {
      return (node && JSON.parse(node.textContent)) || {};
    } catch (_) {
      return {};
    }
  })();
  const COPY = ALL_COPY.card || {};
  const TURN_COPY = ALL_COPY.turn || {};

  /* ------------------------------------------------------------------------
     Reading a tree
     ------------------------------------------------------------------------ */
  const isText = (value) => typeof value === "string";
  const isInt = (value) => Number.isInteger(value);
  const optional = (value) => (isText(value) ? value : null);
  const oneOf = (names, value) => (names.indexOf(value) === -1 ? null : value);
  const known = (table, value) =>
    isText(value) && Object.prototype.hasOwnProperty.call(table, value) ? value : null;

  function httpsUrl(raw) {
    if (!isText(raw)) return null;
    try {
      const url = new URL(raw);
      return url.protocol === "https:" ? url.href : null;
    } catch (_) {
      return null;
    }
  }

  function readAction(raw) {
    if (raw === undefined || raw === null) return null;
    if (typeof raw === "object") {
      if (raw.type === "prompt" && isText(raw.text)) return { type: "prompt", text: raw.text };
      if (raw.type === "submit" && isText(raw.text)) return { type: "submit", text: raw.text };
      if (raw.type === "compose") {
        return { type: "compose", text: optional(raw.text) || "", hint: optional(raw.hint) };
      }
      if (raw.type === "url" && httpsUrl(raw.url)) return { type: "url", url: httpsUrl(raw.url) };
      if (raw.type === "host") return { type: "host", sends: raw.sends === true };
    }
    return { type: "unknown" };
  }

  function readRuns(raw) {
    if (!Array.isArray(raw)) return [];
    return raw
      .filter((run) => run && isText(run.text))
      .map((run) => ({ token: oneOf(TOKENS, run.token), text: run.text }));
  }

  /* The value that a slider of the page shows for `value`, so that no other one is sent. */
  function levelIn(min, max, step, value) {
    if (max <= min) return min;
    const steps = Math.min(Math.round((Math.max(value, min) - min) / step), Math.floor((max - min) / step));
    return min + steps * step;
  }

  const offers = (choice, value) =>
    choice.children.some((child) => child.type === "option" && child.value === value);

  const listOf = (raw) => (Array.isArray(raw) ? raw : []).filter((one) => one && typeof one === "object");

  /* How far something has come. A state that is not known says nothing, and holds nothing up. */
  function readTrack(raw) {
    if (!raw || typeof raw !== "object" || Array.isArray(raw)) return null;
    return {
      into: optional(raw.into),
      state: raw.state === "warn" ? "open" : oneOf(STOP_STATES, raw.state) || "open",
      draft: raw.draft === true,
      stops: listOf(raw.stops).filter((stop) => optional(stop.label)).map((stop) => ({
        label: stop.label, value: optional(stop.value), state: oneOf(STOP_STATES, stop.state) || "plain"
      }))
    };
  }

  /* Minutes from the midnight that a row begins with, as shares of the width. What lies outside is not drawn,
     and what goes on there is cut off. */
  function readHours(raw) {
    if (!raw || !isInt(raw.from) || !isInt(raw.to) || raw.to <= raw.from) return null;
    const share = (minute) => (minute - raw.from) / (raw.to - raw.from);
    const isWithin = (minute) => isInt(minute) && minute >= raw.from && minute <= raw.to;
    const count = (value, least) => Math.min(99, isInt(value) ? Math.max(least, value) : least);
    const readSpan = function (span) {
      const lanes = count(span.lanes, 1);
      return {
        from: Math.max(0, share(span.from)),
        to: Math.min(1, share(span.to)),
        begins: span.from >= raw.from,
        ends: span.to <= raw.to,
        lane: Math.min(lanes - 1, count(span.lane, 0)),
        lanes: lanes,
        look: oneOf(LOOKS, span.look) || "solid",
        title: optional(span.title),
        open: span.open === true,
        faint: span.faint === true
      };
    };
    const rows = listOf(raw.rows).map((row) => ({
      label: optional(row.label),
      note: optional(row.note),
      today: row.today === true,
      aside: optional(row.aside),
      spans: listOf(row.spans)
        .filter((span) => isInt(span.from) && isInt(span.to) && span.to >= span.from && span.to > raw.from && span.from < raw.to)
        .map(readSpan)
    }));
    const midnights = [];
    if (raw.to - raw.from > 2 * DAY) {
      for (let at = raw.from + DAY; at < raw.to && midnights.length < 60; at += DAY) midnights.push(share(at));
    }
    return {
      now: isWithin(raw.now) ? share(raw.now) : null,
      nowText: optional(raw.now_text),
      ticks: listOf(raw.ticks).filter((tick) => isWithin(tick.at) && isText(tick.text))
        .map((tick) => ({ at: share(tick.at), text: tick.text })),
      midnights: midnights,
      rows: rows,
      panes: listOf(raw.panes)
        .filter((pane) => isText(pane.title) && isInt(pane.first) && isInt(pane.last) &&
          pane.first <= pane.last && pane.last >= 0 && pane.first < rows.length)
        .map((pane) => ({
          first: Math.max(0, pane.first),
          last: Math.min(rows.length - 1, pane.last),
          title: pane.title,
          look: oneOf(LOOKS, pane.look) || "solid",
          begins: pane.begins !== false,
          ends: pane.ends !== false
        }))
    };
  }

  function readCover(raw) {
    const track = readTrack(raw.track);
    const hours = track ? null : readHours(raw.hours);
    const isDrawn = Boolean(track || hours);
    return {
      // A track or the hours stand where the picture would.
      scene: isDrawn ? null : oneOf(SCENES, raw.scene),
      url: isDrawn ? null : httpsUrl(raw.url),
      stored: !isDrawn && raw.stored === true,
      track: track,
      hours: hours,
     alt: optional(raw.alt) || "",
      over: optional(raw.over),
      overNote: optional(raw.over_note),
      figure: optional(raw.figure),
      title: optional(raw.title),
      note: optional(raw.note),
      figures: listOf(raw.figures)
        .filter((figure) => isText(figure.label) && isText(figure.value))
        .map((figure) => ({ label: figure.label, value: figure.value, unit: optional(figure.unit) }))
    };
  }

  /* What is missing is null, which is not 0. */
  const readPoint = (raw) => ({
    label: optional(raw.label) || "",
    sky: known(SKIES, raw.sky),
    low: isInt(raw.low) ? raw.low : null,
    high: isInt(raw.high) ? raw.high : null,
    amount: isInt(raw.amount) ? Math.min(1000, Math.max(0, raw.amount)) : null,
    amountText: optional(raw.amount_text),
    extra: optional(raw.extra),
    tone: oneOf(TONES, raw.tone),
    cover: raw.cover && typeof raw.cover === "object" ? readCover(raw.cover) : null
  });

  const allTexts = (raw) => Array.isArray(raw) && raw.every(isText);
  const readPortion = (raw) =>
    raw && allTexts(raw.amounts)
      ? { of: optional(raw.of), amounts: raw.amounts, units: allTexts(raw.units) ? raw.units : [] }
      : null;

  /* The buttons of an agenda are elements like all others, so they are its children. */
  function readAgenda(n) {
    const inner = [];
    const entries = listOf(n.entries).filter((entry) => isText(entry.title)).map((entry) => ({
      when: optional(entry.when),
      whenNote: optional(entry.when_note),
      look: oneOf(LOOKS, entry.look) || "solid",
      isBeside: isInt(entry.lane) && entry.lane > 0,
      faint: entry.faint === true,
      journey: entry.journey === true,
      title: entry.title,
      subtitle: optional(entry.subtitle),
      notes: listOf(entry.notes).filter((note) => isText(note.text)).map((note) => ({
        text: note.text, icon: known(ICONS, note.icon), tone: oneOf(TONES, note.tone)
      })),
      url: httpsUrl(entry.url),
      button: entry.button && entry.button.type === "button" ? inner.push(entry.button) - 1 : null
    }));
    return entries.length > 0 && { entries: entries, inner: inner };
  }

  function readPeople(n) {
    const groups = listOf(n.groups).filter((group) => isText(group.label)).map((group) => ({
      label: group.label,
      answer: oneOf(ANSWERS, group.answer) || "open",
      people: listOf(group.people).filter((person) => isText(person.name)).map((person) => ({
        name: person.name, initials: optional(person.initials) || "", note: optional(person.note)
      })),
      more: optional(group.more)
    }));
    return groups.length > 0 && { groups: groups };
  }

  /* One of several contents, by the row of the hours above that is chosen. */
  function readPages(n) {
    const pages = listOf(n.pages);
    return pages.length > 0 && {
      current: isInt(n.current) && n.current >= 0 && n.current < pages.length ? n.current : 0,
      inner: pages.map((page) => ({ type: "page", children: page.children }))
    };
  }

  /* What each element has besides its children, or null if it lacks what it needs. Its children
     are then drawn as if the element were unknown. `inner` is what is read as its children instead. */
  const READERS = {
    section: (n) => ({ title: optional(n.title) }),
    row: () => ({}),
    grid: () => ({}),
    list: (n) => ({ numbered: n.numbered === true }),
    split: () => ({}),
    cover: (n) => ({ cover: readCover(n) }),
    course: (n) => listOf(n.points).length > 0 && {
      amountLabel: optional(n.amount_label),
      extraLabel: optional(n.extra_label),
      current: isInt(n.current) ? n.current : null,
      per: oneOf(["day", "hour"], n.per),
      points: listOf(n.points).map(readPoint)
    },
    agenda: readAgenda,
    people: readPeople,
    pages: readPages,
    page: () => ({}),
    item: (n) => isText(n.title) && {
      title: n.title,
      subtitle: optional(n.subtitle),
      meta: optional(n.meta),
      portion: readPortion(n.portion),
      icon: known(ICONS, n.icon),
      tone: oneOf(TONES, n.tone),
      url: httpsUrl(n.url),
      name: isText(n.name) && typeof n.checked === "boolean" ? n.name : null,
      checked: n.checked === true,
      action: readAction(n.action)
    },
    disclosure: (n) => isText(n.title) && { title: n.title, open: n.open === true },
    text: (n) => isText(n.text) && {
      text: n.text,
      role: oneOf(["lead", "note", "quote"], n.role) || "body",
      tone: oneOf(TONES, n.tone)
    },
    badge: (n) => isText(n.text) && {
      text: n.text,
      tone: oneOf(TONES, n.tone),
      icon: known(ICONS, n.icon)
    },
    code: (n) => ({
      lines: Array.isArray(n.lines) ? n.lines.map(readRuns) : [],
      text: optional(n.text) || ""
    }),
    diff: (n) => ({
      lines: (Array.isArray(n.lines) ? n.lines : [])
        .filter((line) => line && typeof line === "object")
        .map((line) => ({ op: oneOf(["add", "del"], line.op) || "same", runs: readRuns(line.runs) }))
    }),
    progress: (n) => isInt(n.value) && isInt(n.max) && n.value >= 0 && n.max >= 0 && {
      value: n.value, max: n.max, label: optional(n.label)
    },
    image: (n) => isText(n.url) && {
      url: httpsUrl(n.url),
      alt: optional(n.alt) || "",
      aspect: oneOf(["wide", "tall"], n.aspect) || "square"
    },
    divider: () => ({}),
    count: (n) => isText(n.of) && isText(n.label) && { of: n.of, label: n.label },
    button: (n) => isText(n.name) && isText(n.label) && {
      name: n.name,
      label: n.label,
      tone: oneOf(TONES, n.tone),
      icon: known(ICONS, n.icon),
      action: readAction(n.action)
    },
    toggle: (n) => isText(n.name) && isText(n.label) && {
      name: n.name, label: n.label, checked: n.checked === true, action: readAction(n.action)
    },
    slider: (n) => isText(n.name) && isText(n.label) &&
      [n.min, n.max, n.step, n.value].every(isInt) && {
      name: n.name,
      label: n.label,
      min: n.min,
      max: n.max,
      step: Math.max(1, n.step),
      value: levelIn(n.min, n.max, Math.max(1, n.step), n.value),
      unit: optional(n.unit),
      action: readAction(n.action)
    },
    stepper: (n) => isText(n.name) && isText(n.label) && [n.min, n.max, n.value].every(isInt) &&
      allTexts(n.texts) && n.max >= n.min && n.texts.length === n.max - n.min + 1 && {
      name: n.name, label: n.label, min: n.min, max: n.max, value: levelIn(n.min, n.max, 1, n.value), texts: n.texts
    },
    choice: (n) => isText(n.name) && isText(n.label) && {
      name: n.name, label: n.label, value: optional(n.value), action: readAction(n.action)
    },
    option: (n) => isText(n.value) && isText(n.label) && { value: n.value, label: n.label },
    field: (n) => isText(n.name) && isText(n.label) && {
      name: n.name,
      label: n.label,
      value: optional(n.value) || "",
      action: readAction(n.action)
    }
  };
  /* The children of the last four say the same for a page that does not know them. */
  const LEAVES = [
    "text", "badge", "code", "diff", "progress", "image", "divider", "count", "button", "toggle",
    "slider", "option", "field", "cover", "course", "stepper", "people"
  ];

  function readNodes(raw, depth, card) {
    const nodes = [];
    if (!Array.isArray(raw)) return nodes;
    for (const value of raw) {
      if (!value || typeof value !== "object" || Array.isArray(value)) continue;
      if (card.size >= MAX_NODES || depth > MAX_DEPTH) {
        card.cut = true;
        break;
      }
      card.size += 1;
      const type = known(READERS, value.type);
      const fields = type ? READERS[type](value) : null;
      const node = Object.assign({ type: fields ? type : "unknown" }, fields || {});
      const inner = node.inner || value.children;
      delete node.inner;
      node.children = fields && LEAVES.indexOf(type) !== -1 ? [] : readNodes(inner, depth + 1, card);
      nodes.push(node);
    }
    return nodes;
  }

  function readCard(view, title) {
    const raw = view && typeof view === "object" ? view : {};
    const card = {
      title: optional(raw.title) || title || "",
      subtitle: optional(raw.subtitle),
      group: optional(raw.group),
      // Whatever another word means, not letting the inputs be used is the safer reading.
      state: raw.state === "active" ? "active" : "done",
      size: 0,
      cut: false
    };
    card.children = readNodes(raw.children, 1, card);
    return card;
  }

  function walk(nodes, visit) {
    for (const node of nodes) {
      visit(node);
      walk(node.children, visit);
    }
  }

  /* What an input holds before it is touched. A choice with nothing chosen holds nothing. */
  function initialValue(node) {
    switch (node.type) {
      case "item":
        return node.name === null ? undefined : node.checked;
      case "toggle":
        return node.checked;
      case "choice":
        return node.value !== null && offers(node, node.value) ? node.value : undefined;
      case "slider":
      case "stepper":
      case "field":
        return node.value;
      default:
        return undefined;
    }
  }

  function initialValues(card) {
    const values = Object.create(null);
    walk(card.children, function (node) {
      const value = initialValue(node);
      if (value !== undefined) values[node.name] = value;
    });
    return values;
  }

  /* `<ticked>/<all> <label>` over what can be ticked and whose name starts with the segment `of`. */
  function countTexts(card, values) {
    const groups = new Map();
    walk(card.children, function (node) {
      if (node.type !== "toggle" && (node.type !== "item" || node.name === null)) return;
      const of = node.name.split(".", 1)[0];
      const group = groups.get(of) || { ticked: 0, all: 0 };
      const now = typeof values[node.name] === "boolean" ? values[node.name] : node.checked;
      group.all += 1;
      if (now) group.ticked += 1;
      groups.set(of, group);
    });
    const texts = [];
    walk(card.children, function (node) {
      if (node.type !== "count") return;
      const group = groups.get(node.of) || { ticked: 0, all: 0 };
      texts.push(group.ticked + "/" + group.all + " " + node.label);
    });
    return texts;
  }

  /* ------------------------------------------------------------------------
     What the page does for a control, and what it keeps of a card
     ------------------------------------------------------------------------ */
  const host = {
    /* Asks Computer. */
    prompt: null,
    /* (text, hint): fills the composer and sends nothing. */
    compose: null,
    /* ({turnId, widgetId, rev, control, values, actionId}): the daemon carries it out, and what it
       says goes to `answered`. False if it cannot be sent. */
    send: null,
    /* What to load for a card's image. */
    imageUrl: (url) => url,
    /* ({turnId, widgetId, rev}): where the page gets the picture of a card that the daemon has in the vault. */
    storedUrl: () => null,
    /* The picture of a scene, beside this file. */
    sceneUrl: (name) => "scenes/" + name + ".webp"
  };

  function canRun(action) {
    if (!action) return false;
    switch (action.type) {
      case "url":
        return true;
      case "prompt":
        return Boolean(host.prompt);
      case "compose":
        return Boolean(host.compose);
      case "submit":
      case "host":
        return Boolean(host.send);
      default:
        return false;
    }
  }

  /* What sends a message has to wait while the conversation is answering. */
  const sends = (action) =>
    Boolean(action) &&
    (action.type === "prompt" || action.type === "submit" || (action.type === "host" && action.sends));

  let busy = false;
  /* The controls whose action the daemon has not answered yet. */
  const running = new Set();
  const keyOf = (turnId, widgetId, name) => [turnId, widgetId, name].join("\n");

  /* The cards whose inputs went along with an action that is being carried out: by its control until
     the daemon has answered, and then for as long as the turn runs that it started. What is shown is
     what is carried out, so they cannot be changed. */
  const taken = new Map();
  const inTurn = new Set();
  const isTaken = (card) => inTurn.has(card) || Array.from(taken.values()).includes(card);

  const mustWait = (action, key) =>
    running.has(key) || (sends(action) && (busy || running.size > 0));

  const syncControl = (control) => {
    control.disabled =
      control.hcOff ||
      Boolean(control.hcAction && mustWait(control.hcAction, control.hcKey)) ||
      Boolean(control.hcCard && isTaken(control.hcCard));
    if (control.disabled && control.hcPutBack) control.hcPutBack();
  };

  /* Whether a control of a card in the page is about to start a turn. */
  const starting = () =>
    Array.from(document.querySelectorAll(".hc-card [data-acts]")).some(
      (control) => sends(control.hcAction) && running.has(control.hcKey)
    );

  /* What to do when the daemon has answered, by the id of the action. */
  const waitingFor = new Map();
  /* The last press of each control, if it has no definite answer: the same again has the same id, so
     that the daemon does not do it twice. Only the last one, because after "off" another "on" is
     meant, also when nobody knows what became of the first. */
  const unsettled = new Map();

  function newActionId() {
    const bytes = crypto.getRandomValues(new Uint8Array(16));
    return Array.from(bytes, (b) => b.toString(16).padStart(2, "0")).join("");
  }

  function post(press, done) {
    const key = keyOf(press.turnId, press.widgetId, press.control);
    const same = JSON.stringify(press);
    const last = unsettled.get(key);
    const actionId = last && last.same === same ? last.actionId : newActionId();
    unsettled.set(key, { same: same, actionId: actionId });
    waitingFor.set(actionId, { key: key, done: done });
    if (!host.send(Object.assign({ actionId: actionId }, press))) {
      answered({ actionId: actionId, outcome: "failed" });
    }
  }

  /* ev: { actionId, outcome, settled }, where `settled` says that the daemon is through with it. */
  function answered(ev) {
    const wait = waitingFor.get(ev.actionId);
    if (!wait) return;
    waitingFor.delete(ev.actionId);
    if (ev.settled) unsettled.delete(wait.key);
    wait.done(ev.outcome === "done" || ev.outcome === "started");
  }

  /* The control that had the focus when it was locked. Each step of a slider with the keyboard is an
     action, so the next one needs the focus back. */
  let lostFocus = null;

  /* After `disabled` is set for what the conversation does not change. `card` is for an input. */
  function setUpAction(control, action, key, card) {
    if (!action && !card) return;
    control.hcOff = control.disabled;
    control.hcAction = action;
    control.hcKey = key;
    control.hcCard = card;
    control.dataset.acts = "";
    syncControl(control);
  }

  /* The cards that are there stay as they are, only their controls change. */
  function syncControls() {
    const focused = document.activeElement;
    const controls = Array.from(document.querySelectorAll(".hc-card [data-acts]"));
    controls.forEach(syncControl);
    if (focused && focused.disabled && focused.hcKey) lostFocus = focused.hcKey;
    const back = lostFocus && controls.find((control) => control.hcKey === lostFocus && !control.disabled);
    if (!back) return;
    lostFocus = null;
    const now = document.activeElement;
    if (!now || now === document.body) back.focus({ preventScroll: true });
  }

  function setBusy(answering) {
    if (busy === answering) return;
    busy = answering;
    if (!busy) inTurn.clear();
    syncControls();
  }

  const states = new Map();

  /* `point` is the point of a course that was chosen, `day` the row of the hours,
     `came` is when its track was first seen, `told` is what a message has said about an input, `left` what a person did not want to say, and
     `worked` what the last action of an input that was done has set. */
  function stateFor(turnId, widgetId) {
    const fresh = () => ({
      touched: new Map(), open: new Map(), told: new Map(), left: new Map(), worked: new Map(), point: null, day: null, came: null
    });
    if (!turnId || !widgetId) return fresh();
    const key = turnId + "\n" + widgetId;
    const state = states.get(key) || fresh();
    states.delete(key);
    states.set(key, state);
    if (states.size > MAX_KEPT_STATES) states.delete(states.keys().next().value);
    return state;
  }

  /* All that an input says about what it is for. Names only count the rows of a card, so a newer card
     can have the same name on another row. */
  const saysOf = (node) =>
    node.type === "item"
      ? JSON.stringify([node.title, node.subtitle, node.meta, node.children])
      : node.label;

  /* A change by a person stays only as long as the card still says what it said when they made it,
     and still offers what they chose. */
  function stillFits(node, touched) {
    if (touched.base !== initialValue(node) || touched.says !== saysOf(node)) return false;
    if (node.type === "choice") return offers(node, touched.value);
    if (node.type === "slider" || node.type === "stepper") return touched.value >= node.min && touched.value <= node.max;
    return true;
  }

  /* ------------------------------------------------------------------------
     Drawing
     ------------------------------------------------------------------------ */
  let lastId = 0;
  const newId = () => "hc-card-" + (lastId += 1);

  function el(tag, className, text) {
    const node = document.createElement(tag);
    if (className) node.className = className;
    if (text !== undefined && text !== null) node.textContent = text;
    return node;
  }

  /* The text of a card may be in another direction than the page. */
  function words(tag, className, text) {
    const node = el(tag, className, text);
    node.dir = "auto";
    return node;
  }

  function icon(path, className) {
    const svg = document.createElementNS(SVG_NS, "svg");
    svg.setAttribute("viewBox", "0 0 24 24");
    svg.setAttribute("aria-hidden", "true");
    svg.setAttribute("class", "hc-icon" + (className ? " " + className : ""));
    const line = document.createElementNS(SVG_NS, "path");
    line.setAttribute("d", path);
    svg.appendChild(line);
    return svg;
  }

  function drawing(tag, attributes, children) {
    const node = document.createElementNS(SVG_NS, tag);
    for (const name of Object.keys(attributes)) node.setAttribute(name, attributes[name]);
    for (const child of children || []) node.appendChild(child);
    return node;
  }

  /* The weather, in a few round shapes on a grid of 32, each lit from above. They have their own colors, as
     a picture has. The stylesheet changes two of them for a light card. */
  const PAINTS = {
    sun: ["#ffdf5c", "#ffa319"],
    ray: ["#ffc93c", "#ff9a1f"],
    moon: ["#fff0b8", "#f3be4b"],
    cloud: ["#f7fafe", "#a9bfda"],
    gray: ["#d3deeb", "#7e94b2"],
    dark: ["#a3b2c9", "#566a8a"],
    water: ["#6cc0ff", "#1f7df1"],
    ice: ["#d8f0ff", "#74bff5"],
    bolt: ["#ffe45c", "#ffb000"],
    air: ["#9ed8f2", "#4f9fd6"],
    mist: ["#c3d1e1", "#91a6bf"]
  };
  const CLOUD = "M4.9 17.4A4.9 4.9 0 0 1 4.27 7.64A6.3 6.3 0 0 1 16.3 4.25A4.6 4.6 0 0 1 22.38 8.16A4.9 4.9 0 0 1 20.1 17.4Z";
  const MOON = "M13.75 6.58A10 10 0 1 0 24.34 20.06A8.8 8.8 0 0 1 13.75 6.58Z";
  const BOLT = "M18.6 15.4L11.6 23.8H15.6L13.6 30.4L21.2 21.4H17Z";

  /* What to draw for each sky, from back to front. */
  const SKIES = {
    sun: [["sun", 16, 16, 7]],
    partly: [["sun", 20.2, 11.4, 5.6], ["cloud", "cloud", 2.5, 11.5, 1, "sun", 20.2, 12]],
    cloud: [["cloud", "gray", 12.4, 5.6, 0.72], ["cloud", "cloud", 2, 9.4, 1.02, "gray", 22, 12]],
    fog: [["cloud", "cloud", 3.4, 2.6, 0.98], ["mist", 6, 23.4, 14.5], ["mist", 22.8, 23.4, 3.6], ["mist", 9, 27.6, 3], ["mist", 14.4, 27.6, 11.6]],
    drizzle: [["cloud", "cloud", 3.4, 3.6, 1], ["drop", 11, 23.4, 2.6], ["drop", 17, 23.4, 2.6], ["drop", 22.6, 23.4, 2.6], ["drop", 13.4, 28, 1.6], ["drop", 19.4, 28, 1.6]],
    rain: [["cloud", "gray", 3.4, 3.2, 1], ["drop", 10.4, 23.2, 5], ["drop", 16.4, 23.2, 7.2], ["drop", 22.4, 23.2, 5]],
    downpour: [["cloud", "dark", 3.4, 2.4, 1], ["drop", 8.6, 22.4, 5.4], ["drop", 13.6, 22.4, 8.6], ["drop", 18.6, 22.4, 8.6], ["drop", 23.6, 22.4, 5.4]],
    sleet: [["cloud", "gray", 3.4, 3, 1], ["drop", 11, 23.2, 5.4], ["drop", 22.4, 23.2, 5.4], ["flake", 16, 27, 2.8]],
    snow: [["cloud", "cloud", 3.4, 2.4, 1], ["flake", 9.6, 24.6, 2.7], ["flake", 16.4, 27.4, 3.1], ["flake", 23, 24.2, 2.4]],
    thunder: [["cloud", "dark", 3.4, 2.4, 1], ["drop", 9.4, 22.8, 4.6], ["drop", 23.4, 22.8, 4.6], ["bolt"]],
    wind: [["air", 5, 28.6, "M3.4 12.6H17.4A3.8 3.8 0 1 0 13.73 7.82M6.4 17.4H24.2A4 4 0 1 0 20.74 11.4M3.4 22.2H15.8A3.2 3.2 0 1 1 13.03 27"]],
    night: [["moon", 0, 0, 1], ["star", 25, 8.2, 2.9], ["star", 27.6, 16, 1.8]],
    partly_night: [["moon", 9, -1.14, 0.76], ["cloud", "gray", 2.5, 11.5, 1, "moon", 20, 13]]
  };

  function skyIcon(sky) {
    const svg = drawing("svg", { viewBox: "0 0 32 32", "aria-hidden": "true", class: "hc-sky" });
    /* From `top` to `bottom` of what is painted, in its own coordinates: a line has no box to go by. */
    const paint = function (name, top, bottom) {
      const id = newId();
      const [from, to] = PAINTS[name];
      svg.appendChild(drawing("linearGradient", {
        id: id, class: "hc-paint-" + name, gradientUnits: "userSpaceOnUse", x1: 0, x2: 0, y1: top, y2: bottom
      }, [drawing("stop", { offset: 0, "stop-color": from }), drawing("stop", { offset: 1, "stop-color": to })]));
      return "url(#" + id + ")";
    };
    const line = (d, name, top, bottom, width) => svg.appendChild(drawing("path", {
      d: d, fill: "none", stroke: paint(name, top - width / 2, bottom + width / 2), "stroke-width": width, "stroke-linecap": "round"
    }));
    const spokes = function (count, turned, x, y, from, to) {
      const at = (angle, radius) => (x + Math.cos(angle) * radius).toFixed(2) + " " + (y + Math.sin(angle) * radius).toFixed(2);
      return Array.from({ length: count }, function (_, i) {
        const angle = turned + (i * 2 * Math.PI) / count;
        return "M" + at(angle, from) + "L" + at(angle, to);
      }).join("");
    };
    const DRAW = {
      sun(x, y, r) {
        line(spokes(8, Math.PI / 8, x, y, r * 1.42, r * 1.86), "ray", y - r * 1.72, y + r * 1.72, r * 0.36);
        svg.appendChild(drawing("circle", { cx: x, cy: y, r: r, fill: paint("sun", y - r, y + r) }));
      },
      moon(x, y, scale) {
        svg.appendChild(drawing("path", {
          d: MOON, fill: paint("moon", 6.5, 26.5), transform: "translate(" + x + " " + y + ") scale(" + scale + ")"
        }));
      },
      star(x, y, r) {
        const [cx, cy] = [x, y];
        svg.appendChild(drawing("path", {
          d: "M" + cx + " " + (cy - r) + "Q" + cx + " " + cy + " " + (cx + r) + " " + cy + "Q" + cx + " " + cy + " " + cx + " " + (cy + r) +
            "Q" + cx + " " + cy + " " + (cx - r) + " " + cy + "Q" + cx + " " + cy + " " + cx + " " + (cy - r) + "Z",
          fill: paint("moon", y - r, y + r)
        }));
      },
      /* `light` is the color of what shines through it, at `lx` and `ly`. */
      cloud(name, x, y, scale, light, lx, ly) {
        const clip = newId();
        const parts = [drawing("path", { d: CLOUD, fill: paint(name, 0.4, 17.4) })];
        svg.appendChild(drawing("clipPath", { id: clip }, [drawing("path", { d: CLOUD })]));
        if (light) {
          const id = newId();
          const stop = (offset, opacity) =>
            drawing("stop", { offset: offset, "stop-color": PAINTS[light][1], "stop-opacity": opacity });
          const at = { cx: (lx - x) / scale, cy: (ly - y) / scale, r: 8 / scale };
          svg.appendChild(drawing("radialGradient", Object.assign({ id: id, gradientUnits: "userSpaceOnUse" }, at),
            [stop(0, 0.6), stop(0.42, 0.5), stop(0.72, 0.2), stop(1, 0)]));
          parts.push(drawing("circle", Object.assign({ fill: "url(#" + id + ")" }, at)));
        }
        // The rim that catches the light.
        const rim = newId();
        svg.appendChild(drawing("linearGradient", { id: rim, gradientUnits: "userSpaceOnUse", x1: 0, x2: 0, y1: 0.4, y2: 9 },
          [0.95, 0].map((opacity, i) => drawing("stop", { offset: i, "stop-color": "#fff", "stop-opacity": opacity }))));
        parts.push(drawing("path", { d: CLOUD, fill: "none", stroke: "url(#" + rim + ")", "stroke-width": 1.5 }));
        svg.appendChild(drawing("g", { transform: "translate(" + x + " " + y + ") scale(" + scale + ")" },
          [drawing("g", { "clip-path": "url(#" + clip + ")" }, parts)]));
      },
      drop(x, y, length) {
        line("M" + x + " " + y + "l" + (-length * 0.32).toFixed(2) + " " + (length * 0.94).toFixed(2), "water", y, y + length * 0.94, 2.3);
      },
      flake(x, y, r) {
        line(spokes(6, Math.PI / 6, x, y, 0, r), "ice", y - r, y + r, 1.6);
      },
      mist(x, y, length) {
        line("M" + (x + 1.15) + " " + y + "h" + (length - 2.3).toFixed(2), "mist", y, y, 2.3);
      },
      air(top, bottom, d) {
        line(d, "air", top, bottom, 2.5);
      },
      bolt() {
        const color = paint("bolt", 14.8, 31);
        svg.appendChild(drawing("path", { d: BOLT, fill: color, stroke: color, "stroke-width": 1.3, "stroke-linejoin": "round" }));
      }
    };
    for (const [what, ...how] of SKIES[sky]) DRAW[what](...how);
    return svg;
  }

  /* A curve through all `points`, never higher or lower than they are (Fritsch and Carlson). */
  function smooth(points) {
    const slopes = points.slice(1).map((to, i) => (to[1] - points[i][1]) / (to[0] - points[i][0]));
    const tangents = points.map(function (_, i) {
      if (i === 0 || i === points.length - 1) return slopes[i === 0 ? 0 : i - 1] || 0;
      return slopes[i - 1] * slopes[i] <= 0 ? 0 : (slopes[i - 1] + slopes[i]) / 2;
    });
    slopes.forEach(function (slope, i) {
      if (slope === 0) {
        tangents[i] = tangents[i + 1] = 0;
        return;
      }
      const [a, b] = [tangents[i] / slope, tangents[i + 1] / slope];
      if (a * a + b * b <= 9) return;
      const by = 3 / Math.sqrt(a * a + b * b);
      tangents[i] = by * a * slope;
      tangents[i + 1] = by * b * slope;
    });
    const round = (value) => Number(value.toFixed(3));
    let d = "M" + points[0].map(round).join(" ");
    for (let i = 1; i < points.length; i += 1) {
      const [from, to] = [points[i - 1], points[i]];
      const third = (to[0] - from[0]) / 3;
      d += "C" + [from[0] + third, from[1] + tangents[i - 1] * third, to[0] - third, to[1] - tangents[i] * third, to[0], to[1]]
        .map(round).join(" ");
    }
    return d;
  }

  /* The stretches of `values` without a gap, as lists of indexes. */
  function stretches(values) {
    const found = [];
    values.forEach(function (value, i) {
      if (value === null) return;
      if (i > 0 && values[i - 1] !== null) found[found.length - 1].push(i);
      else found.push([i]);
    });
    return found;
  }

  const degrees = (value) => String(value).replace("-", "\u2212") + "\u00b0";

  /* A round shape with nine soft corners, around 0 0. */
  function cookie(radius) {
    const points = Array.from({ length: 126 }, function (_, i) {
      const turn = (i / 126) * 2 * Math.PI;
      const far = radius * (1 + 0.055 * Math.cos(9 * turn));
      return (far * Math.sin(turn)).toFixed(2) + " " + (-far * Math.cos(turn)).toFixed(2);
    });
    return "M" + points.join("L") + "Z";
  }

  /* What stands on the line of a track: a stop, or the larger end of it. */
  function trackMark(state, isEnd) {
    const shape = (className, radius) => isEnd
      ? drawing("path", { class: className, d: cookie(radius) })
      : drawing("circle", { class: className, r: String(radius) });
    const parts = [];
    if (state === "done" || state === "warn" || state === "bad") {
      parts.push(shape("hc-way-disc", isEnd ? 14 : 11));
      const size = isEnd ? 0.8 : 0.66;
      parts.push(drawing("path", {
        class: "hc-way-sign", d: { done: ICONS.check, warn: EXCLAMATION, bad: CLOSE }[state], transform: "scale(" + size + ") translate(-12 -12)"
      }));
    } else if (state === "plain" && !isEnd) {
      parts.push(shape("hc-way-dot", 5));
    } else {
      parts.push(shape("hc-way-ring", isEnd ? 12.75 : 9.75));
      if (state === "now") parts.push(drawing("circle", { class: "hc-way-dot", r: isEnd ? "5.5" : "4.5" }));
    }
    const half = isEnd ? 20 : 12;
    return drawing("svg", {
      class: "hc-way-mark", viewBox: [-half, -half, 2 * half, 2 * half].join(" "), "data-state": state
    }, parts);
  }

  /* The way of a branch: a line that leaves another one, passes its stops and comes back. It is drawn as far as
     it has come, and only hinted at behind the first stop that holds it up. It goes to the right if all words
     have room below their stops, else down with the words beside them, and that is up to the stylesheet.
     `since` is for how many milliseconds it has been there, or null if it is not to come in. */
  function drawTrack(track, since) {
    const { stops } = track;
    const root = el("div", "hc-way");
    if (track.draft) root.dataset.draft = "";
    const widest = Math.max(0, ...stops.map((stop) => Math.max(inText(stop.label, 13), inText(stop.value || "", 14) * 1.05)));
    // Between the first and the last stop. The words of one alone also have the room beside it.
    const needs = widest > 170 ? 9999 : stops.length > 1 ? (stops.length - 1) * (widest + 10) : 0;
    root.style.setProperty("--needs", String(Math.ceil(needs)));

    const said = stops.map((stop) =>
      (stop.state === "bad" || stop.state === "warn" ? (COPY[stop.state] || "") + ": " : "") + stop.label + (stop.value ? " " + stop.value : ""));
    root.appendChild(words("p", "hc-spoken", said.concat(track.into || []).join(", ")));

    const way = root.appendChild(el("div", "hc-way-lane"));
    way.setAttribute("aria-hidden", "true");
    let order = 0;
    const pops = function (mark) {
      mark.style.setProperty("--at", String(order * 70 - (since || 0)));
      order += 1;
      return mark;
    };
    if (since !== null) {
      root.dataset.comes = "";
      way.style.setProperty("--at", String(-since));
    }

    const holds = stops.findIndex((stop) => !["plain", "done", "warn"].includes(stop.state));
    const isThrough = holds === -1 && (track.state === "done" || track.state === "now");
    const last = holds === -1 ? stops.length - 1 : holds;
    const kind = (isPassed) => (!isPassed ? "ahead" : track.draft ? "draft" : "passed");
    /* Dots and dashes are counted from where two pieces meet, so that they go on evenly there. */
    const line = function (isPassed, isFromEnd) {
      const box = el("span", "hc-way-line");
      box.appendChild(drawing("svg", { "data-kind": kind(isPassed) }, [
        ...[["across", "x", "y"], ["down", "y", "x"]].map(([to, along, beside]) => drawing("line", {
          "data-to": to, [beside + "1"]: "50%", [beside + "2"]: "50%",
          [along + "1"]: isFromEnd ? "100%" : "0", [along + "2"]: isFromEnd ? "0" : "100%"
        }))
      ]));
      return box;
    };
    const bends = (isPassed, isBack) => [
      ["across", 56, 40, isBack ? "M0 40C25 40 31 0 56 0" : "M0 0C25 0 31 40 56 40", isPassed ? 75 : 72],
      ["down", 34, 48, isBack ? "M34 0C34 22 0 26 0 48" : "M0 0C0 22 34 26 34 48", isPassed ? 60 : 64]
    ].map(([to, width, height, d, length]) => drawing("svg", {
      class: "hc-way-bend", viewBox: "0 0 " + width + " " + height, preserveAspectRatio: "none", "data-to": to, "data-kind": kind(isPassed), "data-back": String(isBack)
    }, [drawing("path", { d: d, pathLength: String(length) })]));
    const add = (parent, nodes) => { for (const node of nodes) parent.appendChild(node); };

    way.appendChild(el("span", "hc-way-base"));
    add(way, bends(true, false));
    stops.forEach(function (stop, i) {
      const place = way.appendChild(el("div", "hc-way-stop"));
      place.dataset.state = stop.state;
      if (stops.length > 1 && i === 0) place.dataset.place = "first";
      if (stops.length > 1 && i === stops.length - 1) place.dataset.place = "last";
      const at = el("div", "hc-way-at");
      at.appendChild(pops(trackMark(stop.state, false)));
      const says = at.appendChild(el("div", "hc-way-words"));
      says.appendChild(words("span", "hc-way-label", stop.label));
      if (stop.value) says.appendChild(words("span", "hc-way-value", stop.value));
      add(place, [line(isThrough || i <= last, false), at, line(isThrough || i < last, true)]);
    });
    if (stops.length === 0) {
      const place = way.appendChild(el("div", "hc-way-stop"));
      place.dataset.place = "none";
      add(place, [line(true, false), line(isThrough, true)]);
    }
    add(way, bends(isThrough, true));
    const end = way.appendChild(el("div", "hc-way-end"));
    end.appendChild(pops(trackMark(track.state, true)));
    if (track.into) end.appendChild(words("span", "hc-way-into", track.into));
    const after = way.appendChild(el("span", "hc-way-base"));
    after.dataset.after = track.state === "done" ? "passed" : "";
    return root;
  }

  /* Time from left to right, and what is planned as long as it takes. One row is a day, several are a week. How
     wide it is only the stylesheet knows, so what depends on that is handed over as numbers: where each thing is
     as a share of the width, and for words how much room there is and how much they need. */
  const isEmptyDay = (hours) =>
    hours.rows.length === 0 || (hours.rows.length === 1 && hours.rows[0].spans.length + hours.panes.length === 0);

  function drawHours(hours) {
    const { rows, panes } = hours;
    const isWeek = rows.length > 1;
    const root = el("div", "hc-hours");
    if (isWeek) root.dataset.week = "";
    const set = function (node, numbers) {
      for (const name of Object.keys(numbers)) node.style.setProperty("--" + name, String(Math.round(numbers[name] * 1e4) / 1e4));
      return node;
    };
    set(root, {
      rows: rows.length,
      names: isWeek ? Math.max(0, ...rows.map((row) => inText(row.label || "", 14))) + 8 : 0,
      notes: isWeek ? Math.max(0, ...rows.map((row) => inText(row.note || "", 14))) + 12 : 0
    });
    const box = root.appendChild(el("div", "hc-hours-rows"));
    box.setAttribute("aria-hidden", "true");
    const put = (parent, className, numbers) => parent.appendChild(set(el("span", className), numbers));

    /* What takes whole days lies behind all others, and one of them in another is that much smaller. */
    const level = (pane) => panes.slice(0, panes.indexOf(pane)).filter((other) => other.first <= pane.last && pane.first <= other.last).length;
    const back = box.appendChild(el("div", "hc-hours-track"));
    for (const pane of panes) {
      const shown = put(back, "hc-hours-pane", { first: pane.first, count: pane.last - pane.first + 1, level: Math.min(4, level(pane)) });
      shown.dataset.look = pane.look;
      if (!pane.begins) shown.dataset.before = "";
      if (!pane.ends) shown.dataset.after = "";
    }
    // Each says its name in the first of its rows that has room also on a narrow card, or else in the one with the most.
    const named = new Map();
    for (const pane of panes) {
      const need = inText(pane.title, 14) + 20;
      const free = rows.map((row, i) => (i < pane.first || i > pane.last || named.has(i) ? -1 : Math.min(1, ...row.spans.map((span) => span.from))));
      const fits = free.findIndex((share) => share * 220 >= need);
      const at = fits === -1 ? free.indexOf(Math.max(...free)) : fits;
      if (free[at] > 0) named.set(at, { pane: pane, need: need + 6 * Math.min(4, level(pane)), room: free[at] });
    }

    rows.forEach(function (row, i) {
      const line = box.appendChild(el("div", "hc-hours-row"));
      if (row.today) line.dataset.today = "";
      if (isWeek) {
        line.appendChild(words("span", "hc-hours-name", row.label || ""));
        line.appendChild(words("span", "hc-hours-note", row.note || ""));
      }
      const track = line.appendChild(el("div", "hc-hours-track"));
      const now = hours.now !== null && (!isWeek || row.today) ? hours.now : null;
      for (const span of row.spans) {
        if (span.look === "free") continue;
        const shown = put(track, "hc-hours-span", { from: span.from, to: span.to, lane: span.lane, lanes: span.lanes });
        shown.dataset.look = span.look;
        if (span.faint) shown.dataset.faint = "";
        if (span.open) shown.dataset.open = "";
        if (!span.begins) shown.dataset.before = "";
        if (!span.ends || span.open) shown.dataset.after = "";
      }
      titlesOf(row, named.get(i), now).forEach(function (title) {
        const shown = put(track, "hc-hours-title", title.numbers);
        shown.dataset.at = title.at;
        // Most have a twin that is not seen, and a search in the page is not to find that.
        shown.dataset.text = title.text;
      });
      if (now !== null) put(track, "hc-hours-now", { from: now });
    });

    /* As on a map, only where there is room: to the right of an entry, else to the left of it. `gap` is the room
       as a share of the width, `need` what the words take. `lead` are words that stand in the same gap and come
       first, and `own` is the place of the same words that they would rather have. */
    function titlesOf(row, pane, now) {
      const titles = [];
      // A lane that is less high than its words cannot keep them for itself.
      const laneOf = (span) => (span.lanes > 1 && !isWeek && span.lanes <= 3 ? span.lane : null);
      const things = row.spans.filter((span) => span.look !== "free").map((span) => ({ from: span.from, to: span.to, lane: laneOf(span), span: span }));
      if (now !== null) things.push({ from: now, to: now, lane: null });
      const none = { gap: 0, need: 0 };
      const paneLead = pane ? { gap: pane.room, need: pane.need } : none;
      if (pane) titles.push({ at: "pane", text: pane.pane.title, numbers: { gap: pane.room, need: pane.need, level: Math.min(4, level(pane.pane)) } });

      const taken = new Set();
      const rights = new Map();
      const titled = things.filter((thing) => thing.span && thing.span.title);
      const inWay = (thing) => things.filter((other) => other !== thing && (thing.lane === null || other.lane === null || other.lane === thing.lane));
      for (const thing of titled) {
        const to = Math.min(1, ...inWay(thing).filter((other) => other.to > thing.to || other.from > thing.to).map((other) => other.from));
        const place = [thing.lane, thing.to].join();
        const gap = taken.has(place) ? 0 : Math.max(0, to - thing.to);
        taken.add(place);
        rights.set(thing, { gap: gap, need: inText(thing.span.title, 13) + 14 });
      }
      for (const thing of titled) {
        const right = rights.get(thing);
        const before = inWay(thing).filter((other) => other.from < thing.from);
        const from = Math.max(0, ...before.map((other) => other.to));
        const last = before.find((other) => other.to === from && rights.has(other));
        const lead = last ? rights.get(last) : from === 0 ? paneLead : none;
        const numbers = { lane: thing.span.lane, lanes: thing.span.lanes };
        titles.push({ at: "right", text: thing.span.title, numbers: Object.assign({ from: thing.to }, numbers, right) });
        titles.push({ at: "left", text: thing.span.title, numbers: Object.assign({
          to: thing.from, gap: Math.max(0, thing.from - from), need: right.need,
          "lead-gap": lead.gap, "lead-need": lead.need, "own-gap": right.gap, "own-need": right.need
        }, numbers) });
      }
      for (const span of row.spans) {
        if (span.look !== "free" || !span.title) continue;
        titles.push({ at: "free", text: span.title, numbers: { from: (span.from + span.to) / 2, gap: span.to - span.from, need: inText(span.title, 13) + 10 } });
      }
      if (row.aside) {
        const need = inText(row.aside, 13) + 12;
        const [end, start] = [Math.max(0, ...things.map((thing) => thing.to)), Math.min(1, ...things.map((thing) => thing.from))];
        const last = titled.find((thing) => thing.to === end);
        const lead = last ? rights.get(last) : things.length === 0 ? paneLead : none;
        const right = { gap: 1 - end, need: need, "lead-gap": lead.gap, "lead-need": lead.need };
        titles.push({ at: "end", text: row.aside, numbers: right });
        if (!pane && things.length > 0) {
          titles.push({ at: "start", text: row.aside, numbers: { gap: start, need: need, "own-gap": right.gap, "own-need": need + (lead.gap > 0 ? lead.need : 0) } });
        }
      }
      return titles;
    }

    const line = root.appendChild(el("div", "hc-hours-ticks"));
    line.setAttribute("aria-hidden", "true");
    const scale = line.appendChild(el("div", "hc-hours-track"));
    const { ticks } = hours;
    const [each, least] = [ticks.length > 1 ? ticks[1].at - ticks[0].at : 1, ticks.some((tick) => tick.text.length > 3) ? 48 : 25];
    const isTold = hours.now !== null && hours.nowText !== null && !isWeek;
    for (const at of hours.midnights) put(scale, "hc-hours-midnight", { from: at });
    ticks.forEach(function (tick, i) {
      const shown = put(scale, "hc-hours-tick", {
        from: tick.at, gap: each * (i % 4 === 0 ? 99 : i % 2 === 0 ? 2 : 1), need: least,
        near: isTold ? Math.abs(tick.at - hours.now) : 99
      });
      shown.textContent = tick.text;
    });
    if (isTold) {
      const shown = put(scale, "hc-hours-tick", { from: hours.now, gap: 99, need: 0, near: 99 });
      shown.dataset.now = "";
      shown.textContent = hours.nowText;
    }
    return root;
  }

  /* One stop for the tab key, and arrows from one to the next. `picks()` are those that can be pressed. */
  function moveWithArrows(button, picks, back, on) {
    button.addEventListener("keydown", function (ev) {
      const all = picks();
      const at = all.indexOf(button);
      const to = { [back]: at - 1, [on]: at + 1, Home: 0, End: all.length - 1 }[ev.key];
      if (to === undefined || ev.ctrlKey || ev.altKey || ev.metaKey) return;
      ev.preventDefault();
      all[Math.min(all.length - 1, Math.max(0, to))].focus();
    });
    button.addEventListener("focus", function () {
      for (const other of picks()) other.tabIndex = other === button ? 0 : -1;
    });
  }

  /* Who comes. Who did not answer is only a line. */
  function drawPeople(node) {
    const root = el("div", "hc-people");
    for (const group of node.groups) {
      const part = root.appendChild(el("div", "hc-people-group"));
      part.dataset.answer = group.answer;
      const label = part.appendChild(words("p", "hc-people-label", group.label));
      label.id = newId();
      const list = part.appendChild(el("ul", "hc-people-list"));
      list.setAttribute("aria-labelledby", label.id);
      for (const person of group.people) {
        const line = list.appendChild(el("li", "hc-person"));
        line.appendChild(el("span", "hc-person-mark", person.initials)).setAttribute("aria-hidden", "true");
        const says = line.appendChild(el("span", "hc-person-words"));
        says.appendChild(words("span", "", person.name));
        if (person.note) says.appendChild(words("span", "hc-person-note", person.note));
      }
      if (group.more) list.appendChild(words("li", "hc-people-more", group.more));
    }
    return root;
  }

  const spokenTone = (tone) => el("span", "hc-spoken", (COPY[tone] || "") + ": ");

  /* The icon of a tone, with its word for who cannot see it. An accent only stands out. */
  function toneMark(tone) {
    if (!TONE_ICONS[tone]) return null;
    const mark = el("span", "hc-tone-mark");
    mark.appendChild(icon(TONE_ICONS[tone]));
    mark.appendChild(spokenTone(tone));
    return mark;
  }

  /* Its own icon only: the words say what it is about. */
  function addToneAndIcon(parent, node) {
    if (TONE_ICONS[node.tone]) parent.appendChild(spokenTone(node.tone));
    const mark = node.icon ? ICONS[node.icon] : TONE_ICONS[node.tone];
    if (mark) parent.appendChild(icon(mark));
  }

  /* Those that follow each other share one outline. */
  const isRow = (node) => ["item", "toggle", "slider", "choice", "disclosure"].includes(node.type);

  /* About as wide as a usual sans-serif is, in sp. A font that is wider breaks a line, and nothing is cut. */
  const inText = (text, size) => size * Array.from(text)
    .reduce((sum, char) => sum + (/[\sfijlrtI:.,'/()|-]/.test(char) ? 0.33 : /[mwMW%]/.test(char) ? 0.86 : 0.6), 0);

  /* How much room words take, in sp and on the safe side: a card is drawn before it is in the page,
     and the stylesheet compares this with the width there is. */
  const optionWidth = (option) => option.label.length * 8.5 + 20;
  const lineWidth = (options) => options.reduce((sum, option) => sum + optionWidth(option), 0);

  /* After how many options the second line begins if one is too narrow: where the wider of the two
     lines is as narrow as it can be, and the first one the fuller. */
  function splitOf(options) {
    let best = options.length;
    let least = Infinity;
    for (let at = options.length - 1; at > 0; at -= 1) {
      const widest = Math.max(lineWidth(options.slice(0, at)), lineWidth(options.slice(at)));
      if (widest < least) [best, least] = [at, widest];
    }
    return best;
  }

  /* How many tiles may stand in a line, the most first: never so that the last line has only one. */
  function tilesPerLine(count) {
    const [most, fewer] = [4, 3, 2].filter((n) => n <= count && (n === count || count % n !== 1));
    return [most || 1, fewer || most || 1];
  }

  /* How wide a tile has to be, in sp, so that none of its words is cut. */
  function tileWidth(node) {
    if (node.type !== "item" || node.children.some((child) => child.type !== "badge")) return 260;
    const lead = node.icon || node.name !== null || TONE_ICONS[node.tone] ? 36 : 0;
    const meta = node.meta ? node.meta.length * 7.5 + 12 : 0;
    const badges = node.children.map((child) => child.text.length * 7.5 + 20);
    const words = Math.max(node.title.length * 8.5 + meta, (node.subtitle || "").length * 7.5, ...badges);
    return Math.min(260, Math.max(140, 32 + lead + words + (node.url ? 24 : 0)));
  }

  function runsInto(parent, runs) {
    for (const run of runs) {
      if (run.token) parent.appendChild(el("span", "tk-" + run.token, run.text));
      else parent.appendChild(document.createTextNode(run.text));
    }
  }

  /* An input that has an action has done it already, or has a button for it. */
  const speaksForItself = (node) => !node.name || node.type === "button" || Boolean(node.action);

  function lineOf(node, value) {
    let line;
    if (typeof value === "boolean") {
      line = (value ? "\u2713 " : "\u2717 ") + (node.type === "item" ? node.title : node.label);
    } else if (node.type === "choice") {
      const option = node.children.find((n) => n.type === "option" && n.value === value);
      line = node.label + ": " + (option ? option.label : value);
    } else {
      const isLevel = node.type === "slider" || node.type === "stepper";
      line = node.label + ": " + (isLevel ? levelText(node, value) : value);
    }
    return line.replace(/\s+/g, " ").trim();
  }

  const changesText = (lines) =>
    lines.length > 0 ? [COPY.changes || ""].concat(lines).join("\n") : "";

  const levelText = (node, at) =>
    node.type === "stepper"
      ? node.texts[at - node.min]
      : String(at) + (node.unit ? (node.unit === "%" ? "" : " ") + node.unit : "");

  const RTL = /[\u0590-\u08FF\uFB1D-\uFDFF\uFE70-\uFEFC]/;
  const LETTER = /\p{L}/u;
  function startsRightToLeft(text) {
    const first = text.match(LETTER);
    return Boolean(first && RTL.test(first[0]));
  }

  /*
   * widget: { id, title, view }. options: `turnId` (with the widget's id it is what an action is for
   * and what a change is kept under) and `superseded`, for a card whose group has a newer one. It
   * cannot be used then. One that is done still says that.
   */
  function renderCard(widget, options) {
    const opts = options || {};
    const turnId = opts.turnId ? String(opts.turnId) : "";
    const widgetId = widget && widget.id ? String(widget.id) : "";
    const card = readCard(widget && widget.view, widget && optional(widget.title));
    const superseded = Boolean(opts.superseded);
    // A state that this page does not know only reads as done, so nothing says so.
    const isDone = Boolean(widget && widget.view && widget.view.state === "done");
    const locked = superseded || card.state === "done";
    const state = stateFor(turnId, widgetId);
    const cardKey = turnId + "\n" + widgetId;
    const values = initialValues(card);
    const counts = [];
    const countNodes = [];
    walk(card.children, (node) => { if (node.type === "count") countNodes.push(node); });
    // Above 0 while something is drawn that is in a row already, and so has no surface of its own.
    let inRow = 0;
    // What shows an amount again when the number of a stepper changes.
    const portions = [];
    const first = card.children[0];
    const courses = [];
    walk(card.children, (node) => { if (node.type === "course") courses.push(node); });
    const pages = card.children.find((node) => node.type === "pages") || null;
    // What the head of the card shows, and what marks the point it is about in each course.
    let head = null;
    const marks = [];

    const usable = (action) =>
      canRun(action) && (!superseded || action.type === "url");

    function changed(node, value) {
      values[node.name] = value;
      const base = initialValue(node);
      if (base === value) state.touched.delete(node.name);
      else state.touched.set(node.name, { base: base, value: value, says: saysOf(node) });
      state.left.delete(node.name);
      showCounts();
      for (const show of portions) show();
      syncChip();
    }

    function showCounts() {
      if (counts.length === 0) return;
      const texts = countTexts(card, values);
      for (const count of counts) {
        const text = texts[countNodes.indexOf(count.node)];
        if (count.shown.textContent !== text) count.shown.textContent = text;
      }
    }

    function run(node) {
      const action = node.action;
      const key = keyOf(turnId, widgetId, node.name);
      if (!usable(action) || mustWait(action, key)) return;
      if (action.type === "prompt") host.prompt(action.text);
      else if (action.type === "compose") {
        host.compose([action.text, changes()].filter(Boolean).join("\n\n"), action.hint);
      } else if (action.type !== "url") send(node, key);
    }

    function send(node, key) {
      const sent = values[node.name];
      const startsTurn = sends(node.action);
      // An input that acts for itself says nothing about the others.
      const withAll = startsTurn || node.type === "button";
      const changes = startsTurn ? untold() : [];
      running.add(key);
      if (withAll) taken.set(key, cardKey);
      syncControls();
      const press = {
        turnId: turnId,
        widgetId: widgetId,
        rev: optional(widget.rev) || "",
        control: node.name,
        values: Object.assign({}, values)
      };
      post(press, function (ok) {
        running.delete(key);
        taken.delete(key);
        if (ok && startsTurn) {
          if (busy) inTurn.add(cardKey);
          for (const change of changes) change.tell();
          syncChip();
        }
        if (node.type === "field") {
          // What was sent does not stay in its field. A text that could not be sent does.
          if (ok && shownIn(node) === sent) showAgain(node, null);
        } else if (ok) {
          state.worked.set(node.name, { base: initialValue(node), value: sent, says: saysOf(node) });
        } else if (shownIn(node) === sent) {
          // What was not done is not shown as done. The card need not know what was done before it.
          showAgain(node, state.worked.get(node.name));
        }
        syncControls();
      });
    }

    function shownIn(node) {
      const touched = state.touched.get(node.name);
      return touched ? touched.value : initialValue(node);
    }

    /* Draws the card with `kept` in an input, or with what the card says. */
    function showAgain(node, kept) {
      const before = shownIn(node);
      if (kept && stillFits(node, kept) && kept.value !== kept.base) state.touched.set(node.name, kept);
      else state.touched.delete(node.name);
      if (shownIn(node) !== before) redraw(turnId, widgetId);
    }

    /* What a person has changed on this card, as lines that they can read, edit or delete. */
    function changes() {
      const lines = [];
      walk(card.children, function (node) {
        if (speaksForItself(node) || !state.touched.has(node.name)) return;
        lines.push(lineOf(node, values[node.name]));
      });
      return changesText(lines);
    }

    /* The changes that no message has told Computer about. An input that was changed, told and changed
       back is one of them. */
    function untold() {
      const found = [];
      if (locked || state.touched.size + state.told.size === 0) return found;
      walk(card.children, function (node) {
        if (speaksForItself(node) || !(node.name in values)) return;
        const value = values[node.name];
        const told = state.told.get(node.name);
        if (value === (told ? told.value : initialValue(node)) || state.left.get(node.name) === value) return;
        found.push({
          line: lineOf(node, value),
          tell: () => state.told.set(node.name, { base: initialValue(node), value: value, says: saysOf(node) }),
          leave: () => state.left.set(node.name, value)
        });
      });
      return found;
    }

    /* An input is off in a card that is done, and if it has an action that cannot be run. */
    function setUpInput(input, node) {
      input.dataset.control = node.name;
      if (locked) input.disabled = true;
      else if (node.action && !canRun(node.action)) {
        input.disabled = true;
        input.dataset.unsupported = "";
      }
      // A text can be written while the conversation answers, and sent later.
      const action = node.type === "field" ? null : node.action;
      setUpAction(input, action, keyOf(turnId, widgetId, node.name), cardKey);
    }

    function link(className, url) {
      const a = el("a", className);
      a.href = url;
      a.target = "_blank";
      a.rel = "noopener noreferrer";
      return a;
    }

    /* Nothing can be done with it any more. */
    const isGone = (button) =>
      (!button.action && locked) || (superseded && !(button.action && button.action.type === "url"));

    /* The one button with the most weight. One in a row is about that row, not about the card. */
    function heaviest(nodes) {
      for (const node of nodes) {
        const found = isRow(node) || node.type === "agenda" || node.type === "pages" ? null
          : node.type === "button" ? (node.tone === "accent" && node.action ? node : null)
          : heaviest(node.children);
        if (found) return found;
      }
      return null;
    }
    const filled = heaviest(card.children);
    // Without one, that of the page that is being drawn.
    let filledHere = null;

    /* What stands at the end of a row beside `title`, or below its words where it is too long for that, or leaves
       too little for a word of the title that cannot be broken. */
    function metaOf(text, title) {
      const meta = words("span", "hc-item-meta", text);
      const longest = Math.max(...title.split(/\s+|(?<=-)/).map((word) => inText(word, 16)));
      // With the edges of the card and of the row, an icon and the space between.
      const need = 116 + longest + inText(text, 14);
      const fits = [["always", 11, 220], ["large", 11, 300], ["phone", 15, 360], ["narrow", 15, 450], ["wide", 24, 600]]
        .find(([, most, room]) => text.length <= most && need <= room);
      meta.dataset.fits = fits ? fits[0] : "never";
      return meta;
    }

    /* What an input held when its card was done with. */
    function valueRow(row, node, text) {
      const head = el("div", "hc-item-head");
      head.appendChild(words("span", "hc-item-title", node.label));
      const value = metaOf(text, node.label);
      value.className += " hc-value";
      value.dataset.control = node.name;
      head.appendChild(value);
      row.appendChild(head);
    }

    /* The badges that an item begins with stand below its subtitle. */
    const isBadges = (node) =>
      node.type === "badge" ||
      (node.type === "row" && node.children.length > 0 && node.children.every((n) => n.type === "badge"));

    function factsOf(node, className) {
      const from = node.children.findIndex((child) => !isBadges(child));
      const count = from === -1 ? node.children.length : from;
      const badges = node.children.slice(0, count).flatMap((n) => (n.type === "badge" ? [n] : n.children));
      if (badges.length === 0) return [0, null, badges];
      const facts = el("span", "hc-facts" + (className || ""));
      for (const badge of badges) facts.appendChild(drawBadge(badge));
      return [count, facts, badges];
    }

    /* One of several short points in a row. A row in a row would be as tall as the one it is in. */
    function drawPoint(row, node, facts, badges) {
      row.className += " hc-point";
      if (node.tone) row.dataset.tone = node.tone;
      const mark = node.icon ? ICONS[node.icon] : TONE_ICONS[node.tone];
      if (mark) row.appendChild(icon(mark));
      const main = el("div", "hc-point-main");
      if (TONE_ICONS[node.tone]) main.appendChild(spokenTone(node.tone));
      main.appendChild(words("span", "hc-point-title", node.title));
      if (node.subtitle || node.meta) {
        const more = el("span", "hc-point-more");
        if (node.subtitle) more.appendChild(words("span", "", node.subtitle));
        if (node.meta) more.appendChild(words("span", "", node.meta));
        main.appendChild(more);
      }
      if (facts) main.appendChild(facts);
      row.appendChild(main);
      // As in a row of its own (`drawItem`).
      if (node.tone === "warn" && mark !== TONE_ICONS.warn && !badges.some((badge) => badge.tone === "warn")) {
        row.appendChild(icon(TONE_ICONS.warn));
      }
    }

    /* How much of an item. All amounts are in the tree: this only picks. */
    function drawPortion(portion) {
      const root = words("span", "hc-item-portion", "");
      root.id = newId();
      const stepper = portion.of === null ? null : find(card.children, portion.of);
      const amount = root.appendChild(el("span", "hc-amount"));
      const unit = root.appendChild(el("span", "hc-unit"));
      function show() {
        const at = stepper && stepper.type === "stepper" ? values[stepper.name] - stepper.min : 0;
        amount.textContent = portion.amounts[at] || "";
        unit.textContent = portion.units[at] ? "\u00a0" + portion.units[at] : "";
      }
      show();
      if (stepper) portions.push(show);
      return root;
    }

    function drawItem(row, node, path, isLit) {
      const ticks = node.name !== null;
      const [from, facts, badges] = factsOf(node, " hc-item-facts");
      if (inRow > 0 && !ticks && !node.url && !node.portion && node.children.length === from) {
        drawPoint(row, node, facts, badges);
        return;
      }
      row.className += isLit ? " hc-item hc-lit" : " hc-item";
      if (node.tone) row.dataset.tone = node.tone;
      const head = el(ticks ? "label" : "div", "hc-item-head");
      const titleId = newId();
      const mark = node.icon ? ICONS[node.icon] : TONE_ICONS[node.tone];
      let box = null;
      if (ticks) {
        box = el("input", "hc-check");
        box.type = "checkbox";
        box.checked = values[node.name];
        box.setAttribute("aria-labelledby", titleId);
        setUpInput(box, node);
        box.addEventListener("change", function () {
          changed(node, box.checked);
          run(node);
        });
        const target = el("span", "hc-target");
        target.appendChild(box);
        const lead = el("span", "hc-item-lead");
        lead.appendChild(target);
        head.appendChild(lead);
      } else if (mark) {
        const lead = el("span", "hc-item-lead");
        lead.appendChild(icon(mark));
        head.appendChild(lead);
      }
      const title = el("span", "hc-item-title");
      title.id = titleId;
      if (node.portion) {
        const portion = head.appendChild(drawPortion(node.portion));
        if (ticks) box.setAttribute("aria-labelledby", portion.id + " " + titleId);
      }
      if (TONE_ICONS[node.tone]) title.appendChild(spokenTone(node.tone));
      if (node.url && !ticks) {
        const a = link("hc-item-link", node.url);
        a.dir = "auto";
        a.textContent = node.title;
        title.appendChild(a);
      } else {
        title.appendChild(words("span", "", node.title));
      }
      head.appendChild(title);
      if (node.subtitle) head.appendChild(words("span", "hc-item-sub", node.subtitle));
      if (node.meta && !node.portion) head.appendChild(metaOf(node.meta, node.title));
      if (facts) head.appendChild(facts);
      // The box took the place of what shows the tone, or the icon of the row that of a warning, which has the color
      // of an accent. And no badge says it.
      const isHidden = ticks || (node.tone === "warn" && mark !== TONE_ICONS.warn);
      if (isHidden && TONE_ICONS[node.tone] && !badges.some((badge) => badge.tone === node.tone)) {
        head.appendChild(icon(TONE_ICONS[node.tone], "hc-item-tone"));
      }
      if (node.url && ticks) {
        const a = link("hc-icon-btn", node.url);
        a.setAttribute("aria-labelledby", titleId);
        a.appendChild(icon(OPEN));
        head.appendChild(a);
      } else if (node.url) {
        head.appendChild(icon(OPEN, "hc-item-open"));
      }
      row.appendChild(head);
      const more = el("div", "hc-more");
      inRow += 1;
      drawInto(more, node.children, path, from);
      inRow -= 1;
      if (more.firstChild) {
        row.dataset.more = "";
        row.appendChild(more);
      }
    }

    /* `isAside` for all but the first button of a row. `isSmall` for one of many: its icon alone, as the word would
       stand in each row. */
    function drawButton(node, isAside, isSmall) {
      const isLink = Boolean(node.action) && node.action.type === "url";
      const className = isSmall ? "hc-icon-btn" : "hc-btn";
      const button = isLink ? link(className, node.action.url) : el("button", className);
      button.dataset.control = node.name;
      const isFilled = node === filled || node === filledHere;
      button.dataset.look = isFilled ? "filled" : isLink || isAside ? "text" : "tonal";
      if (node.tone === "bad") button.dataset.tone = "bad";
      if (isSmall) {
        button.appendChild(icon(ICONS[node.icon] || OPEN));
        button.setAttribute("aria-label", node.label);
        button.title = node.label;
      } else {
        // Words alone are how a link looks in a card.
        addToneAndIcon(button, isText && isLink ? Object.assign({}, node, { icon: null }) : node);
        button.appendChild(words("span", "hc-btn-label", node.label));
      }
      if (isLink) return button;
      button.type = "button";
      // What it will ask, before it is asked.
      if (!isSmall && node.action && node.action.text) button.title = node.action.text;
      if (!usable(node.action)) {
        button.disabled = true;
        if (node.action && !locked) button.dataset.unsupported = "";
      }
      setUpAction(button, node.action, keyOf(turnId, widgetId, node.name));
      button.addEventListener("click", () => run(node));
      return button;
    }

    function drawToggle(row, node) {
      if (locked) {
        valueRow(row, node, (values[node.name] ? TURN_COPY.yes : TURN_COPY.no) || "");
        return;
      }
      const root = el("label", "hc-toggle");
      root.appendChild(words("span", "hc-label", node.label));
      const box = el("input", "hc-switch");
      box.type = "checkbox";
      box.setAttribute("role", "switch");
      box.checked = values[node.name];
      setUpInput(box, node);
      box.addEventListener("change", function () {
        changed(node, box.checked);
        run(node);
      });
      root.appendChild(box);
      row.appendChild(root);
    }

    function drawSlider(row, node) {
      if (locked) {
        valueRow(row, node, levelText(node, values[node.name]));
        return;
      }
      const root = el("div", "hc-slider");
      const id = newId();
      const label = words("label", "hc-label", node.label);
      label.setAttribute("for", id);
      const output = el("span", "hc-slider-value");
      output.dir = "auto"; // "20 min" keeps its order in a card that runs the other way
      const box = el("div", "hc-slider-box");
      const input = el("input", "hc-range");
      input.id = id;
      input.type = "range";
      // In this order: the browser holds a value to the range it has at that moment.
      input.min = String(node.min);
      input.max = String(node.max);
      input.step = String(node.step);
      input.value = String(values[node.name]);
      setUpInput(input, node);
      // The places it can stand at, unless they are so many that they would be a pattern and no help.
      const steps = (node.max - node.min) / node.step;
      const marks = [];
      for (let i = 0; Number.isInteger(steps) && steps >= 2 && steps <= 10 && i < steps; i += 1) {
        const mark = el("span", "hc-mark");
        mark.style.setProperty("--m", String(i / steps));
        marks.push(mark);
      }
      function show() {
        const at = Number(input.value);
        const share = node.max > node.min ? (at - node.min) / (node.max - node.min) : 0;
        const text = levelText(node, at);
        box.style.setProperty("--at", String(Math.min(1, Math.max(0, share))));
        marks.forEach(function (mark, i) {
          const place = node.min + i * node.step;
          mark.hidden = place === at;
          mark.className = "hc-mark" + (place < at ? " hc-mark-on" : "");
        });
        output.textContent = text;
        input.setAttribute("aria-valuetext", text);
      }
      input.addEventListener("input", function () {
        changed(node, Number(input.value));
        show();
      });
      input.addEventListener("pointerdown", () => { dragged = input; });
      input.addEventListener("change", function () {
        const late = root.closest(".hc-card");
        const entry = late && late.hcEntry;
        if (!entry || !entry.late) {
          if (dragged === input) dragged = null;
          return run(node);
        }
        // The card says something else by now. If it has this slider still, that one takes over, as
        // the daemon does nothing for a card of before.
        const next = find(readCard(entry.widget.view, "").children, node.name);
        const goesOn = Boolean(next) && sameControl(next, node);
        const value = values[node.name];
        if (goesOn) state.touched.set(node.name, { base: initialValue(next), value: value, says: saysOf(next) });
        letGo();
        if (goesOn) entry.node.hcRun(node.name);
        else run(node);
      });
      const head = el("div", "hc-slider-head");
      head.appendChild(label);
      head.appendChild(output);
      box.appendChild(el("span", "hc-track hc-track-on"));
      box.appendChild(el("span", "hc-track hc-track-off"));
      for (const mark of marks) box.appendChild(mark);
      box.appendChild(input);
      root.appendChild(head);
      root.appendChild(box);
      show();
      row.appendChild(root);
    }

    /* A slider that nobody sees holds the value and has the focus and the keys. The buttons are for the pointer. */
    function drawStepper(node) {
      if (locked) {
        const was = words("span", "hc-value", levelText(node, values[node.name]));
        was.dataset.control = node.name;
        return was;
      }
      const root = el("div", "hc-stepper");
      const input = el("input", "hc-spoken");
      input.type = "range";
      input.min = String(node.min);
      input.max = String(node.max);
      input.step = "1";
      input.value = String(values[node.name]);
      input.setAttribute("aria-label", node.label);
      setUpInput(input, node);
      const shown = words("span", "hc-stepper-value", "");
      const buttons = [[-1, MINUS], [1, PLUS]].map(function ([by, mark]) {
        const button = el("button", "hc-step-btn");
        button.type = "button";
        button.tabIndex = -1;
        button.setAttribute("aria-hidden", "true");
        button.appendChild(icon(mark));
        setUpAction(button, null, keyOf(turnId, widgetId, node.name), cardKey);
        button.addEventListener("click", function () {
          input.value = String(levelIn(node.min, node.max, 1, values[node.name] + by));
          changed(node, Number(input.value));
          show();
        });
        return button;
      });
      function show() {
        const at = values[node.name];
        shown.textContent = levelText(node, at);
        input.setAttribute("aria-valuetext", levelText(node, at));
        buttons.forEach(function (button, i) {
          button.hcOff = at === (i === 0 ? node.min : node.max);
          syncControl(button);
        });
      }
      input.addEventListener("input", function () {
        changed(node, Number(input.value));
        show();
      });
      for (const part of [input, buttons[0], shown, buttons[1]]) root.appendChild(part);
      show();
      return root;
    }

    function drawChoice(row, node) {
      const options = node.children.filter((child) => child.type === "option");
      if (locked) {
        const chosen = options.find((option) => option.value === values[node.name]);
        valueRow(row, node, chosen ? chosen.label : "\u2013");
        return;
      }
      const split = splitOf(options);
      const widest = Math.max(lineWidth(options.slice(0, split)), lineWidth(options.slice(split)));
      // Below this the words of a button take two lines in a narrow window.
      if (options.length > 5 || widest > 560) {
        drawMenu(row, node, options);
        return;
      }
      const root = el("div", "hc-choice");
      const label = words("div", "hc-label", node.label);
      label.id = newId();
      const group = el("div", "hc-options");
      group.setAttribute("role", "radiogroup");
      group.setAttribute("aria-labelledby", label.id);
      const line = el("div", "hc-options-line");
      line.style.setProperty("--need", String(lineWidth(options)));
      const name = newId();
      options.forEach(function (option, i) {
        // It takes a whole line if one line is too narrow for all, and no room at all otherwise.
        if (i === split) line.appendChild(el("span", "hc-options-break"));
        const item = el("label", "hc-option");
        item.style.setProperty("--w", String(optionWidth(option)));
        item.style.setProperty("--line", String(lineWidth(i < split ? options.slice(0, split) : options.slice(split))));
        const radio = el("input", "hc-spoken");
        radio.type = "radio";
        radio.name = name;
        radio.value = option.value;
        radio.checked = values[node.name] === option.value;
        setUpInput(radio, node);
        radio.addEventListener("change", function () {
          if (!radio.checked) return;
          changed(node, option.value);
          run(node);
        });
        item.appendChild(radio);
        item.appendChild(words("span", "", option.label));
        line.appendChild(item);
      });
      group.appendChild(line);
      root.appendChild(label);
      root.appendChild(group);
      row.appendChild(root);
    }

    /* The row shows what is chosen, and the menu of the system lies over it unseen. */
    function drawMenu(row, node, options) {
      const root = el("label", "hc-menu");
      root.appendChild(words("span", "hc-label", node.label));
      const value = words("span", "hc-menu-value", "");
      const select = el("select", "hc-select");
      for (const option of options) {
        const item = el("option", "", option.label);
        item.value = option.value;
        select.appendChild(item);
      }
      // Keys go through the choices of a closed menu, and each of them is a `change`. What the menu does
      // waits until one of them is meant.
      let byKey = false;
      let isWaiting = false;
      const show = function (held) {
        const chosen = options.find((option) => option.value === held);
        value.textContent = chosen ? chosen.label : "";
      };
      function putBack() {
        isWaiting = false;
        if (values[node.name] === undefined) select.selectedIndex = -1;
        else select.value = values[node.name];
        show(values[node.name]);
      }
      function settle() {
        isWaiting = false;
        if (select.value === values[node.name]) return;
        changed(node, select.value);
        run(node);
      }
      putBack();
      select.hcPutBack = () => { if (isWaiting) putBack(); };
      // An open menu says nothing about a choice that it holds already, so it begins with the last one made.
      function opens() {
        byKey = false;
        select.hcPutBack();
      }
      setUpInput(select, node);
      select.addEventListener("keydown", function (ev) {
        if (isWaiting && ev.key === "Enter") {
          ev.preventDefault();
          settle();
        } else if (ev.key === "Enter" || ev.key === " ") opens();
        else {
          byKey = true;
          if (ev.key === "Escape") select.hcPutBack();
        }
      });
      select.addEventListener("pointerdown", opens);
      select.addEventListener("change", function () {
        // The menu stays open when the row is locked, and what is chosen then cannot be done.
        if (select.disabled) return putBack();
        show(select.value);
        if (byKey && node.action) isWaiting = true;
        else settle();
      });
      // The menu keeps the focus of the page when another window is in front. That is no decision.
      select.addEventListener("blur", () => { if (isWaiting && document.activeElement !== select) settle(); });
      root.appendChild(value);
      root.appendChild(icon(UNFOLD));
      root.appendChild(select);
      row.appendChild(root);
    }

    function drawField(node) {
      const root = el("div", "hc-field");
      if (locked) {
        root.dataset.locked = "";
        root.appendChild(words("span", "hc-field-was", node.label));
        const was = words("span", "hc-value", values[node.name] || "\u2013");
        was.dataset.control = node.name;
        root.appendChild(was);
        return root;
      }
      const id = newId();
      const input = el("input", "hc-input");
      input.id = id;
      input.type = "text";
      input.dir = "auto";
      input.maxLength = MAX_FIELD_CHARS;
      input.placeholder = " ";
      input.autocomplete = "off";
      input.value = values[node.name];
      setUpInput(input, node);
      input.addEventListener("input", () => changed(node, input.value));
      const label = words("label", "hc-field-label", node.label);
      label.setAttribute("for", id);
      // Too long to sit on the line of the field.
      if (node.label.length > 32) root.dataset.long = "";
      root.appendChild(input);
      root.appendChild(label);
      // The line around it, open where the label stands: what is behind it can be anything.
      const outline = el("fieldset", "hc-outline");
      outline.setAttribute("aria-hidden", "true");
      const gap = el("legend");
      gap.dataset.label = node.label;
      outline.appendChild(gap);
      root.appendChild(outline);
      if (node.action) {
        const submit = function () {
          if (input.value.trim()) run(node);
        };
        // Enter also ends what an input method is composing.
        input.addEventListener("keydown", function (ev) {
          if (ev.key !== "Enter" || ev.isComposing || ev.keyCode === 229) return;
          ev.preventDefault();
          submit();
        });
        const send = el("button", "hc-btn hc-field-send", COPY.send || "");
        send.type = "button";
        send.dataset.look = "text";
        send.disabled = input.disabled;
        setUpAction(send, node.action, keyOf(turnId, widgetId, node.name));
        send.addEventListener("click", submit);
        root.appendChild(send);
      }
      return root;
    }

    function drawProgress(node) {
      const root = el("div", "hc-progress");
      const share = node.max > 0 ? Math.min(1, node.value / node.max) : 0;
      if (share === 0) root.dataset.empty = "";
      const bar = el("div", "hc-progress-bar");
      bar.setAttribute("role", "progressbar");
      bar.setAttribute("aria-valuemin", "0");
      bar.setAttribute("aria-valuemax", String(node.max));
      bar.setAttribute("aria-valuenow", String(Math.min(node.value, node.max)));
      bar.setAttribute("aria-valuetext", node.value + " / " + node.max);
      bar.style.setProperty("--at", String(share));
      if (share >= 1) bar.dataset.full = "";
      bar.appendChild(el("span", "hc-progress-on"));
      bar.appendChild(el("span", "hc-progress-off"));
      if (node.label) {
        const label = words("span", "hc-progress-label", node.label);
        label.id = newId();
        bar.setAttribute("aria-labelledby", label.id);
        root.appendChild(label);
      }
      root.appendChild(bar);
      return root;
    }

    function drawImage(node) {
      const root = el("div", "hc-image");
      root.dataset.aspect = node.aspect;
      function missing() {
        root.replaceChildren(words("span", "hc-image-alt", node.alt));
        root.dataset.missing = "";
      }
      const url = node.url && host.imageUrl(node.url);
      if (!url) {
        missing();
        return root;
      }
      const img = el("img");
      img.alt = node.alt;
      img.loading = "lazy";
      img.decoding = "async";
      img.referrerPolicy = "no-referrer";
      img.addEventListener("error", missing);
      img.src = url;
      root.appendChild(img);
      return root;
    }

    /* The light of a picture for the sheet below it: its colors in a few soft spots, all of the one lightness
       that text on this theme can be read on. Drawn once and tiny, as a live blur would cost with each frame.
       Nothing is read back, so this works for a photo of another site too. */
    function lightOf(img) {
      const blank = function (size) {
        const canvas = el("canvas");
        canvas.width = canvas.height = size;
        const context = canvas.getContext && canvas.getContext("2d");
        if (context) context.imageSmoothingQuality = "high";
        return [canvas, context];
      };
      const [small, onSmall] = blank(32);
      const [spots, onSpots] = blank(5);
      if (!onSmall || !onSpots) return [];
      onSmall.drawImage(img, 0, 0, 32, 32);
      onSpots.drawImage(small, 0, 0, 5, 5);
      return [["light", "#f0f0f0"], ["dark", "#242424"]].map(function ([theme, gray]) {
        const [canvas, context] = blank(64);
        canvas.dataset.on = theme;
        // From the middle of the outer spots, as beyond there is nothing to mix them with.
        context.drawImage(spots, 0.5, 0.5, 4, 4, 0, 0, 64, 64);
        context.globalCompositeOperation = "luminosity";
        context.fillStyle = gray;
        context.fillRect(0, 0, 64, 64);
        return canvas;
      });
    }

    /* The head of a card: a picture, what is said about it, and a few figures. `all` is every cover that can
       stand here, so that the figures of each have the same columns. */
    function drawCover(node, all) {
      const root = el("div", "hc-cover");
      const light = root.appendChild(el("div", "hc-cover-light"));
      light.setAttribute("aria-hidden", "true");
      const top = root.appendChild(el("div", "hc-cover-top"));
      const picture = top.appendChild(el("div", "hc-cover-picture"));
      const says = top.appendChild(el("div", "hc-cover-words"));
      const row = root.appendChild(el("div", "hc-cover-figures"));
      const figures = row.appendChild(el("dl", "hc-figures"));
      const width = ({ label, value, unit }) =>
        Math.ceil(Math.max(inText(label, 13), inText(value, 17) + (unit ? inText("\u00a0" + unit, 13) : 0)));
      /* How `count` figures stand, so that none is alone in a line: all in one or in lines of three, else two
         and two, else each in a line of its own. The stylesheet picks by the room there is, and the same for
         all covers with as many. */
      const inLine = (count) => (count <= 4 ? count : count % 3 === 1 ? 4 : 3);
      const widths = (count) => all.filter((cover) => cover.figures.length === count).map((cover) => cover.figures.map(width));
      const columns = (count) => Array.from({ length: inLine(count) }, (_, column) =>
        Math.max(...widths(count).flatMap((line) => line.filter((_, i) => i % inLine(count) === column))));
      function setUpFigures(parent, count) {
        if (count === 0) return;
        const needs = columns(count);
        const need = Math.max(...needs);
        for (const [name, value] of [
          ["--most", needs.length], ["--need", need], ["--sum", needs.reduce((sum, one) => sum + one, 0)],
          ["--need-of-two", count > 2 && count % 2 === 0 ? need : 9999]
        ]) parent.style.setProperty(name, String(value));
      }
      /* A track draws itself once. A card that is drawn again meanwhile goes on where that was. */
      function cameSince() {
        if (!turnId || !widgetId) return null;
        if (state.came === null) state.came = Date.now();
        const since = Date.now() - state.came;
        return since < 1500 ? since : null;
      }
      let now = null;
      // The picture that is seen, and those for what is said now: a scene, then the photo that it stands in for.
      let front = null;
      let wanted = [];

      const waits = (img) => img.dataset.waits !== undefined;
      const isPhoto = (img) => img.dataset.scene === undefined;

      function layOut() {
        // A photo has its room from the beginning, so that nothing moves when it comes. One that did not come the
        // last time will hardly come now, and would only give its room and take it away.
        const hasRoom = (img) => isPhoto(img) && !(waits(img) && gone.has(img.hcPhoto));
        const look = wanted.some(hasRoom) ? "photo" : wanted.some((img) => !isPhoto(img)) ? "scene" : "none";
        if (top.dataset.picture === look) return;
        const change = () => { top.dataset.picture = look; };
        // If it is otherwise, the words below do not move for somebody who has scrolled past the picture.
        if (root.isConnected) keepScroll(change, root, () => root, (old) => old.top < 0);
        else change();
      }

      function giveLight(img, isAtOnce) {
        for (const canvas of lightOf(img)) {
          if (isAtOnce) canvas.dataset.still = "";
          light.appendChild(canvas);
        }
      }

      /* `img` can be drawn, and takes the place of what is seen. */
      function arrive(img, isAtOnce) {
        if (!wanted.includes(img) || !waits(img)) return;
        // A scene that comes later than its photo is not needed any more.
        wanted = wanted.slice(wanted.indexOf(img));
        const before = [...picture.childNodes].filter((other) => !wanted.includes(other)).concat(...light.childNodes);
        front = img;
        if (img.naturalHeight > img.naturalWidth) img.dataset.tall = "";
        delete img.dataset.waits;
        giveLight(img, isAtOnce);
        layOut();
        setTimeout(() => before.forEach((other) => other.remove()), 400);
      }

      function photoOf(cover) {
        const address = cover.url ? host.imageUrl(cover.url)
          : cover.stored ? host.storedUrl({ turnId: turnId, widgetId: widgetId, rev: optional(widget.rev), view: view }) : null;
        return address && !broken.has(address) ? address : null;
      }

      function newPicture(address, scene, cover) {
        const img = el("img");
        img.hcAddress = address;
        img.hcPhoto = scene ? null : cover.url || [turnId, widgetId, widget.rev].join("\n");
        img.alt = scene ? "" : cover.alt;
        img.decoding = "async";
        img.referrerPolicy = "no-referrer";
        if (scene) img.dataset.scene = scene;
        else if (!cover.url) img.dataset.stored = "";
        img.dataset.waits = "";
        // What was here before is in the cache, and is not to come softly each time a card is drawn again.
        if (!front && !loaded.has(address)) img.loading = "lazy";
        img.addEventListener("error", function () {
          broken.add(scene || address);
          if (!scene) gone.add(img.hcPhoto);
          img.remove();
          if (front === img) front = null;
          if (wanted.includes(img)) showPicture(now);
        });
        img.addEventListener("load", function () {
          loaded.add(address);
          gone.delete(img.hcPhoto);
          if (!wanted.includes(img)) return;
          if (waits(img)) img.decode ? img.decode().then(() => arrive(img), () => arrive(img)) : arrive(img);
          else if (front === img && !light.firstChild) giveLight(img, false);
        });
        img.src = address;
        return img;
      }

      function showPicture(cover) {
        const photo = photoOf(cover);
        const scene = (cover.scene && !broken.has(cover.scene) && host.sceneUrl(cover.scene)) || null;
        const isFirst = !front;
        const isReady = (img) => img.complete === true && img.naturalWidth > 0;
        // The one that is seen, or on its way, serves again. One that is about to go does not.
        const take = (address, name) =>
          [front, ...wanted.filter(waits)].find((img) => img && img.hcAddress === address) ||
          newPicture(address, name, cover);
        wanted = [];
        let best = photo && take(photo, null);
        if (best) wanted.push(best);
        if (scene && !(best && (best === front || (isFirst && isReady(best))))) wanted.unshift(best = take(scene, cover.scene));
        for (const img of [...picture.childNodes]) {
          if (waits(img) && !wanted.includes(img)) img.remove();
        }
        for (const img of wanted) if (img !== front) picture.appendChild(img);
        if (isFirst && best && isReady(best)) {
          arrive(best, true);
        } else if (isFirst && best && !isPhoto(best)) {
          // Nothing is there that it could take the place of, so it is seen as it loads.
          front = best;
          delete best.dataset.waits;
        }
        // The quiet head has no picture behind its words.
        if (front && !wanted.some((img) => img === front || !isPhoto(img))) {
          front = null;
          for (const old of [...picture.childNodes, ...light.childNodes]) if (!wanted.includes(old)) old.remove();
        }
        layOut();
      }

      /* What `cover` says. What says something else than `was` comes softly, the rest stays. */
      function wordsOf(cover, was) {
        const part = (tag, className, name) => {
          if (cover[name] === null) return null;
          const isNew = was && was[name] !== cover[name];
          return words(tag, className + (isNew ? " hc-comes" : ""), cover[name]);
        };
        const fill = (parent, parts) => {
          for (const one of parts) if (one) parent.appendChild(one);
          return parent.firstChild ? parent : null;
        };
        const over = fill(el("div", "hc-cover-over"), [
          part("p", "hc-cover-where", "over"), part("p", "hc-cover-when", "overNote")
        ]);
        const title = part("h3", "hc-cover-title", "title");
        if (title && cover.figure === null) {
          // As large as its longest word allows. Above a track it is a state, rather in one line, and
          // for that line all letters count, not only those of the longest word.
          title.style.setProperty("--lines", cover.track ? "0.86" : "2");
          const longest = Math.max(...cover.title.split(/[\s-]+/).map((word) => word.length));
          const isReforma = !NOT_IN_REFORMA.test(cover.title.normalize("NFC"));
          if (!isReforma) title.dataset.sans = "";
          const wide = isReforma ? 1 : 1.2;
          title.style.setProperty("--word", String((longest + 1) * wide)); // Short words can be all wide letters.
          title.style.setProperty("--chars", String(cover.title.length * wide));
        }
        const main = el("div", "hc-cover-main");
        const figure = part("div", "hc-cover-figure", "figure");
        if (figure) {
          // The signs are made for text: too large and too thin beside a number of this size, or too low.
          const [, minus, digits, sign] = /^([-\u2212]?)(.*?)(\u00b0?)$/s.exec(cover.figure);
          const between = { ":": "colon", "\u2013": "dash" };
          const parts = [["minus", minus && "\u2212"]]
            .concat(digits.split(/([:\u2013])/).map((text) => [between[text] || "digits", text]), [["sign", sign]]);
          figure.replaceChildren(...parts
            .filter(([, text]) => text).map(([name, text]) => el("span", "hc-cover-" + name, text)));
          // In parts of its size: a degree is seldom long, a time or some days are.
          const widths = { "1": 0.35, ":": 0.25, "\u2013": 0.6, "\u00b0": 0.24 };
          const wide = Array.from(digits + sign).reduce((sum, char) => sum + (widths[char] || 0.65), minus ? 0.42 : 0);
          figure.style.setProperty("--wide", String(Math.round(wide * 100) / 100));
          main.dataset.figure = cover.hours ? "hours" : "";
        }
        if (title && cover.hours) {
          // Beside the number only if no word of it would be broken there.
          title.style.setProperty("--word", String(Math.ceil(Math.max(...cover.title.split(/\s+|(?<=-)/).map((word) => inText(word, 19))))));
        }
        fill(main, [figure, fill(el("div", "hc-cover-says"), [title, part("p", "hc-cover-note", "note")])]);
        // The words of somebody else, who can have written many.
        if (cover.track && cover.over) over.firstChild.title = cover.over;
        const track = cover.track && drawTrack(cover.track, was ? null : cameSince());
        const hours = cover.hours && !isEmptyDay(cover.hours) ? drawHours(cover.hours) : null;
        if (hours && cover.hours.rows.length > 1) hours.insertBefore(drawDays(cover.hours, hours.querySelectorAll(".hc-hours-row")), hours.firstChild);
        return [over, main.firstChild ? main : null, track, hours].filter(Boolean);
      }

      function figuresOf(cover, was) {
        const needs = columns(cover.figures.length);
        return cover.figures.map(function (figure, i) {
          const old = was && was.figures[i];
          const isNew = was && JSON.stringify(old) !== JSON.stringify(figure);
          const cell = el("div", isNew ? "hc-comes" : "");
          cell.style.setProperty("--own", String(needs[i % needs.length]));
          cell.appendChild(words("dt", "", figure.label));
          const value = cell.appendChild(words("dd", "", figure.value));
          if (figure.unit) value.appendChild(el("span", "hc-unit", "\u00a0" + figure.unit));
          return cell;
        });
      }

      function show(cover) {
        const was = now;
        now = cover;
        top.toggleAttribute("data-area", Boolean(cover.track || cover.hours));
        showPicture(cover);
        says.replaceChildren(...wordsOf(cover, was));
        setUpFigures(figures, cover.figures.length);
        figures.replaceChildren(...figuresOf(cover, was));
      }

      /* Behind what is seen stands, unseen, all else that can be, so that the head is always as high as the
         highest needs, at any width. The texts are not in the page: nobody is to find or copy them. */
      function reserve(parent, className, nodes) {
        const unseen = el("div", className + " hc-unseen");
        unseen.setAttribute("aria-hidden", "true");
        const empty = function (node) {
          for (const child of [...node.childNodes]) {
            if (child.childNodes.length) empty(child);
            else if (child.textContent) {
              const text = el("span");
              text.dataset.text = child.textContent;
              child.replaceWith(text);
            }
          }
        };
        for (const node of nodes) unseen.appendChild(node);
        empty(unseen);
        return parent.appendChild(unseen);
      }
      const distinct = (keyOfOne) => [...new Map(all.map((cover) => [JSON.stringify(keyOfOne(cover)), cover])).values()];
      if (all.length > 1) {
        says.setAttribute("aria-live", "polite");
        // One without a picture keeps the room of the others.
        if (all.some((cover) => cover.scene || cover.url)) top.dataset.many = "";
        for (const cover of distinct((c) => [c.over, c.overNote, c.figure, c.title, c.note, c.track, c.hours])) reserve(top, "hc-cover-words", wordsOf(cover, null));
        for (const cover of distinct((c) => c.figures.map(width))) {
          if (cover.figures.length) setUpFigures(reserve(row, "hc-figures", figuresOf(cover, null)), cover.figures.length);
        }
      }
      return { root: root, show: show };
    }

    /* The row of the hours that a person chose, if the card still has it, or else the one it shows first. That
       can be one that belongs to no row. */
    const dayName = (index) => {
      const row = pages && first.type === "cover" && first.cover.hours && first.cover.hours.rows[index];
      return row && pages.children[index] ? JSON.stringify([row.label, row.note]) : null;
    };
    const dayOf = (chosen) => (chosen && dayName(chosen.index) === chosen.says ? chosen.index : pages.current);

    function chooseDay(index) {
      const isBack = index === pages.current || index === dayOf(state.day);
      state.day = isBack ? null : { index: index, says: dayName(index) };
      for (const mark of marks) mark();
    }

    /* What is planned on a page, without the ways there and the time between. */
    const titlesIn = (node) => (node.type === "agenda"
      ? node.entries.filter((entry) => entry.journey || !["free", "way"].includes(entry.look)).map((entry) => entry.title)
      : (node.children || []).flatMap(titlesIn));

    /* The rows of a week can be pressed. They lie under what is planned in them. */
    function drawDays(hours, lines) {
      const list = el("ol", "hc-days");
      const buttons = hours.rows.map(function (row, i) {
        const page = dayName(i) === null ? null : pages.children[i];
        // The whole name of the day is the heading of its page, and its entries are there too: only a few have
        // their title in the row.
        const heading = page && page.children.find((child) => child.type === "section" && child.title);
        const planned = page ? titlesIn(page) : hours.panes
          .filter((pane) => pane.first <= i && i <= pane.last).map((pane) => pane.title)
          .concat(row.aside || [], row.spans.map((span) => span.title).filter(Boolean));
        const said = [heading ? heading.title : [row.label, row.note].filter(Boolean).join(" "), ...planned].filter(Boolean).join(", ");
        const button = list.appendChild(el("li")).appendChild(el(page ? "button" : "span", "hc-day"));
        if (!page) {
          button.appendChild(el("span", "hc-spoken", said));
          return button;
        }
        // Not as text, which a search in the page would find.
        button.setAttribute("aria-label", said);
        button.type = "button";
        button.dataset.point = "day." + i;
        button.addEventListener("click", () => chooseDay(i));
        moveWithArrows(button, () => buttons.filter((other) => other.type === "button"), "ArrowUp", "ArrowDown");
        // Escape goes back first, then leaves the card. The window behind it closes with this key.
        button.addEventListener("keydown", function (ev) {
          if (ev.key !== "Escape") return;
          ev.preventDefault();
          ev.stopPropagation();
          if (dayOf(state.day) === pages.current) button.blur();
          else chooseDay(pages.current);
        });
        return button;
      });
      function mark() {
        const at = pages ? dayOf(state.day) : null;
        const picks = buttons.filter((button) => button.type === "button");
        // Who goes back from a day is still on it.
        const stop = [document.activeElement, buttons[at], picks[0]].find((button) => picks.includes(button));
        buttons.forEach(function (button, i) {
          if (!picks.includes(button)) return;
          for (const place of [button, lines[i]]) {
            if (i === at) place.dataset.chosen = "";
            else delete place.dataset.chosen;
          }
          button.setAttribute("aria-pressed", String(i === at));
          button.tabIndex = button === stop ? 0 : -1;
        });
      }
      marks.push(mark);
      mark();
      return list;
    }

    function drawPages(node, path) {
      const root = el("div", "hc-pages hc-stack");
      let shown = null;
      let forget = null;
      /* A page, and what makes the card stop writing into it. */
      function drawPage(at) {
        const page = el("div", "hc-stack");
        const lists = [counts, portions, marks];
        const before = lists.map((list) => list.slice());
        const { children } = node.children[at];
        filledHere = filled ? null : heaviest(children);
        drawInto(page, children, path + "." + at);
        filledHere = null;
        const own = lists.map((list, i) => list.filter((one) => !before[i].includes(one)));
        showCounts();
        return [page, () => lists.forEach((list, i) => {
          for (const one of own[i]) list.splice(list.indexOf(one), 1);
        })];
      }
      function mark() {
        const at = dayOf(state.day);
        if (at === shown) return;
        if (forget) forget();
        const [page, forgetIt] = drawPage(at);
        forget = forgetIt;
        if (shown !== null) page.className += " hc-comes";
        shown = at;
        root.replaceChildren(page);
      }
      /* All of them, for a document. What belongs to no day comes first, as it does here. */
      root.hcAll = function () {
        const all = node.children.map((_, at) => at);
        const isDay = (at) => node === pages && dayName(at) !== null;
        return [...all.filter((at) => !isDay(at)), ...all.filter(isDay)].map(function (at) {
          const [page, forgetIt] = drawPage(at);
          forgetIt();
          return page;
        });
      };
      // A second one has nothing that could choose in it.
      if (node === pages) marks.push(mark);
      mark();
      return root;
    }

    /* Below each other, with the marks of the hours at their side: solid or clear, beside each other where two are
       at one time, and none where it is free. */
    function drawAgenda(node) {
      const root = el("ol", "hc-agenda");
      if (node.entries.some((entry) => entry.isBeside)) root.dataset.lanes = "";
      for (const entry of node.entries) {
        const line = root.appendChild(el("li", "hc-entry"));
        line.dataset.look = entry.look;
        if (entry.faint) line.dataset.faint = "";
        if (entry.look === "free") {
          line.appendChild(words("span", "hc-entry-free", entry.title));
          continue;
        }
        if (entry.isBeside) line.dataset.beside = "";
        if (entry.journey) line.dataset.journey = "";
        const when = line.appendChild(el("div", "hc-entry-when"));
        if (entry.when) when.appendChild(words("span", "", entry.when));
        if (entry.whenNote) when.appendChild(words("span", "hc-entry-note", entry.whenNote));
        line.appendChild(el("span", "hc-entry-mark"));
        const main = line.appendChild(el("div", "hc-entry-main"));
        if (entry.url) {
          const title = link("hc-entry-title", entry.url);
          title.dir = "auto";
          title.textContent = entry.title;
          main.appendChild(title);
        } else {
          main.appendChild(words("span", "hc-entry-title", entry.title));
        }
        if (entry.subtitle) main.appendChild(words("span", "hc-entry-sub", entry.subtitle));
        if (entry.notes.length > 0) {
          const notes = main.appendChild(el("span", "hc-entry-notes"));
          for (const note of entry.notes) {
            const shown = notes.appendChild(el("span", "hc-entry-told"));
            if (note.tone) shown.dataset.tone = note.tone;
            addToneAndIcon(shown, note);
            shown.appendChild(words("span", "", note.text));
          }
        }
        const button = entry.button === null ? null : node.children[entry.button];
        if (button && button.type === "button" && !isGone(button)) line.appendChild(drawButton(button, true, true));
      }
      return root;
    }

    /* The point that a person chose, if the card still has it. */
    const pointOf = (chosen) => {
      const point = chosen && courses[chosen.course] && courses[chosen.course].points[chosen.index];
      return point && point.cover && JSON.stringify(point) === chosen.says ? point : null;
    };

    function choose(course, index) {
      const point = course.points[index];
      const at = courses.indexOf(course);
      const was = state.point;
      const isBack = index === course.current || Boolean(was && was.course === at && was.index === index);
      state.point = isBack ? null : { course: at, index: index, says: JSON.stringify(point) };
      const now = pointOf(state.point);
      head.show(now ? now.cover : first.cover);
      for (const mark of marks) mark();
    }

    /* Values over time: rows of columns that are all the same width, and over them a button for each point.
       Heights are known here and widths only by the stylesheet, so whether each second or fourth column has no
       words because they are too narrow is up to that. Such a point cannot be pressed: `--every` is counted from
       the marked one, so that it always has words, and that no other moves when one of them is pressed. */
    function drawCourse(node) {
      const points = node.points;
      const root = el("div", "hc-course");
      root.dir = "ltr"; // Time goes to the right.
      root.style.setProperty("--n", String(points.length));
      // Two digits need less than the name of a day. As `Columns.init` in CourseView.swift.
      const longest = Math.max(...points.map((point) => String(point.label || "").length));
      root.style.setProperty("--least", String(Math.min(33, Math.max(28, longest * 6 + 3))));
      const cells = points.map(() => []);
      const has = (name) => points.some((point) => point[name] !== null);
      const isRange = has("low");
      const hasTemperatures = isRange || has("high");

      function row(className, make) {
        const line = root.appendChild(el("div", "hc-course-row " + className));
        line.setAttribute("aria-hidden", "true");
        return points.map(function (point, i) {
          const cell = line.appendChild(el("div", "hc-column"));
          cells[i].push(cell);
          const made = make(point, i, cell);
          if (made) cell.appendChild(made);
          return cell;
        });
      }
      function heading(text) {
        const line = root.appendChild(el("div", "hc-course-head"));
        line.setAttribute("aria-hidden", "true");
        line.appendChild(words("span", "", text || ""));
      }
      const value = function (text, isNothing) {
        const shown = el("span", "", text === null ? "\u2013" : text);
        if (text === null || isNothing) shown.dataset.nothing = "";
        return shown;
      };
      const plot = (className, height, parts) => drawing("svg", {
        class: className, viewBox: "0 0 " + points.length + " " + height, preserveAspectRatio: "none"
      }, parts);

      const list = root.appendChild(el("ol", "hc-points"));
      const columns = row("hc-course-labels", (point) => el("span", "", point.label));
      if (has("sky")) row("hc-course-skies", (point) => (point.sky ? skyIcon(point.sky) : null));

      let high = 0;
      if (hasTemperatures) {
        const all = points.flatMap((p) => [p.low, p.high]).filter((v) => v !== null);
        // Little change looks like little.
        const span = Math.max(isRange ? 5 : 4, Math.max(...all) - Math.min(...all));
        const most = isRange ? (Math.max(...all) + Math.min(...all) + span) / 2 : Math.max(...all);
        const put = (shown, y, height) => {
          shown.style.setProperty("--y", String(Math.round(y * 10) / 10));
          if (height) shown.style.setProperty("--h", String(Math.round(height * 10) / 10));
          return shown;
        };
        const text = (value, y, isLow) => {
          const shown = el("span", "hc-degrees" + (isLow ? " hc-low" : ""), String(value).replace("-", "\u2212"));
          shown.appendChild(el("span", "", "\u00b0"));
          return put(shown, y);
        };
        let lineAt = [];
        if (!isRange && Math.max(...all) - Math.min(...all) < 2) {
          // A level line would say nothing, and look like a slider.
          high = 18;
          row("hc-course-temps", (point) => (point.high === null ? value(null) : text(point.high, 0)));
        } else if (isRange) {
          // All highs in one line and all lows in one, and between them for each day the span of the whole
          // course with its own part in it. The round ends are around the degrees, so no difference is a dot.
          const [groove, size, half] = [21, 64, 4];
          const center = (value) => groove + half + ((size - 2 * half) * (most - value)) / span;
          high = groove + size + groove;
          row("hc-course-temps", function (point, i, cell) {
            const [from, to] = [point.high === null ? point.low : point.high, point.low === null ? point.high : point.low];
            if (from === null) return value(null);
            if (point.high !== null) cell.appendChild(text(point.high, 0));
            cell.appendChild(put(el("span", "hc-groove"), groove, size));
            cell.appendChild(put(el("span", "hc-span"), center(from) - half, center(to) - center(from) + 2 * half));
            return point.low === null ? null : text(point.low, groove + size + 3, true);
          });
        } else {
          const step = Math.min(9, 44 / span);
          lineAt = points.map((point) => (point.high === null ? null : 24 + (most - point.high) * step));
          high = Math.round(Math.max(...lineAt) + 7);
          row("hc-course-temps", function (point, i, cell) {
            if (point.high === null) return value(null);
            // Many points are closer than a number is wide, so it is over the line to both sides too.
            const near = points.length > 12 ? lineAt.slice(Math.max(0, i - 1), i + 2).filter((y) => y !== null) : [lineAt[i]];
            cell.appendChild(text(point.high, Math.min(...near) - 24));
            return put(el("span", "hc-dot"), lineAt[i]);
          });
        }
        const temps = root.childNodes[root.childNodes.length - 1];
        temps.style.setProperty("--h", String(high));
        const lines = stretches(lineAt).filter((run) => run.length > 1);
        if (lines.length > 0) {
          temps.appendChild(plot("hc-course-line", high, lines.map((run) =>
            drawing("path", { d: smooth(run.map((i) => [i + 0.5, lineAt[i]])) }))));
        }
      }
      // How far down the mark of a point goes: over its label, its sky and its temperature.
      root.style.setProperty("--top", String(32 + (has("sky") ? 40 : 0) + (hasTemperatures ? high + 12 : 4)));

      if (has("amount") || has("amountText")) {
        heading(node.amountLabel);
        const amounts = points.map((point) => point.amount);
        const height = (amount) => (amount > 0 ? Math.max(3, (amount / 1000) * 28) : 0);
        const isDaily = node.per === null ? isRange : node.per === "day";
        const largest = Math.max(...amounts);
        if (largest > 0 && largest < (isDaily ? TINY_IN_A_DAY : TINY_IN_AN_HOUR)) {
          // Only the numbers.
        } else if (isDaily) {
          row("hc-course-bars", function (point) {
            if (point.amount === null) return null;
            const bar = el("span", "hc-bar");
            bar.style.setProperty("--h", String(Math.round(height(point.amount) * 10) / 10));
            if (point.amount === 0) bar.dataset.nothing = "";
            return bar;
          });
        } else {
          const band = root.appendChild(el("div", "hc-course-row hc-course-bars"));
          band.setAttribute("aria-hidden", "true");
          band.appendChild(plot("hc-course-band", 28, stretches(amounts).flatMap(function (run) {
            const tops = run.map((i) => [i + 0.5, 28 - height(amounts[i])]);
            // To the edges of its columns, as each hour is a while.
            const ends = [[run[0], tops[0][1]], [run[run.length - 1] + 1, tops[tops.length - 1][1]]];
            const crest = smooth([ends[0], ...tops, ends[1]]);
            return [
              drawing("path", { class: "hc-band-area", d: crest + "V28H" + run[0] + "Z" }), drawing("path", { d: crest })
            ];
          })));
        }
        row("hc-course-values", (point) => value(point.amountText, point.amount === 0));
      }
      if (has("extra")) {
        heading(node.extraLabel);
        row("hc-course-values", function (point) {
          const shown = value(point.extra);
          if (point.tone) shown.dataset.tone = point.tone;
          return shown;
        });
      }

      const unit = (label, text) => (text === null ? null : [label, text].filter(Boolean).join(" "));
      const buttons = points.map(function (point, i) {
        const about = i === node.current && first.cover ? first.cover : point.cover;
        const said = [
          point.label, about && about.title,
          point.low !== null && point.high !== null ? degrees(point.high) + " / " + degrees(point.low)
            : point.high !== null || point.low !== null ? degrees(point.high === null ? point.low : point.high) : null,
          unit(node.amountLabel, point.amountText),
          unit(node.extraLabel, point.extra === null ? null : (point.tone ? (COPY[point.tone] || "") + " " : "") + point.extra)
        ].filter(Boolean).join(", ");
        const line = list.appendChild(el("li"));
        cells[i].push(line);
        // Without a cover of its own there is nothing to show for it.
        const canChoose = Boolean(head) && (i === node.current || point.cover !== null);
        const button = line.appendChild(el(canChoose ? "button" : "span", "hc-pick"));
        button.appendChild(el("span", "hc-spoken", said));
        if (!canChoose) return button;
        button.type = "button";
        button.dataset.point = courses.indexOf(node) + "." + i;
        button.addEventListener("click", () => choose(node, i));
        moveWithArrows(button, () => buttons.filter((other) => other.type === "button" && other.offsetWidth !== 0), "ArrowLeft", "ArrowRight");
        return button;
      });
      function mark() {
        const chosen = pointOf(state.point);
        const at = !chosen ? node.current : courses[state.point.course] === node ? state.point.index : null;
        const from = at === null ? node.current || 0 : at;
        cells.forEach(function (all, i) {
          const far = Math.abs(i - from);
          for (const cell of all) cell.style.setProperty("--every", String(far % 4 === 0 ? 99 : far % 2 === 0 ? 2 : 1));
        });
        const picks = buttons.filter((other) => other.type === "button");
        buttons.forEach(function (button, i) {
          for (const place of [button, columns[i]]) {
            if (i === at) place.dataset.chosen = "";
            else delete place.dataset.chosen;
          }
          if (button.type === "button") button.setAttribute("aria-pressed", String(i === at));
        });
        const stop = picks.includes(buttons[from]) ? buttons[from] : picks[0];
        for (const other of picks) other.tabIndex = other === stop ? 0 : -1;
      }
      marks.push(mark);
      mark();
      return root;
    }

    /* Steps with their numbers, to be read from a distance. */
    const isStep = (node) => node.type === "item" && node.name === null && !node.url && !node.portion;
    function drawSteps(node, path) {
      const root = el("ol", "hc-steps");
      node.children.forEach(function (step, i) {
        const line = root.appendChild(el("li", "hc-step"));
        const number = line.appendChild(el("span", "hc-step-number", String(i + 1)));
        number.setAttribute("aria-hidden", "true");
        const main = line.appendChild(el("div", "hc-step-main"));
        const top = main.appendChild(el("div", "hc-step-top"));
        const title = top.appendChild(words("span", "hc-step-title", step.title));
        if (!step.subtitle) title.dataset.alone = "";
        if (step.meta) top.appendChild(words("span", "hc-step-meta", step.meta));
        if (step.subtitle) main.appendChild(words("p", "hc-step-text", step.subtitle));
        drawInto(main, step.children, path + "." + i);
      });
      return root;
    }

    function drawSplit(node, path) {
      const root = el("div", "hc-split");
      node.children.forEach(function (child, i) {
        const part = root.appendChild(el("div", "hc-split-part hc-stack"));
        drawInto(part, [child], path, 0, -1, i);
      });
      return root;
    }

    function drawCode(node) {
      const root = el("pre", "hc-code");
      root.tabIndex = 0;
      if (node.lines.length === 0) {
        root.textContent = node.text;
        return root;
      }
      node.lines.forEach(function (runs, i) {
        if (i > 0) root.appendChild(document.createTextNode("\n"));
        runsInto(root, runs);
      });
      return root;
    }

    function drawDiff(node) {
      const root = el("div", "hc-code hc-diff");
      root.tabIndex = 0;
      for (const line of node.lines) {
        // The elements say what goes and what comes, the signs are drawn by the stylesheet.
        const row = el(line.op === "add" ? "ins" : line.op === "del" ? "del" : "div", "hc-diff-line");
        runsInto(row, line.runs);
        root.appendChild(row);
      }
      return root;
    }

    function drawDisclosure(row, node, path) {
      row.className += " hc-fold";
      const root = el("details", "hc-disclosure");
      const kept = state.open.get(path);
      root.open = kept === undefined ? node.open : kept;
      const head = el("summary", "hc-summary");
      head.appendChild(words("span", "hc-label", node.title));
      head.appendChild(icon(CHEVRON, "hc-chevron"));
      const body = el("div", "hc-fold-body hc-more");
      inRow += 1;
      drawInto(body, node.children, path);
      inRow -= 1;
      root.appendChild(head);
      root.appendChild(body);
      root.addEventListener("toggle", function () {
        if (root.open === node.open) state.open.delete(path);
        else state.open.set(path, root.open);
      });
      row.appendChild(root);
    }

    function drawText(node) {
      const root = el(node.role === "quote" ? "blockquote" : "p", "hc-text hc-text-" + node.role);
      if (node.tone) root.dataset.tone = node.tone;
      const mark = toneMark(node.tone);
      if (mark) root.appendChild(mark);
      root.appendChild(words("span", "", node.text));
      return root;
    }

    function drawBadge(node) {
      const root = el("span", "hc-badge");
      if (node.tone) root.dataset.tone = node.tone;
      if (!node.tone && !node.icon) root.dataset.plain = "";
      addToneAndIcon(root, node);
      root.appendChild(words("span", "", node.text));
      return root;
    }

    function drawSection(node, path) {
      const root = el("section", "hc-section hc-stack");
      // A count or a number of servings says something about the heading, so it stands beside it.
      const count = node.children.findIndex((child) => child.type === "count" || child.type === "stepper");
      if (node.title || count !== -1) {
        const title = words("h4", "hc-section-title", node.title || "");
        title.id = newId();
        root.setAttribute("aria-labelledby", title.id);
        const head = el("div", "hc-section-head");
        head.appendChild(title);
        const beside = node.children[count];
        if (beside) head.appendChild(beside.type === "stepper" ? drawStepper(beside) : draw(beside, ""));
        root.appendChild(head);
      }
      drawInto(root, node.children, path, 0, count);
      return root;
    }

    function drawGrid(node, path) {
      const root = el("div", "hc-grid");
      const cells = el("div", "hc-cells");
      // Below each other they are the rows of one list.
      const joins = (child) => isRow(child) && !isLit(child);
      node.children.forEach(function (child, i) {
        const cell = el("div", "hc-cell hc-stack");
        drawInto(cell, [child], path, 0, -1, i);
        if (!cell.firstChild) return;
        if (joins(child) && i > 0 && joins(node.children[i - 1])) cell.dataset.joins = "";
        cells.appendChild(cell);
      });
      const [most, fewer] = tilesPerLine(cells.childNodes.length);
      cells.style.setProperty("--most", String(most));
      cells.style.setProperty("--fewer", String(fewer));
      cells.style.setProperty("--need", String(Math.max(140, ...node.children.map(tileWidth))));
      root.appendChild(cells);
      return root;
    }

    function draw(node, path) {
      switch (node.type) {
        case "section":
          return drawSection(node, path);
        case "grid":
          return drawGrid(node, path);
        case "text":
          return drawText(node);
        case "code":
          return drawCode(node);
        case "diff":
          return drawDiff(node);
        case "progress":
          return drawProgress(node);
        case "image":
          return drawImage(node);
        case "split":
          return drawSplit(node, path);
        case "cover": {
          const cover = drawCover(node, [node.cover]);
          cover.show(node.cover);
          return cover.root;
        }
        case "course":
          return drawCourse(node);
        case "agenda":
          return drawAgenda(node);
        case "people":
          return drawPeople(node);
        case "pages":
          return drawPages(node, path);
        case "stepper": {
          const line = el("div", "hc-stepper-line");
          line.appendChild(words("span", "hc-label", node.label));
          line.appendChild(drawStepper(node));
          return line;
        }
        case "divider":
          return el("hr", "hc-divider");
        case "count": {
          const count = words("span", "hc-count", "");
          counts.push({ node: node, shown: count });
          return count;
        }
        case "field":
          return drawField(node);
        default:
          return null;
      }
    }

    function drawRow(tag, node, path, lit) {
      const row = el(tag, "hc-seg");
      if (node.type === "item") drawItem(row, node, path, lit);
      else if (node.type === "toggle") drawToggle(row, node);
      else if (node.type === "slider") drawSlider(row, node);
      else if (node.type === "choice") drawChoice(row, node);
      else drawDisclosure(row, node, path);
      return row;
    }

    /* The one thing to look at first has a surface in the color of the accent. In a list it is one of many. */
    const isLit = (node) => node.type === "item" && node.tone === "accent" && node.name === null && inRow === 0;

    /* Rows, buttons and badges that follow each other are one group. `skipped` is drawn elsewhere,
       and `at` is where the first of `nodes` stands in its parent. */
    function drawInto(parent, nodes, path, from, skipped, at) {
      let group = null;
      let kind = "";
      const close = () => { kind = ""; };
      function add(name, tag, className, make) {
        if (kind !== name) {
          group = parent.appendChild(el(tag, className));
          kind = name;
        }
        group.appendChild(make(group.childNodes.length));
      }
      (function go(list, base, first, isList) {
        list.forEach(function (node, i) {
          if (i < first || (list === nodes && i === skipped)) return;
          const here = base + "." + (list === nodes && at !== undefined ? at : i);
          if (isRow(node)) {
            const lit = !isList && isLit(node);
            if (lit) close();
            add("rows", isList ? "ul" : "div", "hc-rows", () => drawRow(isList ? "li" : "div", node, here, lit));
            if (lit) close();
          } else if (node.type === "button") {
            if (!isGone(node)) add("buttons", "div", "hc-buttons", (n) => drawButton(node, inRow > 0 && n > 0));
          } else if (node.type === "badge") {
            add("facts", "div", "hc-facts", () => drawBadge(node));
          } else if (node.type === "list") {
            close();
            if (node.numbered && node.children.length > 0 && node.children.every(isStep)) {
              parent.appendChild(drawSteps(node, here));
            } else {
              go(node.children, here, 0, true);
              if (group && node.children.some((child) => child.portion)) group.className += " hc-portions";
            }
            close();
          } else if (node.type === "row") {
            // The buttons of a row are a line of their own.
            if (kind !== "rows") close();
            go(node.children, here, 0, isList);
            if (kind !== "rows") close();
          } else if (node.type === "option") {
            // Only a choice can offer it.
            close();
            parent.appendChild(words("span", "hc-text hc-text-body", node.label));
          } else {
            const drawn = draw(node, here);
            if (drawn) {
              close();
              parent.appendChild(drawn);
            } else {
              go(node.children, here, 0, isList);
            }
          }
        });
      })(nodes, path, from || 0, false);
    }

    if (locked) state.touched.clear();
    walk(card.children, function (node) {
      const touched = state.touched.get(node.name);
      if (!touched || (initialValue(node) === undefined && node.type !== "choice")) return;
      if (stillFits(node, touched)) values[node.name] = touched.value;
      else state.touched.delete(node.name);
    });
    walk(card.children, function (node) {
      const told = state.told.get(node.name);
      if (told && (told.base !== initialValue(node) || told.says !== saysOf(node))) state.told.delete(node.name);
      const worked = state.worked.get(node.name);
      if (worked && !stillFits(node, worked)) state.worked.delete(node.name);
    });

    const root = el("section", "hc-card");
    root.hcUntold = untold;
    root.hcRun = (name) => run(find(card.children, name));
    if (turnId) root.dataset.turnId = turnId;
    if (widgetId) root.dataset.widgetId = widgetId;
    root.dataset.state = superseded && !isDone ? "superseded" : card.state;
    if (card.group) root.dataset.group = card.group;
    if (startsRightToLeft(card.title)) root.dir = "rtl";

    const hasCover = Boolean(first) && first.type === "cover";
    if (hasCover) {
      const theirs = courses.flatMap((node) => node.points.map((point) => point.cover)).filter(Boolean);
      head = drawCover(first, [first.cover].concat(theirs));
      const chosen = pointOf(state.point);
      head.show(chosen ? chosen.cover : first.cover);
    }

    const header = el("header", "hc-card-header");
    const heading = el("div", "hc-card-heading");
    const title = words("h3", "hc-card-title", card.title);
    title.id = newId();
    // A cover says what the card is about, and larger.
    if (hasCover) root.setAttribute("aria-label", card.title);
    else {
      root.setAttribute("aria-labelledby", title.id);
      heading.appendChild(title);
    }
    if (card.subtitle && !hasCover) heading.appendChild(words("p", "hc-card-sub", card.subtitle));
    header.appendChild(heading);
    // A count of the whole card stands beside its title, like one of a section.
    const count = card.children.findIndex((child) => child.type === "count");
    if (count !== -1) header.appendChild(draw(card.children[count], ""));
    if (superseded || isDone) {
      const chip = el("span", "hc-card-state");
      chip.appendChild(icon(isDone ? ICONS.check : HISTORY));
      chip.appendChild(el("span", "", (isDone ? COPY.done : COPY.superseded) || ""));
      header.appendChild(chip);
    }

    const body = el("div", "hc-card-body hc-stack");
    // A card about one thing: a picture if there is one, and one part whose title is the larger one.
    // The card's own title is the small line above that.
    const pictures = card.children.findIndex((child) => child.type !== "image");
    const part = pictures !== -1 && card.children.length === pictures + 1 ? card.children[pictures] : null;
    const hero = !hasCover && Boolean(part) && part.type === "section" && Boolean(part.title) && !card.subtitle &&
      part.children.every((child) => ["text", "row", "button", "badge"].includes(child.type));
    if (hero) root.dataset.look = "hero";
    if (hasCover) {
      root.dataset.look = "cover";
      root.appendChild(head.root);
      if (header.childNodes.length > 1) body.appendChild(header);
      drawInto(body, card.children, "", 1, count);
    } else if (card.children.length > 1 && first.type === "image" && first.url && first.aspect !== "wide") {
      // A picture that the card opens with stands beside the rest where there is room.
      const beside = el("div", "hc-beside");
      const rest = el("div", "hc-stack");
      if (hero) rest.appendChild(header);
      else root.appendChild(header);
      beside.appendChild(draw(first, ".0"));
      drawInto(rest, card.children, "", 1, count);
      beside.appendChild(rest);
      body.appendChild(beside);
    } else if (hero) {
      drawInto(body, card.children.slice(0, pictures), "");
      body.appendChild(header);
      drawInto(body, card.children, "", pictures);
    } else {
      root.appendChild(header);
      drawInto(body, card.children, "", 0, count);
    }
    if (card.cut) body.appendChild(el("p", "hc-text hc-text-note", COPY.cut || ""));
    if (body.firstChild) root.appendChild(body);
    showCounts();
    return root;
  }

  /* ------------------------------------------------------------------------
     Cards in a page that changes
     ------------------------------------------------------------------------ */

  /* The slider that is being dragged. A card with one is drawn again only when it is let go. */
  let dragged = null;
  const isHeld = (card) => Boolean(dragged) && dragged.closest(".hc-card") === card;

  function letGo() {
    const card = dragged && dragged.closest(".hc-card");
    dragged = null;
    if (card && card.hcEntry && card.hcEntry.late) drawAgain(card, card.hcEntry.superseded);
  }

  for (const end of ["pointerup", "pointercancel"]) {
    window.addEventListener(end, function () {
      const input = dragged;
      // `change` comes after this, if the slider was moved.
      if (input) setTimeout(() => { if (dragged === input) letGo(); }, 0);
    }, true);
  }

  function find(nodes, name) {
    let found = null;
    walk(nodes, (node) => { if (!found && node.name === name) found = node; });
    return found;
  }

  const sameControl = (a, b) =>
    JSON.stringify(Object.assign({}, a, { value: 0 })) === JSON.stringify(Object.assign({}, b, { value: 0 }));

  const shownOf = (widget, turnId) =>
    JSON.stringify([String(turnId), widget.title, widget.view, widget.rev]);

  /* The card of a turn: the element that is there already, unless what it shows has changed. */
  function keep(owner, widget, turnId) {
    const kept = owner.hcCards || (owner.hcCards = new Map());
    const shown = shownOf(widget, turnId);
    const id = String(widget.id || "");
    let entry = kept.get(id);
    if (id && entry && entry.shown !== shown && isHeld(entry.node)) {
      Object.assign(entry, { shown: shown, widget: widget, turnId: turnId, late: true });
    } else if (!id || !entry || entry.shown !== shown) {
      entry = { shown: shown, widget: widget, turnId: turnId, node: null };
      entry.node = renderCard(widget, { turnId: turnId });
      entry.node.hcEntry = entry;
      kept.set(id, entry);
    }
    return entry.node;
  }

  /* What the reader sees stays where it is while `change` draws cards. A card is a query container:
     WebKit lays out a new one once without what is in it, and a page that is too short for that
     moment scrolls up. `card` is one that is drawn again, `next()` what is there in its place,
     and `isPast` whether the reader is beyond what changes in it. */
  function keepScroll(change, card, next, isPast = (old) => old.bottom <= 0) {
    let y = window.scrollY;
    const old = card ? card.getBoundingClientRect() : null;
    change();
    // Reading a size does that layout now.
    if (old && isPast(old)) y += next().getBoundingClientRect().height - old.height;
    if (document.documentElement.scrollHeight > y && Math.abs(window.scrollY - y) >= 1) {
      window.scrollTo({ top: y, behavior: "instant" });
    }
  }

  /* Gives the focus and the cursor to the control that takes the place of the focused one. */
  function keepFocus(change) {
    const old = document.activeElement;
    const key = (node) => node.dataset.control || node.dataset.point;
    const card = old && old.dataset && key(old) ? old.closest(".hc-card") : null;
    const cursor = card && old.type === "text" ? [old.selectionStart, old.selectionEnd] : null;
    change();
    if (!card || old.isConnected) return;
    const selector = old.dataset.control ? ".hc-card [data-control]" : ".hc-card [data-point]";
    for (const next of document.querySelectorAll(selector)) {
      const its = next.closest(".hc-card").dataset;
      if (key(next) !== key(old) || next.value !== old.value) continue;
      if (its.widgetId !== card.dataset.widgetId || its.turnId !== card.dataset.turnId) continue;
      next.focus({ preventScroll: true });
      if (cursor) next.setSelectionRange(cursor[0], cursor[1]);
      return;
    }
  }

  /* A control that is dragged or typed in loses that as soon as it leaves the page, if only to be
     put back. So what stays is not touched, here and in `replaceAround`. */
  function fill(container, nodes) {
    const put = () => keepFocus(function () {
      for (const node of Array.from(container.childNodes)) {
        if (nodes.indexOf(node) === -1) node.remove();
      }
      nodes.forEach(function (node, i) {
        if (container.childNodes[i] !== node) container.insertBefore(node, container.childNodes[i] || null);
      });
    });
    if (nodes.some((node) => node.parentNode !== container)) keepScroll(put);
    else put();
    syncChip();
  }

  /* Puts `nodes`, a newer version of an answer, in place of what `body` holds, around the slots
     that both have. */
  function replaceAround(body, nodes) {
    const slotOf = (node) => (node.getAttribute ? node.getAttribute("data-widget-slot") : null);
    const old = Array.from(body.childNodes);
    const stays = new Map();
    let from = 0;
    for (const node of nodes) {
      const name = slotOf(node);
      if (name === null) continue;
      const at = old.findIndex((other, i) => i >= from && slotOf(other) === name);
      if (at === -1) continue;
      stays.set(node, old[at]);
      from = at + 1;
    }
    const staying = new Set(stays.values());
    for (const node of old) if (!staying.has(node)) node.remove();
    let next = body.firstChild;
    for (const node of nodes) {
      if (stays.has(node)) next = stays.get(node).nextSibling;
      else body.insertBefore(node, next);
    }
  }

  function drawAgain(card, superseded) {
    const entry = card.hcEntry;
    entry.superseded = superseded;
    entry.late = isHeld(card);
    if (entry.late) return;
    entry.node = renderCard(entry.widget, { turnId: entry.turnId, superseded: superseded });
    entry.node.hcEntry = entry;
    keepScroll(() => keepFocus(() => card.replaceWith(entry.node)), card, () => entry.node);
    syncChip();
  }

  function redraw(turnId, widgetId) {
    for (const card of document.querySelectorAll(".hc-card[data-widget-id]")) {
      if (!card.hcEntry || card.dataset.widgetId !== widgetId || card.dataset.turnId !== turnId) continue;
      drawAgain(card, card.hcEntry.superseded);
    }
  }

  /* Shows `widget` in the place of the card with the same id in the same turn. */
  function replace(turnId, widget) {
    for (const card of document.querySelectorAll(".hc-card[data-widget-id]")) {
      const entry = card.hcEntry;
      if (!entry || card.dataset.widgetId !== widget.id || card.dataset.turnId !== String(turnId)) continue;
      entry.widget = widget;
      entry.shown = shownOf(widget, turnId);
      drawAgain(card, entry.superseded);
    }
    syncGroups();
  }

  /* Of the cards of a group only the last one can be used. */
  function syncGroups() {
    const last = new Map();
    const cards = Array.from(document.querySelectorAll(".hc-card[data-group]"));
    for (const card of cards) last.set(card.dataset.group, card);
    for (const card of cards) {
      const superseded = last.get(card.dataset.group) !== card;
      if (!card.hcEntry || superseded === Boolean(card.hcEntry.superseded)) continue;
      drawAgain(card, superseded);
    }
  }

  /* ------------------------------------------------------------------------
     Changes that go along with a message
     ------------------------------------------------------------------------ */

  /* Whether a line about a change stands in a text already, also with something written behind it. */
  const standsIn = (text, line) =>
    text.split("\n").some((other) => other.trim() === line || other.startsWith(line + " "));

  let chip = null;
  function syncChip() {
    if (chip) chip.sync();
  }

  /*
   * The chip above a message that says which changes go along with it: those on the newest card that
   * can be used and has some. page: `text()` is the message so far, `wanted()` whether what is written
   * now is a message, and `resized()` is called when the chip comes, goes or takes another height.
   */
  function changesChip(page) {
    const root = el("div", "hc-changes");
    root.hidden = true;
    const label = el("button", "hc-changes-label");
    label.type = "button";
    label.setAttribute("aria-expanded", "false");
    const words = el("span", "");
    label.appendChild(words);
    const remove = el("button", "hc-changes-remove");
    remove.type = "button";
    remove.title = COPY.changesRemove || "";
    remove.setAttribute("aria-label", COPY.changesRemove || "");
    remove.appendChild(icon(CLOSE));
    const list = el("div", "hc-changes-lines");
    for (const part of [label, remove, list]) root.appendChild(part);

    const cards = () =>
      Array.from(document.querySelectorAll(".hc-card")).filter((card) => card.hcUntold).reverse();

    function waiting() {
      const text = page.text();
      for (const card of cards()) {
        const changes = card.hcUntold().filter((change) => !standsIn(text, change.line));
        if (changes.length > 0) return changes;
      }
      return [];
    }

    let shown = "";
    function sync() {
      const lines = page.wanted() ? waiting().map((change) => change.line) : [];
      const now = lines.join("\n");
      if (now === shown) return;
      shown = now;
      words.textContent = lines.length === 1
        ? COPY.changesChipOne || ""
        : (COPY.changesChipMany || "").replace("{n}", String(lines.length));
      list.textContent = now;
      root.hidden = lines.length === 0;
      if (root.hidden) open(false);
      page.resized();
    }

    function open(on) {
      root.classList.toggle("is-open", on);
      label.setAttribute("aria-expanded", String(on));
    }

    /* For the message that is sent now: the lines to put under it. */
    function take() {
      const changes = page.wanted() ? waiting() : [];
      const text = page.text();
      for (const card of cards()) {
        for (const change of card.hcUntold()) if (standsIn(text, change.line)) change.tell();
      }
      for (const change of changes) change.tell();
      return changesText(changes.map((change) => change.line));
    }

    // The message keeps the focus.
    root.addEventListener("mousedown", (ev) => ev.preventDefault());
    label.addEventListener("click", () => open(label.getAttribute("aria-expanded") !== "true"));
    remove.addEventListener("click", function () {
      for (const change of waiting()) change.leave();
      sync();
    });
    chip = { root: root, sync: sync, take: take };
    return chip;
  }

  /* With the state of each input in its attributes, which are all that a document has of it. */
  function copyOf(node) {
    const copy = node.cloneNode(true);
    const inputs = node.querySelectorAll("input");
    copy.querySelectorAll("input").forEach(function (input, i) {
      input.toggleAttribute("checked", inputs[i].checked);
      if (inputs[i].type !== "checkbox") input.setAttribute("value", inputs[i].value);
    });
    const options = node.querySelectorAll("option");
    copy.querySelectorAll("option").forEach((option, i) => option.toggleAttribute("selected", options[i].selected));
    return copy;
  }

  /* A copy for a document. */
  function staticCopy(card) {
    const copy = copyOf(card);
    // Nothing can be chosen there, so all pages are below each other.
    const pages = card.querySelectorAll(".hc-pages");
    copy.querySelectorAll(".hc-pages").forEach((box, i) => box.replaceChildren(...pages[i].hcAll().map(copyOf)));
    copy.querySelectorAll(".hc-hours-row").forEach((row) => { delete row.dataset.chosen; });
    copy.querySelectorAll(".hc-day[aria-label]").forEach(function (day) {
      const plain = el("span", "hc-day");
      plain.appendChild(el("span", "hc-spoken", day.getAttribute("aria-label")));
      day.replaceWith(plain);
    });
    // The document does not come with the scenes, and has no daemon to ask for a picture of the vault.
    // Without them its head is one without a picture.
    copy.querySelectorAll(".hc-cover-light").forEach((light) => light.replaceChildren()); // A copy of a canvas is empty.
    copy.querySelectorAll(".hc-unseen").forEach((other) => other.remove());
    copy.querySelectorAll(".hc-cover-top").forEach(function (top) {
      const isOurs = (img) => img.dataset.scene !== undefined || img.dataset.stored !== undefined;
      const [ours, photos] = [true, false].map((isOne) =>
        Array.from(top.querySelectorAll("img")).filter((img) => isOurs(img) === isOne));
      ours.forEach((img) => img.remove());
      photos.forEach((img) => delete img.dataset.waits);
      top.dataset.picture = photos.length ? "photo" : "none";
      top.querySelectorAll(".hc-way").forEach((track) => delete track.dataset.comes);
    });
    return copy;
  }

  window.HCCards = {
    host: host,
    keep: keep,
    fill: fill,
    replaceAround: replaceAround,
    replace: replace,
    syncGroups: syncGroups,
    setBusy: setBusy,
    answered: answered,
    starting: starting,
    changesChip: changesChip,
    staticCopy: staticCopy,
    openAgain: openAgain,
    render: renderCard,
    read: readCard,
    initialValues: initialValues,
    countTexts: countTexts
  };
})();
