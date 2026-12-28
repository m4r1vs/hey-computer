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
    "--tk-doc",
    "--tk-kw",
    "--tk-op",
    "--tk-str",
    "--tk-fn",
    "--tk-entity",
    "--tk-type",
    "--tk-prop",
    "--tk-num",
    "--tk-meta",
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
  const TOKENS = [
    "comment", "doc", "kw", "op", "str", "fn", "entity", "type", "prop", "num", "meta"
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
    note: "M19 3H4.99C3.89 3 3 3.9 3 5l0.01 14c0 1.1 0.89 2 1.99 2h10l6-6V5C21 3.9 20.1 3 19 3zM8 8h8c0.55 0 1 0.45 1 1v0c0 0.55-0.45 1-1 1H8c-0.55 0-1-0.45-1-1v0C7 8.45 7.45 8 8 8zM11 14H8c-0.55 0-1-0.45-1-1v0c0-0.55 0.45-1 1-1h3c0.55 0 1 0.45 1 1v0C12 13.55 11.55 14 11 14zM14 19.5V15c0-0.55 0.45-1 1-1h4.5L14 19.5z"
  };
  const CHECK_CIRCLE = "M12 2C6.48 2 2 6.48 2 12s4.48 10 10 10s10-4.48 10-10S17.52 2 12 2zM9.29 16.29L5.7 12.7c-0.39-0.39-0.39-1.02 0-1.41c0.39-0.39 1.02-0.39 1.41 0L10 14.17l6.88-6.88c0.39-0.39 1.02-0.39 1.41 0c0.39 0.39 0.39 1.02 0 1.41l-7.59 7.59c-0.38 0.39-1.02 0.39-1.41 0z";
  const UNFOLD = "M12 5.83l2.46 2.46c0.39 0.39 1.02 0.39 1.41 0c0.39-0.39 0.39-1.02 0-1.41L12.7 3.7c-0.39-0.39-1.02-0.39-1.41 0L8.12 6.88c-0.39 0.39-0.39 1.02 0 1.41c0.39 0.39 1.02 0.39 1.41 0L12 5.83zM12 18.17l-2.46-2.46c-0.39-0.39-1.02-0.39-1.41 0c-0.39 0.39-0.39 1.02 0 1.41l3.17 3.18c0.39 0.39 1.02 0.39 1.41 0l3.17-3.17c0.39-0.39 0.39-1.02 0-1.41c-0.39-0.39-1.02-0.39-1.41 0L12 18.17z";
  const HISTORY = "M13.26 3C8.17 2.86 4 6.95 4 12L2.21 12c-0.45 0-0.67 0.54-0.35 0.85l2.79 2.8c0.2 0.2 0.51 0.2 0.71 0l2.79-2.8c0.31-0.31 0.09-0.85-0.36-0.85L6 12c0-3.9 3.18-7.05 7.1-7c3.72 0.05 6.85 3.18 6.9 6.9c0.05 3.91-3.1 7.1-7 7.1c-1.61 0-3.1-0.55-4.28-1.48c-0.4-0.31-0.96-0.28-1.32 0.08c-0.42 0.42-0.39 1.13 0.08 1.49C9 20.29 10.91 21 13 21c5.05 0 9.14-4.17 9-9.26c-0.13-4.69-4.05-8.61-8.74-8.74zM12.75 8c-0.41 0-0.75 0.34-0.75 0.75v3.68c0 0.35 0.19 0.68 0.49 0.86l3.12 1.85c0.36 0.21 0.82 0.09 1.03-0.26c0.21-0.36 0.09-0.82-0.26-1.03l-2.88-1.71v-3.4c0-0.4-0.34-0.74-0.75-0.74z";
  const CHEVRON = "M15.88 9.29L12 13.17L8.12 9.29c-0.39-0.39-1.02-0.39-1.41 0c-0.39 0.39-0.39 1.02 0 1.41l4.59 4.59c0.39 0.39 1.02 0.39 1.41 0l4.59-4.59c0.39-0.39 0.39-1.02 0-1.41c-0.39-0.38-1.03-0.39-1.42 0z";
  const OPEN = "M18 19H6c-0.55 0-1-0.45-1-1V6c0-0.55 0.45-1 1-1h5c0.55 0 1-0.45 1-1s-0.45-1-1-1H5c-1.11 0-2 0.9-2 2v14c0 1.1 0.9 2 2 2h14c1.1 0 2-0.9 2-2v-6c0-0.55-0.45-1-1-1s-1 0.45-1 1v5c0 0.55-0.45 1-1 1zM14 4c0 0.55 0.45 1 1 1h2.59l-9.13 9.13c-0.39 0.39-0.39 1.02 0 1.41c0.39 0.39 1.02 0.39 1.41 0L19 6.41V9c0 0.55 0.45 1 1 1s1-0.45 1-1V4c0-0.55-0.45-1-1-1h-5c-0.55 0-1 0.45-1 1z";
  const CLOSE = "M18.3 5.7a1 1 0 0 0-1.4 0L12 10.6 7.1 5.7a1 1 0 0 0-1.4 1.4l4.9 4.9-4.9 4.9a1 1 0 0 0 1.4 1.4l4.9-4.9 4.9 4.9a1 1 0 0 0 1.4-1.4L13.4 12l4.9-4.9a1 1 0 0 0 0-1.4z";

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

  /* What each element has besides its children, or null if it lacks what it needs. Its children
     are then drawn as if the element were unknown. */
  const READERS = {
    section: (n) => ({ title: optional(n.title) }),
    row: () => ({}),
    grid: () => ({}),
    list: () => ({}),
    item: (n) => isText(n.title) && {
      title: n.title,
      subtitle: optional(n.subtitle),
      meta: optional(n.meta),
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
  const LEAVES = [
    "text", "badge", "code", "diff", "progress", "image", "divider", "count", "button", "toggle",
    "slider", "option", "field"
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
      node.children =
        fields && LEAVES.indexOf(type) !== -1 ? [] : readNodes(value.children, depth + 1, card);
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
    imageUrl: (url) => url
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

  /* `told` is what a message has said about an input, `left` what a person did not want to say, and
     `worked` what the last action of an input that was done has set. */
  function stateFor(turnId, widgetId) {
    const fresh = () => ({ touched: new Map(), open: new Map(), told: new Map(), left: new Map(), worked: new Map() });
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
    if (node.type === "slider") return touched.value >= node.min && touched.value <= node.max;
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
      line = node.label + ": " + (node.type === "slider" ? levelText(node, value) : value);
    }
    return line.replace(/\s+/g, " ").trim();
  }

  const changesText = (lines) =>
    lines.length > 0 ? [COPY.changes || ""].concat(lines).join("\n") : "";

  const levelText = (slider, at) =>
    String(at) + (slider.unit ? (slider.unit === "%" ? "" : " ") + slider.unit : "");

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

    const usable = (action) =>
      canRun(action) && (!superseded || action.type === "url");

    function changed(node, value) {
      values[node.name] = value;
      const base = initialValue(node);
      if (base === value) state.touched.delete(node.name);
      else state.touched.set(node.name, { base: base, value: value, says: saysOf(node) });
      state.left.delete(node.name);
      showCounts();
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
    const filled = (function first(nodes) {
      for (const node of nodes) {
        const found = isRow(node) ? null
          : node.type === "button" ? (node.tone === "accent" && node.action ? node : null)
          : first(node.children);
        if (found) return found;
      }
      return null;
    })(card.children);

    /* What stands at the end of a row, or below its words where it is too long for that. */
    function metaOf(text) {
      const meta = words("span", "hc-item-meta", text);
      const fits = [11, 15, 24].findIndex((most) => text.length <= most);
      meta.dataset.fits = ["always", "phone", "wide", "never"][fits === -1 ? 3 : fits];
      return meta;
    }

    /* What an input held when its card was done with. */
    function valueRow(row, node, text) {
      const head = el("div", "hc-item-head");
      head.appendChild(words("span", "hc-item-title", node.label));
      const value = metaOf(text);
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

    function drawItem(row, node, path, isLit) {
      const ticks = node.name !== null;
      const [from, facts, badges] = factsOf(node, " hc-item-facts");
      if (inRow > 0 && !ticks && !node.url && node.children.length === from) {
        drawPoint(row, node, facts, badges);
        return;
      }
      row.className += isLit ? " hc-item hc-lit" : " hc-item";
      if (node.tone) row.dataset.tone = node.tone;
      const head = el(ticks ? "label" : "div", "hc-item-head");
      const titleId = newId();
      const mark = node.icon ? ICONS[node.icon] : TONE_ICONS[node.tone];
      if (ticks) {
        const box = el("input", "hc-check");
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
      if (node.meta) head.appendChild(metaOf(node.meta));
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

    /* `isAside` for all but the first button of a row. */
    function drawButton(node, isAside) {
      const isLink = Boolean(node.action) && node.action.type === "url";
      const button = isLink ? link("hc-btn", node.action.url) : el("button", "hc-btn");
      button.dataset.control = node.name;
      const isText = node !== filled && (isLink || isAside);
      button.dataset.look = node === filled ? "filled" : isText ? "text" : "tonal";
      if (node.tone === "bad") button.dataset.tone = "bad";
      // Words alone are how a link looks in a card.
      addToneAndIcon(button, isText && isLink ? Object.assign({}, node, { icon: null }) : node);
      button.appendChild(words("span", "hc-btn-label", node.label));
      if (isLink) return button;
      button.type = "button";
      // What it will ask, before it is asked.
      if (node.action && node.action.text) button.title = node.action.text;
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
      // A count says something about the heading, so it stands beside it.
      const count = node.children.findIndex((child) => child.type === "count");
      if (node.title || count !== -1) {
        const title = words("h4", "hc-section-title", node.title || "");
        title.id = newId();
        root.setAttribute("aria-labelledby", title.id);
        const head = el("div", "hc-section-head");
        head.appendChild(title);
        if (count !== -1) head.appendChild(draw(node.children[count], ""));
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
            go(node.children, here, 0, true);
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

    const header = el("header", "hc-card-header");
    const heading = el("div", "hc-card-heading");
    const title = words("h3", "hc-card-title", card.title);
    title.id = newId();
    root.setAttribute("aria-labelledby", title.id);
    heading.appendChild(title);
    if (card.subtitle) heading.appendChild(words("p", "hc-card-sub", card.subtitle));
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
    const hero = Boolean(part) && part.type === "section" && Boolean(part.title) && !card.subtitle &&
      part.children.every((child) => ["text", "row", "button", "badge"].includes(child.type));
    if (hero) root.dataset.look = "hero";
    const first = card.children[0];
    if (card.children.length > 1 && first.type === "image" && first.url && first.aspect !== "wide") {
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
     moment scrolls up. `card` is one that is drawn again, `next()` what is there in its place. */
  function keepScroll(change, card, next) {
    let y = window.scrollY;
    const old = card ? card.getBoundingClientRect() : null;
    change();
    // Reading a size does that layout now.
    if (old && old.bottom <= 0) y += next().getBoundingClientRect().height - old.height;
    if (document.documentElement.scrollHeight > y && Math.abs(window.scrollY - y) >= 1) {
      window.scrollTo({ top: y, behavior: "instant" });
    }
  }

  /* Gives the focus and the cursor to the control that takes the place of the focused one. */
  function keepFocus(change) {
    const old = document.activeElement;
    const card = old && old.dataset && old.dataset.control ? old.closest(".hc-card") : null;
    const cursor = card && old.type === "text" ? [old.selectionStart, old.selectionEnd] : null;
    change();
    if (!card || old.isConnected) return;
    for (const next of document.querySelectorAll(".hc-card [data-control]")) {
      const its = next.closest(".hc-card").dataset;
      if (next.dataset.control !== old.dataset.control || next.value !== old.value) continue;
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

  /* A copy for a document, where the state of an input is only what its attributes say. */
  function staticCopy(card) {
    const copy = card.cloneNode(true);
    const inputs = card.querySelectorAll("input");
    copy.querySelectorAll("input").forEach(function (input, i) {
      input.toggleAttribute("checked", inputs[i].checked);
      if (inputs[i].type !== "checkbox") input.setAttribute("value", inputs[i].value);
    });
    const options = card.querySelectorAll("option");
    copy.querySelectorAll("option").forEach((option, i) => option.toggleAttribute("selected", options[i].selected));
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
    render: renderCard,
    read: readCard,
    initialValues: initialValues,
    countTexts: countTexts
  };
})();
