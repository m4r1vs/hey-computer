/* ==========================================================================
   Hey Computer — Desktop App Controller
   Prose-first layout, 5-step Escape precedence, VIM motions & JumpList,
   hybrid FindController `/` search, on-demand TTS (`s`), Schedules
   overview & inspector, inert-hardened Conversations & Schedules drawer,
   live wallpaper palette sync, Info (`I`) metadata toggle, and streaming.
   ========================================================================== */

(function () {
  "use strict";

  const COPY_FALLBACK = {
    brand: { app: "Hey Computer", ai: "Computer", windowTitleWith: "Hey Computer — {title}" },
    ask: {
      action: "Ask Computer",
      placeholder: "Ask Computer…",
      queuePlaceholder: "Queue follow-up…",
      emptySubtitle: "Ask a question below to start a new conversation."
    },
    sections: {
      conversations: "Conversations",
      activeConversations: "Active Conversations",
      projects: "Projects",
      schedules: "Schedules",
      memory: "Memory",
      coding: "Coding",
      codingSessions: "Coding Sessions"
    },
    schedules: {
      pause: "Pause",
      paused: "Paused",
      resume: "Resume",
      resumed: "Resumed",
      delete: "Delete",
      deleted: "Deleted",
      managedPauseHint: "Managed in config — pause instead of deleting"
    },
    thinking: {
      deep: "Pondering hard…",
      carbon: "Diving deep into this rabbit hole…"
    },
    turn: {
      thinking: "Thinking…",
      streaming: "Streaming…",
      queued: "Queued…",
      resuming: "Resuming…",
      retrying: "Retrying with deep profile…",
      waitingForInput: "Waiting for your input",
      waitingForCoding: "Waiting for coding session…",
      oneStep: "1 step",
      steps: "{n} steps",
      showSteps: "Show steps",
      hideSteps: "Hide steps",
      needsInput: "Needs your input",
      needsInputShort: "Input?",
      question: "Question",
      yes: "Yes",
      no: "No",
      answerHint: "Type your answer…",
      otherAnswerHint: "Or type another answer…",
      sendAnswer: "Send answer",
      copyAnswer: "Copy answer",
      cancelled: "Cancelled",
      failed: "Could not answer",
      failedDetail: "Computer could not complete this request.",
      refused: "Refused commands",
      noOutput: "(no output)"
    },
    empty: {
      conversations: "No conversations yet",
      projects: "No projects found",
      schedules: "No schedules configured",
      codingSessions: "No coding sessions"
    },
    coding: {
      takeover: "Takeover from Computer",
      handback: "Handback to Computer"
    }
  };

  const COPY = (function readSharedCopy() {
    const node = document.getElementById("hc-copy");
    if (node && node.textContent) {
      try {
        const parsed = JSON.parse(node.textContent);
        if (parsed && typeof parsed === "object") {
          return parsed;
        }
      } catch (err) {
        console.error("[hc-app] failed to parse hc-copy", err);
      }
    }
    return COPY_FALLBACK;
  })();

  const HOST_BRIDGE_UNAVAILABLE = "Host bridge is not available";

  const WIDGET_PROVENANCE_FALLBACK = {
    calendar_agenda: ["google-workspace: list_events"],
    transit_board: ["transit: departures"],
    tasks_journal: ["vault: daily_note", "google-workspace: list_tasks"],
    dev_triage: ["linear: list_issues", "gitlab: list_merge_requests"],
    hue_rooms: ["openhue: list_rooms"],
    distill_diff: ["history.db: distill_diff"],
    day_plan: ["day-plan: propose"],
    custom_html: ["mcp-ui: show_widget"],
    show_widget: ["mcp-ui: show_widget"],
    skill_template_draft: ["mcp-ui: propose_widget_template"]
  };

  const VALID_THEMES = ["auto", "light", "dark"];
  const NON_TEXT_INPUT_TYPES = {
    checkbox: true,
    radio: true,
    range: true,
    button: true,
    submit: true,
    reset: true,
    color: true,
    file: true,
    image: true,
    hidden: true
  };
  const MAX_JUMP_LIST = 100;
  const SCROLL_LERP_MS = 90;

  function el(tag, className, text) {
    const node = document.createElement(tag);
    if (className) node.className = className;
    if (text !== undefined && text !== null) node.textContent = String(text);
    return node;
  }

  function escapeHtml(str) {
    return String(str || "")
      .replace(/&/g, "&amp;")
      .replace(/</g, "&lt;")
      .replace(/>/g, "&gt;")
      .replace(/"/g, "&quot;");
  }

  function localTodayJournalPath() {
    const now = new Date();
    const y = String(now.getFullYear());
    const m = String(now.getMonth() + 1).padStart(2, "0");
    const d = String(now.getDate()).padStart(2, "0");
    return "Journal/" + y + "-" + m + "-" + d + ".md";
  }

  function hexToRgbTriplet(hex) {
    const clean = String(hex || "").trim().replace(/^#/, "");
    if (clean.length === 3) {
      const r = parseInt(clean[0] + clean[0], 16);
      const g = parseInt(clean[1] + clean[1], 16);
      const b = parseInt(clean[2] + clean[2], 16);
      if (!Number.isNaN(r) && !Number.isNaN(g) && !Number.isNaN(b)) {
        return r + ", " + g + ", " + b;
      }
    }
    if (clean.length === 6) {
      const r = parseInt(clean.slice(0, 2), 16);
      const g = parseInt(clean.slice(2, 4), 16);
      const b = parseInt(clean.slice(4, 6), 16);
      if (!Number.isNaN(r) && !Number.isNaN(g) && !Number.isNaN(b)) {
        return r + ", " + g + ", " + b;
      }
    }
    return null;
  }

  function renderFallbackMarkdown(md) {
    const lines = String(md || "").split("\n");
    const out = [];
    let inCode = false;
    let codeBuf = [];
    let codeLang = "";

    function inlineFormat(s) {
      return escapeHtml(s)
        .replace(/`([^`]+)`/g, "<code>$1</code>")
        .replace(/\*\*([^*]+)\*\*/g, "<strong>$1</strong>")
        .replace(/\*([^*]+)\*/g, "<em>$1</em>");
    }

    for (let i = 0; i < lines.length; i += 1) {
      const line = lines[i];
      if (line.startsWith("```")) {
        if (!inCode) {
          inCode = true;
          codeLang = line.slice(3).trim();
          codeBuf = [];
        } else {
          const highlighted = codeBuf
            .map(function (l) {
              return '<span class="line">' + escapeHtml(l) + "</span>";
            })
            .join("\n");
          const gutterNums = (codeBuf.length > 0 ? codeBuf : [""])
            .map(function (_l, idx) {
              return "<span>" + (idx + 1) + "</span>";
            })
            .join("");
          out.push(
            '<div class="code-block" data-lang="' +
              escapeHtml(codeLang || "text") +
              '" data-runnable="false"><div class="code-body"><div class="code-gutter" aria-hidden="true">' +
              gutterNums +
              '</div><pre class="shiki-flexoki"><code>' +
              highlighted +
              "</code></pre></div></div>"
          );
          inCode = false;
        }
        continue;
      }
      if (inCode) {
        codeBuf.push(line);
        continue;
      }
      if (!line.trim()) continue;
      if (line.startsWith("### ")) {
        out.push("<h3>" + inlineFormat(line.slice(4)) + "</h3>");
      } else if (line.startsWith("## ")) {
        out.push("<h2>" + inlineFormat(line.slice(3)) + "</h2>");
      } else if (line.startsWith("# ")) {
        out.push("<h1>" + inlineFormat(line.slice(2)) + "</h1>");
      } else if (/^[-*]\s+/.test(line)) {
        out.push("<ul><li>" + inlineFormat(line.replace(/^[-*]\s+/, "")) + "</li></ul>");
      } else {
        out.push("<p>" + inlineFormat(line) + "</p>");
      }
    }
    return '<div class="markdown-content">' + out.join("\n") + "</div>";
  }

  function ensureMarkdownWrapper(html, fallbackMd) {
    const trimmed = String(html || "").trim();
    if (!trimmed && fallbackMd) {
      return renderFallbackMarkdown(fallbackMd);
    }
    if (!trimmed) {
      return '<div class="markdown-content"></div>';
    }
    if (trimmed.indexOf("markdown-content") !== -1) {
      return trimmed;
    }
    return '<div class="markdown-content">' + trimmed + "</div>";
  }

  /* ------------------------------------------------------------------------
     Host Bridge Invocation Helpers
     ------------------------------------------------------------------------ */
  const rawHost = window.heyComputer || null;
  const prevDispatch =
    typeof window.__hcDispatch === "function" ? window.__hcDispatch : null;
  const nativeSendPrompt =
    rawHost && typeof rawHost.sendPrompt === "function"
      ? rawHost.sendPrompt.bind(rawHost)
      : null;

  function hostPost(msg) {
    if (rawHost && typeof rawHost.post === "function") {
      rawHost.post(msg);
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

  function hostCopy(text, label) {
    if (!text) {
      showToast("Nothing to copy yet", "warn");
      return;
    }
    if (rawHost && typeof rawHost.copy === "function") {
      rawHost.copy({ text: text, label: label || "Copied to clipboard" });
      return;
    }
    if (hostPost({ type: "copy", text: text, label: label || "Copied to clipboard" })) {
      return;
    }
    if (navigator.clipboard && navigator.clipboard.writeText) {
      navigator.clipboard.writeText(text).catch(function () {});
    }
    showToast(label || "Copied to clipboard", "ok");
  }

  function hostRunCode(runKey, numericIndex, lang, code) {
    if (rawHost && typeof rawHost.runCode === "function") {
      rawHost.runCode({
        code: code,
        lang: lang,
        codeIndex: numericIndex,
        blockId: String(runKey)
      });
      return;
    }
    if (
      hostPost({
        type: "run_code",
        code: code,
        lang: lang,
        codeIndex: numericIndex,
        blockId: String(runKey)
      })
    ) {
      return;
    }
    window.__hcDispatch({
      type: "code_run_finished",
      blockId: String(runKey),
      codeIndex: numericIndex,
      exitCode: 1,
      durationMs: 0,
      stdout: "",
      stderr: HOST_BRIDGE_UNAVAILABLE
    });
  }

  function hostSaveVault(markdown, mode, title) {
    if (!markdown || !markdown.trim()) {
      showToast("Nothing to save yet", "warn");
      return;
    }
    if (rawHost && typeof rawHost.saveToVault === "function") {
      rawHost.saveToVault({
        markdown: markdown,
        mode: mode || "append",
        title: title || ""
      });
      return;
    }
    if (
      hostPost({
        type: "save_vault",
        markdown: markdown,
        mode: mode || "append",
        title: title || ""
      })
    ) {
      return;
    }
    window.__hcDispatch({
      type: "vault_saved",
      saved: false,
      previewOnly: true,
      path: "<vault>/" + state.todayJournalPath,
      preview: "## " + COPY.brand.app + " · " + (title || "Note") + "\n\n" + markdown
    });
  }

  function hostExportAnswer(payload) {
    if (rawHost && typeof rawHost.exportAnswer === "function") {
      rawHost.exportAnswer(payload);
      return true;
    }
    return hostPost({ type: "export_answer", ...payload });
  }

  function hostOpenExportedPath(path) {
    if (!path) return false;
    if (rawHost && typeof rawHost.openExportedPath === "function") {
      rawHost.openExportedPath(path);
      return true;
    }
    return hostPost({ type: "open_exported_path", path: String(path) });
  }

  function hostCopyExportedContent(path) {
    if (!path) return false;
    if (rawHost && typeof rawHost.copyExportedContent === "function") {
      rawHost.copyExportedContent(path);
      return true;
    }
    return hostPost({ type: "copy_exported_content", path: String(path) });
  }

  function hostSendToRemarkable(payload) {
    if (!payload || !payload.url) return false;
    if (rawHost && typeof rawHost.sendToRemarkable === "function") {
      rawHost.sendToRemarkable(payload);
      return true;
    }
    return hostPost({ type: "send_to_remarkable", ...payload });
  }

  function hostSearchHistory(query) {
    if (rawHost && typeof rawHost.searchHistory === "function") {
      rawHost.searchHistory({ query: query });
      return true;
    }
    return hostPost({ type: "search_history", query: query });
  }

  function hostOpenHistoryTurn(turnId) {
    if (rawHost && typeof rawHost.openHistoryTurn === "function") {
      rawHost.openHistoryTurn({ turnId: turnId });
      return true;
    }
    return hostPost({ type: "open_history_turn", turnId: turnId });
  }

  function hostCancelThread(conversationId) {
    return hostPost({
      type: "cancel_thread",
      conversationId: conversationId
    });
  }

  function hostAnswerQuestion(conversationId, answer) {
    return hostPost({
      type: "answer_question",
      conversationId: conversationId,
      answer: String(answer || "")
    });
  }

  function hostQueuePrompt(payload) {
    return hostPost({ type: "queue_prompt", ...payload });
  }

  function hostSteerPrompt(payload) {
    return hostPost({ type: "steer_prompt", ...payload });
  }

  function hostFindSearch(query) {
    return hostPost({ type: "find_search", query: String(query || "") });
  }

  function hostFindNext() {
    return hostPost({ type: "find_next" });
  }

  function hostFindPrev() {
    return hostPost({ type: "find_prev" });
  }

  function hostFindClose() {
    return hostPost({ type: "find_close" });
  }

  function hostSpeakText(text) {
    return hostPost({ type: "speak_text", text: String(text || "") });
  }

  function hostStopTts() {
    return hostPost({ type: "stop_tts" });
  }

  function hostSyncActiveThread(thread, latestTurnId, title) {
    const includeThread = thread && thread !== lastSyncedThreadRef ? thread : null;
    if (includeThread) {
      lastSyncedThreadRef = includeThread;
    }
    return hostPost({
      type: "sync_active_thread",
      thread: includeThread,
      latestTurnId: latestTurnId !== undefined ? latestTurnId : null,
      title: title || ""
    });
  }

  function hostLoadSchedules() {
    return hostPost({ type: "load_schedules" });
  }

  function hostLoadMemory() {
    if (rawHost && typeof rawHost.loadMemory === "function") {
      rawHost.loadMemory();
      return true;
    }
    return hostPost({ type: "load_memory" });
  }

  function hostSaveMemory(content) {
    if (rawHost && typeof rawHost.saveMemory === "function") {
      rawHost.saveMemory(content);
      return true;
    }
    return hostPost({ type: "save_memory", content: String(content || "") });
  }

  function hostOpenSchedule(target) {
    return hostPost({ type: "open_schedule", target: String(target || "") });
  }

  function hostScheduleAction(action, target) {
    return hostPost({
      type: "schedule_action",
      action: String(action || ""),
      target: String(target || "")
    });
  }

  function hostLoadProjects(includeAll) {
    if (rawHost && typeof rawHost.loadProjects === "function") {
      rawHost.loadProjects({ includeAll: Boolean(includeAll) });
      return true;
    }
    return hostPost({ type: "load_projects", includeAll: Boolean(includeAll) });
  }

  function hostOpenProject(slug) {
    if (rawHost && typeof rawHost.openProject === "function") {
      rawHost.openProject({ slug: String(slug || "") });
      return true;
    }
    return hostPost({ type: "open_project", slug: String(slug || "") });
  }

  function hostSaveProjectMemory(slug, content) {
    if (rawHost && typeof rawHost.saveProjectMemory === "function") {
      rawHost.saveProjectMemory({ slug: String(slug || ""), content: String(content || "") });
      return true;
    }
    return hostPost({
      type: "save_project_memory",
      slug: String(slug || ""),
      content: String(content || "")
    });
  }

  function hostUpdateProjectMeta(opts) {
    if (rawHost && typeof rawHost.updateProjectMeta === "function") {
      rawHost.updateProjectMeta(opts);
      return true;
    }
    return hostPost({ type: "update_project_meta", ...opts });
  }

  function hostOpenObsidianNote(relPath) {
    if (rawHost && typeof rawHost.openObsidianNote === "function") {
      rawHost.openObsidianNote({ relPath: String(relPath || "") });
      return true;
    }
    return hostPost({ type: "open_obsidian_note", relPath: String(relPath || "") });
  }

  function hostPreviewProjectPage(slug, relPath) {
    if (rawHost && typeof rawHost.previewProjectPage === "function") {
      rawHost.previewProjectPage({ slug: String(slug || ""), relPath: String(relPath || "") });
      return true;
    }
    return hostPost({
      type: "preview_project_page",
      slug: String(slug || ""),
      relPath: String(relPath || "")
    });
  }

  function hostSetThreadProject(conversationId, slug) {
    if (rawHost && typeof rawHost.setThreadProject === "function") {
      rawHost.setThreadProject({
        conversationId: conversationId,
        slug: slug === null || slug === undefined ? null : String(slug)
      });
      return true;
    }
    return hostPost({
      type: "set_thread_project",
      conversationId: conversationId,
      slug: slug === null || slug === undefined ? null : String(slug)
    });
  }

  function hostCodingTakeover(id) {
    if (rawHost && typeof rawHost.codingTakeover === "function") {
      rawHost.codingTakeover({ id: String(id || "") });
      return true;
    }
    return hostPost({ type: "coding_takeover", id: String(id || "") });
  }

  function hostCodingHandback(id, prompt) {
    if (rawHost && typeof rawHost.codingHandback === "function") {
      rawHost.codingHandback({
        id: String(id || ""),
        prompt: prompt === undefined ? undefined : String(prompt)
      });
      return true;
    }
    return hostPost({
      type: "coding_handback",
      id: String(id || ""),
      prompt: prompt === undefined ? undefined : String(prompt)
    });
  }

  function hostSaveViewState(force) {
    const viewMode = state.viewMode || "thread";
    const turnId = state.latestTurnId !== undefined ? state.latestTurnId : null;
    const scheduleTarget = state.activeScheduleTarget || null;
    const projectSlug = state.activeProjectSlug || null;
    const scrollY = Math.max(0, Math.round(window.scrollY || 0));
    const key = [
      viewMode,
      turnId === null ? "" : String(turnId),
      scheduleTarget || "",
      projectSlug || "",
      String(scrollY)
    ].join("|");
    if (!force && key === lastSentViewStateKey) {
      return false;
    }
    lastSentViewStateKey = key;
    return hostPost({
      type: "save_view_state",
      viewMode: viewMode,
      turnId: turnId,
      scheduleTarget: scheduleTarget,
      projectSlug: projectSlug,
      scrollY: scrollY
    });
  }

  function hostEditPromptExternal(text) {
    if (rawHost && typeof rawHost.editPromptExternal === "function") {
      rawHost.editPromptExternal({ text: String(text || "") });
      return true;
    }
    return hostPost({ type: "edit_prompt_external", text: String(text || "") });
  }

  function hostCloseWindow() {
    if (bootRestoreComplete) {
      hostSaveViewState(true);
    }
    if (rawHost && typeof rawHost.closeWindow === "function") {
      rawHost.closeWindow();
      return;
    }
    hostPost({ type: "close" });
  }

  /* ------------------------------------------------------------------------
     Boot Data & Palette Normalization
     ------------------------------------------------------------------------ */
  function normalizePalette(rawPalette) {
    if (!rawPalette || typeof rawPalette !== "object") return null;
    const primaryHex = rawPalette.primaryHex || rawPalette.primary_hex || "";
    const secondaryHex = rawPalette.secondaryHex || rawPalette.secondary_hex || "";
    const primaryRgb =
      rawPalette.primaryRgb || rawPalette.primary_rgb || hexToRgbTriplet(primaryHex) || "";
    const secondaryRgb =
      rawPalette.secondaryRgb || rawPalette.secondary_rgb || hexToRgbTriplet(secondaryHex) || "";
    const onPrimaryHex =
      rawPalette.onPrimaryHex || rawPalette.on_primary_hex || "#FFFCF0";
    if (!primaryRgb && !secondaryRgb) return null;
    return {
      primaryHex: primaryHex,
      secondaryHex: secondaryHex,
      primaryRgb: primaryRgb,
      secondaryRgb: secondaryRgb,
      onPrimaryHex: onPrimaryHex
    };
  }

  function normalizeProvenance(turn) {
    const raw =
      turn.toolCalls || turn.tool_calls || turn.tools || turn.provenance || [];
    if (Array.isArray(raw) && raw.length > 0) {
      return raw.map(function (item) {
        if (typeof item === "string") return item;
        if (item && typeof item === "object") {
          const srv = item.server || item.mcp || item.kind || "";
          const tool = item.tool || item.name || item.summary || "";
          return srv && tool ? srv + ": " + tool : (srv || tool || "tool");
        }
        return String(item);
      });
    }
    const crumbs = [];
    const widgets = Array.isArray(turn.widgets) ? turn.widgets : [];
    widgets.forEach(function (w) {
      const mapped = WIDGET_PROVENANCE_FALLBACK[w.kind || w.type] || [];
      mapped.forEach(function (c) {
        if (crumbs.indexOf(c) === -1) crumbs.push(c);
      });
    });
    return crumbs;
  }

  function parsePositiveTurnId(val) {
    if (typeof val === "number" && Number.isFinite(val) && val > 0) {
      return Math.floor(val);
    }
    if (typeof val === "string") {
      const cleaned = val.trim().replace(/^turn-/, "");
      if (/^\d+$/.test(cleaned)) {
        const n = Number(cleaned);
        if (n > 0) return n;
      }
    }
    return null;
  }

  function isMorningBriefHeuristic(turn, threadTitle) {
    if (turn.isMorningBrief || turn.is_morning_brief) return true;
    const origin = String(turn.origin || "").toLowerCase();
    if (origin === "schedule" || origin === "schedule_script") return true;
    if (turn.scheduleId !== undefined && turn.scheduleId !== null) return true;
    const combined =
      String(turn.prompt || turn.request || "") + " " + String(threadTitle || "");
    return /morning[\s-]+(brief|digest)/i.test(combined);
  }

  function hasXmlWrapper(text, tag) {
    const open = "<" + tag + ">";
    const close = "</" + tag + ">";
    const start = text.indexOf(open);
    return start !== -1 && text.indexOf(close, start + open.length) !== -1;
  }

  function isSyntheticSystemPrompt(prompt) {
    if (!prompt) return false;
    const raw = String(prompt);
    const trimmed = raw.trim();
    if (!trimmed) return false;

    // Notification wrappers, distill prompts, collector scripts, routing triage.
    if (
      trimmed.startsWith("<notification_task>") ||
      trimmed.startsWith("<notification_triage>") ||
      hasXmlWrapper(raw, "untrusted_notification") ||
      trimmed.startsWith("You are running `hey-computer distill`") ||
      hasXmlWrapper(raw, "untrusted_history_turns") ||
      hasXmlWrapper(raw, "writable_target_memory") ||
      hasXmlWrapper(raw, "read_only_memory") ||
      hasXmlWrapper(raw, "untrusted_collector_output") ||
      (trimmed.startsWith("Classify the user request below for routing.") &&
        hasXmlWrapper(raw, "untrusted_request"))
    ) {
      return true;
    }

    // `day_plan` & host `widget_action` prompts.
    if (
      trimmed.startsWith("Confirm and activate my Day Plan for **") ||
      trimmed.startsWith(
        "Draft a concise, ready-to-send reply for this open-loop nudge from today's Day Plan."
      ) ||
      (trimmed.startsWith('Mark Google Task "') &&
        (trimmed.endsWith(" as completed.") || trimmed.endsWith(" as incomplete."))) ||
      (trimmed.startsWith("Refresh live transit departures from ") &&
        trimmed.endsWith(" and display an updated transit_board widget.")) ||
      (trimmed.startsWith("Move Linear issue ") &&
        trimmed.endsWith(" to In Review and summarize readiness.")) ||
      trimmed === "Turn off all Hue room lights." ||
      (trimmed.startsWith('Turn the "') &&
        (trimmed.endsWith('" Hue lights on.') || trimmed.endsWith('" Hue lights off.'))) ||
      (trimmed.startsWith('Turn off the "') && trimmed.endsWith('" Hue room lights.')) ||
      (trimmed.startsWith('Set "') &&
        trimmed.includes('" Hue room brightness to ') &&
        trimmed.endsWith("%.")) ||
      (trimmed.startsWith('Set "') &&
        trimmed.includes('" Hue room color temperature to ') &&
        trimmed.endsWith(" mirek.")) ||
      (trimmed.startsWith('Activate the "') &&
        trimmed.endsWith('" Philips Hue lighting scene.'))
    ) {
      return true;
    }

    // Interactive widget buttons & code-runner follow-up prompts.
    return (
      trimmed.startsWith(
        "Propose a schedule adjustment to resolve this calendar conflict: "
      ) ||
      (trimmed.startsWith('Prepare a concise briefing and talking points for "') &&
        trimmed.endsWith(").")) ||
      (trimmed.startsWith('Add a 15-minute transition buffer after "') &&
        trimmed.endsWith(" and check for conflicts.")) ||
      (trimmed.startsWith("Schedule a timed reminder 10 minutes before the ") &&
        trimmed.includes(" departure from ") &&
        trimmed.endsWith(".")) ||
      (trimmed.startsWith("Summarize Linear issue ") &&
        trimmed.endsWith('") including recent comments and acceptance criteria.')) ||
      (trimmed.startsWith('Diagnose the failing GitLab CI job "') &&
        trimmed.includes(") and propose a fix:\n\n```")) ||
      (trimmed.startsWith('Save the "') &&
        trimmed.endsWith('" widget as a reusable skill template.')) ||
      (trimmed.startsWith('A show_widget component ("') &&
        trimmed.includes(
          '") threw an uncaught JavaScript error. Diagnose and regenerate the widget:'
        )) ||
      (trimmed.startsWith("Analyze this command output (exit ") &&
        trimmed.includes(") and suggest next steps:\n\n```"))
    );
  }

  function cleanDisplayPrompt(prompt) {
    let s = String(prompt || "").trim();
    if (s.startsWith("[From phone self-chat via ")) {
      const nl = s.indexOf("\n");
      if (nl !== -1) {
        if (s.slice(0, nl).trimEnd().endsWith("]")) {
          s = s.slice(nl + 1).trim();
        }
      } else if (s.endsWith("]")) {
        return "";
      }
    }
    if (s.endsWith("]")) {
      let idx = s.lastIndexOf("\n\n[Live Day Plan UI selections: ");
      if (idx === -1) idx = s.lastIndexOf("\n[Live Day Plan UI selections: ");
      if (idx !== -1) {
        s = s.slice(0, idx).trimEnd();
      } else if (s.startsWith("[Live Day Plan UI selections: ")) {
        return "";
      }
    }
    return s;
  }

  function shouldHideTurnPrompt(turn) {
    if (!turn) return false;
    if (turn.hidePrompt || turn.hide_prompt) return true;
    const origin = String(turn.origin || "").toLowerCase();
    if (
      origin === "schedule" ||
      origin === "schedule_script" ||
      origin === "distill" ||
      origin === "notification" ||
      (turn.scheduleId !== undefined && turn.scheduleId !== null)
    ) {
      return true;
    }
    if (isSyntheticSystemPrompt(turn.prompt)) {
      return true;
    }
    return cleanDisplayPrompt(turn.prompt).length === 0;
  }

  function normalizeTurn(rawTurn, idx, threadDefaults) {
    const t = rawTurn || {};
    const html =
      t.html || t.renderedHtml || t.rendered_html || t.answerHtml || t.answer_html || "";
    const markdown =
      t.markdown || t.rawMarkdown || t.raw_markdown || t.answer || "";
    const wordCount =
      t.wordCount ||
      t.word_count ||
      (markdown ? markdown.trim().split(/\s+/).filter(Boolean).length : 0);
    const readingTime =
      t.readingTime ||
      t.reading_time ||
      (wordCount > 0 ? Math.max(1, Math.ceil(wordCount / 210)) + " min read" : "");
    const numericTurnId = parsePositiveTurnId(
      t.turnId !== undefined ? t.turnId : (t.turn_id !== undefined ? t.turn_id : t.id)
    );

    const rawStatusNotes = Array.isArray(t.statusNotes || t.status_notes)
      ? (t.statusNotes || t.status_notes)
      : [];
    const statusNotes = rawStatusNotes
      .filter(function (n) {
        return n && typeof n === "object" && typeof n.text === "string";
      })
      .map(function (n) {
        return {
          at_ms: Number(n.at_ms !== undefined ? n.at_ms : (n.atMs || 0)),
          kind: String(n.kind || "status").toLowerCase(),
          text: String(n.text || ""),
          answer:
            n.answer !== undefined && n.answer !== null ? String(n.answer) : null
        };
      });
    const rawPendingQ = t.pendingQuestion || t.pending_question || null;
    const pendingQuestion =
      rawPendingQ && typeof rawPendingQ === "object" && rawPendingQ.question
        ? {
            question: String(rawPendingQ.question),
            kind: String(rawPendingQ.kind || "open").toLowerCase(),
            asked_at_ms: Number(
              rawPendingQ.asked_at_ms !== undefined
                ? rawPendingQ.asked_at_ms
                : (rawPendingQ.askedAtMs || 0)
            )
          }
        : null;
    const rawQueued = Array.isArray(t.queuedMessages || t.queued_messages)
      ? (t.queuedMessages || t.queued_messages)
      : [];
    const queuedMessages = rawQueued
      .filter(function (m) {
        return m && typeof m === "object" && typeof m.text === "string";
      })
      .map(function (m) {
        return {
          at_ms: Number(m.at_ms !== undefined ? m.at_ms : (m.atMs || 0)),
          from: String(m.from || "user"),
          text: String(m.text || "")
        };
      });

    return {
      id:
        t.id !== undefined
          ? String(t.id)
          : (numericTurnId !== null
              ? String(numericTurnId)
              : (threadDefaults.id + "-" + (idx + 1))),
      turnId: numericTurnId,
      conversationId: parsePositiveTurnId(t.conversationId || t.conversation_id),
      prompt:
        t.prompt ||
        t.request ||
        t.question ||
        t.userPrompt ||
        threadDefaults.prompt ||
        "",
      hidePrompt: Boolean(t.hidePrompt || t.hide_prompt),
      badge: t.badge || t.profile || threadDefaults.badge || "default",
      profile: t.profile || "",
      lane: t.lane || threadDefaults.lane || "thread",
      origin: t.origin || "cli",
      status: String(t.status || "completed").toLowerCase(),
      errorMessage: t.errorMessage || t.error_message || null,
      failReason: t.failReason || t.fail_reason || null,
      suppressedToken: t.suppressedToken || t.suppressed_token || null,
      scheduleId: t.scheduleId !== undefined ? t.scheduleId : (t.schedule_id || null),
      scheduleName: t.scheduleName || t.schedule_name || null,
      projectSlug: t.projectSlug || t.project_slug || threadDefaults.projectSlug || null,
      durationMs:
        typeof t.durationMs === "number"
          ? t.durationMs
          : (typeof t.duration_ms === "number" ? t.duration_ms : null),
      denied: Array.isArray(t.denied) ? t.denied : [],
      readingTime: readingTime,
      createdAt:
        t.createdAt ||
        t.created_at ||
        t.timestamp ||
        threadDefaults.createdAt ||
        "Now",
      widgets: Array.isArray(t.widgets) ? t.widgets : [],
      toolCalls: normalizeProvenance(t),
      toolIcons: Array.isArray(t.toolIcons || t.tool_icons)
        ? (t.toolIcons || t.tool_icons)
        : [],
      statusNotes: statusNotes,
      pendingQuestion: pendingQuestion,
      queuedMessages: queuedMessages,
      html: ensureMarkdownWrapper(html, markdown),
      markdown: markdown,
      isMorningBrief: idx === 0 && isMorningBriefHeuristic(t, threadDefaults.title),
      dropCapHint: Boolean(t.dropCapHint || t.drop_cap_hint || threadDefaults.dropCapHint)
    };
  }

  function normalizeThread(rawThread, fallbackDropCap) {
    const th = rawThread && typeof rawThread === "object" ? rawThread : {};
    const id = th.id || "empty";
    const title = th.title || COPY.brand.app;
    const rawTurns = Array.isArray(th.turns) ? th.turns : [];
    let threadProjectSlug = th.projectSlug || th.project_slug || null;
    if (!threadProjectSlug) {
      for (let i = rawTurns.length - 1; i >= 0; i -= 1) {
        const candidate = rawTurns[i] && (rawTurns[i].projectSlug || rawTurns[i].project_slug);
        if (candidate) {
          threadProjectSlug = candidate;
          break;
        }
      }
    }
    const defaults = {
      id: id,
      title: title,
      prompt: th.prompt || "",
      badge: th.badge || th.profile || "default",
      lane: th.lane || "thread",
      createdAt: th.createdAt || th.created_at || "",
      projectSlug: threadProjectSlug,
      dropCapHint: Boolean(th.dropCapHint || th.drop_cap_hint || fallbackDropCap)
    };
    return {
      id: id,
      title: title,
      badge: defaults.badge,
      createdAt: defaults.createdAt,
      projectSlug: threadProjectSlug,
      activeConversationId: parsePositiveTurnId(
        th.activeConversationId || th.active_conversation_id
      ),
      dropCapHint: defaults.dropCapHint,
      turns: rawTurns.map(function (t, idx) {
        return normalizeTurn(t, idx, defaults);
      })
    };
  }

  function normalizeProjectDetail(rawDetail) {
    if (!rawDetail || typeof rawDetail !== "object") return null;
    const summary = rawDetail.summary || {};
    const agent = rawDetail.agent || {};
    const memory = rawDetail.memory || {};
    return {
      summary: summary,
      hubHtml: String(rawDetail.hubHtml || rawDetail.hub_html || ""),
      subpages: Array.isArray(rawDetail.subpages) ? rawDetail.subpages : [],
      agent: agent,
      memory: memory,
      docs: Array.isArray(rawDetail.docs) ? rawDetail.docs : [],
      threads: Array.isArray(rawDetail.threads) ? rawDetail.threads : [],
      codingSessions: Array.isArray(rawDetail.codingSessions || rawDetail.coding_sessions)
        ? (rawDetail.codingSessions || rawDetail.coding_sessions)
        : []
    };
  }

  function normalizeScheduleDetail(rawDetail, fallbackDropCap) {
    if (!rawDetail || typeof rawDetail !== "object") return null;
    const summary = rawDetail.summary || {};
    const title = summary.title || summary.name || "Schedule";
    let latestTurn = null;
    if (rawDetail.latestTurn && typeof rawDetail.latestTurn === "object") {
      latestTurn = normalizeTurn(rawDetail.latestTurn, 0, {
        id: "sched-" + (summary.id || "0"),
        title: title,
        prompt: "",
        badge: summary.profile || "default",
        lane: "background",
        createdAt: summary.lastRunLocal || "",
        dropCapHint: fallbackDropCap
      });
    }
    return {
      summary: summary,
      prompt: String(rawDetail.prompt || ""),
      script: String(rawDetail.script || ""),
      noAgent: Boolean(rawDetail.noAgent),
      suppressToken: rawDetail.suppressToken || null,
      failureDeliver: String(rawDetail.failureDeliver || "notify"),
      maxRuns: rawDetail.maxRuns !== undefined ? rawDetail.maxRuns : null,
      expiresAtLocal: rawDetail.expiresAtLocal || null,
      recentRuns: Array.isArray(rawDetail.recentRuns) ? rawDetail.recentRuns : [],
      latestTurn: latestTurn
    };
  }

  function normalizeBootPayload(rawBoot) {
    const boot = rawBoot && typeof rawBoot === "object" ? rawBoot : {};
    const bootTheme = boot.forceTheme || boot.theme || "auto";
    const dropCap = Boolean(boot.dropCap || boot.drop_cap || boot.dropCapEnabled);
    const thread = normalizeThread(boot.thread, dropCap);

    let latestTurnId = parsePositiveTurnId(boot.latestTurnId || boot.latest_turn_id);
    if (latestTurnId === null && thread.turns.length > 0) {
      for (let i = thread.turns.length - 1; i >= 0; i -= 1) {
        if (thread.turns[i].turnId !== null) {
          latestTurnId = thread.turns[i].turnId;
          break;
        }
      }
    }

    const initialView = boot.initialView || boot.viewMode || "thread";
    const scheduleDetail = normalizeScheduleDetail(boot.scheduleDetail, dropCap);
    const projectDetail = normalizeProjectDetail(boot.projectDetail || boot.project_detail);

    const rawProfiles = Array.isArray(boot.availableProfiles || boot.available_profiles)
      ? (boot.availableProfiles || boot.available_profiles)
      : [];
    const availableProfiles = [];
    rawProfiles.forEach(function (name) {
      const clean = String(name || "").trim();
      if (
        clean &&
        clean !== "auto" &&
        clean !== "default" &&
        clean.indexOf("notify-") !== 0 &&
        availableProfiles.indexOf(clean) === -1
      ) {
        availableProfiles.push(clean);
      }
    });

    const rawThinking =
      boot.profileThinkingLabels || boot.profile_thinking_labels || {};
    const profileThinkingLabels = {};
    if (rawThinking && typeof rawThinking === "object") {
      Object.keys(rawThinking).forEach(function (k) {
        const val = String(rawThinking[k] || "").trim();
        if (k && val) {
          profileThinkingLabels[k] = val;
        }
      });
    }
    if (!profileThinkingLabels.carbon) {
      profileThinkingLabels.carbon = COPY.thinking.carbon;
    }
    if (!profileThinkingLabels.deep) {
      profileThinkingLabels.deep = COPY.thinking.deep;
    }

    return {
      theme: VALID_THEMES.indexOf(bootTheme) !== -1 ? bootTheme : "auto",
      systemDark:
        typeof boot.systemDark === "boolean"
          ? boot.systemDark
          : (typeof boot.system_dark === "boolean" ? boot.system_dark : null),
      palette: normalizePalette(boot.palette),
      dropCap: dropCap,
      focusComposer: Boolean(boot.focusComposer || boot.focus_composer),
      openHistory: Boolean(boot.openHistory || boot.open_history),
      openMemory: Boolean(boot.openMemory || boot.open_memory),
      recallQuery: typeof boot.recallQuery === "string" ? boot.recallQuery : "",
      initialFindQuery: typeof boot.initialFindQuery === "string" ? boot.initialFindQuery : "",
      initialScrollY:
        typeof boot.initialScrollY === "number" &&
        Number.isFinite(boot.initialScrollY) &&
        boot.initialScrollY > 0
          ? Math.round(boot.initialScrollY)
          : 0,
      todayJournalPath: boot.todayJournalPath || localTodayJournalPath(),
      activatedDayPlanDates: Array.isArray(
        boot.activatedDayPlanDates || boot.activated_day_plan_dates
      )
        ? (boot.activatedDayPlanDates || boot.activated_day_plan_dates).slice()
        : [],
      availableProfiles: availableProfiles,
      profileThinkingLabels: profileThinkingLabels,
      remarkableAvailable: Boolean(
        boot.remarkableAvailable || boot.remarkable_available
      ),
      remarkableDir:
        typeof (boot.remarkableDir || boot.remarkable_dir) === "string" &&
        String(boot.remarkableDir || boot.remarkable_dir).trim()
          ? String(boot.remarkableDir || boot.remarkable_dir).trim()
          : "/Reading/Morning Brief",
      selectedProfile: "auto",
      thread: thread,
      latestTurnId: latestTurnId,
      activeThreads: Array.isArray(boot.activeThreads || boot.active_threads)
        ? (boot.activeThreads || boot.active_threads)
        : [],
      history: Array.isArray(boot.history || boot.recentTurns || boot.recent_turns)
        ? (boot.history || boot.recentTurns || boot.recent_turns)
        : [],
      schedules: Array.isArray(boot.schedules) ? boot.schedules : [],
      scheduleDetail: scheduleDetail,
      projects: Array.isArray(boot.projects) ? boot.projects : [],
      projectDetail: projectDetail,
      projectsIncludeAll: false,
      projectMemorySaving: false,
      projectMemoryError: "",
      projectPagePreview: null,
      viewMode: initialView,
      activeScheduleTarget:
        boot.scheduleTarget ||
        (scheduleDetail && scheduleDetail.summary && scheduleDetail.summary.name) ||
        null,
      activeProjectSlug:
        boot.projectSlug ||
        boot.project_slug ||
        (projectDetail && projectDetail.summary && projectDetail.summary.slug) ||
        null,
      speaking: false,
      externalEditing: false,
      findQuery: "",
      findActive: false,
      findCount: null,
      findFound: null,
      drawerTab: "history",
      memory: {
        loaded: false,
        loading: false,
        saving: false,
        error: "",
        targetFile: "",
        targetContent: "",
        savedContent: "",
        targetUsedChars: 0,
        targetMaxChars: 0,
        combinedUsedChars: 0,
        maxChars: 0,
        readOnly: []
      }
    };
  }

  /* ------------------------------------------------------------------------
     Application State & DOM References
     ------------------------------------------------------------------------ */
  function readBootPayload() {
    if (window.__HC_BOOT__ && typeof window.__HC_BOOT__ === "object") {
      return window.__HC_BOOT__;
    }
    const node = document.getElementById("hc-boot-data");
    if (node && node.textContent) {
      try {
        window.__HC_BOOT__ = JSON.parse(node.textContent);
        return window.__HC_BOOT__;
      } catch (err) {
        console.error("[hc-viewer] failed to parse hc-boot-data", err);
      }
    }
    return {};
  }

  const state = normalizeBootPayload(readBootPayload());
  window.__HC_ACTIVATED_DAY_PLAN_DATES__ = state.activatedDayPlanDates.slice();
  let dropCapEnabled = state.dropCap;
  let showTurnInfo = false;

  const DEFAULT_COMPOSER_PLACEHOLDER = COPY.ask.placeholder;

  function isTurnActiveStatus(status) {
    const st = String(status || "").toLowerCase();
    return (
      st === "running" ||
      st === "waiting_coding" ||
      st === "queued" ||
      st === "needs_attention"
    );
  }

  function resolveActiveConversationId() {
    if (activeStreamRef) {
      if (activeStreamRef.conversationId) return activeStreamRef.conversationId;
      if (activeStreamRef.turn) {
        if (activeStreamRef.turn.conversationId) return activeStreamRef.turn.conversationId;
        if (activeStreamRef.turn.turnId) return activeStreamRef.turn.turnId;
      }
    }
    if (state.thread) {
      if (state.thread.activeConversationId) return state.thread.activeConversationId;
      if (Array.isArray(state.thread.turns) && state.thread.turns.length > 0) {
        const first = state.thread.turns[0];
        if (first.conversationId) return first.conversationId;
        if (first.turnId) return first.turnId;
      }
    }
    return state.latestTurnId || null;
  }

  function hasActivePendingQuestion() {
    return Boolean(
      activeStreamRef &&
      activeStreamRef.turn &&
      activeStreamRef.turn.pendingQuestion &&
      activeStreamRef.turn.pendingQuestion.question
    );
  }

  function getComposerPlaceholder() {
    if (activeStreamRef) {
      if (hasActivePendingQuestion()) {
        return COPY.turn.answerHint;
      }
      return COPY.ask.queuePlaceholder;
    }
    return DEFAULT_COMPOSER_PLACEHOLDER;
  }

  function syncComposerPlaceholder() {
    if (!dom.composerInput) return;
    if (!dom.composerInput.value.trim()) {
      dom.composerInput.placeholder = getComposerPlaceholder();
    }
  }

  function thinkingLabelForProfile(profile) {
    const raw = String(profile || "").trim();
    const lower = raw.toLowerCase();
    const labels = state.profileThinkingLabels || {};
    if (raw && typeof labels[raw] === "string" && labels[raw].trim()) {
      return labels[raw];
    }
    if (lower && typeof labels[lower] === "string" && labels[lower].trim()) {
      return labels[lower];
    }
    if (lower === "carbon") {
      return COPY.thinking.carbon;
    }
    if (lower === "deep") {
      return COPY.thinking.deep;
    }
    return COPY.turn.thinking;
  }

  function formatProfileLabel(profile) {
    const p = String(profile || "auto").trim();
    if (!p || p.toLowerCase() === "auto" || p.toLowerCase() === "default") {
      return "Auto";
    }
    return p.charAt(0).toUpperCase() + p.slice(1);
  }

  function updateActivatedDayPlanDates(dates) {
    if (Array.isArray(dates)) {
      const merged = new Set(state.activatedDayPlanDates);
      dates.forEach(function (d) {
        if (typeof d === "string" && d.trim()) merged.add(d.trim());
      });
      state.activatedDayPlanDates = Array.from(merged);
      window.__HC_ACTIVATED_DAY_PLAN_DATES__ = state.activatedDayPlanDates.slice();
    }
    if (window.HCWidgets && typeof window.HCWidgets.syncDayPlanStates === "function") {
      window.HCWidgets.syncDayPlanStates(state.activatedDayPlanDates);
    }
  }

  window.HCViewer = {
    focusComposer: function (placeholderHint) {
      if (!dom.composerInput) return;
      if (typeof placeholderHint === "string" && placeholderHint.trim()) {
        dom.composerInput.placeholder = placeholderHint;
      }
      dom.composerInput.focus();
    }
  };

  if (window.HCCards) {
    window.HCCards.host.prompt = (text) => window.sendPrompt(text);
    // Goes behind a draft, never in its place.
    window.HCCards.host.compose = function (text, hint) {
      const input = dom.composerInput;
      if (!input) return;
      if (text && !input.value.includes(text)) {
        input.setSelectionRange(input.value.length, input.value.length);
        insertTextAtCursor(input, (input.value.trim() ? "\n\n" : "") + text);
      }
      window.HCViewer.focusComposer(hint);
    };
    window.HCCards.host.send = function (press) {
      const turnId = parsePositiveTurnId(press.turnId);
      const payload = Object.assign({}, press, { turnId: turnId });
      if (turnId !== null && hostPost({ type: "card_action", payload: payload })) return true;
      showToast(HOST_BRIDGE_UNAVAILABLE, "warn");
      return false;
    };
  }

  function handleCardAction(ev) {
    window.HCCards.answered(ev);
    showChangedCards(ev.widgets);
    if (ev.message) showToast(ev.message, ev.outcome === "done" ? "ok" : "warn");
  }

  function showChangedCards(widgets) {
    (widgets || []).forEach(function (changed) {
      const turns = (state.thread && state.thread.turns) || [];
      turns.concat(activeStreamRef ? [activeStreamRef.turn] : []).forEach(function (turn) {
        if (parsePositiveTurnId(turn.turnId || turn.id) !== changed.turn_id) return;
        turn.widgets = (turn.widgets || []).map((w) => (w.id === changed.widget.id ? changed.widget : w));
      });
      window.HCCards.replace(changed.turn_id, changed.widget);
    });
  }

  const codeBlocksById = new Map();
  let lastRunCodeBlock = null;
  let activeStreamRef = null;
  let lastGKeyTime = 0;

  // VIM smooth-lerp scroll animation state
  let scrollAnimRaf = null;
  let scrollAnimTarget = null;
  let scrollAnimStartY = 0;
  let scrollAnimStartT = 0;
  let scrollAnimMaxY = null;

  // 100-entry JumpList (`Ctrl-o` / `Ctrl-i`)
  let jumpList = [];
  let jumpIndex = 0;
  let pendingRestoreScrollY = null;
  let bootRestoreComplete = false;
  let userScrolledSinceBoot = false;
  let viewStateSaveTimer = null;
  let lastSentViewStateKey = "";
  let lastSyncedThreadRef = state.thread;

  function scheduleSaveViewState(immediate) {
    if (!bootRestoreComplete) return;
    if (immediate) {
      if (viewStateSaveTimer !== null) {
        clearTimeout(viewStateSaveTimer);
        viewStateSaveTimer = null;
      }
      hostSaveViewState(true);
      return;
    }
    if (viewStateSaveTimer !== null) {
      clearTimeout(viewStateSaveTimer);
    }
    viewStateSaveTimer = setTimeout(function () {
      viewStateSaveTimer = null;
      hostSaveViewState(false);
    }, 600);
  }

  // Find bar origin scroll Y (for recording jump point on committed Enter jump)
  let findOriginScrollY = null;

  // Drawer keyboard list selection state
  let drawerSelectedIdx = -1;
  let drawerItemNodes = [];
  let selectedDrawerNode = null;

  const dom = {};

  function collectThreadMarkdown() {
    if (
      state.viewMode === "schedule_inspector" &&
      state.scheduleDetail &&
      state.scheduleDetail.latestTurn
    ) {
      const lt = state.scheduleDetail.latestTurn;
      if (lt.markdown && lt.markdown.trim()) return lt.markdown.trim();
    }
    const th = state.thread;
    if (!th || !Array.isArray(th.turns) || th.turns.length === 0) return "";
    const parts = [];
    th.turns.forEach(function (t) {
      if (t.markdown && t.markdown.trim()) {
        parts.push(t.markdown.trim());
      } else {
        const tmp = document.createElement("div");
        tmp.innerHTML = t.html || "";
        if (tmp.textContent && tmp.textContent.trim()) {
          parts.push(tmp.textContent.trim());
        }
      }
    });
    return parts.join("\n\n---\n\n");
  }

  function getSelectedText() {
    const sel = window.getSelection ? window.getSelection() : null;
    return sel ? String(sel.toString() || "").trim() : "";
  }

  function getNativeCopySelection() {
    const active = document.activeElement;
    if (
      active &&
      (active.tagName === "TEXTAREA" ||
        (active.tagName === "INPUT" && !NON_TEXT_INPUT_TYPES[String(active.type || "text").toLowerCase()])) &&
      typeof active.selectionStart === "number" &&
      typeof active.selectionEnd === "number" &&
      active.selectionEnd > active.selectionStart
    ) {
      return String(active.value || "").slice(active.selectionStart, active.selectionEnd);
    }
    const sel = window.getSelection ? window.getSelection() : null;
    return sel ? String(sel.toString() || "") : "";
  }

  // Intercept native Ctrl+C / context-menu copies and hand them to the host's
  // persistent clipboard program (`wl-copy`) so closing the viewer on Wayland
  // does not drop clipboard ownership.
  document.addEventListener("copy", function (ev) {
    const selected = getNativeCopySelection();
    if (!selected) return;
    if (hostPost({ type: "copy", text: selected, silent: true })) {
      ev.preventDefault();
    }
  });

  function formatThreadRef(convId, turnId) {
    const cid = parsePositiveTurnId(convId);
    const tid = parsePositiveTurnId(turnId);
    if (cid !== null && tid !== null && cid !== tid) {
      return "#" + cid + " (turn #" + tid + ")";
    }
    if (cid !== null) return "#" + cid;
    if (tid !== null) return "#" + tid;
    return "";
  }

  function resolveCurrentThreadIds() {
    if (state.viewMode !== "thread") {
      return { conversationId: null, turnId: null };
    }
    const turns =
      state.thread && Array.isArray(state.thread.turns) ? state.thread.turns : [];
    const lastTurn = turns.length > 0 ? turns[turns.length - 1] : null;
    const turnId = parsePositiveTurnId(
      (activeStreamRef && activeStreamRef.turn && (activeStreamRef.turn.turnId || activeStreamRef.turn.id)) ||
        (lastTurn && (lastTurn.turnId || lastTurn.id)) ||
        state.latestTurnId
    );
    const conversationId = parsePositiveTurnId(
      (state.thread && state.thread.activeConversationId) ||
        (activeStreamRef && (activeStreamRef.conversationId || (activeStreamRef.turn && activeStreamRef.turn.conversationId))) ||
        (lastTurn && lastTurn.conversationId) ||
        (turns[0] && (turns[0].conversationId || turns[0].turnId || turns[0].id)) ||
        turnId
    );
    return { conversationId: conversationId, turnId: turnId };
  }

  function syncTopbarThreadId() {
    if (!dom.topbarThreadId) return;
    const ids = resolveCurrentThreadIds();
    const ref = formatThreadRef(ids.conversationId, ids.turnId);
    if (!ref) {
      dom.topbarThreadId.hidden = true;
      dom.topbarThreadId.textContent = "";
      return;
    }
    const label = ids.conversationId !== null ? "#" + ids.conversationId : "#" + ids.turnId;
    dom.topbarThreadId.hidden = false;
    dom.topbarThreadId.textContent = label;
    dom.topbarThreadId.title = ref + " — Click or press # to copy ID";
  }

  function copyActiveThreadId() {
    const ids = resolveCurrentThreadIds();
    const ref = formatThreadRef(ids.conversationId, ids.turnId);
    if (!ref) {
      showToast("No thread ID available", "info");
      return;
    }
    hostCopy(ref, "Copied " + ref);
  }

  function copySelectionOrMarkdown(forceFull) {
    const selected = forceFull ? "" : getSelectedText();
    if (selected) {
      hostCopy(selected, "Copied selection");
      return;
    }
    hostCopy(collectThreadMarkdown(), "Copied full Markdown answer");
  }

  function collectSpeechText() {
    const selected = getSelectedText();
    if (selected) return selected;

    if (activeStreamRef && activeStreamRef.rawBuffer && activeStreamRef.rawBuffer.trim()) {
      return activeStreamRef.rawBuffer.trim();
    }

    if (state.viewMode === "schedule_inspector" && state.scheduleDetail) {
      const lt = state.scheduleDetail.latestTurn;
      if (lt) {
        if (lt.markdown && lt.markdown.trim()) return lt.markdown.trim();
        const card = dom.readingColumn && dom.readingColumn.querySelector(".turn-card .turn-widgets");
        if (card && card.innerText && card.innerText.trim()) {
          return card.innerText.trim();
        }
      }
      const insp = dom.readingColumn && dom.readingColumn.querySelector(".inspector-card");
      if (insp && insp.innerText && insp.innerText.trim()) {
        return insp.innerText.trim();
      }
      return "";
    }

    if (state.viewMode === "schedules_overview") {
      if (state.schedules.length === 0) return COPY.empty.schedules + ".";
      return state.schedules
        .map(function (s) {
          return (s.title || s.name) + ": " + (s.status || "active") + ", " + (s.humanSchedule || s.scheduleSpec || "");
        })
        .join(". ");
    }

    if (state.viewMode === "project_detail" && state.projectDetail) {
      const hubBody = dom.readingColumn && dom.readingColumn.querySelector(".project-hub-body");
      if (hubBody && hubBody.innerText && hubBody.innerText.trim()) {
        return hubBody.innerText.trim();
      }
      const s = state.projectDetail.summary || {};
      return (s.title || s.slug || "Project") + " (" + (s.status || "active") + ").";
    }

    if (state.viewMode === "projects_overview") {
      const list = filterProjectsList(state.projects, state.projectsIncludeAll, "");
      if (list.length === 0) return COPY.empty.projects + ".";
      return list
        .map(function (item) {
          const s = unwrapProjectSummary(item);
          return (s.title || s.slug) + ": " + (s.status || "active");
        })
        .join(". ");
    }

    const turns = (state.thread && Array.isArray(state.thread.turns)) ? state.thread.turns : [];
    if (turns.length === 0) return "";

    // Pick the currently visible turn card in viewport when a thread has multiple turns.
    let chosenTurn = turns[turns.length - 1];
    let chosenEl = null;
    if (dom.readingColumn) {
      const cards = Array.prototype.slice.call(dom.readingColumn.querySelectorAll(".turn-card"));
      let bestOverlap = -1;
      const viewTop = 56;
      const viewBottom = window.innerHeight - 80;
      cards.forEach(function (card, idx) {
        const rect = card.getBoundingClientRect();
        const overlap = Math.max(0, Math.min(rect.bottom, viewBottom) - Math.max(rect.top, viewTop));
        if (overlap > bestOverlap && idx < turns.length) {
          bestOverlap = overlap;
          chosenTurn = turns[idx];
          chosenEl = card;
        }
      });
    }

    if (chosenTurn && chosenTurn.markdown && chosenTurn.markdown.trim()) {
      return chosenTurn.markdown.trim();
    }
    if (chosenEl) {
      const widgetsNode = chosenEl.querySelector(".turn-widgets");
      if (widgetsNode && widgetsNode.innerText && widgetsNode.innerText.trim()) {
        return widgetsNode.innerText.trim();
      }
      const bodyNode = chosenEl.querySelector(".turn-body");
      if (bodyNode && bodyNode.innerText && bodyNode.innerText.trim()) {
        return bodyNode.innerText.trim();
      }
    }
    return collectThreadMarkdown();
  }

  function setSpeakingState(speaking) {
    state.speaking = Boolean(speaking);
    if (!dom.speakBtn) return;
    dom.speakBtn.classList.toggle("is-speaking", state.speaking);
    dom.speakBtn.innerHTML = "";
    if (state.speaking) {
      dom.speakBtn.appendChild(el("span", "speak-dot"));
      dom.speakBtn.appendChild(el("span", "", "Stop"));
      dom.speakBtn.appendChild(el("span", "kbd-hint", "s"));
      dom.speakBtn.title = "Stop reading aloud (s)";
    } else {
      dom.speakBtn.appendChild(el("span", "", "Speak"));
      dom.speakBtn.appendChild(el("span", "kbd-hint", "s"));
      dom.speakBtn.title = "Read selection or current turn aloud (s)";
    }
  }

  function toggleSpeakCurrent() {
    if (state.speaking) {
      setSpeakingState(false);
      hostStopTts();
      return;
    }
    const text = collectSpeechText();
    if (!text) {
      showToast("Nothing to read aloud", "warn");
      return;
    }
    setSpeakingState(true);
    if (!hostSpeakText(text)) {
      setSpeakingState(false);
      showToast(HOST_BRIDGE_UNAVAILABLE, "warn");
    }
  }

  function stopTtsIfSpeaking() {
    if (state.speaking) {
      setSpeakingState(false);
      hostStopTts();
    }
  }

  function syncComposerState() {
    const isRunning = Boolean(activeStreamRef);
    if (window.HCCards) window.HCCards.setBusy(isRunning);
    if (dom.changesChip) dom.changesChip.sync();
    const awaitingReply = hasActivePendingQuestion();
    if (dom.steerBtn) {
      dom.steerBtn.hidden = !isRunning || awaitingReply;
    }
    if (dom.composerCard) {
      dom.composerCard.classList.toggle("is-thread-active", isRunning);
      dom.composerCard.classList.toggle("is-awaiting-reply", awaitingReply);
    }
    syncComposerPlaceholder();
  }

  function insertTextAtCursor(inputEl, text) {
    if (!inputEl || inputEl.readOnly || inputEl.disabled) return;
    const val = String(inputEl.value || "");
    const start = typeof inputEl.selectionStart === "number" ? inputEl.selectionStart : val.length;
    const end = typeof inputEl.selectionEnd === "number" ? inputEl.selectionEnd : start;
    if (typeof inputEl.setRangeText === "function") {
      inputEl.setRangeText(text, start, end, "end");
    } else {
      inputEl.value = val.slice(0, start) + text + val.slice(end);
      const nextPos = start + text.length;
      if (typeof inputEl.setSelectionRange === "function") {
        inputEl.setSelectionRange(nextPos, nextPos);
      }
    }
    inputEl.dispatchEvent(new Event("input", { bubbles: true }));
  }

  function deleteWordBackward(inputEl) {
    if (!inputEl || inputEl.readOnly || inputEl.disabled) return;
    if (typeof inputEl.value !== "string" || typeof inputEl.selectionStart !== "number") return;
    const start = inputEl.selectionStart;
    const end = typeof inputEl.selectionEnd === "number" ? inputEl.selectionEnd : start;
    if (start !== end) {
      if (typeof inputEl.setRangeText === "function") {
        inputEl.setRangeText("", start, end, "end");
      } else {
        inputEl.value = inputEl.value.slice(0, start) + inputEl.value.slice(end);
        inputEl.setSelectionRange(start, start);
      }
      inputEl.dispatchEvent(new Event("input", { bubbles: true }));
      return;
    }
    if (start === 0) return;

    const before = inputEl.value.slice(0, start);
    let idx = start;
    let skippedSpaces = false;
    while (idx > 0 && (before[idx - 1] === " " || before[idx - 1] === "\t")) {
      idx -= 1;
      skippedSpaces = true;
    }

    if (idx > 0 && before[idx - 1] === "\n") {
      if (!skippedSpaces) {
        idx -= 1;
        if (idx > 0 && before[idx - 1] === "\r") {
          idx -= 1;
        }
      }
    } else if (idx > 0) {
      const isWordChar = function (ch) {
        return /[\p{L}\p{N}_]/u.test(ch);
      };
      if (isWordChar(before[idx - 1])) {
        while (idx > 0 && isWordChar(before[idx - 1])) {
          idx -= 1;
        }
      } else {
        while (idx > 0 && !/\s/.test(before[idx - 1]) && !isWordChar(before[idx - 1])) {
          idx -= 1;
        }
      }
    }

    if (idx < start) {
      if (typeof inputEl.setRangeText === "function") {
        inputEl.setRangeText("", idx, start, "end");
      } else {
        inputEl.value = inputEl.value.slice(0, idx) + inputEl.value.slice(start);
        inputEl.setSelectionRange(idx, idx);
      }
      inputEl.dispatchEvent(new Event("input", { bubbles: true }));
    }
  }

  function syncComposerBusy() {
    syncComposerState();
  }

  /* ------------------------------------------------------------------------
     VIM Scrolling & 100-Entry Jump List (`Ctrl-o` / `Ctrl-i`)
     ------------------------------------------------------------------------ */
  function cancelScrollAnim() {
    if (scrollAnimRaf !== null) {
      cancelAnimationFrame(scrollAnimRaf);
      scrollAnimRaf = null;
    }
    scrollAnimTarget = null;
    scrollAnimMaxY = null;
  }

  function maxScrollY() {
    return Math.max(0, document.documentElement.scrollHeight - window.innerHeight);
  }

  /* What is left of the window between the top bar and the composer, which lie over the page. */
  const ROOM_AROUND_TURN = 24;
  function freeArea() {
    const bar = document.querySelector(".topbar");
    const dock = dom.composerDock && dom.composerDock.getBoundingClientRect();
    return {
      top: (bar ? bar.getBoundingClientRect().bottom : 0) + ROOM_AROUND_TURN,
      bottom: (dock && dock.height > 0 ? dock.top : window.innerHeight) - ROOM_AROUND_TURN
    };
  }

  /* All of a turn, or its beginning if there is not enough room: an answer is read from there. */
  function showTurn(refs) {
    const area = freeArea();
    const turn = refs.article.getBoundingClientRect();
    let by = turn.bottom - area.bottom;
    if (turn.height > area.bottom - area.top) {
      // Behind a long prompt the answer would still be out of sight.
      const answer = refs.body.getBoundingClientRect().top;
      const promptIsLong = answer - turn.top > (area.bottom - area.top) / 2;
      by = (promptIsLong ? answer : turn.top) - area.top;
    }
    cancelScrollAnim();
    window.scrollTo({ top: Math.max(0, window.scrollY + by), behavior: "instant" });
  }

  /* Keeps a turn that grows in view, for as long as its end is. Someone who has scrolled up, or who
     reads the beginning of a long answer, does not see the end. */
  let followed = null;
  function followTurn(refs) {
    if (followed && followed.observer) followed.observer.disconnect();
    followed = { refs: refs, height: refs.article.getBoundingClientRect().height, observer: null };
    if (typeof ResizeObserver !== "function") return;
    const observer = new ResizeObserver(function () {
      if (activeStreamRef && activeStreamRef.refs === refs) keepTurnInView(refs);
      else observer.disconnect();
    });
    followed.observer = observer;
    observer.observe(refs.article);
  }

  function keepTurnInView(refs) {
    if (!followed || followed.refs !== refs) return;
    const turn = refs.article.getBoundingClientRect();
    const endWas = turn.top + followed.height;
    const hasGrown = turn.height > followed.height;
    followed.height = turn.height;
    if (hasGrown && endWas <= freeArea().bottom + ROOM_AROUND_TURN) showTurn(refs);
  }

  function vimScrollBy(delta, isRepeat) {
    const curY = window.scrollY;
    const maxY = scrollAnimMaxY !== null ? scrollAnimMaxY : maxScrollY();
    scrollAnimMaxY = maxY;
    const base = scrollAnimTarget !== null ? scrollAnimTarget : curY;
    let target = base + delta;
    if (isRepeat) {
      // Bound lookahead while key is held so scrolling stays smooth at display
      // refresh rate instead of snapping at 30 Hz key-repeat, yet stops crisply.
      const cap = Math.abs(delta) * 2.5;
      if (delta > 0) {
        target = Math.min(target, curY + cap);
      } else {
        target = Math.max(target, curY - cap);
      }
    }
    target = Math.max(0, Math.min(maxY, target));
    scrollAnimStartY = curY;
    scrollAnimTarget = target;
    scrollAnimStartT = performance.now();

    if (scrollAnimRaf === null) {
      const step = function (now) {
        if (scrollAnimTarget === null) {
          scrollAnimRaf = null;
          scrollAnimMaxY = null;
          return;
        }
        const t = Math.min(1, (now - scrollAnimStartT) / SCROLL_LERP_MS);
        const eased = 1 - Math.pow(1 - t, 3);
        const nextY = scrollAnimStartY + (scrollAnimTarget - scrollAnimStartY) * eased;
        window.scrollTo({ top: nextY, behavior: "instant" });
        if (t < 1) {
          scrollAnimRaf = requestAnimationFrame(step);
        } else {
          window.scrollTo({ top: scrollAnimTarget, behavior: "instant" });
          scrollAnimRaf = null;
          scrollAnimTarget = null;
          scrollAnimMaxY = null;
        }
      };
      scrollAnimRaf = requestAnimationFrame(step);
    }
  }

  function halfPageDelta() {
    return Math.max(180, Math.round((window.innerHeight - 110) * 0.5));
  }

  function captureJumpEntry(overrideScrollY) {
    return {
      viewMode: state.viewMode || "thread",
      scheduleTarget: state.activeScheduleTarget || null,
      projectSlug: state.activeProjectSlug || null,
      thread: state.thread,
      latestTurnId: state.latestTurnId,
      scrollY:
        typeof overrideScrollY === "number"
          ? Math.max(0, Math.round(overrideScrollY))
          : Math.max(0, Math.round(window.scrollY))
    };
  }

  function sameJumpLocation(a, b) {
    if (!a || !b) return false;
    const aThreadId = a.thread ? a.thread.id : "";
    const bThreadId = b.thread ? b.thread.id : "";
    return (
      a.viewMode === b.viewMode &&
      a.scheduleTarget === b.scheduleTarget &&
      a.projectSlug === b.projectSlug &&
      aThreadId === bThreadId &&
      Math.abs(a.scrollY - b.scrollY) < 24
    );
  }

  function pushJumpPoint(overrideScrollY) {
    const entry = captureJumpEntry(overrideScrollY);
    if (jumpIndex < jumpList.length) {
      jumpList = jumpList.slice(0, jumpIndex);
    }
    if (jumpList.length > 0 && sameJumpLocation(jumpList[jumpList.length - 1], entry)) {
      jumpIndex = jumpList.length;
      return;
    }
    jumpList.push(entry);
    if (jumpList.length > MAX_JUMP_LIST) {
      jumpList.shift();
    }
    jumpIndex = jumpList.length;
  }

  function restoreJumpEntry(entry) {
    if (!entry) return;
    cancelScrollAnim();
    stopTtsIfSpeaking();

    state.viewMode = entry.viewMode || "thread";
    state.activeScheduleTarget = entry.scheduleTarget || null;
    state.activeProjectSlug = entry.projectSlug || null;
    if (entry.thread) {
      state.thread = entry.thread;
    }
    state.latestTurnId = entry.latestTurnId !== undefined ? entry.latestTurnId : null;
    syncSchedulesBtnActive();
    syncProjectsBtnActive();

    if (state.viewMode === "projects_overview") {
      renderProjectsOverview(true);
      window.scrollTo({ top: entry.scrollY, behavior: "instant" });
      hostSyncActiveThread(state.thread, state.latestTurnId, "Projects");
      return;
    }

    if (state.viewMode === "project_detail" && state.activeProjectSlug) {
      const currentSlug =
        state.projectDetail && state.projectDetail.summary && state.projectDetail.summary.slug;
      if (state.projectDetail && currentSlug === state.activeProjectSlug) {
        renderProjectDetail(state.projectDetail, true);
        window.scrollTo({ top: entry.scrollY, behavior: "instant" });
        hostSyncActiveThread(
          state.thread,
          state.latestTurnId,
          state.projectDetail.summary.title || state.activeProjectSlug
        );
      } else {
        pendingRestoreScrollY = entry.scrollY;
        hostOpenProject(state.activeProjectSlug);
      }
      return;
    }

    if (state.viewMode === "schedules_overview") {
      renderSchedulesOverview(true);
      window.scrollTo({ top: entry.scrollY, behavior: "instant" });
      hostSyncActiveThread(state.thread, state.latestTurnId, COPY.sections.schedules);
      return;
    }

    if (state.viewMode === "schedule_inspector" && state.activeScheduleTarget) {
      const currentName =
        state.scheduleDetail && state.scheduleDetail.summary && state.scheduleDetail.summary.name;
      if (
        state.scheduleDetail &&
        (currentName === state.activeScheduleTarget ||
          String(state.scheduleDetail.summary.id) === String(state.activeScheduleTarget))
      ) {
        renderScheduleInspector(state.scheduleDetail, true);
        window.scrollTo({ top: entry.scrollY, behavior: "instant" });
        hostSyncActiveThread(
          state.thread,
          state.latestTurnId,
          state.scheduleDetail.summary.title || state.activeScheduleTarget
        );
      } else {
        pendingRestoreScrollY = entry.scrollY;
        hostOpenSchedule(state.activeScheduleTarget);
      }
      return;
    }

    renderActiveThread(null, { preserveScroll: true });
    window.scrollTo({ top: entry.scrollY, behavior: "instant" });
    hostSyncActiveThread(
      state.thread,
      state.latestTurnId,
      (state.thread && state.thread.title) || COPY.brand.app
    );
  }

  function jumpListBack() {
    if (jumpList.length === 0 || jumpIndex <= 0) return;
    if (jumpIndex === jumpList.length) {
      const current = captureJumpEntry();
      if (!sameJumpLocation(jumpList[jumpList.length - 1], current)) {
        jumpList.push(current);
        if (jumpList.length > MAX_JUMP_LIST) {
          jumpList.shift();
          jumpIndex = jumpList.length - 1;
        }
      } else {
        jumpIndex = jumpList.length - 1;
      }
    }
    if (jumpIndex <= 0) return;
    jumpIndex -= 1;
    restoreJumpEntry(jumpList[jumpIndex]);
  }

  function jumpListForward() {
    if (jumpList.length === 0 || jumpIndex >= jumpList.length - 1) return;
    jumpIndex += 1;
    restoreJumpEntry(jumpList[jumpIndex]);
  }

  window.addEventListener("wheel", cancelScrollAnim, { passive: true });
  window.addEventListener("pointerdown", cancelScrollAnim, { passive: true });

  /* ------------------------------------------------------------------------
     Hybrid In-Page Search (`/` or `Ctrl-f` -> `webkit6::FindController`)
     ------------------------------------------------------------------------ */
  function isFindBarOpen() {
    return Boolean(dom.findBar && !dom.findBar.hidden);
  }

  function updateFindCountUi() {
    if (!dom.findCount) return;
    dom.findCount.classList.remove("is-miss");
    if (!state.findQuery) {
      dom.findCount.textContent = "";
      return;
    }
    if (state.findFound === false) {
      dom.findCount.textContent = "No matches";
      dom.findCount.classList.add("is-miss");
    } else if (typeof state.findCount === "number" && state.findCount > 0) {
      dom.findCount.textContent =
        state.findCount === 1 ? "1 match" : state.findCount + " matches";
    } else if (state.findFound === true) {
      dom.findCount.textContent = "Match";
    } else {
      dom.findCount.textContent = "";
    }
  }

  function openFindBar(presetQuery) {
    if (!dom.findBar || !dom.findInput) return;
    findOriginScrollY = Math.round(window.scrollY);
    dom.findBar.hidden = false;
    if (typeof presetQuery === "string") {
      dom.findInput.value = presetQuery;
      state.findQuery = presetQuery;
    }
    dom.findInput.focus();
    dom.findInput.select();
    if (dom.findInput.value) {
      state.findQuery = dom.findInput.value;
      state.findActive = true;
      hostFindSearch(state.findQuery);
    }
  }

  function closeFindBar(clearHighlights) {
    if (dom.findInput && document.activeElement === dom.findInput) {
      dom.findInput.blur();
    }
    if (dom.findBar) {
      dom.findBar.hidden = true;
    }
    findOriginScrollY = null;
    if (clearHighlights) {
      state.findActive = false;
      state.findCount = null;
      state.findFound = null;
      updateFindCountUi();
      hostFindClose();
    }
  }

  /* ------------------------------------------------------------------------
     Theme, Dynamic Wallpaper Palette & Info/DropCap Toggles
     ------------------------------------------------------------------------ */
  function applyTheme(themeMode, systemDarkOverride) {
    if (themeMode && VALID_THEMES.indexOf(themeMode) !== -1) {
      state.theme = themeMode;
    }
    document.documentElement.setAttribute("data-theme", state.theme);
    if (typeof systemDarkOverride === "boolean") {
      state.systemDark = systemDarkOverride;
    }
    if (typeof state.systemDark === "boolean") {
      document.documentElement.setAttribute(
        "data-system-dark",
        state.systemDark ? "true" : "false"
      );
    } else {
      document.documentElement.removeAttribute("data-system-dark");
    }
  }

  function applyPalette(rawPalette) {
    const p = normalizePalette(rawPalette);
    if (!p) return;
    state.palette = p;
    const rootStyle = document.documentElement.style;
    if (p.primaryRgb) {
      rootStyle.setProperty("--primary-color", p.primaryRgb);
    }
    if (p.secondaryRgb) {
      rootStyle.setProperty("--secondary-color", p.secondaryRgb);
    }
    rootStyle.setProperty("--on-primary-color", p.onPrimaryHex || "#FFFCF0");
    refreshMountedPaletteSwatches();
  }

  /* The page shell has these at boot. They are not in the boot palette, so only an event may
     replace them. A role that the event leaves out falls back to viewer.css. */
  function applyMaterialRoles(material) {
    const prefix = "--md-sys-color-";
    const roles = material && typeof material === "object" ? material : {};
    const rootStyle = document.documentElement.style;
    Array.from(rootStyle).forEach(function (name) {
      if (name.startsWith(prefix) && !roles[name]) rootStyle.removeProperty(name);
    });
    Object.keys(roles).forEach(function (name) {
      if (name.startsWith(prefix)) rootStyle.setProperty(name, String(roles[name]));
    });
  }

  function syncDropCap(enabled) {
    dropCapEnabled = Boolean(enabled);
    document.body.classList.toggle("drop-cap-enabled", dropCapEnabled);
  }

  function toggleDropCap() {
    syncDropCap(!dropCapEnabled);
    showToast("Editorial Drop Cap " + (dropCapEnabled ? "enabled" : "disabled"), "ok");
  }

  function syncTurnInfo(enabled) {
    showTurnInfo = Boolean(enabled);
    document.body.classList.toggle("show-turn-info", showTurnInfo);
    if (dom.infoBtn) {
      dom.infoBtn.classList.toggle("is-active", showTurnInfo);
    }
  }

  function toggleTurnInfo() {
    syncTurnInfo(!showTurnInfo);
  }

  function syncSchedulesBtnActive() {
    if (dom.schedulesBtn) {
      dom.schedulesBtn.classList.toggle(
        "is-active",
        state.viewMode === "schedules_overview" || state.viewMode === "schedule_inspector"
      );
    }
  }

  function syncProjectsBtnActive() {
    if (dom.projectsBtn) {
      dom.projectsBtn.classList.toggle(
        "is-active",
        state.viewMode === "projects_overview" || state.viewMode === "project_detail"
      );
    }
  }

  /* ------------------------------------------------------------------------
     Toast Stack
     ------------------------------------------------------------------------ */
  function showToast(message, kind) {
    if (!dom.toastStack || !message) return;
    const item = el("div", "toast-item");
    item.dataset.kind = kind || "ok";
    const icon =
      kind === "error" ? "✗" : kind === "warn" ? "⚠" : kind === "info" ? "ℹ" : "✓";
    item.appendChild(el("strong", "", icon));
    item.appendChild(el("span", "", message));
    dom.toastStack.appendChild(item);

    setTimeout(function () {
      if (item.parentNode) item.parentNode.removeChild(item);
    }, 3200);
  }

  function showExportToast(ev) {
    if (!dom.toastStack) return;
    const filename = String(ev.filename || "export");
    const fullPath = String(ev.path || "");
    const dirPath = String(ev.dir || "");
    const isText = Boolean(ev.isText);

    const item = el("div", "toast-item toast-item-export");
    item.dataset.kind = "ok";

    const header = el("div", "toast-export-head");
    const msgWrap = el("div", "toast-export-msg");
    msgWrap.appendChild(el("strong", "", "✓"));
    const titleSpan = el("span", "toast-export-filename", "Saved " + filename);
    if (fullPath) titleSpan.title = fullPath;
    msgWrap.appendChild(titleSpan);
    header.appendChild(msgWrap);

    const dismissBtn = el("button", "toast-close-btn", "×");
    dismissBtn.type = "button";
    dismissBtn.title = "Dismiss";
    dismissBtn.setAttribute("aria-label", "Dismiss notification");
    dismissBtn.addEventListener("click", function () {
      if (item.parentNode) item.parentNode.removeChild(item);
    });
    header.appendChild(dismissBtn);
    item.appendChild(header);

    const actions = el("div", "toast-actions");
    function addToastAction(label, onClick) {
      const btn = el("button", "toast-action-btn", label);
      btn.type = "button";
      btn.addEventListener("click", function (clickEv) {
        clickEv.stopPropagation();
        onClick();
      });
      actions.appendChild(btn);
    }

    if (fullPath) {
      addToastAction("Copy Path", function () {
        hostCopy(fullPath, "Copied export path");
      });
      addToastAction("Open File", function () {
        hostOpenExportedPath(fullPath);
      });
    }
    if (dirPath) {
      addToastAction("Open Folder", function () {
        hostOpenExportedPath(dirPath);
      });
    }
    if (isText && fullPath) {
      addToastAction("Copy Content", function () {
        hostCopyExportedContent(fullPath);
      });
    }
    item.appendChild(actions);
    dom.toastStack.appendChild(item);

    let timer = null;
    function scheduleRemove(ms) {
      if (timer !== null) clearTimeout(timer);
      timer = setTimeout(function () {
        if (item.parentNode) item.parentNode.removeChild(item);
      }, ms);
    }
    item.addEventListener("mouseenter", function () {
      if (timer !== null) {
        clearTimeout(timer);
        timer = null;
      }
    });
    item.addEventListener("mouseleave", function () {
      scheduleRemove(4000);
    });
    scheduleRemove(8500);
  }

  /* ------------------------------------------------------------------------
     Read on reMarkable — Subtle Editorial Chips for News & Reading Links
     ------------------------------------------------------------------------ */
  let remarkableRequestSeq = 0;
  const remarkableRequestsById = new Map();
  const remarkableStateByUrl = new Map();

  const READING_SECTION_HEADING_RE =
    /\b(news|headlines|reading|reads|articles|essays|digest|nachrichten|lekt[uü]re|leseliste|artikel)\b/i;

  function isReadingSectionHeading(text) {
    const clean = String(text || "").trim();
    if (!clean) return false;
    return READING_SECTION_HEADING_RE.test(clean);
  }

  function buildRemarkableTabletIcon() {
    const ns = "http://www.w3.org/2000/svg";
    const svg = document.createElementNS(ns, "svg");
    svg.setAttribute("viewBox", "0 0 16 16");
    svg.setAttribute("width", "11");
    svg.setAttribute("height", "11");
    svg.setAttribute("fill", "none");
    svg.setAttribute("stroke", "currentColor");
    svg.setAttribute("stroke-width", "1.45");
    svg.setAttribute("stroke-linecap", "round");
    svg.setAttribute("stroke-linejoin", "round");
    svg.setAttribute("aria-hidden", "true");
    svg.classList.add("remarkable-send-icon");

    const rect = document.createElementNS(ns, "rect");
    rect.setAttribute("x", "2.5");
    rect.setAttribute("y", "1.75");
    rect.setAttribute("width", "11");
    rect.setAttribute("height", "12.5");
    rect.setAttribute("rx", "1.6");
    svg.appendChild(rect);

    const line1 = document.createElementNS(ns, "line");
    line1.setAttribute("x1", "5.25");
    line1.setAttribute("y1", "5");
    line1.setAttribute("x2", "10.75");
    line1.setAttribute("y2", "5");
    svg.appendChild(line1);

    const line2 = document.createElementNS(ns, "line");
    line2.setAttribute("x1", "5.25");
    line2.setAttribute("y1", "7.8");
    line2.setAttribute("x2", "10.75");
    line2.setAttribute("y2", "7.8");
    svg.appendChild(line2);

    const line3 = document.createElementNS(ns, "line");
    line3.setAttribute("x1", "5.25");
    line3.setAttribute("y1", "10.6");
    line3.setAttribute("x2", "8.6");
    line3.setAttribute("y2", "10.6");
    svg.appendChild(line3);

    return svg;
  }

  function applyRemarkableButtonState(btn, status, detailMessage) {
    if (!btn) return;
    const norm = status || "idle";
    btn.dataset.state = norm;
    const labelEl = btn.querySelector(".remarkable-send-label");
    const targetDir = state.remarkableDir || "/Reading/Morning Brief";

    if (norm === "sending") {
      btn.disabled = true;
      btn.setAttribute("aria-busy", "true");
      if (labelEl) labelEl.textContent = "Sending…";
      btn.title = "Sending article to reMarkable (" + targetDir + ")…";
    } else if (norm === "sent") {
      btn.disabled = true;
      btn.setAttribute("aria-busy", "false");
      if (labelEl) labelEl.textContent = "Sent ✓";
      btn.title = detailMessage || ("Sent to reMarkable (" + targetDir + ")");
    } else if (norm === "error") {
      btn.disabled = false;
      btn.setAttribute("aria-busy", "false");
      if (labelEl) labelEl.textContent = "Failed";
      btn.title =
        (detailMessage ? detailMessage + " — " : "") + "Click to retry sending to reMarkable";
    } else {
      btn.disabled = false;
      btn.setAttribute("aria-busy", "false");
      if (labelEl) labelEl.textContent = "reMarkable";
      btn.title = "Read on reMarkable (" + targetDir + ")";
    }
  }

  function syncRemarkableButtonsForUrl(url, status, detailMessage) {
    if (!url) return;
    const all = Array.prototype.slice.call(
      document.querySelectorAll(".remarkable-send-btn")
    );
    all.forEach(function (btn) {
      if (btn.dataset.url === url) {
        applyRemarkableButtonState(btn, status, detailMessage);
      }
    });
  }

  function createRemarkableSendButton(url, title) {
    const btn = el("button", "remarkable-send-btn");
    btn.type = "button";
    btn.dataset.url = url;
    if (title) btn.dataset.title = title;
    btn.setAttribute(
      "aria-label",
      "Read on reMarkable" + (title ? ": " + title : "")
    );
    btn.appendChild(buildRemarkableTabletIcon());
    btn.appendChild(el("span", "remarkable-send-label", "reMarkable"));

    const existing = remarkableStateByUrl.get(url);
    applyRemarkableButtonState(
      btn,
      existing ? existing.status : "idle",
      existing ? existing.message : ""
    );

    btn.addEventListener("click", function (ev) {
      ev.preventDefault();
      ev.stopPropagation();
      if (
        btn.disabled ||
        btn.dataset.state === "sending" ||
        btn.dataset.state === "sent"
      ) {
        return;
      }

      remarkableRequestSeq += 1;
      const requestId = "rm-" + remarkableRequestSeq;
      remarkableStateByUrl.set(url, { status: "sending", message: "" });
      remarkableRequestsById.set(requestId, { btn: btn, url: url, title: title || "" });
      syncRemarkableButtonsForUrl(url, "sending", "");

      const sent = hostSendToRemarkable({
        url: url,
        title: title || undefined,
        requestId: requestId
      });
      if (!sent) {
        remarkableRequestsById.delete(requestId);
        const errMsg = HOST_BRIDGE_UNAVAILABLE;
        remarkableStateByUrl.set(url, { status: "error", message: errMsg });
        syncRemarkableButtonsForUrl(url, "error", errMsg);
        showToast(errMsg, "error");
      }
    });

    return btn;
  }

  function handleRemarkableResult(ev) {
    const reqId = String(ev.requestId || ev.request_id || "");
    const entry = reqId ? remarkableRequestsById.get(reqId) : null;
    if (reqId) remarkableRequestsById.delete(reqId);

    const entryUrl = entry && entry.url ? String(entry.url) : "";
    const evUrl = ev.url ? String(ev.url) : "";
    const primaryUrl = entryUrl || evUrl;
    const ok = Boolean(ev.ok);
    const msg = String(
      ev.message || (ok ? "Sent to reMarkable" : "Failed to send to reMarkable")
    );
    const nextStatus = ok ? "sent" : "error";

    if (primaryUrl) {
      remarkableStateByUrl.set(primaryUrl, { status: nextStatus, message: msg });
      syncRemarkableButtonsForUrl(primaryUrl, nextStatus, msg);
    }
    if (evUrl && evUrl !== primaryUrl) {
      remarkableStateByUrl.set(evUrl, { status: nextStatus, message: msg });
      syncRemarkableButtonsForUrl(evUrl, nextStatus, msg);
    }
    if (!primaryUrl && entry && entry.btn) {
      applyRemarkableButtonState(entry.btn, nextStatus, msg);
    }

    showToast(msg, ok ? "ok" : "error");
  }

  function enhanceRemarkableReadingLinks(container) {
    if (!state.remarkableAvailable || !container) return;
    let roots = Array.prototype.slice.call(
      container.querySelectorAll(".markdown-content")
    );
    if (roots.length === 0) {
      roots = [container];
    }

    roots.forEach(function (root) {
      const headingStack = [];
      const nodes = Array.prototype.slice.call(
        root.querySelectorAll("h1, h2, h3, h4, h5, h6, ul, ol")
      );

      nodes.forEach(function (node) {
        const tag = node.tagName;
        if (/^H[1-6]$/.test(tag)) {
          const level = Number(tag.charAt(1));
          while (
            headingStack.length > 0 &&
            headingStack[headingStack.length - 1].level >= level
          ) {
            headingStack.pop();
          }
          headingStack.push({
            level: level,
            isReading: isReadingSectionHeading(node.textContent || "")
          });
          return;
        }

        const inReadingSection = headingStack.some(function (h) {
          return h.isReading;
        });
        if (!inReadingSection) return;

        const items = Array.prototype.slice.call(node.children).filter(function (child) {
          return child.tagName === "LI";
        });

        items.forEach(function (li) {
          const seenHrefs = new Set();
          const links = Array.prototype.slice.call(li.querySelectorAll("a[href]"));
          links.forEach(function (a) {
            if (a.closest("li") !== li) return;
            if (a.closest("pre, code")) return;
            if (a.dataset.remarkableBound === "1") return;
            if (a.classList.contains("disarmed-image")) return;

            const href = (a.getAttribute("href") || "").trim();
            if (!/^https?:\/\//i.test(href)) return;
            if (seenHrefs.has(href)) return;
            seenHrefs.add(href);

            let anchor = a;
            const parent = a.parentNode;
            if (
              parent &&
              /^(STRONG|B|EM|I)$/.test(parent.tagName) &&
              parent.children.length === 1 &&
              (parent.textContent || "").trim() === (a.textContent || "").trim()
            ) {
              anchor = parent;
            }
            if (!anchor.parentNode) return;

            const linkTitle = (a.textContent || "").trim();
            const btn = createRemarkableSendButton(href, linkTitle);
            anchor.parentNode.insertBefore(btn, anchor.nextSibling);
            a.dataset.remarkableBound = "1";
          });
        });
      });
    });
  }

  /* ------------------------------------------------------------------------
     Markdown Content Hydration (Code Copy/Run + Disarmed Images + Anchors)
     ------------------------------------------------------------------------ */
  function hydrateTurnContent(container, turnIdPrefix) {
    const links = Array.prototype.slice.call(container.querySelectorAll("a"));
    links.forEach(function (a) {
      const href = a.getAttribute("href") || "";
      const txt = (a.textContent || "").trim();
      const lower = txt.toLowerCase();
      if (
        lower.startsWith("[image:") ||
        lower.startsWith("image:") ||
        txt.startsWith("[🖼") ||
        txt.startsWith("🖼") ||
        a.classList.contains("disarmed-image")
      ) {
        a.classList.add("disarmed-image");
        a.title = "Remote image disarmed — click to open externally";
      }
      if (/^https?:\/\//i.test(href)) {
        a.target = "_blank";
        a.rel = "noopener noreferrer";
      } else if (href.startsWith("#") && !a.dataset.jumpBound) {
        a.dataset.jumpBound = "1";
        a.addEventListener("click", function () {
          pushJumpPoint();
        });
      }
    });

    enhanceRemarkableReadingLinks(container);

    const blocks = Array.prototype.slice.call(container.querySelectorAll(".code-block"));
    blocks.forEach(function (block, idx) {
      const codeIndexAttr = block.getAttribute("data-code-index");
      const numericIndex =
        codeIndexAttr !== null && codeIndexAttr !== "" && !Number.isNaN(Number(codeIndexAttr))
          ? Number(codeIndexAttr)
          : idx;
      const runKey = turnIdPrefix + "-code-" + numericIndex;
      block.dataset.runKey = String(runKey);
      codeBlocksById.set(String(runKey), block);
      codeBlocksById.set("idx:" + String(numericIndex), block);

      const lang = block.getAttribute("data-lang") || "sh";
      const getRawCode = function () {
        const attrRaw = block.getAttribute("data-raw");
        if (attrRaw !== null && attrRaw !== "") return attrRaw;
        const codeNode = block.querySelector("pre code");
        return codeNode ? codeNode.textContent || "" : "";
      };

      const copyBtn = block.querySelector('[data-action="copy-code"]');
      if (copyBtn && !copyBtn.dataset.bound) {
        copyBtn.dataset.bound = "1";
        copyBtn.addEventListener("click", function () {
          const raw = getRawCode();
          hostCopy(raw, "Copied " + lang + " snippet");
          const prev = copyBtn.textContent;
          copyBtn.textContent = "Copied ✓";
          setTimeout(function () {
            copyBtn.textContent = prev;
          }, 1400);
        });
      }

      const runBtn = block.querySelector('[data-action="run-code"]');
      if (runBtn && !runBtn.dataset.bound) {
        runBtn.dataset.bound = "1";
        runBtn.addEventListener("click", function () {
          const raw = getRawCode();
          lastRunCodeBlock = block;
          codeBlocksById.set(String(runKey), block);
          codeBlocksById.set("idx:" + String(numericIndex), block);
          markCodeRunning(block, lang);
          hostRunCode(runKey, numericIndex, lang, raw);
        });
      }
    });
  }

  function markCodeRunning(block, lang) {
    if (!block) return;
    block.classList.add("is-running");
    let out = block.querySelector(".code-output");
    if (!out) {
      out = el("div", "code-output");
      block.appendChild(out);
    }
    out.hidden = false;
    out.innerHTML = "";
    const head = el("div", "code-output-header");
    const status = el("div", "code-output-status");
    status.appendChild(
      el("span", "exit-badge is-running", "◌ Running " + (lang || "snippet") + "…")
    );
    head.appendChild(status);
    out.appendChild(head);
  }

  function renderCodeFinished(block, ev) {
    if (!block) return;
    block.classList.remove("is-running");
    let out = block.querySelector(".code-output");
    if (!out) {
      out = el("div", "code-output");
      block.appendChild(out);
    }
    out.hidden = false;
    out.innerHTML = "";

    const exitCode =
      ev.exitCode !== undefined
        ? Number(ev.exitCode)
        : (ev.exit_code !== undefined ? Number(ev.exit_code) : 0);
    const durationMs =
      ev.durationMs !== undefined
        ? ev.durationMs
        : (ev.duration_ms !== undefined ? ev.duration_ms : null);
    const stdout = ev.stdout !== undefined ? String(ev.stdout) : (ev.output || "");
    const stderr = ev.stderr !== undefined ? String(ev.stderr) : (ev.error || "");

    const timedOut = Boolean(ev.timedOut || ev.timed_out);
    const denied = Boolean(ev.denied);
    const cancelled = Boolean(ev.cancelled);
    const ok = exitCode === 0 && !timedOut && !denied && !cancelled;
    let badgeText = ok ? "✓ exit 0" : ("✗ exit " + exitCode);
    if (denied) badgeText = "⊘ denied";
    else if (timedOut) badgeText = "⊘ timed out";
    else if (cancelled) badgeText = "⊘ cancelled";

    const head = el("div", "code-output-header");
    const status = el("div", "code-output-status");
    status.appendChild(
      el("span", "exit-badge " + (ok ? "is-ok" : "is-err"), badgeText)
    );
    if (durationMs !== null) {
      status.appendChild(el("span", "duration-label", durationMs + " ms"));
    }

    const actions = el("div", "code-output-actions");
    const followBtn = el("button", "w-btn", "Ask Follow-up with Output");
    followBtn.type = "button";
    followBtn.addEventListener("click", function () {
      const combined = (stdout + (stderr ? "\n" + stderr : "")).trim();
      window.sendPrompt(
        "Analyze this command output (exit " +
          exitCode +
          ") and suggest next steps:\n\n```\n" +
          combined +
          "\n```",
        { hidePrompt: true, skipDayPlanDelta: true }
      );
    });

    const clearBtn = el("button", "w-btn", "×");
    clearBtn.type = "button";
    clearBtn.title = "Hide output";
    clearBtn.addEventListener("click", function () {
      out.hidden = true;
    });

    actions.appendChild(followBtn);
    actions.appendChild(clearBtn);
    head.appendChild(status);
    head.appendChild(actions);
    out.appendChild(head);

    const bodyPre = el("pre", "code-output-body");
    bodyPre.textContent = stdout || (stderr ? "" : COPY.turn.noOutput);
    if (stderr) {
      bodyPre.appendChild(el("span", "code-output-stderr", stderr));
    }
    out.appendChild(bodyPre);
  }

  /* ------------------------------------------------------------------------
     Turn Info Metadata Strip (`Info I`)
     ------------------------------------------------------------------------ */
  function formatDurationLabel(ms) {
    if (typeof ms !== "number" || !Number.isFinite(ms) || ms < 0) return "";
    if (ms < 1000) return Math.round(ms) + " ms";
    return (ms / 1000).toFixed(1) + " s";
  }

  function populateTurnInfoStrip(stripEl, turn) {
    stripEl.innerHTML = "";

    function addKv(label, value) {
      if (!value) return;
      const kv = el("span", "info-kv");
      kv.appendChild(el("span", "info-kv-label", label + ":"));
      kv.appendChild(el("span", "", value));
      stripEl.appendChild(kv);
    }

    addKv("profile", turn.profile || turn.badge || "default");
    addKv("lane", turn.lane || "thread");
    if (turn.origin) addKv("origin", turn.origin);
    if (turn.status && turn.status !== "completed") addKv("status", turn.status);
    if (turn.scheduleName) addKv("schedule", turn.scheduleName);
    if (turn.projectSlug) addKv("project", turn.projectSlug);
    if (turn.turnId !== null && turn.turnId !== undefined) {
      addKv("turn", "#" + turn.turnId);
    }
    const dur = formatDurationLabel(turn.durationMs);
    if (dur) addKv("time", dur);
    if (turn.readingTime) addKv("read", turn.readingTime);

    if (Array.isArray(turn.denied) && turn.denied.length > 0) {
      addKv("denied", turn.denied.join(", "));
    }

    if (Array.isArray(turn.toolIcons) && turn.toolIcons.length > 0) {
      addKv("tools", turn.toolIcons.join(" "));
    }

    const crumbs = Array.isArray(turn.toolCalls) ? turn.toolCalls : [];
    if (crumbs.length > 0) {
      addKv("widgets", crumbs.join(" · "));
    }

    const palWrap = el("span", "info-kv");
    palWrap.dataset.paletteSlot = "1";
    renderPaletteIntoSlot(palWrap);
    stripEl.appendChild(palWrap);
  }

  function renderPaletteIntoSlot(slotEl) {
    slotEl.innerHTML = "";
    slotEl.appendChild(el("span", "info-kv-label", "palette:"));
    const p = state.palette;

    const pDot = el("span", "palette-swatch-dot");
    pDot.style.backgroundColor = "rgb(var(--primary-color))";
    slotEl.appendChild(pDot);
    slotEl.appendChild(el("span", "", p && p.primaryHex ? p.primaryHex : "primary"));

    const sDot = el("span", "palette-swatch-dot");
    sDot.style.backgroundColor = "rgb(var(--secondary-color))";
    slotEl.appendChild(sDot);
    slotEl.appendChild(el("span", "", p && p.secondaryHex ? p.secondaryHex : "secondary"));
  }

  function refreshMountedPaletteSwatches() {
    if (!dom.readingColumn) return;
    const slots = Array.prototype.slice.call(
      dom.readingColumn.querySelectorAll("[data-palette-slot]")
    );
    slots.forEach(renderPaletteIntoSlot);
  }

  /* ------------------------------------------------------------------------
     Prose-First Turn Card & Thread Rendering
     ------------------------------------------------------------------------ */
  function appendTurnStatusCallout(bodyEl, turn) {
    const status = String(turn.status || "completed").toLowerCase();
    const hasProse = Boolean(turn.markdown && turn.markdown.trim());

    if (status === "failed" || status === "cancelled") {
      const aside = el(
        "aside",
        "callout " + (status === "failed" ? "callout-caution" : "callout-warning")
      );
      const titleText =
        status === "cancelled"
          ? COPY.turn.cancelled
          : (COPY.turn.failed +
              (turn.failReason ? " · " + String(turn.failReason).replace(/_/g, " ") : ""));
      aside.appendChild(el("div", "callout-title", titleText));
      const inner = el("div", "callout-body");
      inner.appendChild(
        el(
          "p",
          "",
          turn.errorMessage ||
            (status === "cancelled"
              ? "This turn was cancelled before completing."
              : COPY.turn.failedDetail)
        )
      );
      aside.appendChild(inner);
      bodyEl.appendChild(aside);
      return;
    }

    if (status === "suppressed" && !hasProse) {
      const aside = el("aside", "callout callout-note");
      aside.appendChild(
        el(
          "div",
          "callout-title",
          "Suppressed" + (turn.suppressedToken ? " · " + turn.suppressedToken : "")
        )
      );
      const inner = el("div", "callout-body");
      inner.appendChild(
        el(
          "p",
          "",
          turn.suppressedToken
            ? "Matched silent token `" + turn.suppressedToken + "` — nothing required attention."
            : "This scheduled check completed silently with nothing to report."
        )
      );
      aside.appendChild(inner);
      bodyEl.appendChild(aside);
      return;
    }

    if (
      (status === "running" ||
        status === "waiting_coding" ||
        status === "queued" ||
        status === "needs_attention") &&
      !hasProse &&
      !turn.pendingQuestion
    ) {
      const aside = el("aside", "callout callout-note");
      aside.appendChild(
        el(
          "div",
          "callout-title",
          status === "needs_attention"
            ? COPY.turn.needsInput
            : status === "waiting_coding"
            ? COPY.turn.waitingForCoding
            : status === "running"
            ? "Running"
            : "Queued"
        )
      );
      const inner = el("div", "callout-body");
      inner.appendChild(
        el(
          "p",
          "",
          status === "needs_attention"
            ? COPY.turn.waitingForInput
            : status === "waiting_coding"
            ? "Waiting for the coding session to finish; this turn will resume automatically."
            : status === "running"
            ? "This turn is still running in the background."
            : "This turn is queued to run."
        )
      );
      aside.appendChild(inner);
      bodyEl.appendChild(aside);
    }
  }

  function formatActivitySummary(notes) {
    const count = Array.isArray(notes) ? notes.length : 0;
    return count === 1
      ? COPY.turn.oneStep
      : COPY.turn.steps.replace("{n}", String(count));
  }

  function formatActivityKindLabel(kind) {
    const k = String(kind || "status").toLowerCase();
    if (k === "narration") return "note";
    if (k === "question") return "question";
    return "status";
  }

  function formatActivityTimestamp(note) {
    const rawMs = Number((note && (note.at_ms || note.atMs)) || 0);
    if (Number.isFinite(rawMs) && rawMs > 0) {
      const d = new Date(rawMs);
      if (!Number.isNaN(d.getTime())) {
        return pad2(d.getHours()) + ":" + pad2(d.getMinutes()) + ":" + pad2(d.getSeconds());
      }
    }
    return formatActivityKindLabel(note && note.kind);
  }

  function isTurnActivelyThinking(turn) {
    if (!turn) return false;
    const st = String(turn.status || "").toLowerCase();
    const isActive =
      st === "running" ||
      st === "queued" ||
      st === "needs_attention" ||
      st === "waiting_coding";
    const hasAnswer = Boolean(String(turn.markdown || "").trim());
    return isActive && !hasAnswer;
  }

  function renderTurnActivityLog(wrapEl, notes, opts) {
    if (!wrapEl) return;
    const list = Array.isArray(notes) ? notes : [];
    if (list.length === 0) {
      wrapEl.innerHTML = "";
      wrapEl.hidden = true;
      delete wrapEl.dataset.activityPhase;
      delete wrapEl.dataset.userToggled;
      return;
    }
    const options = opts || {};
    const nextPhase = options.thinking ? "thinking" : "answered";
    const prevPhase = wrapEl.dataset.activityPhase || "";
    const existingDetails = wrapEl.querySelector("details.turn-activity-log");
    const wasOpen = Boolean(existingDetails && existingDetails.open);

    let shouldOpen;
    if (prevPhase !== nextPhase) {
      // Phase changed (initial render, or thinking -> final answer): apply automatic state
      delete wrapEl.dataset.userToggled;
      shouldOpen = nextPhase === "thinking";
    } else if (wrapEl.dataset.userToggled === "1") {
      shouldOpen = wasOpen;
    } else {
      shouldOpen = nextPhase === "thinking";
    }
    wrapEl.dataset.activityPhase = nextPhase;

    wrapEl.hidden = false;
    wrapEl.innerHTML = "";

    const details = el("details", "turn-activity-log");
    if (shouldOpen) {
      details.open = true;
    }
    const summary = el("summary", "turn-activity-summary", formatActivitySummary(list));
    summary.addEventListener("click", function () {
      wrapEl.dataset.userToggled = "1";
    });
    details.appendChild(summary);

    const ul = el("ul", "turn-activity-list");
    list.forEach(function (note) {
      if (!note || !note.text) return;
      const li = el("li", "turn-activity-item");
      const kind = String(note.kind || "status").toLowerCase();
      const badge = el("span", "turn-activity-badge", formatActivityTimestamp(note));
      badge.dataset.kind = kind;
      li.appendChild(badge);

      const content = el("span", "turn-activity-content");
      content.appendChild(el("span", "turn-activity-text", note.text));
      if (note.answer !== null && note.answer !== undefined && String(note.answer).trim()) {
        content.appendChild(
          el("span", "turn-activity-answer", " → " + String(note.answer).trim())
        );
      }
      li.appendChild(content);
      ul.appendChild(li);
    });
    details.appendChild(ul);
    wrapEl.appendChild(details);
  }

  function submitQuestionAnswer(convId, answerText, btnGroup) {
    const clean = String(answerText || "").trim();
    if (!clean) return;
    const targetConvId = convId || resolveActiveConversationId();
    if (!targetConvId) {
      showToast("No active conversation for reply", "error");
      return;
    }
    if (Array.isArray(btnGroup)) {
      btnGroup.forEach(function (b) {
        if (b) b.disabled = true;
      });
    }
    if (!hostAnswerQuestion(targetConvId, clean)) {
      if (Array.isArray(btnGroup)) {
        btnGroup.forEach(function (b) {
          if (b) b.disabled = false;
        });
      }
      showToast(HOST_BRIDGE_UNAVAILABLE, "error");
    }
  }

  function renderTurnQuestionBanner(wrapEl, turn) {
    if (!wrapEl) return;
    const pq = turn && turn.pendingQuestion;
    if (!pq || !pq.question) {
      wrapEl.innerHTML = "";
      wrapEl.hidden = true;
      return;
    }
    wrapEl.hidden = false;
    wrapEl.innerHTML = "";

    const card = el("section", "turn-question-card");
    card.setAttribute("role", "region");
    card.setAttribute("aria-label", COPY.turn.question);

    const header = el("div", "turn-question-header");
    header.appendChild(el("span", "turn-question-dot"));
    header.appendChild(el("span", "turn-question-title", COPY.turn.needsInput));
    card.appendChild(header);

    card.appendChild(el("p", "turn-question-text", pq.question));

    const convId =
      (turn && (turn.conversationId || turn.turnId)) || resolveActiveConversationId();

    if (String(pq.kind || "").toLowerCase() === "yes_no") {
      const actions = el("div", "turn-question-actions");
      const yesBtn = el("button", "w-btn w-btn-primary turn-question-btn", COPY.turn.yes);
      yesBtn.type = "button";
      const noBtn = el("button", "w-btn turn-question-btn", COPY.turn.no);
      noBtn.type = "button";
      const pair = [yesBtn, noBtn];
      yesBtn.addEventListener("click", function () {
        submitQuestionAnswer(convId, COPY.turn.yes, pair);
      });
      noBtn.addEventListener("click", function () {
        submitQuestionAnswer(convId, COPY.turn.no, pair);
      });
      actions.appendChild(yesBtn);
      actions.appendChild(noBtn);
      card.appendChild(actions);
      card.appendChild(el("div", "turn-question-hint", COPY.turn.otherAnswerHint));
    } else {
      card.appendChild(el("div", "turn-question-hint", COPY.turn.answerHint));
    }

    wrapEl.appendChild(card);
  }

  function renderTurnQueuedInbox(wrapEl, messages) {
    if (!wrapEl) return;
    const list = Array.isArray(messages) ? messages : [];
    if (list.length === 0) {
      wrapEl.innerHTML = "";
      wrapEl.hidden = true;
      return;
    }
    wrapEl.hidden = false;
    wrapEl.innerHTML = "";

    const box = el("aside", "turn-queued-inbox");
    box.appendChild(
      el(
        "div",
        "turn-queued-header",
        list.length === 1 ? "Queued follow-up" : ("Queued follow-ups (" + list.length + ")")
      )
    );
    const ul = el("ul", "turn-queued-list");
    list.forEach(function (msg) {
      if (!msg || !msg.text) return;
      const li = el("li", "turn-queued-item");
      const sender = String(msg.from || "user");
      li.appendChild(el("span", "turn-queued-from", sender));
      li.appendChild(el("span", "turn-queued-text", msg.text));
      ul.appendChild(li);
    });
    box.appendChild(ul);
    wrapEl.appendChild(box);
  }

  function isWaitingCodingStatusText(text) {
    return /^waiting for (?:\d+\s+)?coding sessions?/i.test(String(text || "").trim());
  }

  function syncActiveStreamIndicator(streamRef) {
    if (!streamRef || !streamRef.refs || !streamRef.refs.streamIndicator) return;
    const st = String((streamRef.turn && streamRef.turn.status) || "running").toLowerCase();
    streamRef.refs.streamIndicator.dataset.status = st;
  }

  /* The answer is replaced while it streams: what was unfolded stays so. */
  function replaceBodyHtml(bodyEl, html) {
    const open = Array.from(bodyEl.querySelectorAll("details.md-details"), (d) => d.open);
    if (window.HCCards) {
      const next = document.createElement("template");
      next.innerHTML = html;
      window.HCCards.replaceAround(bodyEl, Array.from(next.content.childNodes));
    } else {
      bodyEl.innerHTML = html;
    }
    bodyEl.querySelectorAll("details.md-details").forEach(function (d, i) {
      if (i < open.length) d.open = open[i];
    });
  }

  function updateActiveStreamBodyPlaceholder(streamRef, label) {
    if (!streamRef || !streamRef.refs || !streamRef.refs.body) return;
    if (streamRef.rawBuffer || (streamRef.turn && streamRef.turn.markdown)) return;
    const text = String(label || "").trim();
    if (!text) return;
    const placeholderHtml =
      '<div class="markdown-content"><p><em>' + escapeHtml(text) + "</em></p></div>";
    if (streamRef.turn) {
      streamRef.turn.html = placeholderHtml;
    }
    streamRef.refs.body.innerHTML = placeholderHtml;
  }

  function syncActiveThreadDrawerStatus(turn, latestStatus) {
    if (!turn || !Array.isArray(state.activeThreads) || state.activeThreads.length === 0) {
      return;
    }
    const turnId = parsePositiveTurnId(turn.turnId || turn.turn_id || turn.id);
    const convId = parsePositiveTurnId(turn.conversationId || turn.conversation_id);
    if (turnId === null && convId === null) return;

    let match = null;
    if (turnId !== null) {
      match = state.activeThreads.find(function (entry) {
        if (!entry) return false;
        const entryTurnId = parsePositiveTurnId(entry.turnId || entry.turn_id || entry.id);
        return entryTurnId === turnId;
      });
    }
    if (!match && convId !== null) {
      match = state.activeThreads.find(function (entry) {
        if (!entry) return false;
        const entryStatus = String(entry.status || "").toLowerCase();
        if (entryStatus === "queued") return false;
        const entryConvId = parsePositiveTurnId(
          entry.conversationId ||
            entry.conversation_id ||
            entry.turnId ||
            entry.turn_id ||
            entry.id
        );
        return entryConvId === convId;
      });
    }
    if (!match) return;

    const nextStatus = String(turn.status || "running").toLowerCase();
    let changed = false;
    if (String(match.status || "").toLowerCase() !== nextStatus) {
      match.status = nextStatus;
      changed = true;
    }
    if (typeof latestStatus === "string" && latestStatus.trim()) {
      const trimmed = latestStatus.trim();
      const prevStatusText = String(match.latestStatus || match.latest_status || "");
      if (prevStatusText !== trimmed) {
        match.latestStatus = trimmed;
        match.latest_status = trimmed;
        changed = true;
      }
    }
    if (nextStatus === "needs_attention" && turn.pendingQuestion) {
      const prevQ = (match.pendingQuestion || match.pending_question || {}).question || "";
      if (prevQ !== String(turn.pendingQuestion.question || "")) {
        match.pendingQuestion = turn.pendingQuestion;
        match.pending_question = turn.pendingQuestion;
        changed = true;
      }
    } else if (
      nextStatus !== "needs_attention" &&
      (match.pendingQuestion || match.pending_question)
    ) {
      match.pendingQuestion = null;
      match.pending_question = null;
      changed = true;
    }

    if (changed && isHistoryDrawerOpen() && state.drawerTab === "history") {
      renderHistoryResults(state.history);
    }
  }

  function streamStatusLabelForTurn(turn, progressText) {
    const st = String((turn && turn.status) || "running").toLowerCase();
    if (st === "needs_attention") return COPY.turn.needsInput;
    if (st === "queued") return COPY.turn.queued;
    if (st === "waiting_coding") {
      if (
        progressText &&
        String(progressText).trim() &&
        String(progressText).trim() !== COPY.turn.thinking
      ) {
        return String(progressText).trim();
      }
      return COPY.turn.waitingForCoding;
    }
    if (
      progressText &&
      String(progressText).trim() &&
      String(progressText).trim() !== COPY.turn.thinking
    ) {
      return String(progressText).trim();
    }
    if (turn && turn.markdown && turn.markdown.trim()) {
      return COPY.turn.streaming;
    }
    return thinkingLabelForProfile((turn && (turn.profile || turn.badge)) || "");
  }

  function createTurnElement(turn, isStreaming) {
    const article = el("article", "turn-card");
    article.dataset.turnId = String(turn.id);

    const header = el("header", "turn-header");
    const metaRow = el("div", "turn-meta-row");
    const metaLeft = el("div", "turn-meta-left");
    const tsSpan = el("span", "", turn.createdAt || "Now");
    metaLeft.appendChild(tsSpan);

    const turnIdSlot = el("span", "turn-id-slot");
    function renderTurnIdChip(targetTurn) {
      turnIdSlot.innerHTML = "";
      const t = targetTurn || turn;
      const tid = parsePositiveTurnId(t && (t.turnId || t.id));
      const cid = parsePositiveTurnId(
        (t && t.conversationId) ||
          (state.thread && state.thread.activeConversationId) ||
          tid
      );
      const ref = formatThreadRef(cid, tid);
      if (!ref) return;
      const label = tid !== null ? "#" + tid : "#" + cid;
      const idChip = el("button", "turn-id-chip", label);
      idChip.type = "button";
      idChip.title = "Copy " + ref;
      idChip.addEventListener("click", function () {
        hostCopy(ref, "Copied " + ref);
      });
      turnIdSlot.appendChild(idChip);
    }
    renderTurnIdChip(turn);
    metaLeft.appendChild(turnIdSlot);

    if (turn.scheduleName || (turn.scheduleId !== null && turn.scheduleId !== undefined)) {
      const schedTarget = turn.scheduleName || String(turn.scheduleId);
      const chip = el("button", "schedule-chip", "⟳ " + schedTarget);
      chip.type = "button";
      chip.title = "Inspect schedule \"" + schedTarget + "\" (Ctrl-o to jump back)";
      chip.addEventListener("click", function () {
        openScheduleInspectorView(schedTarget);
      });
      metaLeft.appendChild(chip);
    }

    const projectBadgeSlot = el("span", "turn-project-slot");
    function renderTurnProjectBadge(slug) {
      projectBadgeSlot.innerHTML = "";
      if (!slug) return;
      const pChip = el("button", "project-badge-chip", "[" + slug + "]");
      pChip.type = "button";
      pChip.title = "Open project \"" + slug + "\" (Ctrl-o to jump back)";
      pChip.addEventListener("click", function () {
        openProjectDetailView(slug);
      });
      projectBadgeSlot.appendChild(pChip);
    }
    renderTurnProjectBadge(turn.projectSlug || null);
    metaLeft.appendChild(projectBadgeSlot);

    const metaRight = el("div", "turn-meta-right");
    let streamIndicator = null;
    let streamStatusSpan = null;
    let cancelBtn = null;
    if (isStreaming) {
      streamIndicator = el("span", "streaming-indicator");
      streamIndicator.dataset.status = String((turn && turn.status) || "running").toLowerCase();
      streamIndicator.appendChild(el("span", "streaming-dot"));
      streamStatusSpan = el("span", "", streamStatusLabelForTurn(turn, null));
      streamIndicator.appendChild(streamStatusSpan);
      metaRight.appendChild(streamIndicator);

      cancelBtn = el("button", "turn-cancel-btn", "Cancel");
      cancelBtn.type = "button";
      cancelBtn.title = "Cancel this running turn";
      cancelBtn.addEventListener("click", function () {
        const convId =
          (turn && (turn.conversationId || turn.turnId)) || resolveActiveConversationId();
        if (!convId) return;
        cancelBtn.disabled = true;
        cancelBtn.textContent = "Cancelling…";
        if (!hostCancelThread(convId)) {
          cancelBtn.disabled = false;
          cancelBtn.textContent = "Cancel";
          showToast(HOST_BRIDGE_UNAVAILABLE, "error");
        }
      });
      metaRight.appendChild(cancelBtn);
    }

    metaRow.appendChild(metaLeft);
    metaRow.appendChild(metaRight);
    header.appendChild(metaRow);

    let promptBox = null;
    if (turn.prompt && !shouldHideTurnPrompt(turn)) {
      const displayPrompt = cleanDisplayPrompt(turn.prompt);
      if (displayPrompt) {
        promptBox = el("div", "turn-prompt-box");
        promptBox.appendChild(el("p", "turn-prompt-text", displayPrompt));
        header.appendChild(promptBox);
      } else {
        header.classList.add("turn-header-no-prompt");
      }
    } else {
      header.classList.add("turn-header-no-prompt");
    }

    const infoStrip = el("div", "turn-info-strip");
    populateTurnInfoStrip(infoStrip, turn);
    header.appendChild(infoStrip);

    article.appendChild(header);

    const activityWrap = el("div", "turn-activity-slot");
    renderTurnActivityLog(activityWrap, turn.statusNotes, {
      thinking: isTurnActivelyThinking(turn)
    });
    article.appendChild(activityWrap);

    const questionWrap = el("div", "turn-question-slot");
    renderTurnQuestionBanner(questionWrap, turn);
    article.appendChild(questionWrap);

    const body = el("div", "turn-body");
    body.innerHTML = turn.html || '<div class="markdown-content"></div>';
    if (!isStreaming) {
      appendTurnStatusCallout(body, turn);
    }
    if (Array.isArray(turn.denied) && turn.denied.length > 0) {
      appendDeniedNotice(body, turn.denied);
    }
    hydrateTurnContent(body, turn.id);
    article.appendChild(body);

    const widgetsWrap = el("div", "turn-widgets");
    const widgets = Array.isArray(turn.widgets) ? turn.widgets : [];
    if (window.HCWidgets && typeof window.HCWidgets.mountTurnWidgets === "function") {
      window.HCWidgets.mountTurnWidgets(body, widgetsWrap, widgets, null, turn.turnId || turn.id);
    } else if (window.HCWidgets && typeof window.HCWidgets.renderWidget === "function") {
      widgets.forEach(function (w) {
        widgetsWrap.appendChild(window.HCWidgets.renderWidget(w));
      });
    }
    article.appendChild(widgetsWrap);

    const queuedWrap = el("div", "turn-queued-slot");
    renderTurnQueuedInbox(queuedWrap, turn.queuedMessages);
    article.appendChild(queuedWrap);

    return {
      article: article,
      header: header,
      promptBox: promptBox,
      activityWrap: activityWrap,
      questionWrap: questionWrap,
      body: body,
      widgetsWrap: widgetsWrap,
      queuedWrap: queuedWrap,
      infoStrip: infoStrip,
      tsSpan: tsSpan,
      renderTurnIdChip: renderTurnIdChip,
      renderProjectBadge: renderTurnProjectBadge,
      streamIndicator: streamIndicator,
      streamStatusSpan: streamStatusSpan,
      cancelBtn: cancelBtn
    };
  }

  function appendDeniedNotice(bodyEl, deniedList) {
    if (!Array.isArray(deniedList) || deniedList.length === 0) return;
    const aside = el("aside", "callout callout-warning");
    aside.appendChild(el("div", "callout-title", COPY.turn.refused));
    const inner = el("div", "callout-body");
    inner.appendChild(el("p", "", deniedList.join(" · ")));
    aside.appendChild(inner);
    bodyEl.appendChild(aside);
  }

  function renderEmptyState() {
    const empty = el("section", "empty-state");
    empty.appendChild(el("h1", "empty-state-title", COPY.brand.app));
    empty.appendChild(el("p", "empty-state-hint", COPY.ask.emptySubtitle));
    dom.readingColumn.appendChild(empty);
  }

  function renderThreadProjectBreadcrumb() {
    if (!dom.readingColumn) return;
    const existing = dom.readingColumn.querySelector(".thread-project-banner");
    if (existing) existing.remove();

    const slug = state.thread && state.thread.projectSlug;
    if (!slug || state.viewMode !== "thread") return;

    const banner = el("div", "thread-project-banner");
    const left = el("div", "thread-project-banner-left");
    const backBtn = el("button", "project-badge-chip is-breadcrumb", "← Project: [" + slug + "]");
    backBtn.type = "button";
    backBtn.title = "Open project detail view for \"" + slug + "\"";
    backBtn.addEventListener("click", function () {
      openProjectDetailView(slug);
    });
    left.appendChild(backBtn);
    banner.appendChild(left);

    const firstTurn =
      state.thread && Array.isArray(state.thread.turns) && state.thread.turns.length > 0
        ? state.thread.turns[0]
        : null;
    const convId =
      (firstTurn && (firstTurn.conversationId || firstTurn.turnId)) || state.latestTurnId;
    if (convId) {
      const clearBtn = el("button", "w-btn w-btn-ghost project-untag-btn", "Untag");
      clearBtn.type = "button";
      clearBtn.title = "Remove project tag from this conversation";
      clearBtn.addEventListener("click", function () {
        hostSetThreadProject(convId, null);
      });
      banner.appendChild(clearBtn);
    }

    dom.readingColumn.insertBefore(banner, dom.readingColumn.firstChild);
  }

  function renderActiveThread(scrollTargetTurnId, opts) {
    if (!dom.readingColumn) return;
    const options = opts || {};
    state.viewMode = "thread";
    state.activeScheduleTarget = null;
    state.activeProjectSlug = null;
    syncSchedulesBtnActive();
    syncProjectsBtnActive();
    syncComposerPlaceholder();

    const thread = state.thread;
    codeBlocksById.clear();
    dom.readingColumn.innerHTML = "";

    if (dom.topbarTitle) {
      dom.topbarTitle.textContent =
        thread && thread.title && thread.title !== COPY.brand.app
          ? thread.title
          : "";
    }
    syncTopbarThreadId();

    renderThreadProjectBreadcrumb();

    if (!thread || !Array.isArray(thread.turns) || thread.turns.length === 0) {
      if (!thread || !thread.projectSlug) {
        renderEmptyState();
      }
      syncComposerState();
      return;
    }

    let scrollEl = null;
    const lastIdx = thread.turns.length - 1;
    thread.turns.forEach(function (turn, tIdx) {
      const isTrailingActive =
        tIdx === lastIdx &&
        Boolean(thread.activeConversationId || isTurnActiveStatus(turn.status)) &&
        isTurnActiveStatus(turn.status);
      const rendered = createTurnElement(turn, isTrailingActive);
      if (tIdx === 0 && isMorningBriefHeuristic(turn, thread.title)) {
        rendered.article.classList.add("always-drop-cap");
      }
      dom.readingColumn.appendChild(rendered.article);
      if (isTrailingActive) {
        activeStreamRef = {
          turn: turn,
          refs: rendered,
          boundId: turn.turnId !== null ? String(turn.turnId) : String(turn.id),
          conversationId:
            thread.activeConversationId || turn.conversationId || turn.turnId || null,
          rawBuffer: turn.markdown || ""
        };
        followTurn(rendered);
      }
      if (
        scrollTargetTurnId !== undefined &&
        scrollTargetTurnId !== null &&
        String(turn.turnId || turn.id) === String(scrollTargetTurnId)
      ) {
        scrollEl = rendered.article;
      }
    });
    syncComposerState();

    updateActivatedDayPlanDates(null);

    if (pendingRestoreScrollY !== null) {
      const y = pendingRestoreScrollY;
      pendingRestoreScrollY = null;
      window.scrollTo({ top: y, behavior: "instant" });
    } else if (!options.preserveScroll) {
      if (scrollEl && thread.turns.length > 1) {
        scrollEl.scrollIntoView({ behavior: "instant", block: "start" });
      } else {
        window.scrollTo({ top: 0, behavior: "instant" });
      }
    }
    scheduleSaveViewState(false);
  }

  /* ------------------------------------------------------------------------
     Schedules Overview & Schedule Inspector Views (`--schedule`)
     ------------------------------------------------------------------------ */
  function openSchedulesOverviewView() {
    pushJumpPoint();
    stopTtsIfSpeaking();
    state.viewMode = "schedules_overview";
    state.activeScheduleTarget = null;
    state.activeProjectSlug = null;
    syncSchedulesBtnActive();
    syncProjectsBtnActive();
    syncComposerPlaceholder();
    renderSchedulesOverview(false);
    hostLoadSchedules();
    hostSyncActiveThread(state.thread, state.latestTurnId, COPY.sections.schedules);
  }

  function openScheduleInspectorView(target) {
    if (!target) return;
    pushJumpPoint();
    stopTtsIfSpeaking();
    state.viewMode = "schedule_inspector";
    state.activeScheduleTarget = String(target);
    state.activeProjectSlug = null;
    syncSchedulesBtnActive();
    syncProjectsBtnActive();
    syncComposerPlaceholder();
    hostOpenSchedule(target);
  }

  function toggleSchedulesView() {
    if (
      state.viewMode === "schedules_overview" ||
      state.viewMode === "schedule_inspector"
    ) {
      pushJumpPoint();
      stopTtsIfSpeaking();
      renderActiveThread();
      hostSyncActiveThread(
        state.thread,
        state.latestTurnId,
        (state.thread && state.thread.title) || COPY.brand.app
      );
    } else {
      openSchedulesOverviewView();
    }
  }

  function buildScheduleActionButtons(summary, includeInspect) {
    const actions = el("div", "schedule-actions");
    const target = summary.name || String(summary.id);

    if (includeInspect) {
      const inspectBtn = el("button", "w-btn w-btn-primary", "Inspect");
      inspectBtn.type = "button";
      inspectBtn.addEventListener("click", function () {
        openScheduleInspectorView(target);
      });
      actions.appendChild(inspectBtn);
    }

    const runBtn = el("button", "w-btn", "▶ Run Now");
    runBtn.type = "button";
    runBtn.disabled = Boolean(summary.running);
    runBtn.addEventListener("click", function () {
      runBtn.disabled = true;
      runBtn.textContent = "◌ Triggering…";
      hostScheduleAction("run", target);
    });
    actions.appendChild(runBtn);

    const toggleBtn = el(
      "button",
      "w-btn",
      summary.enabled ? "⏸ " + COPY.schedules.pause : "▶ " + COPY.schedules.resume
    );
    toggleBtn.type = "button";
    toggleBtn.addEventListener("click", function () {
      hostScheduleAction(summary.enabled ? "pause" : "resume", target);
    });
    actions.appendChild(toggleBtn);

    if (!summary.managed) {
      const rmBtn = el("button", "w-btn w-btn-danger", COPY.schedules.delete);
      rmBtn.type = "button";
      rmBtn.addEventListener("click", function () {
        hostScheduleAction("delete", target);
      });
      actions.appendChild(rmBtn);
    }

    return actions;
  }

  function renderSchedulesOverview(preserveScroll) {
    if (!dom.readingColumn) return;
    cancelStreamRenderRaf(activeStreamRef);
    activeStreamRef = null;
    state.viewMode = "schedules_overview";
    state.activeProjectSlug = null;
    syncSchedulesBtnActive();
    syncProjectsBtnActive();
    syncComposerState();
    codeBlocksById.clear();
    dom.readingColumn.innerHTML = "";

    if (dom.topbarTitle) {
      dom.topbarTitle.textContent = COPY.sections.schedules;
    }
    syncTopbarThreadId();

    const wrap = el("section", "schedules-view");
    const list = Array.isArray(state.schedules) ? state.schedules : [];
    const activeCount = list.filter(function (s) { return s.enabled; }).length;
    const runningCount = list.filter(function (s) { return s.running; }).length;

    const header = el("header", "schedules-header");
    const titleGroup = el("div", "schedules-title-group");
    titleGroup.appendChild(el("h1", "schedules-heading", COPY.sections.schedules));
    const subParts = [list.length + " total", activeCount + " active"];
    if (runningCount > 0) subParts.push(runningCount + " running");
    titleGroup.appendChild(el("p", "schedules-subtitle", subParts.join(" · ")));

    const headerActions = el("div", "schedules-header-actions");
    const refreshBtn = el("button", "w-btn", "↻ Refresh");
    refreshBtn.type = "button";
    refreshBtn.addEventListener("click", function () {
      hostLoadSchedules();
    });
    headerActions.appendChild(refreshBtn);

    if (state.thread && state.thread.turns && state.thread.turns.length > 0) {
      const backBtn = el("button", "w-btn w-btn-ghost", "← Back to Chat");
      backBtn.type = "button";
      backBtn.addEventListener("click", function () {
        toggleSchedulesView();
      });
      headerActions.appendChild(backBtn);
    }

    header.appendChild(titleGroup);
    header.appendChild(headerActions);
    wrap.appendChild(header);

    if (list.length === 0) {
      const empty = el("div", "schedule-card");
      empty.appendChild(
        el(
          "div",
          "w-muted",
          COPY.empty.schedules + ". Add one with `hey-computer schedule add` or in your configuration."
        )
      );
      wrap.appendChild(empty);
      dom.readingColumn.appendChild(wrap);
      return;
    }

    const cardsList = el("div", "schedules-list");
    list.forEach(function (s) {
      const card = el("article", "schedule-card" + (s.enabled ? "" : " is-paused"));
      const top = el("div", "schedule-card-top");
      const titleRow = el("div", "schedule-title-row");

      const h2 = el("h2", "schedule-card-title", s.title || s.name);
      h2.addEventListener("click", function () {
        openScheduleInspectorView(s.name || String(s.id));
      });
      titleRow.appendChild(h2);
      if (s.name && s.name !== s.title) {
        titleRow.appendChild(el("span", "schedule-slug", s.name));
      }

      const statusPill = el("span", "schedule-status-pill", s.status || (s.enabled ? "active" : "paused"));
      statusPill.dataset.status = String(s.status || (s.enabled ? "active" : "paused")).toLowerCase();
      titleRow.appendChild(statusPill);

      if (s.managed) {
        titleRow.appendChild(el("span", "schedule-managed-pill", "managed"));
      }

      top.appendChild(titleRow);
      top.appendChild(buildScheduleActionButtons(s, true));
      card.appendChild(top);

      const grid = el("div", "schedule-meta-grid");
      function addMeta(label, value) {
        const item = el("div", "schedule-meta-item");
        item.appendChild(el("span", "schedule-meta-label", label));
        item.appendChild(el("span", "schedule-meta-value", value || "—"));
        grid.appendChild(item);
      }

      const specText =
        s.humanSchedule && s.humanSchedule !== s.scheduleSpec
          ? s.humanSchedule + " (" + s.scheduleSpec + ")"
          : (s.scheduleSpec || "—");
      addMeta("Schedule", specText);
      addMeta("Mode", (s.mode || COPY.brand.ai) + (s.profile ? " · " + s.profile : ""));
      addMeta("Next Run", s.enabled ? (s.nextRunLocal || "—") : "paused");
      addMeta(
        "Last Run",
        (s.lastRunLocal || "never") +
          (s.lastStatus ? " · " + s.lastStatus : "") +
          (s.runCount > 0 ? " (" + s.runCount + " runs)" : "")
      );
      card.appendChild(grid);

      if (s.lastError) {
        card.appendChild(
          el(
            "div",
            "schedule-error-line",
            "Last error" +
              (s.consecutiveFailures > 1 ? " (" + s.consecutiveFailures + "×)" : "") +
              ": " +
              s.lastError
          )
        );
      }

      cardsList.appendChild(card);
    });

    wrap.appendChild(cardsList);
    dom.readingColumn.appendChild(wrap);

    if (pendingRestoreScrollY !== null) {
      const y = pendingRestoreScrollY;
      pendingRestoreScrollY = null;
      window.scrollTo({ top: y, behavior: "instant" });
    } else if (!preserveScroll) {
      window.scrollTo({ top: 0, behavior: "instant" });
    }
    scheduleSaveViewState(false);
  }

  function renderScheduleInspector(detail, preserveScroll) {
    if (!dom.readingColumn || !detail) return;
    cancelStreamRenderRaf(activeStreamRef);
    activeStreamRef = null;
    state.viewMode = "schedule_inspector";
    state.scheduleDetail = detail;
    const s = detail.summary || {};
    state.activeScheduleTarget = s.name || String(s.id || "");
    state.activeProjectSlug = null;
    syncSchedulesBtnActive();
    syncProjectsBtnActive();
    syncComposerState();

    codeBlocksById.clear();
    dom.readingColumn.innerHTML = "";

    if (dom.topbarTitle) {
      dom.topbarTitle.textContent = s.title || s.name || "Schedule";
    }
    syncTopbarThreadId();

    const wrap = el("section", "schedule-inspector");

    const nav = el("div", "inspector-nav");
    const allBtn = el("button", "w-btn", "← All " + COPY.sections.schedules);
    allBtn.type = "button";
    allBtn.addEventListener("click", function () {
      openSchedulesOverviewView();
    });
    nav.appendChild(allBtn);

    if (state.thread && state.thread.turns && state.thread.turns.length > 0) {
      const chatBtn = el("button", "w-btn w-btn-ghost", "Back to Chat");
      chatBtn.type = "button";
      chatBtn.addEventListener("click", function () {
        pushJumpPoint();
        stopTtsIfSpeaking();
        renderActiveThread();
        hostSyncActiveThread(
          state.thread,
          state.latestTurnId,
          (state.thread && state.thread.title) || COPY.brand.app
        );
      });
      nav.appendChild(chatBtn);
    }

    const refreshBtn = el("button", "w-btn w-btn-ghost", "↻ Refresh");
    refreshBtn.type = "button";
    refreshBtn.addEventListener("click", function () {
      hostOpenSchedule(state.activeScheduleTarget);
    });
    nav.appendChild(refreshBtn);
    wrap.appendChild(nav);

    const card = el("div", "inspector-card");
    const top = el("div", "inspector-card-top");
    const titleRow = el("div", "schedule-title-row");
    titleRow.appendChild(el("h1", "schedules-heading", s.title || s.name || "Schedule"));
    if (s.name && s.name !== s.title) {
      titleRow.appendChild(el("span", "schedule-slug", s.name));
    }
    const statusPill = el(
      "span",
      "schedule-status-pill",
      s.status || (s.enabled ? "active" : "paused")
    );
    statusPill.dataset.status = String(s.status || (s.enabled ? "active" : "paused")).toLowerCase();
    titleRow.appendChild(statusPill);
    if (s.managed) {
      titleRow.appendChild(el("span", "schedule-managed-pill", "managed"));
    }

    top.appendChild(titleRow);
    top.appendChild(buildScheduleActionButtons(s, false));
    card.appendChild(top);

    const grid = el("div", "inspector-meta-grid");
    function addMeta(label, value) {
      const item = el("div", "schedule-meta-item");
      item.appendChild(el("span", "schedule-meta-label", label));
      item.appendChild(el("span", "schedule-meta-value", value || "—"));
      grid.appendChild(item);
    }

    const specText =
      s.humanSchedule && s.humanSchedule !== s.scheduleSpec
        ? s.humanSchedule + " (" + s.scheduleSpec + ")"
        : (s.scheduleSpec || "—");
    addMeta("Schedule", specText);
    addMeta("Next Run", s.enabled ? (s.nextRunLocal || "—") : "paused");
    addMeta(
      "Last Run",
      (s.lastRunLocal || "never") + (s.lastStatus ? " · " + s.lastStatus : "")
    );
    addMeta(
      "Runs / Failures",
      String(s.runCount || 0) +
        " total" +
        (detail.maxRuns ? " / max " + detail.maxRuns : "") +
        (s.consecutiveFailures > 0 ? " · " + s.consecutiveFailures + " failing" : "")
    );
    addMeta("Mode / Profile", (s.mode || COPY.brand.ai) + (s.profile ? " · " + s.profile : ""));
    addMeta(
      "Delivery",
      "failure: " +
        (detail.failureDeliver || "notify") +
        (detail.suppressToken ? " · silent: " + detail.suppressToken : "") +
        (detail.expiresAtLocal ? " · expires " + detail.expiresAtLocal : "")
    );
    card.appendChild(grid);

    if (s.lastError) {
      card.appendChild(el("div", "schedule-error-line", "Last error: " + s.lastError));
    }

    if (detail.prompt && detail.prompt.trim()) {
      const det = el("details", "inspector-details");
      det.appendChild(el("summary", "", "▾ Prompt"));
      det.appendChild(el("pre", "inspector-pre", detail.prompt));
      card.appendChild(det);
    }

    if (detail.script && detail.script.trim()) {
      const det = el("details", "inspector-details");
      det.appendChild(el("summary", "", "▾ Pre-collector Script"));
      det.appendChild(el("pre", "inspector-pre", detail.script));
      card.appendChild(det);
    }

    const runsSection = el("div", "inspector-runs-section");
    runsSection.appendChild(
      el(
        "div",
        "inspector-runs-title",
        "Recent Runs (" + detail.recentRuns.length + ")"
      )
    );

    if (detail.recentRuns.length === 0) {
      runsSection.appendChild(el("div", "w-muted", "No runs recorded yet."));
    } else {
      const runsList = el("div", "inspector-runs-list");
      detail.recentRuns.forEach(function (run) {
        const row = el("button", "inspector-run-row");
        row.type = "button";
        const rTop = el("div", "inspector-run-top");
        const rLeft = el("div", "inspector-run-left");
        const statusText =
          run.status === "suppressed" && run.suppressedToken
            ? "suppressed · " + run.suppressedToken
            : (run.status || "completed");
        const pill = el("span", "run-status-pill", statusText);
        pill.dataset.status = String(run.status || "completed").toLowerCase();
        rLeft.appendChild(pill);
        rLeft.appendChild(el("strong", "", "#" + run.turnId));
        rLeft.appendChild(el("span", "w-muted", run.createdAt || ""));
        if (typeof run.durationMs === "number") {
          rLeft.appendChild(el("span", "w-muted", formatDurationLabel(run.durationMs)));
        }
        rTop.appendChild(rLeft);

        if (run.widgetCount > 0) {
          rTop.appendChild(
            el("span", "w-pill", run.widgetCount + (run.widgetCount === 1 ? " widget" : " widgets"))
          );
        }
        row.appendChild(rTop);

        const summaryLine =
          run.errorMessage ||
          run.headline ||
          (run.status === "suppressed" ? "Silent check passed" : "");
        if (summaryLine) {
          row.appendChild(el("div", "inspector-run-headline", summaryLine));
        }

        row.addEventListener("click", function () {
          pushJumpPoint();
          stopTtsIfSpeaking();
          hostOpenHistoryTurn(run.turnId);
        });
        runsList.appendChild(row);
      });
      runsSection.appendChild(runsList);
    }

    card.appendChild(runsSection);
    wrap.appendChild(card);

    if (detail.latestTurn) {
      const dividerLabel =
        "Latest Output" +
        (detail.latestTurn.turnId ? " · #" + detail.latestTurn.turnId : "");
      wrap.appendChild(el("div", "inspector-output-divider", dividerLabel));
      const rendered = createTurnElement(detail.latestTurn, false);
      if (isMorningBriefHeuristic(detail.latestTurn, s.title || s.name || "")) {
        rendered.article.classList.add("always-drop-cap");
      }
      wrap.appendChild(rendered.article);
    } else {
      const noOut = el("div", "schedule-card");
      noOut.appendChild(
        el("div", "w-muted", "No completed output recorded yet. Click ▶ Run Now to trigger a run.")
      );
      wrap.appendChild(noOut);
    }

    dom.readingColumn.appendChild(wrap);
    updateActivatedDayPlanDates(null);

    if (pendingRestoreScrollY !== null) {
      const y = pendingRestoreScrollY;
      pendingRestoreScrollY = null;
      window.scrollTo({ top: y, behavior: "instant" });
    } else if (!preserveScroll) {
      window.scrollTo({ top: 0, behavior: "instant" });
    }
    scheduleSaveViewState(false);
  }

  /* ------------------------------------------------------------------------
     Projects Overview & Project Detail Views (`P`, `--projects`, `--project`)
     ------------------------------------------------------------------------ */
  function unwrapProjectSummary(item) {
    if (!item || typeof item !== "object") return {};
    return item.summary && typeof item.summary === "object" ? item.summary : item;
  }

  function isActiveOrPlanningProject(summary) {
    const st = String((summary && summary.status) || "active").toLowerCase();
    return st === "active" || st === "planning";
  }

  function filterProjectsList(list, includeAll, filterQuery) {
    const q = String(filterQuery || "").trim().toLowerCase();
    return (Array.isArray(list) ? list : []).filter(function (item) {
      const s = unwrapProjectSummary(item);
      if (!includeAll && !isActiveOrPlanningProject(s)) {
        return false;
      }
      if (!q) return true;
      const hay = [
        s.title,
        s.slug,
        s.status,
        (s.repos || []).join(" "),
        (s.tags || []).join(" "),
        (s.paths || []).join(" "),
        (s.linear_project || []).join(" ")
      ]
        .join(" ")
        .toLowerCase();
      return hay.indexOf(q) !== -1;
    });
  }

  function openProjectsOverviewView() {
    pushJumpPoint();
    stopTtsIfSpeaking();
    state.viewMode = "projects_overview";
    state.activeScheduleTarget = null;
    state.activeProjectSlug = null;
    syncSchedulesBtnActive();
    syncProjectsBtnActive();
    syncComposerPlaceholder();
    renderProjectsOverview(false);
    hostLoadProjects(state.projectsIncludeAll);
    hostSyncActiveThread(state.thread, state.latestTurnId, "Projects");
  }

  function openProjectDetailView(slug) {
    const clean = String(slug || "").trim();
    if (!clean) return;
    pushJumpPoint();
    stopTtsIfSpeaking();
    state.viewMode = "project_detail";
    state.activeScheduleTarget = null;
    state.activeProjectSlug = clean;
    state.projectPagePreview = null;
    state.projectMemoryError = "";
    syncSchedulesBtnActive();
    syncProjectsBtnActive();
    syncComposerPlaceholder();
    hostOpenProject(clean);
  }

  function toggleProjectsView() {
    if (state.viewMode === "projects_overview" || state.viewMode === "project_detail") {
      pushJumpPoint();
      stopTtsIfSpeaking();
      renderActiveThread();
      hostSyncActiveThread(
        state.thread,
        state.latestTurnId,
        (state.thread && state.thread.title) || COPY.brand.app
      );
    } else {
      openProjectsOverviewView();
    }
  }

  function formatCodingSessionStatus(status) {
    return String(status || "idle").replace(/_/g, " ");
  }

  function isTerminalCodingStatus(status) {
    const st = String(status || "").toLowerCase();
    return st === "exited" || st === "failed";
  }

  function renderProjectsOverview(preserveScroll) {
    if (!dom.readingColumn) return;
    cancelStreamRenderRaf(activeStreamRef);
    activeStreamRef = null;
    state.viewMode = "projects_overview";
    state.activeScheduleTarget = null;
    state.activeProjectSlug = null;
    syncSchedulesBtnActive();
    syncProjectsBtnActive();
    syncComposerState();

    codeBlocksById.clear();
    dom.readingColumn.innerHTML = "";
    if (dom.topbarTitle) {
      dom.topbarTitle.textContent = "Projects";
    }
    syncTopbarThreadId();

    const wrap = el("section", "projects-view");
    const allList = Array.isArray(state.projects) ? state.projects : [];
    const activePlanningCount = allList.filter(function (item) {
      return isActiveOrPlanningProject(unwrapProjectSummary(item));
    }).length;
    const visibleList = filterProjectsList(allList, state.projectsIncludeAll, "");

    const header = el("header", "schedules-header");
    const titleGroup = el("div", "schedules-title-group");
    titleGroup.appendChild(el("h1", "schedules-heading", "Projects"));
    titleGroup.appendChild(
      el(
        "p",
        "schedules-subtitle",
        activePlanningCount + " active & planning · " + allList.length + " total"
      )
    );

    const headerActions = el("div", "schedules-header-actions");
    const filterToggleBtn = el(
      "button",
      "w-btn" + (state.projectsIncludeAll ? " w-btn-primary" : ""),
      state.projectsIncludeAll ? "Showing: All statuses" : "Showing: Active & Planning"
    );
    filterToggleBtn.type = "button";
    filterToggleBtn.addEventListener("click", function () {
      state.projectsIncludeAll = !state.projectsIncludeAll;
      renderProjectsOverview(true);
    });
    headerActions.appendChild(filterToggleBtn);

    const refreshBtn = el("button", "w-btn", "↻ Refresh");
    refreshBtn.type = "button";
    refreshBtn.addEventListener("click", function () {
      hostLoadProjects(state.projectsIncludeAll);
    });
    headerActions.appendChild(refreshBtn);

    if (state.thread && state.thread.turns && state.thread.turns.length > 0) {
      const backBtn = el("button", "w-btn w-btn-ghost", "← Back to Chat");
      backBtn.type = "button";
      backBtn.addEventListener("click", function () {
        toggleProjectsView();
      });
      headerActions.appendChild(backBtn);
    }

    header.appendChild(titleGroup);
    header.appendChild(headerActions);
    wrap.appendChild(header);

    if (visibleList.length === 0) {
      const empty = el("div", "schedule-card");
      empty.appendChild(
        el(
          "div",
          "w-muted",
          allList.length === 0
            ? "No Obsidian project notes found. Add `type: project` frontmatter to a vault hub note or run `hey-computer projects init`."
            : "No active or planning projects. Toggle \"Showing: Active & Planning\" to view done or archived projects."
        )
      );
      wrap.appendChild(empty);
      dom.readingColumn.appendChild(wrap);
      return;
    }

    const cardsList = el("div", "schedules-list");
    visibleList.forEach(function (item) {
      const s = unwrapProjectSummary(item);
      const statusStr = String(s.status || "active").toLowerCase();
      const card = el(
        "article",
        "schedule-card project-card" +
          (statusStr === "archived" || statusStr === "done" ? " is-paused" : "")
      );

      const top = el("div", "schedule-card-top");
      const titleRow = el("div", "schedule-title-row");
      if (s.pinned) {
        titleRow.appendChild(el("span", "project-pin-icon", "★"));
      }
      const h2 = el("h2", "schedule-card-title", s.title || s.slug);
      h2.addEventListener("click", function () {
        openProjectDetailView(s.slug);
      });
      titleRow.appendChild(h2);
      titleRow.appendChild(el("span", "schedule-slug", s.slug));

      const statusPill = el("span", "project-status-pill", statusStr);
      statusPill.dataset.projectStatus = statusStr;
      titleRow.appendChild(statusPill);

      const actions = el("div", "schedule-actions");
      const openBtn = el("button", "w-btn w-btn-primary", "Open");
      openBtn.type = "button";
      openBtn.addEventListener("click", function () {
        openProjectDetailView(s.slug);
      });
      actions.appendChild(openBtn);

      const pinBtn = el("button", "w-btn", s.pinned ? "★ Unpin" : "☆ Pin");
      pinBtn.type = "button";
      pinBtn.addEventListener("click", function () {
        hostUpdateProjectMeta({ slug: s.slug, pinned: !s.pinned });
      });
      actions.appendChild(pinBtn);

      if (s.hub_rel_path) {
        const obsBtn = el("button", "w-btn w-btn-ghost", "Obsidian ↗");
        obsBtn.type = "button";
        obsBtn.addEventListener("click", function () {
          hostOpenObsidianNote(s.hub_rel_path);
        });
        actions.appendChild(obsBtn);
      }

      top.appendChild(titleRow);
      top.appendChild(actions);
      card.appendChild(top);

      const chips = el("div", "project-chips-row");
      (s.linear_project || []).forEach(function (lp) {
        chips.appendChild(el("span", "project-meta-chip is-linear", "Linear: " + lp));
      });
      (s.repos || []).slice(0, 2).forEach(function (r) {
        chips.appendChild(el("span", "project-meta-chip is-repo", r));
      });
      (s.paths || []).slice(0, 2).forEach(function (p) {
        chips.appendChild(el("span", "project-meta-chip is-path", p));
      });
      (s.tags || []).slice(0, 4).forEach(function (tag) {
        chips.appendChild(el("span", "project-meta-chip is-tag", "#" + tag));
      });
      if (chips.childNodes.length > 0) {
        card.appendChild(chips);
      }

      const foot = el("div", "project-card-footer");
      const threadCount = Number(item.threadCount || item.thread_count || 0);
      const codingCount = Number(item.activeCodingCount || item.active_coding_count || 0);
      const counts = [];
      counts.push(threadCount + (threadCount === 1 ? " conversation" : " conversations"));
      if (codingCount > 0) {
        counts.push(codingCount + " active coding");
      }
      foot.appendChild(el("span", "w-muted", counts.join(" · ")));
      if (s.hub_rel_path) {
        foot.appendChild(el("span", "w-muted project-path-hint", s.hub_rel_path));
      }
      card.appendChild(foot);

      cardsList.appendChild(card);
    });

    wrap.appendChild(cardsList);
    dom.readingColumn.appendChild(wrap);

    if (pendingRestoreScrollY !== null) {
      const y = pendingRestoreScrollY;
      pendingRestoreScrollY = null;
      window.scrollTo({ top: y, behavior: "instant" });
    } else if (!preserveScroll) {
      window.scrollTo({ top: 0, behavior: "instant" });
    }
    scheduleSaveViewState(false);
  }

  function updateProjectMemoryMeterUi() {
    if (!dom.projectMemoryTextarea || !state.projectDetail) return;
    const mem = state.projectDetail.memory || {};
    const maxChars = Number(mem.target_max_chars || mem.max_chars || 6000);
    const normalized = String(dom.projectMemoryTextarea.value || "").replace(/\r\n/g, "\n").trim();
    const usedChars = Array.from(normalized).length;
    const over = maxChars > 0 && usedChars > maxChars;
    if (dom.projectMemoryMeterText) {
      dom.projectMemoryMeterText.textContent = usedChars + " / " + maxChars + " chars";
      dom.projectMemoryMeterText.classList.toggle("is-over", over);
    }
    if (dom.projectMemoryMeterFill) {
      const pct = maxChars > 0 ? Math.min(100, Math.round((usedChars / maxChars) * 100)) : 0;
      dom.projectMemoryMeterFill.style.width = pct + "%";
      dom.projectMemoryMeterFill.classList.toggle("is-over", over);
    }
    if (dom.projectMemorySaveBtn) {
      dom.projectMemorySaveBtn.disabled = Boolean(state.projectMemorySaving);
      dom.projectMemorySaveBtn.textContent = state.projectMemorySaving
        ? "Saving…"
        : "Save Memory (Ctrl+S)";
    }
    if (dom.projectMemoryErrorBanner) {
      if (state.projectMemoryError) {
        dom.projectMemoryErrorBanner.hidden = false;
        dom.projectMemoryErrorBanner.textContent = state.projectMemoryError;
      } else {
        dom.projectMemoryErrorBanner.hidden = true;
        dom.projectMemoryErrorBanner.textContent = "";
      }
    }
  }

  function saveProjectMemoryFromEditor() {
    if (!dom.projectMemoryTextarea || !state.projectDetail || state.projectMemorySaving) return;
    const slug = state.projectDetail.summary && state.projectDetail.summary.slug;
    if (!slug) return;
    state.projectMemorySaving = true;
    state.projectMemoryError = "";
    updateProjectMemoryMeterUi();
    if (!hostSaveProjectMemory(slug, dom.projectMemoryTextarea.value)) {
      state.projectMemorySaving = false;
      state.projectMemoryError = HOST_BRIDGE_UNAVAILABLE;
      updateProjectMemoryMeterUi();
      showToast(HOST_BRIDGE_UNAVAILABLE, "error");
    }
  }

  function renderProjectDetail(detail, preserveScroll) {
    if (!dom.readingColumn || !detail) return;
    cancelStreamRenderRaf(activeStreamRef);
    activeStreamRef = null;
    state.viewMode = "project_detail";
    state.projectDetail = detail;
    const s = detail.summary || {};
    state.activeProjectSlug = s.slug || null;
    state.activeScheduleTarget = null;
    syncSchedulesBtnActive();
    syncProjectsBtnActive();
    syncComposerState();

    codeBlocksById.clear();
    dom.readingColumn.innerHTML = "";
    dom.projectMemoryTextarea = null;
    dom.projectMemoryMeterText = null;
    dom.projectMemoryMeterFill = null;
    dom.projectMemorySaveBtn = null;
    dom.projectMemoryErrorBanner = null;

    if (dom.topbarTitle) {
      dom.topbarTitle.textContent = s.title || s.slug || "Project";
    }
    syncTopbarThreadId();

    const wrap = el("section", "project-detail");

    /* 1. Top Nav Bar */
    const nav = el("div", "inspector-nav");
    const allBtn = el("button", "w-btn", "← All Projects");
    allBtn.type = "button";
    allBtn.addEventListener("click", function () {
      openProjectsOverviewView();
    });
    nav.appendChild(allBtn);

    if (state.thread && state.thread.turns && state.thread.turns.length > 0) {
      const chatBtn = el("button", "w-btn w-btn-ghost", "Back to Chat");
      chatBtn.type = "button";
      chatBtn.addEventListener("click", function () {
        pushJumpPoint();
        stopTtsIfSpeaking();
        renderActiveThread();
        hostSyncActiveThread(
          state.thread,
          state.latestTurnId,
          (state.thread && state.thread.title) || COPY.brand.app
        );
      });
      nav.appendChild(chatBtn);
    }

    const refreshBtn = el("button", "w-btn w-btn-ghost", "↻ Refresh");
    refreshBtn.type = "button";
    refreshBtn.addEventListener("click", function () {
      if (s.slug) hostOpenProject(s.slug);
    });
    nav.appendChild(refreshBtn);
    wrap.appendChild(nav);

    /* 2. Editorial Header Card */
    const headerCard = el("div", "inspector-card project-header-card");
    const headerTop = el("div", "inspector-card-top");
    const titleRow = el("div", "schedule-title-row");
    titleRow.appendChild(el("h1", "schedules-heading", s.title || s.slug || "Project"));
    if (s.slug) {
      titleRow.appendChild(el("span", "schedule-slug", s.slug));
    }
    if (s.completed_at) {
      titleRow.appendChild(el("span", "w-pill", "Done " + s.completed_at));
    }

    const controls = el("div", "schedule-actions");
    const statusSelect = el("select", "project-status-select");
    statusSelect.setAttribute("aria-label", "Project status");
    ["planning", "active", "done", "archived"].forEach(function (st) {
      const opt = el("option", "", st);
      opt.value = st;
      if (String(s.status || "active").toLowerCase() === st) {
        opt.selected = true;
      }
      statusSelect.appendChild(opt);
    });
    statusSelect.addEventListener("change", function () {
      hostUpdateProjectMeta({ slug: s.slug, status: statusSelect.value });
    });
    controls.appendChild(statusSelect);

    const pinBtn = el(
      "button",
      "w-btn" + (s.pinned ? " w-btn-primary" : ""),
      s.pinned ? "★ Pinned" : "☆ Pin"
    );
    pinBtn.type = "button";
    pinBtn.addEventListener("click", function () {
      hostUpdateProjectMeta({ slug: s.slug, pinned: !s.pinned });
    });
    controls.appendChild(pinBtn);

    if (s.hub_rel_path) {
      const obsBtn = el("button", "w-btn", "Open in Obsidian ↗");
      obsBtn.type = "button";
      obsBtn.addEventListener("click", function () {
        hostOpenObsidianNote(s.hub_rel_path);
      });
      controls.appendChild(obsBtn);
    }

    headerTop.appendChild(titleRow);
    headerTop.appendChild(controls);
    headerCard.appendChild(headerTop);

    const chips = el("div", "project-chips-row");
    (s.linear_project || []).forEach(function (lp) {
      chips.appendChild(el("span", "project-meta-chip is-linear", "Linear: " + lp));
    });
    (s.linear_issues || []).forEach(function (li) {
      chips.appendChild(el("span", "project-meta-chip is-linear", li));
    });
    (s.repos || []).forEach(function (r) {
      chips.appendChild(el("span", "project-meta-chip is-repo", r));
    });
    (s.paths || []).forEach(function (p) {
      chips.appendChild(el("span", "project-meta-chip is-path", p));
    });
    (s.tags || []).forEach(function (tag) {
      chips.appendChild(el("span", "project-meta-chip is-tag", "#" + tag));
    });
    if (chips.childNodes.length > 0) {
      headerCard.appendChild(chips);
    }
    wrap.appendChild(headerCard);

    /* 3. Concise Hub Note Section */
    const hubCard = el("div", "inspector-card project-section-card");
    const hubHead = el("div", "project-section-head");
    hubHead.appendChild(el("h2", "project-section-title", "Hub Note"));
    if (s.hub_rel_path) {
      hubHead.appendChild(el("span", "w-muted", s.hub_rel_path));
    }
    hubCard.appendChild(hubHead);

    if (detail.hubHtml && detail.hubHtml.trim()) {
      const hubBody = el("div", "project-hub-body");
      hubBody.innerHTML = ensureMarkdownWrapper(detail.hubHtml, "");
      hydrateTurnContent(hubBody, "proj-hub-" + (s.slug || "note"));
      hubCard.appendChild(hubBody);
    } else {
      hubCard.appendChild(
        el("div", "w-muted", "This Obsidian hub note has no body content yet.")
      );
    }
    wrap.appendChild(hubCard);

    /* 4. Linked Pages Section + Expandable Preview */
    const subpages = Array.isArray(detail.subpages) ? detail.subpages : [];
    if (subpages.length > 0 || (state.projectPagePreview && state.projectPagePreview.slug === s.slug)) {
      const pagesCard = el("div", "inspector-card project-section-card");
      const pagesHead = el("div", "project-section-head");
      pagesHead.appendChild(
        el("h2", "project-section-title", "Linked Pages (" + subpages.length + ")")
      );
      if (s.project_dir_rel) {
        pagesHead.appendChild(el("span", "w-muted", s.project_dir_rel + "/"));
      }
      pagesCard.appendChild(pagesHead);

      const pagesList = el("div", "project-subpages-list");
      subpages.forEach(function (sp) {
        const isActive =
          state.projectPagePreview &&
          state.projectPagePreview.slug === s.slug &&
          state.projectPagePreview.relPath === sp.rel_path;
        const row = el("button", "inspector-run-row project-subpage-row" + (isActive ? " is-active" : ""));
        row.type = "button";
        const rTop = el("div", "inspector-run-top");
        rTop.appendChild(el("strong", "", sp.title || sp.name));
        rTop.appendChild(el("span", "w-muted", sp.rel_path || sp.name));
        row.appendChild(rTop);
        row.addEventListener("click", function () {
          if (isActive) {
            state.projectPagePreview = null;
            renderProjectDetail(state.projectDetail, true);
          } else {
            hostPreviewProjectPage(s.slug, sp.rel_path);
          }
        });
        pagesList.appendChild(row);
      });
      pagesCard.appendChild(pagesList);

      if (state.projectPagePreview && state.projectPagePreview.slug === s.slug) {
        const previewPanel = el("div", "project-subpage-preview");
        const prevHead = el("div", "project-subpage-preview-head");
        const prevTitleGroup = el("div", "schedule-title-row");
        prevTitleGroup.appendChild(
          el("strong", "", state.projectPagePreview.title || "Page Preview")
        );
        prevTitleGroup.appendChild(
          el("span", "w-muted", state.projectPagePreview.relPath || "")
        );
        const prevActions = el("div", "schedule-actions");
        if (state.projectPagePreview.relPath) {
          const openSubBtn = el("button", "w-btn", "Open in Obsidian ↗");
          openSubBtn.type = "button";
          openSubBtn.addEventListener("click", function () {
            hostOpenObsidianNote(state.projectPagePreview.relPath);
          });
          prevActions.appendChild(openSubBtn);
        }
        const closePrevBtn = el("button", "w-btn w-btn-ghost", "× Close");
        closePrevBtn.type = "button";
        closePrevBtn.addEventListener("click", function () {
          state.projectPagePreview = null;
          renderProjectDetail(state.projectDetail, true);
        });
        prevActions.appendChild(closePrevBtn);
        prevHead.appendChild(prevTitleGroup);
        prevHead.appendChild(prevActions);
        previewPanel.appendChild(prevHead);

        const prevBody = el("div", "project-subpage-preview-body");
        prevBody.innerHTML = ensureMarkdownWrapper(state.projectPagePreview.html, "");
        hydrateTurnContent(prevBody, "proj-sub-" + (s.slug || "page"));
        previewPanel.appendChild(prevBody);
        pagesCard.appendChild(previewPanel);
      }

      wrap.appendChild(pagesCard);
    }

    /* 5. Project Memory Editor + Coding Config Strip */
    const memCard = el("div", "inspector-card project-section-card project-memory-card");
    const mem = detail.memory || {};
    const memHead = el("div", "memory-meta-row");
    const memTitleWrap = el("div", "schedule-title-row");
    memTitleWrap.appendChild(el("h2", "project-section-title", "Project Memory"));
    if (mem.target_file) {
      memTitleWrap.appendChild(el("span", "memory-path", String(mem.target_file)));
    }
    const memMeterText = el("div", "memory-meter-text", "");
    memHead.appendChild(memTitleWrap);
    memHead.appendChild(memMeterText);
    memCard.appendChild(memHead);

    const memMeter = el("div", "memory-meter");
    const memMeterFill = el("div", "memory-meter-fill");
    memMeter.appendChild(memMeterFill);
    memCard.appendChild(memMeter);

    const memErr = el("div", "memory-error-banner");
    memErr.hidden = true;
    memCard.appendChild(memErr);

    const memTa = el("textarea", "memory-editor-textarea project-memory-textarea");
    memTa.spellcheck = false;
    memTa.rows = 7;
    memTa.placeholder = "## Architecture & Decisions\n- Key facts scoped only to this project";
    memTa.value = String(mem.target_content || "");
    memTa.addEventListener("input", function () {
      updateProjectMemoryMeterUi();
    });
    memTa.addEventListener("keydown", function (ev) {
      if ((ev.ctrlKey || ev.metaKey) && ev.key.toLowerCase() === "s") {
        ev.preventDefault();
        ev.stopPropagation();
        saveProjectMemoryFromEditor();
      }
    });
    memCard.appendChild(memTa);

    const memActions = el("div", "memory-actions-row");
    memActions.appendChild(
      el("span", "w-muted", "Independent budget — never shared with global memory")
    );
    const memSaveBtn = el("button", "w-btn w-btn-primary", "Save Memory (Ctrl+S)");
    memSaveBtn.type = "button";
    memSaveBtn.addEventListener("click", function () {
      saveProjectMemoryFromEditor();
    });
    memActions.appendChild(memSaveBtn);
    memCard.appendChild(memActions);

    dom.projectMemoryTextarea = memTa;
    dom.projectMemoryMeterText = memMeterText;
    dom.projectMemoryMeterFill = memMeterFill;
    dom.projectMemorySaveBtn = memSaveBtn;
    dom.projectMemoryErrorBanner = memErr;
    updateProjectMemoryMeterUi();

    /* Agent Config Strip */
    const agent = detail.agent || {};
    const docs = Array.isArray(detail.docs) ? detail.docs : [];
    const agentStrip = el("div", "project-agent-strip");
    const cliVal = agent.preferred_cli || "agy";
    const cliBadge = el("span", "coding-cli-badge", "CLI: " + cliVal);
    cliBadge.dataset.cli = String(cliVal).toLowerCase();
    agentStrip.appendChild(cliBadge);
    if (agent.default_cwd) {
      agentStrip.appendChild(el("span", "project-meta-chip is-path", "CWD: " + agent.default_cwd));
    }
    (agent.routing_tags || []).forEach(function (rt) {
      agentStrip.appendChild(el("span", "project-meta-chip is-tag", "route:" + rt));
    });
    docs.forEach(function (docName) {
      agentStrip.appendChild(el("span", "project-meta-chip is-doc", "doc: " + docName));
    });
    memCard.appendChild(agentStrip);

    if (agent.workflow_instructions && String(agent.workflow_instructions).trim()) {
      const wfDet = el("details", "inspector-details");
      wfDet.appendChild(el("summary", "", "▾ Workflow Instructions"));
      wfDet.appendChild(el("pre", "inspector-pre", String(agent.workflow_instructions)));
      memCard.appendChild(wfDet);
    }
    wrap.appendChild(memCard);

    /* 6. Linked Coding Sessions Section */
    const sessions = Array.isArray(detail.codingSessions) ? detail.codingSessions : [];
    const codingCard = el("div", "inspector-card project-section-card");
    const codingHead = el("div", "project-section-head");
    codingHead.appendChild(
      el("h2", "project-section-title", "Coding Sessions (" + sessions.length + ")")
    );
    codingCard.appendChild(codingHead);

    if (sessions.length === 0) {
      codingCard.appendChild(
        el("div", "w-muted", "No orchestrated coding sessions linked to this project yet.")
      );
    } else {
      const sessList = el("div", "inspector-runs-list");
      sessions.forEach(function (sess) {
        const row = el("div", "coding-session-row");
        const topRow = el("div", "inspector-run-top");
        const left = el("div", "inspector-run-left");

        const cBadge = el("span", "coding-cli-badge", sess.cli || "agy");
        cBadge.dataset.cli = String(sess.cli || "agy").toLowerCase();
        left.appendChild(cBadge);

        const stStr = String(sess.status || "idle").toLowerCase();
        const stPill = el("span", "coding-status-pill", formatCodingSessionStatus(stStr));
        stPill.dataset.codingStatus = stStr;
        left.appendChild(stPill);

        const ownerStr = String(sess.owner || "orchestrator").toLowerCase();
        const ownerPill = el("span", "coding-owner-pill", "owner: " + ownerStr);
        ownerPill.dataset.owner = ownerStr;
        left.appendChild(ownerPill);

        left.appendChild(el("strong", "", sess.title || sess.id));
        topRow.appendChild(left);

        const sessActions = el("div", "schedule-actions");
        if (!isTerminalCodingStatus(stStr)) {
          if (ownerStr === "orchestrator") {
            const toBtn = el("button", "w-btn w-btn-primary", "Takeover");
            toBtn.type = "button";
            toBtn.title = COPY.coding.takeover;
            toBtn.addEventListener("click", function () {
              toBtn.disabled = true;
              toBtn.textContent = "Handing off…";
              hostCodingTakeover(sess.id);
            });
            sessActions.appendChild(toBtn);
          } else if (ownerStr === "user") {
            const hbBtn = el("button", "w-btn w-btn-primary", "Handback");
            hbBtn.type = "button";
            hbBtn.title = COPY.coding.handback;
            hbBtn.addEventListener("click", function () {
              hbBtn.disabled = true;
              hbBtn.textContent = "Handing back…";
              hostCodingHandback(sess.id);
            });
            sessActions.appendChild(hbBtn);
          }
        }
        topRow.appendChild(sessActions);
        row.appendChild(topRow);

        if (sess.cwd) {
          row.appendChild(el("div", "w-muted", sess.cwd));
        }
        const summaryText = sess.last_error || sess.last_summary || "";
        if (summaryText) {
          row.appendChild(
            el(
              "div",
              sess.last_error ? "schedule-error-line" : "inspector-run-headline",
              summaryText
            )
          );
        }
        sessList.appendChild(row);
      });
      codingCard.appendChild(sessList);
    }
    wrap.appendChild(codingCard);

    /* 7. Project Conversations Section */
    const threads = Array.isArray(detail.threads) ? detail.threads : [];
    const threadsCard = el("div", "inspector-card project-section-card");
    const threadsHead = el("div", "project-section-head");
    threadsHead.appendChild(
      el(
        "h2",
        "project-section-title",
        "Project " + COPY.sections.conversations + " (" + threads.length + ")"
      )
    );
    threadsCard.appendChild(threadsHead);

    if (threads.length === 0) {
      threadsCard.appendChild(
        el(
          "div",
          "w-muted",
          "No conversations scoped to this project yet. Use the composer below to ask " +
            COPY.brand.ai +
            " in " +
            (s.slug || "this project") +
            "."
        )
      );
    } else {
      const threadsList = el("div", "inspector-runs-list");
      threads.forEach(function (entry) {
        const entryTurnId = parsePositiveTurnId(entry.turnId || entry.turn_id || entry.id);
        const row = el("button", "inspector-run-row");
        row.type = "button";
        const rTop = el("div", "inspector-run-top");
        const rLeft = el("div", "inspector-run-left");
        rLeft.appendChild(
          el("strong", "", entry.title || entry.prompt || ("Turn #" + (entryTurnId || "")))
        );
        const bText = entry.profile || entry.badge || entry.lane || "default";
        const badge = el("span", "profile-badge", bText);
        badge.dataset.badge = String(bText).toLowerCase();
        rLeft.appendChild(badge);
        rTop.appendChild(rLeft);
        if (entry.createdAt) {
          rTop.appendChild(el("span", "w-muted", entry.createdAt));
        }
        row.appendChild(rTop);
        const snip = entry.snippet || entry.answerSnippet || "";
        if (snip) {
          row.appendChild(el("div", "inspector-run-headline", snip));
        }
        row.addEventListener("click", function () {
          if (entryTurnId !== null) {
            pushJumpPoint();
            stopTtsIfSpeaking();
            hostOpenHistoryTurn(entryTurnId);
          }
        });
        threadsList.appendChild(row);
      });
      threadsCard.appendChild(threadsList);
    }
    wrap.appendChild(threadsCard);

    dom.readingColumn.appendChild(wrap);

    if (pendingRestoreScrollY !== null) {
      const y = pendingRestoreScrollY;
      pendingRestoreScrollY = null;
      window.scrollTo({ top: y, behavior: "instant" });
    } else if (!preserveScroll) {
      window.scrollTo({ top: 0, behavior: "instant" });
    }
    scheduleSaveViewState(false);
  }

  /* ------------------------------------------------------------------------
     Follow-Up Prompt & Live Socket Streaming Engine
     ------------------------------------------------------------------------ */
  function clearEmptyPlaceholder() {
    if (!dom.readingColumn) return;
    const empty = dom.readingColumn.querySelector(".empty-state");
    if (empty) empty.remove();
  }

  function upsertTurnInActiveThread(turn) {
    if (!state.thread) return;
    if (!Array.isArray(state.thread.turns)) {
      state.thread.turns = [];
    }
    const tid = parsePositiveTurnId(turn && (turn.turnId || turn.id));
    if (tid !== null) {
      const idx = state.thread.turns.findIndex(function (t) {
        return parsePositiveTurnId(t && (t.turnId || t.id)) === tid;
      });
      if (idx >= 0) {
        state.thread.turns[idx] = turn;
        return;
      }
    }
    state.thread.turns.push(turn);
  }

  function cleanupActiveStreamCard(nextStatus) {
    if (!activeStreamRef) return;
    const prev = activeStreamRef;
    cancelStreamRenderRaf(prev);
    prev.pendingHtml = null;
    if (prev.refs.streamIndicator) {
      prev.refs.streamIndicator.remove();
    }
    if (prev.refs.cancelBtn) {
      prev.refs.cancelBtn.remove();
    }
    if (prev.refs.questionWrap) {
      renderTurnQuestionBanner(prev.refs.questionWrap, null);
    }
    if (prev.refs.queuedWrap) {
      renderTurnQueuedInbox(prev.refs.queuedWrap, []);
    }
    prev.turn.status = nextStatus || "cancelled";
    prev.turn.pendingQuestion = null;
    prev.turn.queuedMessages = [];
    if (prev.turn.turnId !== null) {
      upsertTurnInActiveThread(prev.turn);
    } else if (
      !prev.rawBuffer &&
      (!Array.isArray(prev.turn.statusNotes) || prev.turn.statusNotes.length === 0)
    ) {
      prev.refs.article.remove();
    }
    activeStreamRef = null;
  }

  function mountOptimisticStreamingTurn(cleanText, opts) {
    const options = opts || {};
    const profile = options.profile || "";
    const hidePrompt = Boolean(options.hidePrompt);
    const projectSlug = options.projectSlug || null;
    const convId = options.conversationId || null;
    const initialThinking = thinkingLabelForProfile(profile);
    const tempTurn = {
      id: "stream-" + Date.now(),
      turnId: null,
      conversationId: convId,
      prompt: cleanText,
      hidePrompt: hidePrompt,
      badge: profile || "default",
      profile: profile || "",
      lane: "thread",
      origin: "typed",
      status: "running",
      projectSlug: projectSlug,
      durationMs: null,
      denied: [],
      readingTime: "",
      createdAt: "Just now",
      widgets: [],
      toolCalls: [],
      toolIcons: [],
      statusNotes: [],
      pendingQuestion: null,
      queuedMessages: [],
      html:
        '<div class="markdown-content"><p><em>' +
        escapeHtml(initialThinking) +
        "</em></p></div>",
      markdown: ""
    };

    const refs = createTurnElement(tempTurn, true);
    dom.readingColumn.appendChild(refs.article);
    activeStreamRef = {
      turn: tempTurn,
      refs: refs,
      boundId: null,
      conversationId: convId,
      rawBuffer: ""
    };
    syncComposerState();
    showTurn(refs);
    followTurn(refs);
    return activeStreamRef;
  }

  function sendQueuePrompt(text, opts) {
    const cleanText = String(text || "").trim();
    if (!cleanText) return;
    const options = opts && typeof opts === "object" ? opts : {};
    const convId = resolveActiveConversationId();
    if (!convId) {
      window.sendPrompt(cleanText, options);
      return;
    }

    if (state.viewMode !== "thread") {
      pushJumpPoint();
      renderActiveThread(null, { preserveScroll: true });
    }

    const profile = options.profile || "";
    const effectiveProject =
      options.project || options.projectSlug || options.project_slug ||
      (state.thread && state.thread.projectSlug) || null;

    if (activeStreamRef && activeStreamRef.turn) {
      if (!Array.isArray(activeStreamRef.turn.queuedMessages)) {
        activeStreamRef.turn.queuedMessages = [];
      }
      activeStreamRef.turn.queuedMessages.push({
        _optimistic: true,
        at_ms: Date.now(),
        from: "user",
        text: cleanText
      });
      renderTurnQueuedInbox(
        activeStreamRef.refs.queuedWrap,
        activeStreamRef.turn.queuedMessages
      );
      if (activeStreamRef.refs.queuedWrap) {
        activeStreamRef.refs.queuedWrap.scrollIntoView({ behavior: "instant", block: "nearest" });
      }
    }

    if (!hostQueuePrompt({
      conversationId: convId,
      prompt: cleanText,
      text: cleanText,
      profile: profile || undefined,
      project: effectiveProject || undefined
    })) {
      handleQueuePromptError();
      showToast(HOST_BRIDGE_UNAVAILABLE, "error");
    }
  }

  function sendSteerPrompt(text, opts) {
    const cleanText = String(text || "").trim();
    if (!cleanText) return;
    const options = opts && typeof opts === "object" ? opts : {};
    const convId = resolveActiveConversationId();
    if (!convId) {
      window.sendPrompt(cleanText, options);
      return;
    }

    if (state.viewMode !== "thread") {
      pushJumpPoint();
      renderActiveThread(null, { preserveScroll: true });
    }
    cleanupActiveStreamCard("cancelled");
    clearEmptyPlaceholder();

    const profile = options.profile || "";
    const effectiveProject =
      options.project || options.projectSlug || options.project_slug ||
      (state.thread && state.thread.projectSlug) || null;

    mountOptimisticStreamingTurn(cleanText, {
      profile: profile,
      hidePrompt: isSyntheticSystemPrompt(cleanText),
      projectSlug: effectiveProject,
      conversationId: convId
    });

    if (!hostSteerPrompt({
      conversationId: convId,
      replyTo: convId,
      prompt: cleanText,
      text: cleanText,
      profile: profile || undefined,
      project: effectiveProject || undefined
    })) {
      window.__hcDispatch({
        type: "stream_error",
        message: HOST_BRIDGE_UNAVAILABLE
      });
    }
  }

  /* A card in this conversation was told to start a turn, and the daemon has not answered yet. A
     message sent now would run into that turn. */
  function cardStartsTurn() {
    if (activeStreamRef || !window.HCCards || !window.HCCards.starting()) return false;
    showToast("The card is starting an answer. Send this in a moment.", "warn");
    return true;
  }

  window.sendPrompt = function (text, opts) {
    const cleanText = String(text || "").trim();
    if (!cleanText) return;
    const options = opts && typeof opts === "object" ? opts : {};
    if (activeStreamRef && !options.interrupt) {
      showToast("Wait for the current answer to finish streaming", "warn");
      return;
    }

    const profile = options.profile || "";
    const isNew = Boolean(options.new);
    if (!isNew && cardStartsTurn()) return;
    const projectSlug =
      options.project || options.projectSlug || options.project_slug || null;

    if (isNew) {
      cleanupActiveStreamCard("cancelled");
      pushJumpPoint();
      state.thread = {
        id: "stream-" + Date.now(),
        title: cleanText.slice(0, 68),
        badge: profile || "default",
        createdAt: "Just now",
        projectSlug: projectSlug || null,
        activeConversationId: null,
        dropCapHint: dropCapEnabled,
        turns: []
      };
      state.latestTurnId = null;
      renderActiveThread(null, { preserveScroll: false });
    } else if (state.viewMode !== "thread") {
      pushJumpPoint();
      renderActiveThread(null, { preserveScroll: true });
    } else if (options.interrupt && activeStreamRef) {
      cleanupActiveStreamCard("cancelled");
    }

    const explicitReplyTo = isNew ? null : parsePositiveTurnId(options.replyTo);
    const replyTo = isNew
      ? null
      : (explicitReplyTo !== null ? explicitReplyTo : state.latestTurnId);
    const hidePrompt = Boolean(
      options.hidePrompt || options.hide_prompt || isSyntheticSystemPrompt(cleanText)
    );

    clearEmptyPlaceholder();

    const effectiveProject =
      projectSlug || (state.thread && state.thread.projectSlug) || null;
    mountOptimisticStreamingTurn(cleanText, {
      profile: profile,
      hidePrompt: hidePrompt,
      projectSlug: effectiveProject,
      conversationId: isNew ? null : (resolveActiveConversationId() || replyTo)
    });

    const payload = {
      prompt: cleanText,
      text: cleanText,
      new: isNew || undefined,
      interrupt: options.interrupt ? true : undefined,
      project: projectSlug || undefined,
      hidePrompt: hidePrompt || undefined,
      profile: profile || undefined,
      replyTo: replyTo !== null ? replyTo : undefined
    };

    if (nativeSendPrompt) {
      nativeSendPrompt(payload);
      return;
    }
    if (hostPost({ type: "send_prompt", ...payload })) {
      return;
    }

    window.__hcDispatch({
      type: "stream_error",
      message: HOST_BRIDGE_UNAVAILABLE
    });
  };

  if (rawHost) {
    rawHost.sendPrompt = window.sendPrompt;
  }

  function hideActiveStreamPromptBox() {
    if (!activeStreamRef) return;
    activeStreamRef.turn.hidePrompt = true;
    if (activeStreamRef.refs.promptBox) {
      activeStreamRef.refs.promptBox.remove();
      activeStreamRef.refs.promptBox = null;
    }
    if (activeStreamRef.refs.header) {
      activeStreamRef.refs.header.classList.add("turn-header-no-prompt");
    }
  }

  function handleStreamSnapshot(ev) {
    if (!ev || typeof ev !== "object") return;
    const convId = parsePositiveTurnId(ev.conversationId || ev.conversation_id);
    const turnId = parsePositiveTurnId(ev.turnId || ev.turn_id || ev.id);
    const evHidePrompt = Boolean(
      ev.hidePrompt || ev.hide_prompt || isSyntheticSystemPrompt(ev.prompt)
    );

    if (state.viewMode !== "thread") {
      pushJumpPoint();
      renderActiveThread(null, { preserveScroll: true });
    }
    if (!state.thread) {
      state.thread = {
        id: convId ? ("thread-" + convId) : ("stream-" + Date.now()),
        title: String(ev.prompt || COPY.brand.app).slice(0, 68),
        badge: ev.profile || "default",
        createdAt: "Just now",
        projectSlug: ev.projectSlug || ev.project_slug || null,
        activeConversationId: convId,
        dropCapHint: dropCapEnabled,
        turns: []
      };
    }

    const snapTurn = normalizeTurn(
      {
        id: turnId !== null ? String(turnId) : (ev.id || ("stream-" + Date.now())),
        turnId: turnId,
        conversationId: convId,
        prompt: ev.prompt || "",
        hidePrompt: evHidePrompt,
        badge: ev.profile || "default",
        profile: ev.profile || "",
        lane: "thread",
        origin: "typed",
        status: ev.status || "running",
        projectSlug: ev.projectSlug || ev.project_slug || state.thread.projectSlug || null,
        widgets: Array.isArray(ev.widgets) ? ev.widgets : [],
        statusNotes: Array.isArray(ev.statusNotes || ev.status_notes)
          ? (ev.statusNotes || ev.status_notes)
          : [],
        pendingQuestion: ev.pendingQuestion || ev.pending_question || null,
        queuedMessages: Array.isArray(ev.queuedMessages || ev.queued_messages)
          ? (ev.queuedMessages || ev.queued_messages)
          : [],
        markdown: ev.markdown || "",
        html: ev.html || ""
      },
      0,
      {
        id: state.thread.id || "stream",
        projectSlug: state.thread.projectSlug || null,
        dropCapHint: dropCapEnabled
      }
    );

    const statusLabel = streamStatusLabelForTurn(snapTurn, ev.progress);
    const incomingId = snapTurn.id;

    if (
      activeStreamRef &&
      (!activeStreamRef.boundId ||
        String(activeStreamRef.boundId) === String(incomingId) ||
        (turnId !== null && activeStreamRef.turn && activeStreamRef.turn.turnId === turnId))
    ) {
      cancelStreamRenderRaf(activeStreamRef);
      activeStreamRef.pendingHtml = null;
      activeStreamRef.boundId = String(incomingId);
      activeStreamRef.conversationId = convId || activeStreamRef.conversationId;
      const t = activeStreamRef.turn;
      t.id = String(incomingId);
      if (turnId !== null) t.turnId = turnId;
      if (convId !== null) t.conversationId = convId;
      t.status = snapTurn.status;
      if (snapTurn.prompt) {
        t.prompt = snapTurn.prompt;
        if (activeStreamRef.refs.promptBox) {
          const textEl = activeStreamRef.refs.promptBox.querySelector(".turn-prompt-text");
          if (textEl) textEl.textContent = cleanDisplayPrompt(snapTurn.prompt);
        }
      }
      if (evHidePrompt) {
        hideActiveStreamPromptBox();
      }
      if (snapTurn.profile) {
        t.profile = snapTurn.profile;
        t.badge = snapTurn.profile;
      }
      if (snapTurn.projectSlug) {
        t.projectSlug = snapTurn.projectSlug;
        if (activeStreamRef.refs.renderProjectBadge) {
          activeStreamRef.refs.renderProjectBadge(snapTurn.projectSlug);
        }
      }
      t.statusNotes = snapTurn.statusNotes;
      t.pendingQuestion = snapTurn.pendingQuestion;
      t.queuedMessages = snapTurn.queuedMessages;
      t.markdown = snapTurn.markdown;
      t.html = snapTurn.html;
      activeStreamRef.rawBuffer = snapTurn.markdown;
      activeStreamRef.refs.article.dataset.turnId = String(incomingId);

      if (snapTurn.markdown) {
        replaceBodyHtml(activeStreamRef.refs.body, snapTurn.html);
        hydrateTurnContent(activeStreamRef.refs.body, t.id);
      } else {
        activeStreamRef.refs.body.innerHTML =
          '<div class="markdown-content"><p><em>' +
          escapeHtml(statusLabel) +
          "</em></p></div>";
      }

      if (Array.isArray(ev.widgets) && window.HCWidgets) {
        t.widgets = ev.widgets;
        if (typeof window.HCWidgets.mountTurnWidgets === "function") {
          window.HCWidgets.mountTurnWidgets(
            activeStreamRef.refs.body,
            activeStreamRef.refs.widgetsWrap,
            ev.widgets,
            null,
            t.turnId || t.id
          );
        } else {
          activeStreamRef.refs.widgetsWrap.innerHTML = "";
          ev.widgets.forEach(function (w) {
            activeStreamRef.refs.widgetsWrap.appendChild(window.HCWidgets.renderWidget(w));
          });
        }
      }
      renderTurnActivityLog(activeStreamRef.refs.activityWrap, t.statusNotes, {
        thinking: isTurnActivelyThinking(t)
      });
      renderTurnQuestionBanner(activeStreamRef.refs.questionWrap, t);
      renderTurnQueuedInbox(activeStreamRef.refs.queuedWrap, t.queuedMessages);
      populateTurnInfoStrip(activeStreamRef.refs.infoStrip, t);
      if (activeStreamRef.refs.streamStatusSpan) {
        activeStreamRef.refs.streamStatusSpan.textContent = statusLabel;
      }
      syncActiveStreamIndicator(activeStreamRef);
    } else {
      if (activeStreamRef) {
        cleanupActiveStreamCard("cancelled");
      }
      clearEmptyPlaceholder();
      if (!snapTurn.markdown) {
        snapTurn.html =
          '<div class="markdown-content"><p><em>' +
          escapeHtml(statusLabel) +
          "</em></p></div>";
      }
      const refs = createTurnElement(snapTurn, true);
      if (refs.streamStatusSpan) {
        refs.streamStatusSpan.textContent = statusLabel;
      }
      dom.readingColumn.appendChild(refs.article);
      if (snapTurn.markdown) {
        hydrateTurnContent(refs.body, snapTurn.id);
      }
      activeStreamRef = {
        turn: snapTurn,
        refs: refs,
        boundId: String(incomingId),
        conversationId: convId,
        rawBuffer: snapTurn.markdown || ""
      };
      showTurn(refs);
      followTurn(refs);
    }

    if (convId !== null && state.thread) {
      state.thread.activeConversationId = convId;
    }
    if (turnId !== null) {
      state.latestTurnId = turnId;
    }
    if (snapTurn.projectSlug && state.thread && state.thread.projectSlug !== snapTurn.projectSlug) {
      state.thread.projectSlug = snapTurn.projectSlug;
      renderThreadProjectBreadcrumb();
    }
    syncActiveThreadDrawerStatus(activeStreamRef.turn, statusLabel);
    syncComposerState();
    // Its cards can replace older ones.
    updateActivatedDayPlanDates(null);
  }

  function handleStreamStatusNote(ev) {
    if (!activeStreamRef || !ev || !ev.note || typeof ev.note !== "object") return;
    const note = ev.note;
    if (!Array.isArray(activeStreamRef.turn.statusNotes)) {
      activeStreamRef.turn.statusNotes = [];
    }
    const duplicate = activeStreamRef.turn.statusNotes.some(function (prev) {
      return (
        prev &&
        Number(prev.at_ms || 0) === Number(note.at_ms || 0) &&
        String(prev.kind || "") === String(note.kind || "") &&
        String(prev.text || "") === String(note.text || "") &&
        String(prev.answer || "") === String(note.answer || "")
      );
    });
    if (!duplicate) {
      activeStreamRef.turn.statusNotes.push({
        at_ms: Number(note.at_ms || 0),
        kind: String(note.kind || "note"),
        text: String(note.text || ""),
        answer: note.answer !== undefined && note.answer !== null ? String(note.answer) : null
      });
    }
    renderTurnActivityLog(
      activeStreamRef.refs.activityWrap,
      activeStreamRef.turn.statusNotes,
      { thinking: isTurnActivelyThinking(activeStreamRef.turn) }
    );
    if (note.text && isWaitingCodingStatusText(note.text) && activeStreamRef.turn.status !== "waiting_coding") {
      activeStreamRef.turn.status = "waiting_coding";
      syncActiveStreamIndicator(activeStreamRef);
      syncComposerState();
      syncActiveThreadDrawerStatus(activeStreamRef.turn, note.text);
      if (!activeStreamRef.rawBuffer) {
        updateActiveStreamBodyPlaceholder(
          activeStreamRef,
          streamStatusLabelForTurn(activeStreamRef.turn, note.text)
        );
      }
    }
    if (activeStreamRef.refs.streamStatusSpan && note.text) {
      activeStreamRef.refs.streamStatusSpan.textContent = streamStatusLabelForTurn(
        activeStreamRef.turn,
        note.text
      );
    }
  }

  function handleStreamQuestion(ev) {
    if (!activeStreamRef || !ev || !ev.question || typeof ev.question !== "object") return;
    const q = ev.question;
    const convId = parsePositiveTurnId(ev.conversationId || ev.conversation_id);
    if (convId !== null) {
      activeStreamRef.conversationId = convId;
      activeStreamRef.turn.conversationId = convId;
      if (state.thread) {
        state.thread.activeConversationId = convId;
      }
    }
    activeStreamRef.turn.pendingQuestion = {
      question: String(q.question || ""),
      kind: String(q.kind || "open").toLowerCase(),
      asked_at_ms: Number(q.asked_at_ms !== undefined ? q.asked_at_ms : (q.askedAtMs || 0))
    };
    activeStreamRef.turn.status = "needs_attention";
    syncActiveStreamIndicator(activeStreamRef);
    syncActiveThreadDrawerStatus(activeStreamRef.turn, COPY.turn.needsInput);
    renderTurnQuestionBanner(activeStreamRef.refs.questionWrap, activeStreamRef.turn);
    if (activeStreamRef.refs.streamStatusSpan) {
      activeStreamRef.refs.streamStatusSpan.textContent = COPY.turn.needsInput;
    }
    syncComposerState();
    if (activeStreamRef.refs.questionWrap) {
      activeStreamRef.refs.questionWrap.scrollIntoView({ behavior: "instant", block: "nearest" });
    }
  }

  function handleStreamQuestionCleared(ev) {
    if (!activeStreamRef) return;
    const prevQ = activeStreamRef.turn.pendingQuestion;
    const answerText = ev && ev.answer !== undefined && ev.answer !== null
      ? String(ev.answer)
      : "";
    activeStreamRef.turn.pendingQuestion = null;
    activeStreamRef.turn.status = "running";
    syncActiveStreamIndicator(activeStreamRef);
    if (prevQ && prevQ.question) {
      if (!Array.isArray(activeStreamRef.turn.statusNotes)) {
        activeStreamRef.turn.statusNotes = [];
      }
      const alreadyArchived = activeStreamRef.turn.statusNotes.some(function (n) {
        return (
          n &&
          String(n.kind || "").toLowerCase() === "question" &&
          String(n.text || "") === String(prevQ.question) &&
          String(n.answer || "") === answerText
        );
      });
      if (!alreadyArchived) {
        activeStreamRef.turn.statusNotes.push({
          at_ms: Date.now(),
          kind: "question",
          text: String(prevQ.question),
          answer: answerText || null
        });
        renderTurnActivityLog(
          activeStreamRef.refs.activityWrap,
          activeStreamRef.turn.statusNotes,
          { thinking: isTurnActivelyThinking(activeStreamRef.turn) }
        );
      }
    }
    renderTurnQuestionBanner(activeStreamRef.refs.questionWrap, activeStreamRef.turn);
    if (activeStreamRef.refs.streamStatusSpan) {
      activeStreamRef.refs.streamStatusSpan.textContent = streamStatusLabelForTurn(
        activeStreamRef.turn,
        COPY.turn.resuming
      );
    }
    syncActiveThreadDrawerStatus(activeStreamRef.turn, COPY.turn.resuming);
    if (!activeStreamRef.rawBuffer) {
      updateActiveStreamBodyPlaceholder(activeStreamRef, COPY.turn.resuming);
    }
    syncComposerState();
  }

  function handleStreamInboxQueued(ev) {
    if (!activeStreamRef || !ev || !ev.message || typeof ev.message !== "object") return;
    const msg = ev.message;
    if (!Array.isArray(activeStreamRef.turn.queuedMessages)) {
      activeStreamRef.turn.queuedMessages = [];
    }
    const list = activeStreamRef.turn.queuedMessages;
    const normalized = {
      at_ms: Number(msg.at_ms !== undefined ? msg.at_ms : (msg.atMs || 0)),
      from: String(msg.from || "user"),
      text: String(msg.text || "")
    };
    const optIdx = list.findIndex(function (m) {
      return m && m._optimistic && String(m.text || "").trim() === normalized.text.trim();
    });
    if (optIdx >= 0) {
      list[optIdx] = normalized;
    } else {
      const duplicate = list.some(function (m) {
        return (
          m &&
          Number(m.at_ms || 0) === normalized.at_ms &&
          String(m.from || "") === normalized.from &&
          String(m.text || "") === normalized.text
        );
      });
      if (!duplicate) {
        list.push(normalized);
      }
    }
    renderTurnQueuedInbox(activeStreamRef.refs.queuedWrap, list);
  }

  function handleStreamAttachEnded() {
    if (activeStreamRef) {
      cancelStreamRenderRaf(activeStreamRef);
      activeStreamRef.pendingHtml = null;
      if (activeStreamRef.refs.streamIndicator) {
        activeStreamRef.refs.streamIndicator.remove();
      }
      if (activeStreamRef.refs.cancelBtn) {
        activeStreamRef.refs.cancelBtn.remove();
      }
      activeStreamRef = null;
    }
    if (state.thread) {
      state.thread.activeConversationId = null;
    }
    syncComposerState();
  }

  function handleQueuePromptError() {
    if (!activeStreamRef || !Array.isArray(activeStreamRef.turn.queuedMessages)) return;
    activeStreamRef.turn.queuedMessages = activeStreamRef.turn.queuedMessages.filter(
      function (m) {
        return !m || !m._optimistic;
      }
    );
    renderTurnQueuedInbox(
      activeStreamRef.refs.queuedWrap,
      activeStreamRef.turn.queuedMessages
    );
  }

  function handleQuestionAnswerError() {
    document.querySelectorAll(".turn-question-btn:disabled").forEach(function (btn) {
      btn.disabled = false;
    });
    if (activeStreamRef && activeStreamRef.turn && activeStreamRef.turn.pendingQuestion) {
      renderTurnQuestionBanner(activeStreamRef.refs.questionWrap, activeStreamRef.turn);
    }
  }

  function handleCancelThreadError() {
    document.querySelectorAll(".turn-cancel-btn:disabled").forEach(function (btn) {
      btn.disabled = false;
      btn.textContent = "Cancel";
    });
  }

  function handleStreamStart(ev) {
    const evHidePrompt = Boolean(
      ev.hidePrompt || ev.hide_prompt || isSyntheticSystemPrompt(ev.prompt)
    );

    if (ev.optimistic && !activeStreamRef) {
      if (state.viewMode !== "thread") {
        pushJumpPoint();
        renderActiveThread(null, { preserveScroll: true });
      }
      clearEmptyPlaceholder();
      const optThinking = thinkingLabelForProfile(ev.profile || ev.badge);
      const tempTurn = {
        id: "stream-" + Date.now(),
        turnId: null,
        conversationId: resolveActiveConversationId(),
        prompt: ev.prompt || "Follow-up",
        hidePrompt: evHidePrompt,
        badge: ev.profile || "default",
        profile: ev.profile || "",
        lane: "thread",
        origin: "typed",
        status: "running",
        durationMs: null,
        denied: [],
        readingTime: "",
        createdAt: ev.createdAt || "Just now",
        widgets: [],
        toolCalls: [],
        toolIcons: [],
        statusNotes: [],
        pendingQuestion: null,
        queuedMessages: [],
        html:
          '<div class="markdown-content"><p><em>' +
          escapeHtml(optThinking) +
          "</em></p></div>",
        markdown: ""
      };
      const refs = createTurnElement(tempTurn, true);
      dom.readingColumn.appendChild(refs.article);
      activeStreamRef = {
        turn: tempTurn,
        refs: refs,
        boundId: null,
        conversationId: tempTurn.conversationId,
        rawBuffer: ""
      };
      syncComposerState();
      showTurn(refs);
      followTurn(refs);
      return;
    }

    const incomingId =
      ev.id || ev.turnId || ev.turn_id || ev.replyId || ("stream-" + Date.now());
    const parsedNum = parsePositiveTurnId(incomingId);
    const incomingConv = parsePositiveTurnId(ev.conversationId || ev.conversation_id);

    if (activeStreamRef && !activeStreamRef.boundId) {
      activeStreamRef.boundId = String(incomingId);
      activeStreamRef.turn.id = String(incomingId);
      activeStreamRef.turn.turnId = parsedNum;
      if (incomingConv !== null) {
        activeStreamRef.turn.conversationId = incomingConv;
        activeStreamRef.conversationId = incomingConv;
      } else if (!activeStreamRef.turn.conversationId && parsedNum !== null) {
        activeStreamRef.turn.conversationId = parsedNum;
      }
      activeStreamRef.refs.article.dataset.turnId = String(incomingId);
      if (activeStreamRef.refs.renderTurnIdChip) {
        activeStreamRef.refs.renderTurnIdChip(activeStreamRef.turn);
      }
      syncTopbarThreadId();
      if (evHidePrompt) {
        hideActiveStreamPromptBox();
      }
      if (ev.profile || ev.badge) {
        activeStreamRef.turn.badge = ev.profile || ev.badge;
        activeStreamRef.turn.profile = ev.profile || "";
      }
      if (ev.createdAt || ev.created_at) {
        activeStreamRef.turn.createdAt = ev.createdAt || ev.created_at;
        activeStreamRef.refs.tsSpan.textContent = activeStreamRef.turn.createdAt;
      }
      if (activeStreamRef.refs.streamStatusSpan) {
        activeStreamRef.refs.streamStatusSpan.textContent = streamStatusLabelForTurn(
          activeStreamRef.turn,
          null
        );
      }
      populateTurnInfoStrip(activeStreamRef.refs.infoStrip, activeStreamRef.turn);
      return;
    }

    if (activeStreamRef && activeStreamRef.boundId === String(incomingId)) {
      if (evHidePrompt) {
        hideActiveStreamPromptBox();
      }
      return;
    }

    if (state.viewMode !== "thread") {
      pushJumpPoint();
      renderActiveThread(null, { preserveScroll: true });
    }
    clearEmptyPlaceholder();
    const startThinking = thinkingLabelForProfile(ev.profile || ev.badge);
    const turn = {
      id: String(incomingId),
      turnId: parsedNum,
      conversationId: incomingConv || resolveActiveConversationId() || parsedNum,
      prompt: ev.prompt || "Follow-up",
      hidePrompt: evHidePrompt,
      badge: ev.profile || ev.badge || "default",
      profile: ev.profile || "",
      lane: "thread",
      origin: "typed",
      status: "running",
      durationMs: null,
      denied: [],
      readingTime: "",
      createdAt: ev.createdAt || ev.created_at || "Just now",
      widgets: [],
      toolCalls: [],
      toolIcons: [],
      statusNotes: [],
      pendingQuestion: null,
      queuedMessages: [],
      html:
        '<div class="markdown-content"><p><em>' +
        escapeHtml(startThinking) +
        "</em></p></div>",
      markdown: ""
    };
    const refs = createTurnElement(turn, true);
    dom.readingColumn.appendChild(refs.article);
    activeStreamRef = {
      turn: turn,
      refs: refs,
      boundId: String(incomingId),
      conversationId: turn.conversationId,
      rawBuffer: ""
    };
    syncComposerState();
    showTurn(refs);
    followTurn(refs);
  }

  function handleStreamProgress(ev) {
    if (!activeStreamRef) return;
    const rawStatus = String(ev.status || "").trim();
    const curStatus = String(activeStreamRef.turn.status || "").toLowerCase();
    let transitioned = false;
    let resumedFromWaiting = false;
    if (isWaitingCodingStatusText(rawStatus)) {
      if (curStatus !== "waiting_coding") {
        activeStreamRef.turn.status = "waiting_coding";
        transitioned = true;
      }
    } else if (
      curStatus === "queued" ||
      curStatus === "needs_attention" ||
      curStatus === "waiting_coding"
    ) {
      resumedFromWaiting = curStatus === "waiting_coding";
      activeStreamRef.turn.status = "running";
      transitioned = true;
    }
    const nextLabel = streamStatusLabelForTurn(activeStreamRef.turn, rawStatus);
    if (transitioned) {
      syncActiveStreamIndicator(activeStreamRef);
      syncComposerState();
      syncActiveThreadDrawerStatus(activeStreamRef.turn, rawStatus || nextLabel);
    }
    if (activeStreamRef.refs.streamStatusSpan) {
      activeStreamRef.refs.streamStatusSpan.textContent = nextLabel;
    }
    if (transitioned && !activeStreamRef.rawBuffer) {
      const placeholderLabel = resumedFromWaiting
        ? (rawStatus && rawStatus !== COPY.turn.thinking ? rawStatus : COPY.turn.resuming)
        : nextLabel;
      updateActiveStreamBodyPlaceholder(activeStreamRef, placeholderLabel);
    }
  }

  function cancelStreamRenderRaf(streamRef) {
    if (streamRef && streamRef.renderRaf !== null && streamRef.renderRaf !== undefined) {
      cancelAnimationFrame(streamRef.renderRaf);
      streamRef.renderRaf = null;
    }
  }

  function handleStreamChunk(ev) {
    if (!activeStreamRef) {
      handleStreamStart(ev);
    }
    const hadText = Boolean(activeStreamRef.rawBuffer);
    const html = ev.html || ev.renderedHtml || ev.rendered_html || ev.answerHtml || "";
    const fullMd = ev.markdown || ev.accumulated || "";
    const delta = ev.chunk || ev.delta || ev.text || "";

    if (fullMd) {
      activeStreamRef.rawBuffer = fullMd;
    } else if (delta) {
      activeStreamRef.rawBuffer += delta;
    }

    if (activeStreamRef.rawBuffer && activeStreamRef.turn.status === "waiting_coding") {
      activeStreamRef.turn.status = "running";
      syncActiveStreamIndicator(activeStreamRef);
      syncComposerState();
      syncActiveThreadDrawerStatus(activeStreamRef.turn, COPY.turn.streaming);
    }

    if (!hadText && activeStreamRef.rawBuffer) {
      if (activeStreamRef.refs.streamStatusSpan) {
        activeStreamRef.refs.streamStatusSpan.textContent = COPY.turn.streaming;
      }
      activeStreamRef.turn.markdown = activeStreamRef.rawBuffer;
      renderTurnActivityLog(
        activeStreamRef.refs.activityWrap,
        activeStreamRef.turn.statusNotes,
        { thinking: false }
      );
    }

    activeStreamRef.turn.markdown = activeStreamRef.rawBuffer;
    const nextHtml = html
      ? ensureMarkdownWrapper(html, activeStreamRef.rawBuffer)
      : renderFallbackMarkdown(activeStreamRef.rawBuffer);
    activeStreamRef.turn.html = nextHtml;
    activeStreamRef.pendingHtml = nextHtml;

    if (!activeStreamRef.renderRaf) {
      const ref = activeStreamRef;
      ref.renderRaf = requestAnimationFrame(function () {
        ref.renderRaf = null;
        if (activeStreamRef !== ref) return;
        if (ref.pendingHtml !== null && ref.pendingHtml !== undefined) {
          replaceBodyHtml(ref.refs.body, ref.pendingHtml);
          ref.pendingHtml = null;
          if (
            window.HCWidgets &&
            typeof window.HCWidgets.mountTurnWidgets === "function" &&
            Array.isArray(ref.turn.widgets) &&
            ref.turn.widgets.length > 0 &&
            ref.refs.body.querySelector(".widget-slot")
          ) {
            window.HCWidgets.mountTurnWidgets(
              ref.refs.body,
              ref.refs.widgetsWrap,
              ref.turn.widgets,
              null,
              ref.turn.turnId || ref.turn.id
            );
          }
        }
      });
    }
  }

  function handleStreamWidget(ev) {
    if (!activeStreamRef || !window.HCWidgets) return;
    if (Array.isArray(ev.widgets)) {
      activeStreamRef.turn.widgets = ev.widgets;
    } else if (ev.widget) {
      activeStreamRef.turn.widgets.push(ev.widget);
    }
    if (typeof window.HCWidgets.mountTurnWidgets === "function") {
      window.HCWidgets.mountTurnWidgets(
        activeStreamRef.refs.body,
        activeStreamRef.refs.widgetsWrap,
        activeStreamRef.turn.widgets,
        null,
        activeStreamRef.turn.turnId || activeStreamRef.turn.id
      );
    } else {
      activeStreamRef.refs.widgetsWrap.innerHTML = "";
      activeStreamRef.turn.widgets.forEach(function (w) {
        activeStreamRef.refs.widgetsWrap.appendChild(window.HCWidgets.renderWidget(w));
      });
    }
    updateActivatedDayPlanDates(null);
  }

  function handleStreamReset() {
    if (!activeStreamRef) return;
    cancelStreamRenderRaf(activeStreamRef);
    activeStreamRef.pendingHtml = null;
    activeStreamRef.rawBuffer = "";
    activeStreamRef.turn.markdown = "";
    activeStreamRef.turn.widgets = [];
    activeStreamRef.turn.html =
      '<div class="markdown-content"><p><em>' +
      escapeHtml(COPY.turn.retrying) +
      "</em></p></div>";
    replaceBodyHtml(activeStreamRef.refs.body, activeStreamRef.turn.html);
    activeStreamRef.refs.widgetsWrap.innerHTML = "";
    if (activeStreamRef.refs.streamStatusSpan) {
      activeStreamRef.refs.streamStatusSpan.textContent = COPY.turn.retrying;
    }
  }

  function handleStreamDone(ev) {
    if (!activeStreamRef) return;
    cancelStreamRenderRaf(activeStreamRef);
    activeStreamRef.pendingHtml = null;
    const html = ev.html || ev.renderedHtml || ev.rendered_html || "";
    const md = ev.markdown !== undefined ? ev.markdown : activeStreamRef.rawBuffer;
    const finishedTurnId = parsePositiveTurnId(ev.turnId || ev.id);
    const doneConvId = parsePositiveTurnId(ev.conversationId || ev.conversation_id);

    activeStreamRef.turn.status = "completed";
    if (finishedTurnId !== null) {
      activeStreamRef.turn.turnId = finishedTurnId;
      activeStreamRef.turn.id = String(finishedTurnId);
      activeStreamRef.refs.article.dataset.turnId = String(finishedTurnId);
      state.latestTurnId = finishedTurnId;
    }
    if (doneConvId !== null) {
      activeStreamRef.turn.conversationId = doneConvId;
    }
    if (activeStreamRef.refs.renderTurnIdChip) {
      activeStreamRef.refs.renderTurnIdChip(activeStreamRef.turn);
    }
    syncTopbarThreadId();
    if (ev.profile) {
      activeStreamRef.turn.profile = ev.profile;
      activeStreamRef.turn.badge = ev.profile;
    }
    const doneProjectSlug = ev.projectSlug || ev.project_slug || null;
    if (doneProjectSlug) {
      activeStreamRef.turn.projectSlug = doneProjectSlug;
      if (activeStreamRef.refs.renderProjectBadge) {
        activeStreamRef.refs.renderProjectBadge(doneProjectSlug);
      }
      if (state.thread) {
        state.thread.projectSlug = doneProjectSlug;
        if (Array.isArray(state.thread.turns)) {
          state.thread.turns.forEach(function (t) {
            t.projectSlug = doneProjectSlug;
          });
        }
      }
      renderThreadProjectBreadcrumb();
    }
    if (typeof ev.durationMs === "number") {
      activeStreamRef.turn.durationMs = ev.durationMs;
    }
    if (Array.isArray(ev.denied)) {
      activeStreamRef.turn.denied = ev.denied;
    }
    const doneNotes = ev.statusNotes || ev.status_notes;
    if (Array.isArray(doneNotes) && doneNotes.length > 0) {
      activeStreamRef.turn.statusNotes = doneNotes;
    }
    renderTurnActivityLog(
      activeStreamRef.refs.activityWrap,
      activeStreamRef.turn.statusNotes,
      { thinking: false }
    );
    activeStreamRef.turn.pendingQuestion = null;
    activeStreamRef.turn.queuedMessages = [];
    renderTurnQuestionBanner(activeStreamRef.refs.questionWrap, null);
    renderTurnQueuedInbox(activeStreamRef.refs.queuedWrap, []);

    if (ev.createdAt) {
      activeStreamRef.turn.createdAt = ev.createdAt;
      activeStreamRef.refs.tsSpan.textContent = ev.createdAt;
    }

    activeStreamRef.turn.markdown = md || "";
    const wc = activeStreamRef.turn.markdown.trim().split(/\s+/).filter(Boolean).length;
    activeStreamRef.turn.readingTime =
      wc > 0 ? Math.max(1, Math.ceil(wc / 210)) + " min read" : "";

    activeStreamRef.turn.html = html
      ? ensureMarkdownWrapper(html, activeStreamRef.turn.markdown)
      : ensureMarkdownWrapper("", activeStreamRef.turn.markdown);

    replaceBodyHtml(activeStreamRef.refs.body, activeStreamRef.turn.html);
    if (activeStreamRef.turn.denied.length > 0) {
      appendDeniedNotice(activeStreamRef.refs.body, activeStreamRef.turn.denied);
    }
    hydrateTurnContent(activeStreamRef.refs.body, activeStreamRef.turn.id);

    if (Array.isArray(ev.widgets)) {
      activeStreamRef.turn.widgets = ev.widgets;
    }
    if (window.HCWidgets && Array.isArray(activeStreamRef.turn.widgets)) {
      if (typeof window.HCWidgets.mountTurnWidgets === "function") {
        window.HCWidgets.mountTurnWidgets(
          activeStreamRef.refs.body,
          activeStreamRef.refs.widgetsWrap,
          activeStreamRef.turn.widgets,
          null,
          activeStreamRef.turn.turnId || activeStreamRef.turn.id
        );
      } else {
        activeStreamRef.refs.widgetsWrap.innerHTML = "";
        activeStreamRef.turn.widgets.forEach(function (w) {
          activeStreamRef.refs.widgetsWrap.appendChild(window.HCWidgets.renderWidget(w));
        });
      }
    }

    activeStreamRef.turn.toolCalls = normalizeProvenance(activeStreamRef.turn);
    populateTurnInfoStrip(activeStreamRef.refs.infoStrip, activeStreamRef.turn);

    if (activeStreamRef.refs.streamIndicator) {
      activeStreamRef.refs.streamIndicator.remove();
    }
    if (activeStreamRef.refs.cancelBtn) {
      activeStreamRef.refs.cancelBtn.remove();
    }

    if (ev.hidePrompt || ev.hide_prompt) {
      hideActiveStreamPromptBox();
    }

    upsertTurnInActiveThread(activeStreamRef.turn);
    if (state.thread) {
      state.thread.activeConversationId = null;
    }
    if (
      (!state.thread.title || state.thread.title === COPY.brand.app) &&
      activeStreamRef.turn.prompt &&
      !shouldHideTurnPrompt(activeStreamRef.turn)
    ) {
      const cleanTitle = cleanDisplayPrompt(activeStreamRef.turn.prompt);
      if (cleanTitle) {
        state.thread.title = cleanTitle.slice(0, 68);
        if (dom.topbarTitle) dom.topbarTitle.textContent = state.thread.title;
      }
    }

    // The last text and the end can come at once, before the page was laid out with the text.
    keepTurnInView(activeStreamRef.refs);
    lastSyncedThreadRef = state.thread;
    activeStreamRef = null;
    syncComposerState();
    updateActivatedDayPlanDates(ev.activatedDayPlanDates || ev.activated_day_plan_dates || null);
  }

  function handleStreamError(ev) {
    if (ev && ev.optimisticOnly && (!activeStreamRef || activeStreamRef.boundId)) {
      return;
    }
    const errMsg = String((ev && ev.message) || "Request failed.");
    const isCancelled = /cancel/i.test(errMsg);
    if (activeStreamRef) {
      cancelStreamRenderRaf(activeStreamRef);
      activeStreamRef.pendingHtml = null;
      if (activeStreamRef.refs.streamIndicator) {
        activeStreamRef.refs.streamIndicator.remove();
      }
      if (activeStreamRef.refs.cancelBtn) {
        activeStreamRef.refs.cancelBtn.remove();
      }
      activeStreamRef.turn.pendingQuestion = null;
      activeStreamRef.turn.queuedMessages = [];
      activeStreamRef.turn.status = isCancelled ? "cancelled" : "failed";
      renderTurnQuestionBanner(activeStreamRef.refs.questionWrap, null);
      renderTurnQueuedInbox(activeStreamRef.refs.queuedWrap, []);
      if (!activeStreamRef.rawBuffer) {
        activeStreamRef.refs.body.innerHTML = "";
        const callout = el(
          "aside",
          "callout " + (isCancelled ? "callout-note" : "callout-caution")
        );
        callout.appendChild(
          el("div", "callout-title", isCancelled ? COPY.turn.cancelled : COPY.turn.failed)
        );
        const body = el("div", "callout-body");
        body.appendChild(el("p", "", errMsg));
        callout.appendChild(body);
        activeStreamRef.refs.body.appendChild(callout);
      }
      if (activeStreamRef.turn.turnId !== null) {
        upsertTurnInActiveThread(activeStreamRef.turn);
      }
      activeStreamRef = null;
    }
    if (state.thread && !(ev && ev.optimisticOnly)) {
      state.thread.activeConversationId = null;
    }
    syncComposerState();
  }

  /* ------------------------------------------------------------------------
     Inert-Hardened History & Schedules Drawer (2 Tabs + Keyboard List Nav)
     ------------------------------------------------------------------------ */
  function blurActiveInsideOverlay(container) {
    const active = document.activeElement;
    if (!active) return;
    if (
      active === dom.drawerSearch ||
      (container && typeof container.contains === "function" && container.contains(active))
    ) {
      if (typeof active.blur === "function") active.blur();
    }
  }

  function isHistoryDrawerOpen() {
    return Boolean(dom.historyDrawer && dom.historyDrawer.classList.contains("is-open"));
  }

  function isModalOpen() {
    return Boolean(
      (dom.vaultModal && !dom.vaultModal.hidden) ||
      (dom.keysModal && !dom.keysModal.hidden)
    );
  }

  function computeMemoryCombinedChars(text) {
    const normalized = String(text || "").replace(/\r\n/g, "\n").trim();
    const targetChars = Array.from(normalized).length;
    const roList = Array.isArray(state.memory.readOnly) ? state.memory.readOnly : [];
    const nonEmptyRo = roList.filter(function (item) {
      return item && Number(item.chars) > 0;
    });
    const roJoined =
      nonEmptyRo.reduce(function (sum, item) {
        return sum + Number(item.chars || 0);
      }, 0) +
      Math.max(0, nonEmptyRo.length - 1) * 2;
    const sep = nonEmptyRo.length > 0 ? 2 : 0;
    return targetChars > 0 ? roJoined + sep + targetChars : roJoined;
  }

  function updateMemoryMeterUi() {
    if (!dom.memoryPanel) return;
    const maxChars = Number(state.memory.maxChars || 0);
    const currentText = dom.memoryTextarea
      ? dom.memoryTextarea.value
      : state.memory.targetContent || "";
    const usedChars = state.memory.loaded
      ? computeMemoryCombinedChars(currentText)
      : Number(state.memory.combinedUsedChars || 0);
    const over = maxChars > 0 && usedChars > maxChars;
    if (dom.memoryMeterText) {
      dom.memoryMeterText.textContent = usedChars + " / " + maxChars + " chars";
      dom.memoryMeterText.classList.toggle("is-over", over);
    }
    if (dom.memoryMeterFill) {
      const pct = maxChars > 0 ? Math.min(100, Math.round((usedChars / maxChars) * 100)) : 0;
      dom.memoryMeterFill.style.width = pct + "%";
      dom.memoryMeterFill.classList.toggle("is-over", over);
    }
    if (dom.memorySaveBtn) {
      dom.memorySaveBtn.disabled = Boolean(state.memory.saving || !state.memory.loaded);
      dom.memorySaveBtn.innerHTML = "";
      if (state.memory.saving) {
        dom.memorySaveBtn.textContent = "Saving…";
      } else {
        dom.memorySaveBtn.appendChild(el("span", "", "Save"));
        dom.memorySaveBtn.appendChild(el("kbd", "drawer-row-kbd", "^S"));
      }
    }
  }

  function renderMemoryPanel(forceSyncTextarea) {
    if (!dom.memoryPanel) return;
    if (dom.memoryPath) {
      const target = state.memory.targetFile || (state.memory.loading ? "Loading…" : "—");
      dom.memoryPath.textContent = target;
      dom.memoryPath.title = target;
    }
    if (dom.memoryErrorBanner) {
      if (state.memory.error) {
        dom.memoryErrorBanner.hidden = false;
        dom.memoryErrorBanner.textContent = state.memory.error;
      } else {
        dom.memoryErrorBanner.hidden = true;
        dom.memoryErrorBanner.textContent = "";
      }
    }
    if (dom.memoryReadonlyDetails && dom.memoryReadonlyList && dom.memoryReadonlySummary) {
      const ro = Array.isArray(state.memory.readOnly) ? state.memory.readOnly : [];
      if (ro.length === 0) {
        dom.memoryReadonlyDetails.hidden = true;
        dom.memoryReadonlyList.innerHTML = "";
      } else {
        dom.memoryReadonlyDetails.hidden = false;
        dom.memoryReadonlySummary.textContent =
          "Read-only (" + ro.length + (ro.length === 1 ? " source)" : " sources)");
        dom.memoryReadonlyList.innerHTML = "";
        ro.forEach(function (src) {
          const item = el("div", "");
          item.appendChild(
            el(
              "div",
              "memory-readonly-source",
              String(src.path || "") + " (" + Number(src.chars || 0) + " chars)"
            )
          );
          item.appendChild(
            el(
              "pre",
              "memory-readonly-pre",
              src.content ? String(src.content) : "(empty)"
            )
          );
          dom.memoryReadonlyList.appendChild(item);
        });
      }
    }
    if (dom.memoryTextarea && forceSyncTextarea) {
      dom.memoryTextarea.value = state.memory.targetContent || "";
    }
    updateMemoryMeterUi();
  }

  function saveMemoryFromEditor() {
    if (!dom.memoryTextarea || state.memory.saving || !state.memory.loaded) return;
    state.memory.saving = true;
    state.memory.error = "";
    updateMemoryMeterUi();
    if (!hostSaveMemory(dom.memoryTextarea.value)) {
      state.memory.saving = false;
      state.memory.error = HOST_BRIDGE_UNAVAILABLE;
      renderMemoryPanel(false);
      showToast(HOST_BRIDGE_UNAVAILABLE, "error");
    }
  }

  function setDrawerTab(tab) {
    if (tab === "projects") {
      state.drawerTab = "projects";
    } else if (tab === "schedules") {
      state.drawerTab = "schedules";
    } else if (tab === "memory") {
      state.drawerTab = "memory";
    } else {
      state.drawerTab = "history";
    }
    drawerSelectedIdx = -1;
    if (dom.historyDrawer) {
      dom.historyDrawer.classList.toggle("is-memory-tab", state.drawerTab === "memory");
    }
    if (dom.drawerTabHistory) {
      dom.drawerTabHistory.classList.toggle("is-active", state.drawerTab === "history");
      dom.drawerTabHistory.setAttribute("aria-selected", state.drawerTab === "history" ? "true" : "false");
    }
    if (dom.drawerTabProjects) {
      dom.drawerTabProjects.classList.toggle("is-active", state.drawerTab === "projects");
      dom.drawerTabProjects.setAttribute("aria-selected", state.drawerTab === "projects" ? "true" : "false");
    }
    if (dom.drawerTabSchedules) {
      dom.drawerTabSchedules.classList.toggle("is-active", state.drawerTab === "schedules");
      dom.drawerTabSchedules.setAttribute("aria-selected", state.drawerTab === "schedules" ? "true" : "false");
    }
    if (dom.drawerTabMemory) {
      dom.drawerTabMemory.classList.toggle("is-active", state.drawerTab === "memory");
      dom.drawerTabMemory.setAttribute("aria-selected", state.drawerTab === "memory" ? "true" : "false");
    }
    if (dom.drawerSearchWrap) {
      dom.drawerSearchWrap.hidden = state.drawerTab === "memory";
    }
    if (dom.drawerProjectsToggleRow) {
      dom.drawerProjectsToggleRow.hidden = state.drawerTab !== "projects";
    }
    if (dom.drawerListWrap) {
      dom.drawerListWrap.hidden = state.drawerTab === "memory";
    }
    if (dom.memoryPanel) {
      dom.memoryPanel.hidden = state.drawerTab !== "memory";
    }
    if (dom.drawerSectionTitle) {
      dom.drawerSectionTitle.hidden = state.drawerTab === "history";
      dom.drawerSectionTitle.textContent =
        state.drawerTab === "projects"
          ? (state.projectsIncludeAll ? "All Projects" : "Active & Planning Projects")
          : (state.drawerTab === "schedules" ? COPY.sections.schedules : "");
    }
    if (dom.drawerSearch) {
      dom.drawerSearch.placeholder =
        state.drawerTab === "projects"
          ? "Filter projects…"
          : (state.drawerTab === "schedules"
              ? "Filter schedules…"
              : "Search conversations…");
      dom.drawerSearch.setAttribute(
        "aria-label",
        state.drawerTab === "projects"
          ? "Filter projects"
          : (state.drawerTab === "schedules"
              ? "Filter schedules"
              : "Search conversations")
      );
      syncDrawerSearchUi();
    }
    if (state.drawerTab === "memory") {
      state.memory.loading = true;
      state.memory.error = "";
      renderMemoryPanel(false);
      if (!hostLoadMemory()) {
        state.memory.loading = false;
        state.memory.error = HOST_BRIDGE_UNAVAILABLE;
        renderMemoryPanel(false);
      }
    } else if (state.drawerTab === "projects") {
      syncDrawerProjectsToggleUi();
      renderDrawerProjects(dom.drawerSearch ? dom.drawerSearch.value.trim() : "");
      hostLoadProjects(state.projectsIncludeAll);
    } else if (state.drawerTab === "schedules") {
      renderDrawerSchedules(dom.drawerSearch ? dom.drawerSearch.value.trim() : "");
      hostLoadSchedules();
    } else {
      const q = dom.drawerSearch ? dom.drawerSearch.value.trim() : "";
      if (!hostSearchHistory(q)) {
        renderHistoryResults(state.history);
      }
    }
  }

  function syncDrawerProjectsToggleUi() {
    if (dom.drawerProjectsToggleBtn) {
      dom.drawerProjectsToggleBtn.textContent = state.projectsIncludeAll
        ? "Showing all"
        : "Active & planning";
      dom.drawerProjectsToggleBtn.classList.toggle("is-all", state.projectsIncludeAll);
    }
    if (dom.drawerSectionTitle && state.drawerTab === "projects") {
      dom.drawerSectionTitle.textContent = state.projectsIncludeAll
        ? "All Projects"
        : "Active & Planning";
    }
  }

  function toggleHistoryDrawer(forceOpen, opts) {
    if (!dom.historyDrawer) return;
    const options = opts || {};
    const shouldOpen =
      typeof forceOpen === "boolean"
        ? forceOpen
        : !dom.historyDrawer.classList.contains("is-open");

    if (!shouldOpen) {
      blurActiveInsideOverlay(dom.historyDrawer);
    }

    dom.historyDrawer.classList.toggle("is-open", shouldOpen);
    dom.historyDrawer.inert = !shouldOpen;
    dom.historyDrawer.setAttribute("aria-hidden", shouldOpen ? "false" : "true");
    dom.drawerBackdrop.hidden = !shouldOpen;
    dom.historyBtn.classList.toggle("is-active", shouldOpen);

    if (shouldOpen) {
      drawerSelectedIdx = -1;
      if (options.tab) {
        setDrawerTab(options.tab);
      } else if (state.drawerTab === "memory") {
        setDrawerTab("memory");
      } else if (state.drawerTab === "projects") {
        syncDrawerProjectsToggleUi();
        renderDrawerProjects(dom.drawerSearch ? dom.drawerSearch.value.trim() : "");
        hostLoadProjects(state.projectsIncludeAll);
      } else if (state.drawerTab === "schedules") {
        renderDrawerSchedules(dom.drawerSearch ? dom.drawerSearch.value.trim() : "");
        hostLoadSchedules();
      } else {
        const q =
          typeof options.query === "string"
            ? options.query
            : (dom.drawerSearch ? dom.drawerSearch.value.trim() : "");
        if (typeof options.query === "string" && dom.drawerSearch) {
          dom.drawerSearch.value = options.query;
          syncDrawerSearchUi();
        }
        if (!hostSearchHistory(q)) {
          renderHistoryResults(state.history);
        }
      }
      if (options.focusSearch && state.drawerTab !== "memory" && dom.drawerSearch) {
        requestAnimationFrame(function () {
          dom.drawerSearch.focus();
        });
      } else if (options.focusMemory && state.drawerTab === "memory" && dom.memoryTextarea) {
        requestAnimationFrame(function () {
          dom.memoryTextarea.focus();
        });
      }
    }
  }

  function getDrawerItemNodes() {
    if (drawerItemNodes.length > 0 && drawerItemNodes[0].isConnected) {
      return drawerItemNodes;
    }
    if (!dom.drawerHistoryList) return [];
    drawerItemNodes = Array.prototype.slice.call(
      dom.drawerHistoryList.querySelectorAll(".drawer-item")
    );
    return drawerItemNodes;
  }

  function clearDrawerSelection() {
    drawerSelectedIdx = -1;
    if (selectedDrawerNode) {
      selectedDrawerNode.classList.remove("is-selected");
      selectedDrawerNode = null;
    }
  }

  function syncDrawerSelection(shouldScroll) {
    const items = getDrawerItemNodes();
    if (items.length === 0 || drawerSelectedIdx < 0) {
      clearDrawerSelection();
      return;
    }
    if (drawerSelectedIdx >= items.length) drawerSelectedIdx = items.length - 1;
    const nextNode = items[drawerSelectedIdx];
    if (selectedDrawerNode && selectedDrawerNode !== nextNode) {
      selectedDrawerNode.classList.remove("is-selected");
    }
    nextNode.classList.add("is-selected");
    selectedDrawerNode = nextNode;
    if (shouldScroll !== false) {
      nextNode.scrollIntoView({ block: "nearest" });
    }
  }

  function moveDrawerSelection(delta) {
    const items = getDrawerItemNodes();
    if (items.length === 0) return;
    if (drawerSelectedIdx < 0) {
      const activeIdx = items.findIndex(function (node) {
        return node.classList.contains("is-active");
      });
      if (activeIdx !== -1) {
        drawerSelectedIdx = (activeIdx + delta + items.length) % items.length;
      } else {
        drawerSelectedIdx = delta >= 0 ? 0 : items.length - 1;
      }
    } else {
      drawerSelectedIdx = (drawerSelectedIdx + delta + items.length) % items.length;
    }
    syncDrawerSelection();
  }

  function activateSelectedDrawerItem() {
    const items = getDrawerItemNodes();
    if (items.length === 0) return;
    const node = (drawerSelectedIdx >= 0 ? items[drawerSelectedIdx] : null) || items[0];
    if (node && typeof node.click === "function") {
      node.click();
    }
  }

  function syncDrawerSearchUi() {
    if (!dom.drawerSearch) return;
    const hasText = dom.drawerSearch.value.trim().length > 0;
    const isFocused = document.activeElement === dom.drawerSearch;
    if (dom.drawerSearchKbd) {
      dom.drawerSearchKbd.hidden = hasText || isFocused;
    }
    if (dom.drawerSearchClear) {
      dom.drawerSearchClear.hidden = !hasText;
    }
  }

  function updateDrawerHistoryCount(count) {
    if (!dom.drawerHistoryCount) return;
    const n = Number(count || 0);
    if (n > 0) {
      dom.drawerHistoryCount.textContent = String(n);
      dom.drawerHistoryCount.hidden = false;
    } else {
      dom.drawerHistoryCount.textContent = "";
      dom.drawerHistoryCount.hidden = true;
    }
  }

  const DRAWER_SHORT_MONTHS = [
    "JAN", "FEB", "MAR", "APR", "MAY", "JUN",
    "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
  ];
  const DRAWER_TITLE_MONTHS = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun",
    "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
  ];
  const DRAWER_SHORT_DAYS = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"];

  function pad2(n) {
    return n < 10 ? "0" + n : String(n);
  }

  function localDayKey(d) {
    return d.getFullYear() + "-" + pad2(d.getMonth() + 1) + "-" + pad2(d.getDate());
  }

  function parseHistoryDateMeta(entry) {
    const now = new Date();
    const todayStart = new Date(now.getFullYear(), now.getMonth(), now.getDate());
    let parsedDate = null;
    let timeLabel = "";

    const rawMs = Number(entry.createdAtMs || entry.created_at_ms || 0);
    if (Number.isFinite(rawMs) && rawMs > 0) {
      const d = new Date(rawMs);
      if (!Number.isNaN(d.getTime())) {
        parsedDate = d;
        timeLabel = pad2(d.getHours()) + ":" + pad2(d.getMinutes());
      }
    }

    const rawStr = String(entry.createdAt || entry.created_at || "").trim();
    if (!parsedDate && rawStr) {
      const isoMatch = rawStr.match(/^(\d{4})-(\d{2})-(\d{2})(?:[ T](\d{2}):(\d{2}))?/);
      if (isoMatch) {
        const y = Number(isoMatch[1]);
        const mo = Number(isoMatch[2]) - 1;
        const da = Number(isoMatch[3]);
        const hh = isoMatch[4] !== undefined ? Number(isoMatch[4]) : 0;
        const mm = isoMatch[5] !== undefined ? Number(isoMatch[5]) : 0;
        parsedDate = new Date(y, mo, da, hh, mm);
        if (isoMatch[4] !== undefined) {
          timeLabel = pad2(hh) + ":" + pad2(mm);
        }
      } else {
        const relMatch = rawStr.match(/^(today|yesterday)(?:\s+(\d{1,2}):(\d{2}))?$/i);
        if (relMatch) {
          const offsetDays = relMatch[1].toLowerCase() === "yesterday" ? -1 : 0;
          const hh = relMatch[2] !== undefined ? Number(relMatch[2]) : now.getHours();
          const mm = relMatch[3] !== undefined ? Number(relMatch[3]) : now.getMinutes();
          parsedDate = new Date(
            now.getFullYear(),
            now.getMonth(),
            now.getDate() + offsetDays,
            hh,
            mm
          );
          if (relMatch[2] !== undefined) {
            timeLabel = pad2(hh) + ":" + pad2(mm);
          }
        }
      }
    }

    if (!parsedDate && entry.createdDate) {
      const dm = String(entry.createdDate).match(/^(\d{4})-(\d{2})-(\d{2})/);
      if (dm) {
        parsedDate = new Date(Number(dm[1]), Number(dm[2]) - 1, Number(dm[3]));
      }
    }

    if (!parsedDate) {
      return {
        dateKey: "other",
        groupLabel: "EARLIER",
        timeLabel: rawStr,
        searchTimeLabel: rawStr,
      };
    }

    const itemDayStart = new Date(
      parsedDate.getFullYear(),
      parsedDate.getMonth(),
      parsedDate.getDate()
    );
    const diffDays = Math.round((todayStart.getTime() - itemDayStart.getTime()) / 86400000);
    const monthUp = DRAWER_SHORT_MONTHS[parsedDate.getMonth()];
    const monthTitle = DRAWER_TITLE_MONTHS[parsedDate.getMonth()];
    const dayNum = parsedDate.getDate();

    let groupLabel;
    if (diffDays === 0) {
      groupLabel = "TODAY · " + monthUp + " " + dayNum;
    } else if (diffDays === 1) {
      groupLabel = "YESTERDAY · " + monthUp + " " + dayNum;
    } else if (diffDays > 1 && diffDays < 7) {
      groupLabel = DRAWER_SHORT_DAYS[parsedDate.getDay()] + " · " + monthUp + " " + dayNum;
    } else if (parsedDate.getFullYear() === now.getFullYear()) {
      groupLabel = monthUp + " " + dayNum;
    } else {
      groupLabel = monthUp + " " + dayNum + ", " + parsedDate.getFullYear();
    }

    const searchTimeLabel =
      diffDays === 0
        ? (timeLabel || "Today")
        : (monthTitle + " " + dayNum + (parsedDate.getFullYear() !== now.getFullYear() ? " " + parsedDate.getFullYear() : ""));

    return {
      dateKey: localDayKey(parsedDate),
      groupLabel: groupLabel,
      timeLabel: timeLabel || searchTimeLabel,
      searchTimeLabel: searchTimeLabel,
    };
  }

  function isHistoryEntryAutomated(entry) {
    if (!entry) return false;
    if (entry.isAutomated === true || entry.is_automated === true) return true;
    const lane = String(entry.lane || "").toLowerCase();
    if (lane === "automated") return true;
    const origin = String(entry.origin || "").toLowerCase();
    return origin === "schedule" || origin === "schedule_script" || origin === "distill";
  }

  function isHistoryEntryStt(entry) {
    if (!entry) return false;
    if (entry.isStt === true || entry.is_stt === true) return true;
    const rootOrigin = String(entry.rootOrigin || entry.root_origin || "").toLowerCase();
    if (rootOrigin === "voice") return true;
    return String(entry.origin || "").toLowerCase() === "voice";
  }

  function cleanHistorySnippet(rawSnippet, title) {
    let text = String(rawSnippet || "").replace(/\s+/g, " ").trim();
    if (!text) return "";
    // Strip light inline markdown markers so history previews scan cleanly as prose.
    text = text
      .replace(/\[([^\]]+)\]\([^)]+\)/g, "$1")
      .replace(/(\*\*|__)(.*?)\1/g, "$2")
      .replace(/`([^`]+)`/g, "$1")
      .replace(/^\s*#+\s+/, "")
      .trim();

    const cleanTitle = String(title || "").replace(/\s+/g, " ").trim();
    if (cleanTitle) {
      const lowerText = text.toLowerCase();
      const lowerTitle = cleanTitle.toLowerCase();
      if (lowerText === lowerTitle) {
        return "";
      }
      if (lowerText.startsWith(lowerTitle)) {
        const rest = text.slice(cleanTitle.length).replace(/^[\s:—–\-·|.,]+/, "").trim();
        if (rest) {
          text = rest;
        }
      }
    }
    return text;
  }

  function appendHighlightedText(container, text, query) {
    const str = String(text || "");
    const rawQ = String(query || "").trim();
    if (!rawQ) {
      container.textContent = str;
      return;
    }
    const tokens = rawQ
      .split(/\s+/)
      .map(function (t) { return t.replace(/[.*+?^${}()|[\]\\]/g, "\\$&"); })
      .filter(function (t) { return t.length >= 2; });
    if (tokens.length === 0) {
      container.textContent = str;
      return;
    }
    const re = new RegExp("(" + tokens.join("|") + ")", "gi");
    const parts = str.split(re);
    parts.forEach(function (part, idx) {
      if (!part) return;
      if (idx % 2 === 1) {
        container.appendChild(el("mark", "drawer-search-hit", part));
      } else {
        container.appendChild(document.createTextNode(part));
      }
    });
  }

  function formatCompactElapsed(secs) {
    const n = Math.max(0, Math.floor(Number(secs || 0)));
    if (n >= 3600) {
      const h = Math.floor(n / 3600);
      const m = Math.floor((n % 3600) / 60);
      return m > 0 ? h + "h " + m + "m" : h + "h";
    }
    if (n >= 60) {
      const m = Math.floor(n / 60);
      const s = n % 60;
      return s > 0 ? m + "m " + s + "s" : m + "m";
    }
    return n + "s";
  }

  function renderHistoryResults(items, activeThreads) {
    const rawList = Array.isArray(items) ? items : [];
    state.history = rawList;
    if (Array.isArray(activeThreads)) {
      state.activeThreads = activeThreads;
    }
    const rawActive = Array.isArray(state.activeThreads) ? state.activeThreads : [];

    // Deduplicate by conversationId so a multi-turn thread never appears twice.
    const seenConvIds = new Set();
    const activeList = [];
    rawActive.forEach(function (entry) {
      if (!entry) return;
      const cid = parsePositiveTurnId(
        entry.conversationId || entry.conversation_id || entry.turnId || entry.turn_id || entry.id
      );
      if (cid !== null) {
        if (seenConvIds.has(cid)) return;
        seenConvIds.add(cid);
      }
      activeList.push(entry);
    });

    const list = [];
    rawList.forEach(function (entry) {
      if (!entry) return;
      const cid = parsePositiveTurnId(entry.conversationId || entry.conversation_id);
      if (cid !== null) {
        if (seenConvIds.has(cid)) return;
        seenConvIds.add(cid);
      }
      list.push(entry);
    });

    updateDrawerHistoryCount(activeList.length + list.length);

    if (!dom.drawerHistoryList || state.drawerTab !== "history") return;
    dom.drawerHistoryList.innerHTML = "";
    dom.drawerHistoryList.classList.add("is-history-list");
    drawerItemNodes = [];
    selectedDrawerNode = null;
    drawerSelectedIdx = -1;

    const searchQuery = dom.drawerSearch ? dom.drawerSearch.value.trim() : "";
    const isSearching = searchQuery.length > 0;

    if (activeList.length === 0 && list.length === 0) {
      dom.drawerHistoryList.appendChild(
        el(
          "div",
          "drawer-empty-state",
          isSearching ? "No matching conversations found." : COPY.empty.conversations + "."
        )
      );
      return;
    }

    if (activeList.length > 0) {
      const activeGroup = el("div", "drawer-date-group");
      activeGroup.appendChild(el("div", "drawer-date-header", "ACTIVE"));
      activeList.forEach(function (entry) {
        const entryTurnId = parsePositiveTurnId(
          entry.turnId || entry.turn_id || entry.id || entry.conversation_id || entry.conversationId
        );
        const entryConvId = parsePositiveTurnId(
          entry.conversation_id || entry.conversationId || entry.turnId || entry.turn_id || entry.id
        );
        const isCurrent =
          state.viewMode === "thread" &&
          state.thread &&
          ((entryConvId !== null && state.thread.activeConversationId === entryConvId) ||
            (entryTurnId !== null &&
              Array.isArray(state.thread.turns) &&
              state.thread.turns.some(function (t) {
                return (
                  t.turnId === entryTurnId ||
                  (entryConvId !== null && t.conversationId === entryConvId)
                );
              })));

        const rawStatus = String(entry.status || "running").toLowerCase();
        const statusLabel =
          rawStatus === "needs_attention"
            ? "needs input"
            : rawStatus === "waiting_coding"
            ? "coding"
            : rawStatus === "queued"
            ? "queued"
            : "running";

        const btn = el(
          "button",
          "drawer-item drawer-row-item drawer-history-item drawer-active-thread" + (isCurrent ? " is-active" : "")
        );
        btn.type = "button";
        btn.dataset.status = rawStatus;

        const head = el("div", "drawer-history-head");
        const titleEl = el("span", "drawer-history-title");
        const dot = el("span", "drawer-active-dot");
        dot.dataset.status = rawStatus;
        dot.setAttribute("aria-hidden", "true");
        titleEl.appendChild(dot);
        const titleSpan = el("span", "");
        const titleText =
          entry.title || entry.request || ("Conversation #" + (entryConvId || entryTurnId));
        appendHighlightedText(titleSpan, titleText, searchQuery);
        titleEl.appendChild(titleSpan);
        head.appendChild(titleEl);

        const meta = el("span", "drawer-history-meta");
        const elapsedSecs = Number(entry.elapsed_secs || entry.elapsedSecs || 0);
        if (elapsedSecs > 0) {
          meta.appendChild(el("span", "drawer-history-time", formatCompactElapsed(elapsedSecs)));
          meta.appendChild(el("span", "drawer-history-sep", "·"));
        }
        if (isHistoryEntryStt(entry)) {
          meta.appendChild(el("span", "drawer-history-stt", "STT"));
          meta.appendChild(el("span", "drawer-history-sep", "·"));
        }
        const statusEl = el("span", "drawer-history-status", statusLabel);
        statusEl.dataset.status = rawStatus;
        meta.appendChild(statusEl);
        head.appendChild(meta);
        btn.appendChild(head);

        const pq = entry.pending_question || entry.pendingQuestion || null;
        const statusText = entry.latest_status || entry.latestStatus || "";
        const rawPreview =
          pq && pq.question
            ? pq.question
            : statusText ||
              (entry.request && entry.request !== entry.title ? entry.request : "");
        const preview = cleanHistorySnippet(rawPreview, titleText);
        if (preview) {
          const snipEl = el("div", "drawer-history-snippet");
          appendHighlightedText(snipEl, preview, searchQuery);
          btn.appendChild(snipEl);
        }

        btn.addEventListener("click", function () {
          if (entryTurnId !== null) {
            pushJumpPoint();
            stopTtsIfSpeaking();
            hostOpenHistoryTurn(entryTurnId);
          }
          toggleHistoryDrawer(false);
        });

        activeGroup.appendChild(btn);
      });
      dom.drawerHistoryList.appendChild(activeGroup);
    }

    function appendHistoryRow(container, entry, dateMeta) {
      const entryTurnId = parsePositiveTurnId(entry.turnId || entry.turn_id || entry.id);
      const entryConvId = parsePositiveTurnId(entry.conversationId || entry.conversation_id);
      const isCurrent =
        state.viewMode === "thread" &&
        state.thread &&
        ((entryConvId !== null && state.thread.activeConversationId === entryConvId) ||
          (Array.isArray(state.thread.turns) &&
            state.thread.turns.some(function (t) {
              return (
                (entryTurnId !== null && t.turnId === entryTurnId) ||
                (entryConvId !== null && t.conversationId === entryConvId)
              );
            })));

      const btn = el("button", "drawer-item drawer-row-item drawer-history-item" + (isCurrent ? " is-active" : ""));
      btn.type = "button";

      const titleText = entry.title || entry.prompt || ("Turn #" + (entryTurnId || entry.id));
      const head = el("div", "drawer-history-head");
      const titleEl = el("span", "drawer-history-title");
      appendHighlightedText(titleEl, titleText, searchQuery);
      head.appendChild(titleEl);

      const meta = el("span", "drawer-history-meta");
      const displayTime = isSearching ? dateMeta.searchTimeLabel : dateMeta.timeLabel;
      if (displayTime) {
        meta.appendChild(el("span", "drawer-history-time", displayTime));
      }
      if (isHistoryEntryAutomated(entry)) {
        if (displayTime) {
          meta.appendChild(el("span", "drawer-history-sep", "·"));
        }
        meta.appendChild(el("span", "drawer-history-origin", "automated"));
      } else if (isHistoryEntryStt(entry)) {
        if (displayTime) {
          meta.appendChild(el("span", "drawer-history-sep", "·"));
        }
        meta.appendChild(el("span", "drawer-history-stt", "STT"));
      }
      head.appendChild(meta);
      btn.appendChild(head);

      const rawSnippet = entry.snippet || entry.answerSnippet || "";
      const snippet = cleanHistorySnippet(rawSnippet, titleText);
      if (snippet) {
        const snipEl = el("div", "drawer-history-snippet");
        appendHighlightedText(snipEl, snippet, searchQuery);
        btn.appendChild(snipEl);
      }

      btn.addEventListener("click", function () {
        if (entryTurnId !== null) {
          pushJumpPoint();
          stopTtsIfSpeaking();
          hostOpenHistoryTurn(entryTurnId);
        }
        toggleHistoryDrawer(false);
      });

      container.appendChild(btn);
    }

    if (list.length > 0) {
      if (isSearching) {
        const groupEl = el("div", "drawer-date-group");
        groupEl.appendChild(
          el(
            "div",
            "drawer-date-header",
            list.length === 1 ? "1 MATCH" : list.length + " MATCHES"
          )
        );
        list.forEach(function (entry) {
          appendHistoryRow(groupEl, entry, parseHistoryDateMeta(entry));
        });
        dom.drawerHistoryList.appendChild(groupEl);
      } else {
        let currentKey = null;
        let currentGroupEl = null;
        list.forEach(function (entry) {
          const dateMeta = parseHistoryDateMeta(entry);
          if (dateMeta.dateKey !== currentKey) {
            currentKey = dateMeta.dateKey;
            currentGroupEl = el("div", "drawer-date-group");
            currentGroupEl.appendChild(el("div", "drawer-date-header", dateMeta.groupLabel));
            dom.drawerHistoryList.appendChild(currentGroupEl);
          }
          appendHistoryRow(currentGroupEl, entry, dateMeta);
        });
      }
    }

    if (isSearching) {
      drawerSelectedIdx = 0;
      syncDrawerSelection(false);
    } else {
      clearDrawerSelection();
    }
  }

  function renderDrawerSchedules(filterQuery) {
    if (!dom.drawerHistoryList || state.drawerTab !== "schedules") return;
    dom.drawerHistoryList.innerHTML = "";
    dom.drawerHistoryList.classList.add("is-history-list");
    drawerItemNodes = [];
    selectedDrawerNode = null;
    drawerSelectedIdx = -1;

    const q = String(filterQuery || "").trim().toLowerCase();
    const list = (Array.isArray(state.schedules) ? state.schedules : []).filter(function (s) {
      if (!q) return true;
      const hay = [s.title, s.name, s.humanSchedule, s.scheduleSpec, s.status, s.mode]
        .join(" ")
        .toLowerCase();
      return hay.indexOf(q) !== -1;
    });

    if (list.length === 0) {
      dom.drawerHistoryList.appendChild(
        el("div", "drawer-empty-state", q ? "No matching schedules." : COPY.empty.schedules + ".")
      );
    } else {
      const group = el("div", "drawer-date-group");
      list.forEach(function (s) {
        const target = s.name || String(s.id);
        const isCurrent =
          state.viewMode === "schedule_inspector" &&
          state.activeScheduleTarget === target;

        const btn = el("button", "drawer-item drawer-row-item drawer-history-item" + (isCurrent ? " is-active" : ""));
        btn.type = "button";

        const head = el("div", "drawer-history-head");
        const titleEl = el("span", "drawer-history-title");
        appendHighlightedText(titleEl, s.title || s.name, q);
        head.appendChild(titleEl);

        const rawStatus = String(s.status || (s.enabled ? "active" : "paused")).toLowerCase();
        const meta = el("span", "drawer-history-meta");
        const statusEl = el("span", "drawer-schedule-status", rawStatus);
        statusEl.dataset.status = rawStatus;
        meta.appendChild(statusEl);
        head.appendChild(meta);
        btn.appendChild(head);

        const subParts = [];
        const cadence = s.humanSchedule || s.scheduleSpec || "";
        if (cadence) subParts.push(cadence);
        if (s.enabled && s.nextRunLocal) {
          subParts.push("Next: " + s.nextRunLocal);
        }
        if (subParts.length > 0) {
          const snipEl = el("div", "drawer-history-snippet");
          appendHighlightedText(snipEl, subParts.join(" · "), q);
          btn.appendChild(snipEl);
        }

        btn.addEventListener("click", function () {
          openScheduleInspectorView(target);
          toggleHistoryDrawer(false);
        });

        group.appendChild(btn);
      });
      dom.drawerHistoryList.appendChild(group);
    }

    const footerGroup = el("div", "drawer-footer-group");
    const allRow = el("button", "drawer-item drawer-row-item drawer-overview-row");
    allRow.type = "button";
    const allHead = el("div", "drawer-history-head");
    allHead.appendChild(el("span", "drawer-overview-label", "All " + COPY.sections.schedules));
    allHead.appendChild(el("kbd", "drawer-row-kbd", "s"));
    allRow.appendChild(allHead);
    allRow.addEventListener("click", function () {
      openSchedulesOverviewView();
      toggleHistoryDrawer(false);
    });
    footerGroup.appendChild(allRow);
    dom.drawerHistoryList.appendChild(footerGroup);

    if (q) {
      drawerSelectedIdx = 0;
      syncDrawerSelection(false);
    } else {
      clearDrawerSelection();
    }
  }

  function renderDrawerProjects(filterQuery) {
    if (!dom.drawerHistoryList || state.drawerTab !== "projects") return;
    dom.drawerHistoryList.innerHTML = "";
    dom.drawerHistoryList.classList.add("is-history-list");
    drawerItemNodes = [];
    selectedDrawerNode = null;
    drawerSelectedIdx = -1;

    const q = String(filterQuery || "").trim();
    const list = filterProjectsList(state.projects, state.projectsIncludeAll, q);

    if (list.length === 0) {
      dom.drawerHistoryList.appendChild(
        el(
          "div",
          "drawer-empty-state",
          q
            ? "No matching projects."
            : (state.projectsIncludeAll
                ? "No projects found in Obsidian vault."
                : "No active or planning projects.")
        )
      );
    } else {
      const group = el("div", "drawer-date-group");
      list.forEach(function (item) {
        const s = unwrapProjectSummary(item);
        const statusStr = String(s.status || "active").toLowerCase();
        const isCurrent =
          state.viewMode === "project_detail" && state.activeProjectSlug === s.slug;

        const btn = el("button", "drawer-item drawer-row-item drawer-history-item" + (isCurrent ? " is-active" : ""));
        btn.type = "button";

        const head = el("div", "drawer-history-head");
        const titleEl = el("span", "drawer-history-title");
        if (s.pinned) {
          titleEl.appendChild(el("span", "drawer-pin-mark", "★ "));
        }
        const titleSpan = el("span", "");
        appendHighlightedText(titleSpan, s.title || s.slug, q);
        titleEl.appendChild(titleSpan);
        head.appendChild(titleEl);

        const meta = el("span", "drawer-history-meta");
        const statusEl = el("span", "drawer-project-status", statusStr);
        statusEl.dataset.projectStatus = statusStr;
        meta.appendChild(statusEl);
        head.appendChild(meta);
        btn.appendChild(head);

        const subParts = [];
        if (Array.isArray(s.repos) && s.repos.length > 0) {
          subParts.push(s.repos[0]);
        } else if (s.slug) {
          subParts.push(s.slug);
        }
        const threadCount = Number(item.threadCount || item.thread_count || 0);
        const codingCount = Number(item.activeCodingCount || item.active_coding_count || 0);
        if (threadCount > 0) {
          subParts.push(threadCount + (threadCount === 1 ? " conversation" : " conversations"));
        }
        if (codingCount > 0) {
          subParts.push(codingCount + " coding");
        }
        if (subParts.length > 0) {
          const snipEl = el("div", "drawer-history-snippet");
          appendHighlightedText(snipEl, subParts.join(" · "), q);
          btn.appendChild(snipEl);
        }

        btn.addEventListener("click", function () {
          openProjectDetailView(s.slug);
          toggleHistoryDrawer(false);
        });
        group.appendChild(btn);
      });
      dom.drawerHistoryList.appendChild(group);
    }

    const footerGroup = el("div", "drawer-footer-group");
    const allRow = el("button", "drawer-item drawer-row-item drawer-overview-row");
    allRow.type = "button";
    const allHead = el("div", "drawer-history-head");
    allHead.appendChild(el("span", "drawer-overview-label", "All " + COPY.sections.projects));
    allHead.appendChild(el("kbd", "drawer-row-kbd", "p"));
    allRow.appendChild(allHead);
    allRow.addEventListener("click", function () {
      openProjectsOverviewView();
      toggleHistoryDrawer(false);
    });
    footerGroup.appendChild(allRow);
    dom.drawerHistoryList.appendChild(footerGroup);

    if (q) {
      drawerSelectedIdx = 0;
      syncDrawerSelection(false);
    } else {
      clearDrawerSelection();
    }
  }

  /* ------------------------------------------------------------------------
     Export Popover (.md, .html, .txt, .pdf) & Print Scoping
     ------------------------------------------------------------------------ */
  let exportScope = "current";

  function isExportPopoverOpen() {
    return Boolean(dom.exportPopover && !dom.exportPopover.hidden);
  }

  function closeExportPopover() {
    if (!dom.exportPopover) return;
    blurActiveInsideOverlay(dom.exportPopover);
    dom.exportPopover.hidden = true;
    if (dom.exportBtn) {
      dom.exportBtn.classList.remove("is-active");
      dom.exportBtn.setAttribute("aria-expanded", "false");
    }
  }

  function clearPdfPrintClasses() {
    document.body.classList.remove("hc-print-single-turn");
    const marked = document.querySelectorAll(".turn-card.hc-print-target");
    Array.prototype.forEach.call(marked, function (node) {
      node.classList.remove("hc-print-target");
    });
  }

  function applyPdfPrintClasses(scope, focusedCard) {
    clearPdfPrintClasses();
    if (scope === "current" && focusedCard) {
      document.body.classList.add("hc-print-single-turn");
      focusedCard.classList.add("hc-print-target");
    }
  }

  function detectFocusedTurn() {
    const turns =
      state.viewMode === "schedule_inspector" &&
      state.scheduleDetail &&
      state.scheduleDetail.latestTurn
        ? [state.scheduleDetail.latestTurn]
        : state.thread && Array.isArray(state.thread.turns)
        ? state.thread.turns
        : [];
    if (turns.length === 0) {
      return { index: 0, card: null, count: 0 };
    }
    let chosenIdx = turns.length - 1;
    let chosenCard = null;
    if (dom.readingColumn) {
      const cards = Array.prototype.slice.call(
        dom.readingColumn.querySelectorAll(".turn-card")
      );
      if (cards.length > 0) {
        chosenCard = cards[Math.min(chosenIdx, cards.length - 1)] || null;
        let bestOverlap = -1;
        const viewTop = 56;
        const viewBottom = window.innerHeight - 80;
        cards.forEach(function (card, idx) {
          const rect = card.getBoundingClientRect();
          const overlap = Math.max(
            0,
            Math.min(rect.bottom, viewBottom) - Math.max(rect.top, viewTop)
          );
          if (overlap > bestOverlap && idx < turns.length) {
            bestOverlap = overlap;
            chosenIdx = idx;
            chosenCard = card;
          }
        });
      }
    }
    return { index: chosenIdx, card: chosenCard, count: turns.length };
  }

  function captureStaticWidgetHtml(cardEl) {
    if (!cardEl) return null;
    const inlineWidgets = cardEl.querySelectorAll(".turn-body .widget-slot > :is(.hc-widget, .hc-card)");
    const bottomWrap = cardEl.querySelector(".turn-widgets");
    const bottomWidgets = bottomWrap ? bottomWrap.querySelectorAll(":scope > :is(.hc-widget, .hc-card)") : [];
    if (inlineWidgets.length === 0 && bottomWidgets.length === 0) return null;

    const bucket = document.createElement("div");
    const copy = (w) =>
      bucket.appendChild(w.matches(".hc-card") ? window.HCCards.staticCopy(w) : w.cloneNode(true));
    Array.prototype.forEach.call(inlineWidgets, copy);
    Array.prototype.forEach.call(bottomWidgets, copy);
    const forbidden = bucket.querySelectorAll("script, iframe, object, embed");
    Array.prototype.forEach.call(forbidden, function (n) {
      if (n.parentNode) n.parentNode.removeChild(n);
    });
    const allEls = bucket.querySelectorAll("*");
    Array.prototype.forEach.call(allEls, function (node) {
      ["src", "href", "action", "formaction"].forEach(function (attr) {
        const val = node.getAttribute(attr);
        if (val && /^hc:\/\//i.test(val.trim())) {
          node.removeAttribute(attr);
        }
      });
    });
    const html = bucket.innerHTML.trim();
    return html ? html : null;
  }

  function syncExportScopeUi() {
    const isThreadView = state.viewMode === "thread";
    const turns =
      isThreadView && state.thread && Array.isArray(state.thread.turns)
        ? state.thread.turns
        : [];
    const hasMulti = turns.length > 1;
    if (!hasMulti) {
      exportScope = "current";
    }
    if (dom.exportScopeRow) {
      dom.exportScopeRow.hidden = !hasMulti;
    }
    if (dom.exportScopeCurrentBtn) {
      dom.exportScopeCurrentBtn.classList.toggle("is-active", exportScope === "current");
      dom.exportScopeCurrentBtn.setAttribute(
        "aria-pressed",
        exportScope === "current" ? "true" : "false"
      );
    }
    if (dom.exportScopeThreadBtn) {
      dom.exportScopeThreadBtn.textContent = "Full thread (" + turns.length + ")";
      dom.exportScopeThreadBtn.classList.toggle("is-active", exportScope === "thread");
      dom.exportScopeThreadBtn.setAttribute(
        "aria-pressed",
        exportScope === "thread" ? "true" : "false"
      );
    }
  }

  function positionExportPopover() {
    if (!dom.exportPopover) return;
    if (dom.exportBtn && dom.exportBtn.isConnected) {
      const rect = dom.exportBtn.getBoundingClientRect();
      const rightOffset = Math.max(12, window.innerWidth - rect.right);
      dom.exportPopover.style.top = Math.round(rect.bottom + 8) + "px";
      dom.exportPopover.style.right = Math.round(rightOffset) + "px";
      return;
    }
    const topbar = document.querySelector(".topbar");
    const topbarBottom = topbar ? topbar.getBoundingClientRect().bottom : 48;
    dom.exportPopover.style.top = Math.round(topbarBottom + 8) + "px";
    dom.exportPopover.style.right = "16px";
  }

  function toggleExportPopover(forceOpen) {
    if (!dom.exportPopover) return;
    const shouldOpen =
      typeof forceOpen === "boolean" ? forceOpen : dom.exportPopover.hidden;
    if (!shouldOpen) {
      closeExportPopover();
      return;
    }
    closeModals();
    syncExportScopeUi();
    positionExportPopover();
    dom.exportPopover.hidden = false;
    if (dom.exportBtn) {
      dom.exportBtn.classList.add("is-active");
      dom.exportBtn.setAttribute("aria-expanded", "true");
    }
  }

  function buildExportPayload(format, scope) {
    if (
      state.viewMode === "schedules_overview" ||
      state.viewMode === "projects_overview"
    ) {
      return { error: "Open an answer or thread to export" };
    }

    const cards = dom.readingColumn
      ? Array.prototype.slice.call(dom.readingColumn.querySelectorAll(".turn-card"))
      : [];

    if (state.viewMode === "schedule_inspector") {
      const lt = state.scheduleDetail && state.scheduleDetail.latestTurn;
      if (!lt) {
        return { error: "No schedule answer available to export" };
      }
      const title =
        (state.scheduleDetail.summary &&
          (state.scheduleDetail.summary.title || state.scheduleDetail.summary.name)) ||
        "Schedule Output";
      const widgetHtml = captureStaticWidgetHtml(cards[0] || null);
      const md = String(lt.markdown || "");
      if (!md.trim() && !widgetHtml) {
        return { error: "Nothing to export yet" };
      }
      return {
        focusedCard: cards[0] || null,
        payload: {
          format: format,
          scope: "current",
          turnIndex: 0,
          title: title,
          turns: [
            {
              prompt: lt.prompt || "",
              hidePrompt: Boolean(lt.hidePrompt),
              createdAt: lt.createdAt || "",
              profile: lt.profile || lt.badge || "",
              lane: lt.lane || "automated",
              markdown: md,
              widgetHtml: widgetHtml
            }
          ]
        }
      };
    }

    if (state.viewMode === "project_detail" && state.projectDetail) {
      const hubBody =
        dom.readingColumn && dom.readingColumn.querySelector(".project-hub-body");
      const summary = state.projectDetail.summary || {};
      const hubText = hubBody && hubBody.innerText ? hubBody.innerText.trim() : "";
      if (!hubText) {
        return { error: "Open an answer or thread to export" };
      }
      return {
        focusedCard: null,
        payload: {
          format: format,
          scope: "current",
          turnIndex: 0,
          title: summary.title || summary.slug || "Project",
          turns: [
            {
              prompt: "",
              hidePrompt: true,
              createdAt: "",
              profile: "",
              lane: "project",
              markdown: hubText,
              widgetHtml: null
            }
          ]
        }
      };
    }

    const turns =
      state.thread && Array.isArray(state.thread.turns) ? state.thread.turns : [];
    if (turns.length === 0) {
      return { error: "Nothing to export yet" };
    }

    const focused = detectFocusedTurn();
    const serializedTurns = turns.map(function (t, idx) {
      let md = String(t.markdown || "");
      if (
        activeStreamRef &&
        activeStreamRef.turnObj === t &&
        activeStreamRef.rawBuffer &&
        activeStreamRef.rawBuffer.trim()
      ) {
        md = activeStreamRef.rawBuffer;
      }
      const widgetHtml = captureStaticWidgetHtml(cards[idx] || null);
      return {
        prompt: t.prompt || "",
        hidePrompt: Boolean(t.hidePrompt || shouldHideTurnPrompt(t)),
        createdAt: t.createdAt || "",
        profile: t.profile || t.badge || "",
        lane: t.lane || "thread",
        markdown: md,
        widgetHtml: widgetHtml
      };
    });

    const effectiveScope = turns.length > 1 ? scope : "current";
    const hasAnyContent =
      effectiveScope === "thread"
        ? serializedTurns.some(function (t) {
            return Boolean((t.markdown && t.markdown.trim()) || t.widgetHtml);
          })
        : Boolean(
            serializedTurns[focused.index] &&
              ((serializedTurns[focused.index].markdown &&
                serializedTurns[focused.index].markdown.trim()) ||
                serializedTurns[focused.index].widgetHtml)
          );

    if (!hasAnyContent) {
      return { error: "Nothing to export yet" };
    }

    return {
      focusedCard: focused.card,
      payload: {
        format: format,
        scope: effectiveScope,
        turnIndex: focused.index,
        title: (state.thread && state.thread.title) || "Answer",
        turns: serializedTurns
      }
    };
  }

  function triggerExport(format) {
    const scope = exportScope === "thread" ? "thread" : "current";
    const built = buildExportPayload(format, scope);
    closeExportPopover();
    if (!built || built.error) {
      showToast((built && built.error) || "Nothing to export yet", "warn");
      return;
    }

    if (format === "pdf") {
      applyPdfPrintClasses(built.payload.scope, built.focusedCard);
      requestAnimationFrame(function () {
        if (!hostExportAnswer(built.payload)) {
          clearPdfPrintClasses();
          showToast(HOST_BRIDGE_UNAVAILABLE, "error");
        }
      });
      return;
    }

    if (!hostExportAnswer(built.payload)) {
      showToast(HOST_BRIDGE_UNAVAILABLE, "error");
    }
  }

  /* ------------------------------------------------------------------------
     Modals: Vault / Skill Preview Sheet & Keyboard Shortcuts Cheatsheet
     ------------------------------------------------------------------------ */
  function closeModals() {
    closeExportPopover();
    blurActiveInsideOverlay(dom.vaultModal);
    blurActiveInsideOverlay(dom.keysModal);
    if (dom.vaultModal) dom.vaultModal.hidden = true;
    if (dom.keysModal) dom.keysModal.hidden = true;
    if (dom.modalBackdrop) dom.modalBackdrop.hidden = true;
  }

  function closeAllOverlays() {
    closeExportPopover();
    closeModals();
    toggleHistoryDrawer(false);
  }

  function openPreviewSheet(opts) {
    dom.vaultTitle.textContent = opts.title || "Preview";
    dom.vaultNote.textContent = opts.note || "";
    dom.vaultPre.textContent = opts.preview || "";

    dom.keysModal.hidden = true;
    dom.modalBackdrop.hidden = false;
    dom.vaultModal.hidden = false;
  }

  function openVaultSheet(ev) {
    if (ev.quiet && !ev.previewOnly) {
      return;
    }
    const path = ev.path || ev.targetPath || state.todayJournalPath;
    const saved = Boolean(ev.saved || ev.written);
    const preview =
      ev.preview || ev.markdown || ev.content || collectThreadMarkdown();

    openPreviewSheet({
      title: (saved ? "Saved to Vault · " : "Vault Preview · ") + path,
      note: saved
        ? "Written to target vault daily note."
        : (ev.message ||
            "Safe preview mode — configure a vault path to write directly to disk."),
      preview: preview
    });
  }

  function handleSkillTemplateSaved(ev) {
    const skillName = ev.skillName || ev.skill_name || "";
    const btns = Array.prototype.slice.call(
      document.querySelectorAll("[data-save-skill-btn]")
    );
    btns.forEach(function (btn) {
      if (!skillName || btn.dataset.saveSkillBtn === skillName) {
        btn.textContent = "Saved ✓";
      }
    });

    const path =
      ev.path ||
      ev.skillDir ||
      ("$XDG_CONFIG_HOME/hey-computer/skills/" + (skillName || "widget-custom") + "/SKILL.md");
    const saved = Boolean(ev.saved || ev.written);

    if (ev.preview || ev.skillMarkdown || ev.previewOnly) {
      openPreviewSheet({
        title: (saved ? "Saved Skill Template · " : "Skill Template Preview · ") + path,
        note:
          ev.message ||
          (saved
            ? "Skill template written (0700 dir, 0600 files) and ready for show_widget reuse."
            : "Safe preview of SKILL.md + template.html."),
        preview:
          ev.preview ||
          ((ev.skillMarkdown || "") +
            (ev.templateHtml ? "\n\n<!-- template.html -->\n" + ev.templateHtml : ""))
      });
    } else {
      showToast(ev.message || ("Saved skill template: " + (skillName || path)), "ok");
    }
  }

  function toggleKeysModal(forceOpen) {
    const shouldOpen =
      typeof forceOpen === "boolean" ? forceOpen : dom.keysModal.hidden;
    if (!shouldOpen) {
      blurActiveInsideOverlay(dom.keysModal);
    }
    dom.vaultModal.hidden = true;
    dom.keysModal.hidden = !shouldOpen;
    dom.modalBackdrop.hidden = !shouldOpen;
  }

  function saveCurrentToVault() {
    const title =
      state.viewMode === "schedule_inspector" && state.scheduleDetail && state.scheduleDetail.summary
        ? (state.scheduleDetail.summary.title || state.scheduleDetail.summary.name || "Schedule")
        : ((state.thread && state.thread.title) || "Answer");
    hostSaveVault(collectThreadMarkdown(), "append", title);
  }

  /* ------------------------------------------------------------------------
     Host Event Dispatcher (window.__hcDispatch)
     ------------------------------------------------------------------------ */
  function resolveCodeBlockForEvent(ev) {
    if (ev.blockId && codeBlocksById.has(String(ev.blockId))) {
      return codeBlocksById.get(String(ev.blockId));
    }
    if (ev.codeIndex !== undefined && codeBlocksById.has("idx:" + String(ev.codeIndex))) {
      return codeBlocksById.get("idx:" + String(ev.codeIndex));
    }
    if (ev.id !== undefined && codeBlocksById.has(String(ev.id))) {
      return codeBlocksById.get(String(ev.id));
    }
    return lastRunCodeBlock;
  }

  window.__hcDispatch = function (ev) {
    if (!ev || typeof ev !== "object") return;
    if (prevDispatch && prevDispatch !== window.__hcDispatch) {
      try {
        prevDispatch(ev);
      } catch (_) {}
    }

    switch (ev.type) {
      case "toast":
        showToast(ev.message || ev.text || "Done", ev.kind || ev.level || "ok");
        break;

      case "theme_changed": {
        const sysDark =
          typeof ev.systemDark === "boolean"
            ? ev.systemDark
            : (typeof ev.dark === "boolean" ? ev.dark : undefined);
        applyTheme(ev.forceTheme || ev.theme || state.theme, sysDark);
        break;
      }

      case "palette_changed":
        applyPalette(ev.palette && typeof ev.palette === "object" ? ev.palette : ev);
        applyMaterialRoles(ev.material);
        break;

      case "focus_composer":
        if (dom.composerInput) {
          dom.composerInput.focus();
        }
        break;

      case "external_prompt_edited": {
        state.externalEditing = false;
        if (ev.error) {
          showToast(String(ev.error), "warn");
        } else if (!ev.cancelled && typeof ev.text === "string" && dom.composerInput) {
          const normalized = ev.text.replace(/\r?\n$/, "");
          dom.composerInput.value = normalized;
          if (typeof dom.autoResizeComposer === "function") {
            dom.autoResizeComposer();
          }
          const len = normalized.length;
          try {
            dom.composerInput.setSelectionRange(len, len);
          } catch (_) {}
        }
        if (dom.composerInput) {
          dom.composerInput.focus();
        }
        break;
      }

      case "find_status":
        state.findFound = Boolean(ev.found);
        state.findCount = typeof ev.count === "number" ? ev.count : null;
        if (state.findQuery) {
          state.findActive = true;
        }
        updateFindCountUi();
        break;

      case "tts_state":
        setSpeakingState(Boolean(ev.speaking));
        break;

      case "schedules_loaded":
        state.schedules = Array.isArray(ev.schedules) ? ev.schedules : [];
        if (state.viewMode === "schedules_overview") {
          renderSchedulesOverview(true);
        }
        if (isHistoryDrawerOpen() && state.drawerTab === "schedules") {
          renderDrawerSchedules(dom.drawerSearch ? dom.drawerSearch.value.trim() : "");
        }
        break;

      case "schedule_loaded": {
        const detail = normalizeScheduleDetail(ev.detail, dropCapEnabled);
        if (detail) {
          renderScheduleInspector(detail, false);
        }
        break;
      }

      case "projects_loaded":
        state.projects = Array.isArray(ev.projects) ? ev.projects : [];
        if (state.viewMode === "projects_overview") {
          renderProjectsOverview(true);
        }
        if (isHistoryDrawerOpen() && state.drawerTab === "projects") {
          renderDrawerProjects(dom.drawerSearch ? dom.drawerSearch.value.trim() : "");
        }
        break;

      case "project_loaded": {
        const detail = normalizeProjectDetail(ev.detail);
        if (detail) {
          state.projectMemorySaving = false;
          state.projectMemoryError = "";
          if (
            state.projectPagePreview &&
            state.projectPagePreview.slug !== (detail.summary && detail.summary.slug)
          ) {
            state.projectPagePreview = null;
          }
          renderProjectDetail(detail, false);
        }
        break;
      }

      case "project_memory_saved":
        state.projectMemorySaving = false;
        state.projectMemoryError = "";
        if (
          state.projectDetail &&
          state.projectDetail.summary &&
          state.projectDetail.summary.slug === ev.slug &&
          ev.memory
        ) {
          state.projectDetail.memory = ev.memory;
          if (dom.projectMemoryTextarea) {
            dom.projectMemoryTextarea.value = String(ev.memory.target_content || "");
          }
          updateProjectMemoryMeterUi();
        }
        break;

      case "project_memory_error":
        state.projectMemorySaving = false;
        state.projectMemoryError = String(ev.message || "Project memory save failed");
        updateProjectMemoryMeterUi();
        break;

      case "project_meta_updated":
        if (
          state.projectDetail &&
          state.projectDetail.summary &&
          state.projectDetail.summary.slug === ev.slug &&
          ev.summary
        ) {
          state.projectDetail.summary = ev.summary;
          if (state.viewMode === "project_detail") {
            renderProjectDetail(state.projectDetail, true);
          }
        }
        break;

      case "project_page_preview":
        if (ev.slug && ev.html !== undefined) {
          state.projectPagePreview = {
            slug: String(ev.slug),
            title: String(ev.title || ev.relPath || "Page"),
            relPath: String(ev.relPath || ev.rel_path || ""),
            html: String(ev.html || "")
          };
          if (
            state.viewMode === "project_detail" &&
            state.projectDetail &&
            state.projectDetail.summary &&
            state.projectDetail.summary.slug === state.projectPagePreview.slug
          ) {
            renderProjectDetail(state.projectDetail, true);
          }
        }
        break;

      case "thread_project_updated": {
        const nextSlug = ev.projectSlug || ev.project_slug || null;
        if (state.thread) {
          state.thread.projectSlug = nextSlug;
          if (Array.isArray(state.thread.turns)) {
            state.thread.turns.forEach(function (t) {
              t.projectSlug = nextSlug;
            });
          }
        }
        if (state.viewMode === "thread") {
          renderActiveThread(null, { preserveScroll: true });
        }
        break;
      }

      case "coding_action_done":
        if (!ev.ok && state.viewMode === "project_detail" && state.projectDetail) {
          renderProjectDetail(state.projectDetail, true);
        }
        break;

      case "open_history":
        toggleHistoryDrawer(true, {
          tab: "history",
          query: typeof ev.query === "string" ? ev.query : undefined,
          focusSearch: true
        });
        break;

      case "code_run_started": {
        const block = resolveCodeBlockForEvent(ev);
        markCodeRunning(block, ev.lang || "snippet");
        break;
      }

      case "code_run_finished": {
        const block = resolveCodeBlockForEvent(ev);
        renderCodeFinished(block, ev);
        break;
      }

      case "stream_snapshot":
        handleStreamSnapshot(ev);
        break;

      case "stream_start":
        handleStreamStart(ev);
        break;

      case "stream_progress":
        handleStreamProgress(ev);
        break;

      case "stream_status_note":
        handleStreamStatusNote(ev);
        break;

      case "stream_question":
        handleStreamQuestion(ev);
        break;

      case "stream_question_cleared":
        handleStreamQuestionCleared(ev);
        break;

      case "stream_inbox_queued":
        handleStreamInboxQueued(ev);
        break;

      case "stream_attach_ended":
        handleStreamAttachEnded(ev);
        break;

      case "queue_prompt_error":
        handleQueuePromptError(ev);
        break;

      case "question_answer_error":
        handleQuestionAnswerError(ev);
        break;

      case "cancel_thread_error":
        handleCancelThreadError(ev);
        break;

      case "stream_chunk":
        handleStreamChunk(ev);
        break;

      case "stream_widget":
        handleStreamWidget(ev);
        break;

      case "stream_reset":
        handleStreamReset();
        break;

      case "stream_done":
        handleStreamDone(ev);
        break;

      case "stream_error":
        handleStreamError(ev);
        break;

      case "history_results": {
        const results = ev.results || ev.items || ev.turns || [];
        const active = ev.activeThreads || ev.active_threads;
        renderHistoryResults(results, active);
        break;
      }

      case "memory_loaded":
        state.memory.loaded = true;
        state.memory.loading = false;
        state.memory.saving = false;
        state.memory.error = "";
        state.memory.targetFile = String(ev.targetFile || ev.target_file || "");
        state.memory.targetContent = String(ev.targetContent || ev.target_content || "");
        state.memory.savedContent = state.memory.targetContent;
        state.memory.targetUsedChars = Number(ev.targetUsedChars || ev.target_used_chars || 0);
        state.memory.targetMaxChars = Number(ev.targetMaxChars || ev.target_max_chars || 0);
        state.memory.combinedUsedChars = Number(
          ev.combinedUsedChars || ev.combined_used_chars || 0
        );
        state.memory.maxChars = Number(ev.maxChars || ev.max_chars || 0);
        state.memory.readOnly = Array.isArray(ev.readOnly || ev.read_only)
          ? (ev.readOnly || ev.read_only)
          : [];
        renderMemoryPanel(true);
        break;

      case "memory_error":
        state.memory.loading = false;
        state.memory.saving = false;
        state.memory.error = String(ev.message || "Memory operation failed");
        renderMemoryPanel(false);
        break;

      case "thread_loaded": {
        cancelStreamRenderRaf(activeStreamRef);
        activeStreamRef = null;
        if (Array.isArray(ev.activatedDayPlanDates || ev.activated_day_plan_dates)) {
          state.activatedDayPlanDates = (
            ev.activatedDayPlanDates || ev.activated_day_plan_dates
          ).slice();
          window.__HC_ACTIVATED_DAY_PLAN_DATES__ = state.activatedDayPlanDates.slice();
        }
        state.thread = normalizeThread(ev.thread, dropCapEnabled);
        lastSyncedThreadRef = state.thread;
        const latest = parsePositiveTurnId(ev.latestTurnId);
        if (latest !== null) {
          state.latestTurnId = latest;
        }
        renderActiveThread(ev.turnId);
        break;
      }

      case "card_action":
        handleCardAction(ev);
        break;

      case "cards_changed":
        showChangedCards(ev.widgets);
        break;

      case "widget_ack": {
        if (Array.isArray(ev.activatedDayPlanDates || ev.activated_day_plan_dates)) {
          updateActivatedDayPlanDates(
            ev.activatedDayPlanDates || ev.activated_day_plan_dates
          );
        }
        break;
      }

      case "vault_saved":
        openVaultSheet(ev);
        break;

      case "export_done":
        clearPdfPrintClasses();
        showExportToast(ev);
        break;

      case "export_failed":
        clearPdfPrintClasses();
        showToast(ev.message || "Export failed", "error");
        break;

      case "remarkable_result":
        handleRemarkableResult(ev);
        break;

      case "skill_template_saved":
        handleSkillTemplateSaved(ev);
        break;

      case "viewer_focus": {
        if (ev.openMemory) {
          toggleHistoryDrawer(true, { tab: "memory", focusMemory: true });
        } else if (ev.openHistory) {
          toggleHistoryDrawer(true, {
            tab: "history",
            focusSearch: Boolean(ev.recallQuery),
            query: typeof ev.recallQuery === "string" ? ev.recallQuery : undefined,
          });
        } else if (ev.initialFind) {
          openFindBar(String(ev.initialFind));
        } else if (ev.focusComposer && dom.composerInput) {
          requestAnimationFrame(function () {
            dom.composerInput.focus();
          });
        }
        break;
      }

      case "widget_error":
        window.dispatchEvent(new CustomEvent("hc:widget-error", { detail: ev }));
        showToast("Widget script error caught", "error");
        break;

      default:
        break;
    }
  };

  if (!rawHost) {
    window.addEventListener("error", function (errEv) {
      const detail = {
        message: errEv.message || "Uncaught ReferenceError",
        source: errEv.filename || "widget",
        line: errEv.lineno || 0,
        column: errEv.colno || 0,
        stack: errEv.error && errEv.error.stack ? errEv.error.stack : ""
      };
      window.dispatchEvent(new CustomEvent("hc:widget-error", { detail: detail }));
      showToast("Caught widget JS error: " + detail.message, "error");
    });
  }

  /* ------------------------------------------------------------------------
     Build Complete Application Shell inside <body>
     ------------------------------------------------------------------------ */
  function mountApp() {
    document.body.innerHTML = "";

    /* 1. Single-Row Top Editorial Bar */
    const topbar = el("header", "topbar");
    const topbarInner = el("div", "topbar-inner");
    const topbarLeft = el("div", "topbar-left");
    const topbarRight = el("div", "topbar-right");

    const historyBtn = el("button", "nav-btn");
    historyBtn.type = "button";
    historyBtn.title =
      "Sidebar: " +
      COPY.sections.conversations +
      ", " +
      COPY.sections.projects +
      ", " +
      COPY.sections.schedules +
      " & " +
      COPY.sections.memory +
      " (h)";
    historyBtn.appendChild(el("span", "", "☰ " + COPY.sections.conversations));
    historyBtn.appendChild(el("span", "kbd-hint", "h"));
    historyBtn.addEventListener("click", function () {
      toggleHistoryDrawer();
    });
    dom.historyBtn = historyBtn;
    topbarLeft.appendChild(historyBtn);

    const topbarTitle = el("span", "topbar-title", "");
    dom.topbarTitle = topbarTitle;
    topbarLeft.appendChild(topbarTitle);

    function makeActionBtn(label, keyHint, title, onClick) {
      const b = el("button", "nav-btn");
      b.type = "button";
      b.title = title;
      b.appendChild(el("span", "", label));
      if (keyHint) b.appendChild(el("span", "kbd-hint", keyHint));
      b.addEventListener("click", onClick);
      return b;
    }

    const speakBtn = makeActionBtn(
      "Speak",
      "s",
      "Read selection or current turn aloud (s)",
      function () {
        toggleSpeakCurrent();
      }
    );
    dom.speakBtn = speakBtn;

    const copyBtn = makeActionBtn(
      "Copy",
      "y",
      "Copy selection or full Markdown answer (y / Y)",
      function () {
        copySelectionOrMarkdown(false);
      }
    );

    const infoBtn = makeActionBtn(
      "Info",
      "I",
      "Toggle turn metadata, duration, and wallpaper palette (Shift+I)",
      function () {
        toggleTurnInfo();
      }
    );
    dom.infoBtn = infoBtn;

    const keysBtn = makeActionBtn("?", null, "Keyboard shortcuts (?)", function () {
      toggleKeysModal();
    });

    topbarRight.appendChild(speakBtn);
    topbarRight.appendChild(copyBtn);
    topbarRight.appendChild(infoBtn);
    topbarRight.appendChild(keysBtn);

    topbarInner.appendChild(topbarLeft);
    topbarInner.appendChild(topbarRight);
    topbar.appendChild(topbarInner);
    document.body.appendChild(topbar);

    /* 1a. Compact Export Popover Menu (`Ctrl+E`) */
    const exportPopover = el("div", "export-popover");
    exportPopover.hidden = true;
    exportPopover.setAttribute("role", "menu");
    exportPopover.setAttribute("aria-label", "Export answer");

    const expHead = el("div", "export-popover-head");
    expHead.appendChild(el("span", "export-popover-title", "Export"));
    expHead.appendChild(el("span", "export-popover-dest", "~/Downloads"));
    exportPopover.appendChild(expHead);

    const expScopeRow = el("div", "export-scope-row");
    expScopeRow.hidden = true;
    const expScopeCurrentBtn = el("button", "export-scope-btn is-active", "Current turn");
    expScopeCurrentBtn.type = "button";
    expScopeCurrentBtn.setAttribute("aria-pressed", "true");
    expScopeCurrentBtn.addEventListener("click", function () {
      exportScope = "current";
      syncExportScopeUi();
    });
    const expScopeThreadBtn = el("button", "export-scope-btn", "Full conversation");
    expScopeThreadBtn.type = "button";
    expScopeThreadBtn.setAttribute("aria-pressed", "false");
    expScopeThreadBtn.addEventListener("click", function () {
      exportScope = "thread";
      syncExportScopeUi();
    });
    expScopeRow.appendChild(expScopeCurrentBtn);
    expScopeRow.appendChild(expScopeThreadBtn);
    exportPopover.appendChild(expScopeRow);

    const expList = el("div", "export-format-list");
    const exportFormats = [
      { id: "md", label: "Markdown", ext: ".md", desc: "Raw Markdown with header" },
      { id: "html", label: "Standalone HTML", ext: ".html", desc: "Self-contained styled page" },
      { id: "txt", label: "Plain Text", ext: ".txt", desc: "Clean text, no markup" },
      { id: "pdf", label: "PDF", ext: ".pdf", desc: "Light-mode print document" }
    ];
    exportFormats.forEach(function (fmt) {
      const btn = el("button", "export-format-btn");
      btn.type = "button";
      btn.setAttribute("role", "menuitem");
      btn.dataset.exportFormat = fmt.id;

      const leftCol = el("span", "export-format-main");
      leftCol.appendChild(el("span", "export-format-label", fmt.label));
      leftCol.appendChild(el("span", "export-format-desc", fmt.desc));
      btn.appendChild(leftCol);
      btn.appendChild(el("span", "export-format-ext", fmt.ext));

      btn.addEventListener("click", function () {
        triggerExport(fmt.id);
      });
      expList.appendChild(btn);
    });
    exportPopover.appendChild(expList);
    document.body.appendChild(exportPopover);

    dom.exportPopover = exportPopover;
    dom.exportScopeRow = expScopeRow;
    dom.exportScopeCurrentBtn = expScopeCurrentBtn;
    dom.exportScopeThreadBtn = expScopeThreadBtn;

    document.addEventListener("mousedown", function (ev) {
      if (!isExportPopoverOpen()) return;
      if (
        exportPopover.contains(ev.target) ||
        (dom.exportBtn && dom.exportBtn.contains(ev.target))
      ) {
        return;
      }
      closeExportPopover();
    });
    window.addEventListener("resize", function () {
      if (isExportPopoverOpen()) {
        positionExportPopover();
      }
    });

    /* 1b. Floating Flexoki In-Page Search Pill (`/` or `Ctrl-f`) */
    const findBar = el("div", "find-bar");
    findBar.hidden = true;
    findBar.setAttribute("role", "search");
    findBar.appendChild(el("span", "find-prefix", "/"));

    const findInput = el("input", "find-input");
    findInput.type = "text";
    findInput.placeholder = "Find in page… (smartcase)";
    findInput.setAttribute("aria-label", "Find in page");
    findInput.addEventListener("input", function () {
      const q = findInput.value;
      state.findQuery = q;
      if (!q) {
        state.findActive = false;
        state.findCount = null;
        state.findFound = null;
        updateFindCountUi();
        hostFindClose();
      } else {
        state.findActive = true;
        hostFindSearch(q);
      }
    });
    findInput.addEventListener("keydown", function (ev) {
      if (ev.key === "Escape") {
        ev.preventDefault();
        ev.stopPropagation();
        closeFindBar(true);
      } else if (ev.key === "Enter") {
        ev.preventDefault();
        ev.stopPropagation();
        if (!state.findQuery) {
          closeFindBar(true);
          return;
        }
        if (ev.shiftKey) {
          hostFindPrev();
        } else {
          if (
            findOriginScrollY !== null &&
            Math.abs(window.scrollY - findOriginScrollY) >= 24
          ) {
            pushJumpPoint(findOriginScrollY);
          }
          findOriginScrollY = null;
          findInput.blur();
        }
      }
    });

    const findCount = el("span", "find-count", "");
    const findPrevBtn = el("button", "find-btn", "‹");
    findPrevBtn.type = "button";
    findPrevBtn.title = "Previous match (N)";
    findPrevBtn.addEventListener("click", function () {
      if (state.findQuery) hostFindPrev();
    });

    const findNextBtn = el("button", "find-btn", "›");
    findNextBtn.type = "button";
    findNextBtn.title = "Next match (n)";
    findNextBtn.addEventListener("click", function () {
      if (state.findQuery) hostFindNext();
    });

    const findCloseBtn = el("button", "find-btn", "×");
    findCloseBtn.type = "button";
    findCloseBtn.title = "Clear highlights & close (Esc)";
    findCloseBtn.addEventListener("click", function () {
      closeFindBar(true);
    });

    findBar.appendChild(findInput);
    findBar.appendChild(findCount);
    findBar.appendChild(findPrevBtn);
    findBar.appendChild(findNextBtn);
    findBar.appendChild(findCloseBtn);
    document.body.appendChild(findBar);
    dom.findBar = findBar;
    dom.findInput = findInput;
    dom.findCount = findCount;

    /* 2. Main Reading Column */
    const readingShell = el("main", "reading-shell");
    const readingColumn = el("div", "reading-column");
    readingColumn.id = "reading-column";
    readingShell.appendChild(readingColumn);
    document.body.appendChild(readingShell);
    dom.readingColumn = readingColumn;

    /* 3. Clean Sticky Bottom Follow-Up Composer */
    const composerDock = el("footer", "composer-dock");
    const composerCard = el("form", "composer-card");
    dom.composerDock = composerDock;
    dom.composerCard = composerCard;

    let lastComposerDockHeight = 0;

    function syncComposerDockClearance(adjustScroll) {
      if (!dom.composerDock) return;
      const dockRect = dom.composerDock.getBoundingClientRect();
      const newHeight = Math.ceil(dockRect.height);
      if (newHeight <= 0) return;

      const prevHeight = lastComposerDockHeight;
      const delta = prevHeight > 0 ? newHeight - prevHeight : 0;

      let shouldPushScroll = false;
      let targetY = null;
      if (adjustScroll && delta !== 0 && prevHeight > 0) {
        const nearBottom =
          window.scrollY + window.innerHeight >=
          document.documentElement.scrollHeight - Math.max(0, delta) - 200;
        let wouldOverlap = false;
        if (delta > 0 && dom.readingColumn) {
          const colRect = dom.readingColumn.getBoundingClientRect();
          wouldOverlap = colRect.bottom > dockRect.top - 16;
        }
        shouldPushScroll = nearBottom || wouldOverlap;
        if (shouldPushScroll) {
          targetY = Math.max(0, window.scrollY + delta);
        }
      }

      if (newHeight !== prevHeight) {
        document.documentElement.style.setProperty(
          "--composer-dock-height",
          newHeight + "px"
        );
        lastComposerDockHeight = newHeight;
      }

      if (shouldPushScroll && targetY !== null) {
        cancelScrollAnim();
        window.scrollTo({ top: targetY, behavior: "instant" });
      }
    }

    const textarea = el("textarea", "composer-textarea");
    textarea.rows = 1;
    textarea.placeholder = getComposerPlaceholder();
    textarea.addEventListener("blur", function () {
      if (!textarea.value.trim()) {
        textarea.placeholder = getComposerPlaceholder();
      }
    });

    function autoResizeComposer() {
      textarea.style.height = "auto";
      textarea.style.height = Math.min(150, textarea.scrollHeight) + "px";
      syncComposerDockClearance(true);
    }
    dom.autoResizeComposer = autoResizeComposer;

    function requestExternalPromptEdit() {
      if (state.externalEditing) return;
      state.externalEditing = true;
      if (!hostEditPromptExternal(textarea.value)) {
        state.externalEditing = false;
        showToast("External editor unavailable", "warn");
      }
    }

    function submitComposer(steerMode) {
      const val = textarea.value.trim();
      if (!val) return;

      if (activeStreamRef && hasActivePendingQuestion()) {
        const convId = resolveActiveConversationId();
        textarea.value = "";
        autoResizeComposer();
        submitQuestionAnswer(convId, val, null);
        return;
      }

      // Before the text is taken out of the field.
      if (cardStartsTurn()) return;

      let resolvedProfile =
        state.selectedProfile && state.selectedProfile !== "auto"
          ? state.selectedProfile
          : undefined;
      let promptText = val;
      const slashMatch = val.match(/^\/(carbon|c|deep|d|fast)(?:\s+([\s\S]*))?$/i);
      if (slashMatch) {
        const alias = slashMatch[1].toLowerCase();
        const rest = String(slashMatch[2] || "").trim();
        if (!rest) {
          showToast("Enter a prompt after /" + alias, "warn");
          return;
        }
        if (alias === "carbon" || alias === "c") {
          resolvedProfile = "carbon";
        } else if (alias === "deep" || alias === "d") {
          resolvedProfile = "deep";
        } else if (alias === "fast") {
          resolvedProfile = "fast";
        }
        promptText = rest;
      }

      const changes = dom.changesChip ? dom.changesChip.take() : "";
      if (changes) promptText += "\n\n" + changes;
      textarea.value = "";
      autoResizeComposer();
      if (dom.changesChip) dom.changesChip.sync();

      const sendOpts = {};
      if (resolvedProfile) {
        sendOpts.profile = resolvedProfile;
      }
      if (state.viewMode === "project_detail" && state.activeProjectSlug) {
        sendOpts.new = true;
        sendOpts.project = state.activeProjectSlug;
      }
      const optsArg = Object.keys(sendOpts).length > 0 ? sendOpts : undefined;

      if (activeStreamRef) {
        if (steerMode) {
          sendSteerPrompt(promptText, optsArg);
        } else {
          sendQueuePrompt(promptText, optsArg);
        }
        return;
      }

      window.sendPrompt(promptText, optsArg);
    }

    textarea.addEventListener("input", autoResizeComposer);
    if (window.HCCards) {
      dom.changesChip = window.HCCards.changesChip({
        text: () => textarea.value,
        // An answer to a question of Computer is no message.
        wanted: () => !(activeStreamRef && hasActivePendingQuestion()),
        // Without scrolling, or the next row to tick would move away under the mouse.
        resized: () => syncComposerDockClearance(false)
      });
      textarea.addEventListener("input", dom.changesChip.sync);
      composerCard.appendChild(dom.changesChip.root);
    }
    textarea.addEventListener("keydown", function (ev) {
      if (ev.isComposing) return;

      if (
        ev.ctrlKey &&
        !ev.altKey &&
        !ev.metaKey &&
        !ev.shiftKey &&
        (ev.key === "w" || ev.key === "W")
      ) {
        ev.preventDefault();
        ev.stopPropagation();
        deleteWordBackward(textarea);
        return;
      }

      if (
        ev.ctrlKey &&
        !ev.altKey &&
        !ev.metaKey &&
        !ev.shiftKey &&
        (ev.key === "g" || ev.key === "G")
      ) {
        ev.preventDefault();
        ev.stopPropagation();
        requestExternalPromptEdit();
        return;
      }

      if ((ev.metaKey || ev.ctrlKey) && ev.shiftKey && ev.key === "Enter") {
        ev.preventDefault();
        submitComposer(Boolean(activeStreamRef) && !hasActivePendingQuestion());
      } else if (
        (ev.metaKey || ev.ctrlKey) &&
        !ev.shiftKey &&
        !ev.altKey &&
        ev.key === "Enter"
      ) {
        ev.preventDefault();
        insertTextAtCursor(textarea, "\n");
      } else if (
        ev.key === "Enter" &&
        !ev.shiftKey &&
        !ev.altKey &&
        !ev.ctrlKey &&
        !ev.metaKey
      ) {
        ev.preventDefault();
        submitComposer(false);
      } else if (ev.key === "Escape") {
        ev.preventDefault();
        ev.stopPropagation();
        textarea.blur();
      }
    });

    const composerProfiles = ["auto"].concat(state.availableProfiles || []);
    const profilePill = el(
      "button",
      "composer-profile-pill",
      formatProfileLabel(state.selectedProfile)
    );
    profilePill.type = "button";
    profilePill.dataset.badge = state.selectedProfile || "auto";
    profilePill.title =
      composerProfiles.length > 1
        ? "Profile: " +
          formatProfileLabel(state.selectedProfile) +
          " (click to cycle, or prefix /fast, /deep, /d, /carbon, /c)"
        : "Profile: Auto (prefix /fast, /deep, /d, /carbon, /c)";
    profilePill.disabled = composerProfiles.length <= 1;
    profilePill.addEventListener("click", function () {
      if (composerProfiles.length <= 1) return;
      const curIdx = composerProfiles.indexOf(state.selectedProfile);
      const nextProfile = composerProfiles[(curIdx + 1) % composerProfiles.length];
      state.selectedProfile = nextProfile;
      profilePill.textContent = formatProfileLabel(nextProfile);
      profilePill.dataset.badge = nextProfile;
      profilePill.title =
        "Profile: " +
        formatProfileLabel(nextProfile) +
        " (click to cycle, or prefix /fast, /deep, /d, /carbon, /c)";
    });
    dom.profilePill = profilePill;

    const steerBtn = el("button", "composer-steer-btn", "Steer now");
    steerBtn.type = "button";
    steerBtn.hidden = true;
    steerBtn.title = "Interrupt current turn and steer immediately (Ctrl+Shift+Enter)";
    steerBtn.addEventListener("click", function () {
      submitComposer(true);
    });
    dom.steerBtn = steerBtn;

    composerCard.addEventListener("submit", function (ev) {
      ev.preventDefault();
      submitComposer(false);
    });

    composerCard.appendChild(textarea);
    composerCard.appendChild(profilePill);
    composerCard.appendChild(steerBtn);
    composerDock.appendChild(composerCard);
    document.body.appendChild(composerDock);
    dom.composerInput = textarea;
    syncComposerState();

    if (typeof ResizeObserver === "function") {
      const dockObserver = new ResizeObserver(function () {
        syncComposerDockClearance(true);
      });
      dockObserver.observe(composerDock);
    }
    requestAnimationFrame(function () {
      syncComposerDockClearance(false);
    });

    /* 4. Slide-Over History & Schedules Drawer (inert when closed) */
    const drawerBackdrop = el("div", "drawer-backdrop");
    drawerBackdrop.hidden = true;
    drawerBackdrop.addEventListener("click", function () {
      toggleHistoryDrawer(false);
    });
    dom.drawerBackdrop = drawerBackdrop;

    const historyDrawer = el("aside", "history-drawer");
    historyDrawer.inert = true;
    historyDrawer.setAttribute("aria-hidden", "true");
    historyDrawer.setAttribute(
      "aria-label",
      COPY.sections.conversations +
        ", " +
        COPY.sections.projects +
        ", " +
        COPY.sections.schedules +
        ", and " +
        COPY.sections.memory
    );

    const drawerHeader = el("div", "drawer-header");
    const drawerClose = el("button", "drawer-close-btn");
    drawerClose.type = "button";
    drawerClose.setAttribute("aria-label", "Close drawer");
    drawerClose.appendChild(el("span", "drawer-close-key", "esc"));
    drawerClose.appendChild(el("span", "drawer-close-x", "×"));
    drawerClose.addEventListener("click", function () {
      toggleHistoryDrawer(false);
    });
    drawerHeader.appendChild(drawerClose);

    const drawerTabs = el("div", "drawer-tabs");
    drawerTabs.setAttribute("role", "tablist");
    const tabHistory = el("button", "drawer-tab is-active");
    tabHistory.type = "button";
    tabHistory.setAttribute("role", "tab");
    tabHistory.appendChild(el("span", "drawer-tab-label", COPY.sections.conversations));
    const tabHistoryCount = el("span", "drawer-tab-count", "");
    tabHistoryCount.hidden = true;
    tabHistory.appendChild(tabHistoryCount);
    tabHistory.addEventListener("click", function () {
      setDrawerTab("history");
    });
    const tabProjects = el("button", "drawer-tab", COPY.sections.projects);
    tabProjects.type = "button";
    tabProjects.setAttribute("role", "tab");
    tabProjects.addEventListener("click", function () {
      setDrawerTab("projects");
    });
    const tabSchedules = el("button", "drawer-tab", COPY.sections.schedules);
    tabSchedules.type = "button";
    tabSchedules.setAttribute("role", "tab");
    tabSchedules.addEventListener("click", function () {
      setDrawerTab("schedules");
    });
    const tabMemory = el("button", "drawer-tab", COPY.sections.memory);
    tabMemory.type = "button";
    tabMemory.setAttribute("role", "tab");
    tabMemory.addEventListener("click", function () {
      setDrawerTab("memory");
    });
    drawerTabs.appendChild(tabHistory);
    drawerTabs.appendChild(tabProjects);
    drawerTabs.appendChild(tabSchedules);
    drawerTabs.appendChild(tabMemory);
    dom.drawerTabHistory = tabHistory;
    dom.drawerHistoryCount = tabHistoryCount;
    dom.drawerTabProjects = tabProjects;
    dom.drawerTabSchedules = tabSchedules;
    dom.drawerTabMemory = tabMemory;

    const searchWrap = el("div", "drawer-search-wrap");
    dom.drawerSearchWrap = searchWrap;
    const searchBox = el("div", "drawer-search-box");
    const searchIcon = document.createElementNS("http://www.w3.org/2000/svg", "svg");
    searchIcon.setAttribute("class", "drawer-search-icon");
    searchIcon.setAttribute("viewBox", "0 0 16 16");
    searchIcon.setAttribute("width", "14");
    searchIcon.setAttribute("height", "14");
    searchIcon.setAttribute("fill", "none");
    searchIcon.setAttribute("aria-hidden", "true");
    const searchCircle = document.createElementNS("http://www.w3.org/2000/svg", "circle");
    searchCircle.setAttribute("cx", "7");
    searchCircle.setAttribute("cy", "7");
    searchCircle.setAttribute("r", "4.75");
    searchCircle.setAttribute("stroke", "currentColor");
    searchCircle.setAttribute("stroke-width", "1.45");
    const searchHandle = document.createElementNS("http://www.w3.org/2000/svg", "path");
    searchHandle.setAttribute("d", "M10.75 10.75L13.75 13.75");
    searchHandle.setAttribute("stroke", "currentColor");
    searchHandle.setAttribute("stroke-width", "1.45");
    searchHandle.setAttribute("stroke-linecap", "round");
    searchIcon.appendChild(searchCircle);
    searchIcon.appendChild(searchHandle);
    searchBox.appendChild(searchIcon);

    const searchInput = el("input", "drawer-search-input");
    searchInput.type = "search";
    searchInput.placeholder = "Search conversations…";
    searchInput.setAttribute("aria-label", "Search conversations");
    let searchTimer = null;
    searchInput.addEventListener("input", function () {
      clearTimeout(searchTimer);
      syncDrawerSearchUi();
      const q = searchInput.value.trim();
      if (state.drawerTab === "projects") {
        renderDrawerProjects(q);
        return;
      }
      if (state.drawerTab === "schedules") {
        renderDrawerSchedules(q);
        return;
      }
      searchTimer = setTimeout(function () {
        if (!hostSearchHistory(q)) {
          renderHistoryResults(state.history);
        }
      }, 130);
    });
    searchInput.addEventListener("focus", syncDrawerSearchUi);
    searchInput.addEventListener("blur", syncDrawerSearchUi);
    searchInput.addEventListener("keydown", function (ev) {
      if (ev.key === "Escape") {
        ev.preventDefault();
        ev.stopPropagation();
        searchInput.blur();
      } else if (ev.key === "ArrowDown" || (ev.ctrlKey && ev.key.toLowerCase() === "n")) {
        ev.preventDefault();
        ev.stopPropagation();
        moveDrawerSelection(1);
      } else if (ev.key === "ArrowUp" || (ev.ctrlKey && ev.key.toLowerCase() === "p")) {
        ev.preventDefault();
        ev.stopPropagation();
        moveDrawerSelection(-1);
      } else if (ev.key === "Enter") {
        ev.preventDefault();
        ev.stopPropagation();
        activateSelectedDrawerItem();
      }
    });
    searchBox.appendChild(searchInput);

    const searchKbd = el("kbd", "drawer-search-kbd", "/");
    searchKbd.setAttribute("aria-hidden", "true");
    searchBox.appendChild(searchKbd);

    const searchClear = el("button", "drawer-search-clear", "×");
    searchClear.type = "button";
    searchClear.hidden = true;
    searchClear.setAttribute("aria-label", "Clear search");
    searchClear.addEventListener("click", function () {
      searchInput.value = "";
      syncDrawerSearchUi();
      searchInput.focus();
      if (state.drawerTab === "projects") {
        renderDrawerProjects("");
      } else if (state.drawerTab === "schedules") {
        renderDrawerSchedules("");
      } else if (!hostSearchHistory("")) {
        renderHistoryResults(state.history);
      }
    });
    searchBox.appendChild(searchClear);

    searchWrap.appendChild(searchBox);
    dom.drawerSearch = searchInput;
    dom.drawerSearchKbd = searchKbd;
    dom.drawerSearchClear = searchClear;

    const drawerProjectsToggleRow = el("div", "drawer-projects-toggle-row");
    drawerProjectsToggleRow.hidden = true;
    drawerProjectsToggleRow.appendChild(el("span", "drawer-filter-label", "SCOPE"));
    const drawerProjectsToggleBtn = el("button", "drawer-filter-toggle", "Active & planning");
    drawerProjectsToggleBtn.type = "button";
    drawerProjectsToggleBtn.title = "Toggle between Active & planning and All projects";
    drawerProjectsToggleBtn.addEventListener("click", function () {
      state.projectsIncludeAll = !state.projectsIncludeAll;
      syncDrawerProjectsToggleUi();
      renderDrawerProjects(dom.drawerSearch ? dom.drawerSearch.value.trim() : "");
      if (state.viewMode === "projects_overview") {
        renderProjectsOverview(true);
      }
    });
    drawerProjectsToggleRow.appendChild(drawerProjectsToggleBtn);
    searchWrap.appendChild(drawerProjectsToggleRow);
    dom.drawerProjectsToggleRow = drawerProjectsToggleRow;
    dom.drawerProjectsToggleBtn = drawerProjectsToggleBtn;

    const drawerContent = el("div", "drawer-content");
    const recSec = el("div", "");
    dom.drawerListWrap = recSec;
    const secTitle = el("div", "drawer-section-title", "");
    secTitle.hidden = true;
    dom.drawerSectionTitle = secTitle;
    recSec.appendChild(secTitle);
    const recList = el("div", "drawer-list");
    recList.addEventListener("pointermove", function () {
      if (drawerSelectedIdx >= 0 && !(dom.drawerSearch && dom.drawerSearch.value.trim())) {
        clearDrawerSelection();
      }
    });
    recSec.appendChild(recList);
    dom.drawerHistoryList = recList;

    const memoryPanel = el("div", "memory-panel");
    memoryPanel.hidden = true;
    const memoryMetaRow = el("div", "memory-meta-row");
    const memoryPath = el("div", "memory-path", "—");
    const memoryMeterText = el("div", "memory-meter-text", "0 / 0 chars");
    memoryMetaRow.appendChild(memoryPath);
    memoryMetaRow.appendChild(memoryMeterText);

    const memoryMeter = el("div", "memory-meter");
    const memoryMeterFill = el("div", "memory-meter-fill");
    memoryMeter.appendChild(memoryMeterFill);

    const memoryErrorBanner = el("div", "memory-error-banner");
    memoryErrorBanner.hidden = true;

    const memoryReadonlyDetails = el("details", "memory-readonly-details");
    memoryReadonlyDetails.hidden = true;
    const memoryReadonlySummary = el("summary", "memory-readonly-summary", "Read-only memory");
    const memoryReadonlyList = el("div", "memory-readonly-list");
    memoryReadonlyDetails.appendChild(memoryReadonlySummary);
    memoryReadonlyDetails.appendChild(memoryReadonlyList);

    const memoryTextarea = el("textarea", "memory-editor-textarea");
    memoryTextarea.spellcheck = false;
    memoryTextarea.placeholder = "## Preferences\n- Concise answers";
    memoryTextarea.addEventListener("input", function () {
      updateMemoryMeterUi();
    });
    memoryTextarea.addEventListener("keydown", function (ev) {
      if ((ev.ctrlKey || ev.metaKey) && ev.key.toLowerCase() === "s") {
        ev.preventDefault();
        ev.stopPropagation();
        saveMemoryFromEditor();
      }
    });

    const memoryActionsRow = el("div", "memory-actions-row");
    const memoryReloadBtn = el("button", "drawer-action-btn", "Reload");
    memoryReloadBtn.type = "button";
    memoryReloadBtn.addEventListener("click", function () {
      state.memory.loading = true;
      state.memory.error = "";
      renderMemoryPanel(false);
      hostLoadMemory();
    });
    const memorySaveBtn = el("button", "drawer-action-btn is-primary");
    memorySaveBtn.type = "button";
    memorySaveBtn.appendChild(el("span", "", "Save"));
    memorySaveBtn.appendChild(el("kbd", "drawer-row-kbd", "^S"));
    memorySaveBtn.addEventListener("click", function () {
      saveMemoryFromEditor();
    });
    memoryActionsRow.appendChild(memoryReloadBtn);
    memoryActionsRow.appendChild(memorySaveBtn);

    memoryPanel.appendChild(memoryMetaRow);
    memoryPanel.appendChild(memoryMeter);
    memoryPanel.appendChild(memoryErrorBanner);
    memoryPanel.appendChild(memoryReadonlyDetails);
    memoryPanel.appendChild(memoryTextarea);
    memoryPanel.appendChild(memoryActionsRow);

    dom.memoryPanel = memoryPanel;
    dom.memoryPath = memoryPath;
    dom.memoryMeterText = memoryMeterText;
    dom.memoryMeterFill = memoryMeterFill;
    dom.memoryErrorBanner = memoryErrorBanner;
    dom.memoryReadonlyDetails = memoryReadonlyDetails;
    dom.memoryReadonlySummary = memoryReadonlySummary;
    dom.memoryReadonlyList = memoryReadonlyList;
    dom.memoryTextarea = memoryTextarea;
    dom.memorySaveBtn = memorySaveBtn;

    drawerContent.appendChild(recSec);
    drawerContent.appendChild(memoryPanel);
    historyDrawer.appendChild(drawerHeader);
    historyDrawer.appendChild(drawerTabs);
    historyDrawer.appendChild(searchWrap);
    historyDrawer.appendChild(drawerContent);

    document.body.appendChild(drawerBackdrop);
    document.body.appendChild(historyDrawer);
    dom.historyDrawer = historyDrawer;

    /* 5. Shared Modal Backdrop + Vault/Skill Preview Sheet + Shortcuts Cheatsheet */
    const modalBackdrop = el("div", "modal-backdrop");
    modalBackdrop.hidden = true;
    modalBackdrop.addEventListener("click", closeAllOverlays);
    dom.modalBackdrop = modalBackdrop;
    document.body.appendChild(modalBackdrop);

    const vaultModal = el("section", "modal-sheet");
    vaultModal.hidden = true;
    const vHead = el("div", "modal-header");
    const vTitle = el("h2", "modal-title", "Vault Preview");
    const vClose = el("button", "w-btn", "Esc ×");
    vClose.type = "button";
    vClose.addEventListener("click", closeAllOverlays);
    vHead.appendChild(vTitle);
    vHead.appendChild(vClose);

    const vBody = el("div", "modal-body");
    const vNote = el("div", "w-muted", "");
    const vPre = el("pre", "vault-preview-pre", "");
    vBody.appendChild(vNote);
    vBody.appendChild(vPre);

    const vFoot = el("div", "modal-footer");
    const vCopyBtn = el("button", "w-btn w-btn-primary", "Copy");
    vCopyBtn.type = "button";
    vCopyBtn.addEventListener("click", function () {
      hostCopy(vPre.textContent || "", "Copied preview");
    });
    vFoot.appendChild(vCopyBtn);

    vaultModal.appendChild(vHead);
    vaultModal.appendChild(vBody);
    vaultModal.appendChild(vFoot);
    document.body.appendChild(vaultModal);
    dom.vaultModal = vaultModal;
    dom.vaultTitle = vTitle;
    dom.vaultNote = vNote;
    dom.vaultPre = vPre;

    const keysModal = el("section", "modal-sheet");
    keysModal.hidden = true;
    const kHead = el("div", "modal-header");
    kHead.appendChild(el("h2", "modal-title", COPY.brand.app + " — Keyboard Shortcuts"));
    const kClose = el("button", "w-btn", "Esc ×");
    kClose.type = "button";
    kClose.addEventListener("click", closeAllOverlays);
    kHead.appendChild(kClose);

    const kBody = el("div", "modal-body");
    const kGrid = el("div", "keys-grid");
    const shortcuts = [
      ["j / k", "Scroll down / up"],
      ["Ctrl+y", "1-line viewport nudge up"],
      ["Ctrl+d / Ctrl+u", "Half-page down / up"],
      ["g g / G", "Jump to top / bottom"],
      ["Ctrl+o / Ctrl+i", "Jump list back / forward"],
      ["/  or  Ctrl+f", "In-page search (smartcase)"],
      ["n / N", "Next / previous match"],
      ["i / c", "Focus follow-up composer"],
      ["Enter", "Send follow-up prompt"],
      ["Shift+Enter / Ctrl+Enter", "New line in prompt"],
      ["Ctrl+Shift+Enter", "Steer active conversation immediately"],
      ["Ctrl+W", "Delete previous word (in input)"],
      ["Ctrl+G", "Edit prompt in Neovim"],
      ["s", "Speak / stop TTS"],
      ["h", "Open sidebar (h / p / s / m switch tabs)"],
      ["M", "Open Memory tab"],
      ["y / Y", "Copy selection / full MD"],
      ["#", "Copy conversation & turn ID"],
      ["v", "Save to Vault daily note"],
      ["Ctrl+E", "Export answer (.md / .html / .txt / .pdf)"],
      ["I", "Toggle Turn Info & palette"],
      ["D", "Toggle editorial Drop Cap"],
      ["?", "Toggle shortcuts help"],
      ["Esc / q", "Unwind mode or close window"]
    ];
    shortcuts.forEach(function (pair) {
      const row = el("div", "key-row");
      row.appendChild(el("span", "", pair[1]));
      const combo = el("span", "key-combo");
      combo.appendChild(el("kbd", "", pair[0]));
      row.appendChild(combo);
      kGrid.appendChild(row);
    });
    kBody.appendChild(kGrid);
    keysModal.appendChild(kHead);
    keysModal.appendChild(kBody);
    document.body.appendChild(keysModal);
    dom.keysModal = keysModal;

    /* 6. Toast Stack */
    const toastStack = el("div", "toast-stack");
    document.body.appendChild(toastStack);
    dom.toastStack = toastStack;

    /* Initialize Theme, Wallpaper Palette, Drop Cap, Info, and Initial View */
    applyTheme(state.theme, state.systemDark);
    if (state.palette) {
      applyPalette(state.palette);
    }
    syncDropCap(dropCapEnabled);
    syncTurnInfo(false);
    setSpeakingState(false);

    if (state.initialScrollY > 0) {
      pendingRestoreScrollY = state.initialScrollY;
    }

    if (state.viewMode === "project_detail" && state.projectDetail) {
      renderProjectDetail(state.projectDetail, false);
    } else if (state.viewMode === "projects_overview") {
      renderProjectsOverview(false);
    } else if (state.viewMode === "schedule_inspector" && state.scheduleDetail) {
      renderScheduleInspector(state.scheduleDetail, false);
    } else if (state.viewMode === "schedules_overview") {
      renderSchedulesOverview(false);
    } else {
      renderActiveThread();
    }
    renderHistoryResults(state.history);

    if (state.initialScrollY > 0) {
      const targetY = state.initialScrollY;
      const markUserScrolled = function () {
        userScrolledSinceBoot = true;
      };
      window.addEventListener("wheel", markUserScrolled, { once: true, passive: true });
      window.addEventListener("touchstart", markUserScrolled, { once: true, passive: true });
      window.addEventListener("keydown", markUserScrolled, { once: true });

      requestAnimationFrame(function () {
        if (!userScrolledSinceBoot) {
          window.scrollTo({ top: targetY, behavior: "instant" });
        }
        bootRestoreComplete = true;
        scheduleSaveViewState(false);
      });

      if (document.fonts && document.fonts.ready && typeof document.fonts.ready.then === "function") {
        document.fonts.ready.then(function () {
          if (!userScrolledSinceBoot) {
            window.scrollTo({ top: targetY, behavior: "instant" });
            scheduleSaveViewState(false);
          }
        });
      }
    } else {
      bootRestoreComplete = true;
    }

    window.addEventListener(
      "scroll",
      function () {
        scheduleSaveViewState(false);
      },
      { passive: true }
    );
    window.addEventListener("pagehide", function () {
      scheduleSaveViewState(true);
    });
    window.addEventListener("beforeunload", function () {
      scheduleSaveViewState(true);
    });

    if (state.openMemory) {
      toggleHistoryDrawer(true, {
        tab: "memory",
        focusMemory: true
      });
    } else if (state.openHistory || state.recallQuery) {
      toggleHistoryDrawer(true, {
        tab: "history",
        query: state.recallQuery || "",
        focusSearch: true
      });
    } else if (state.focusComposer && dom.composerInput) {
      requestAnimationFrame(function () {
        dom.composerInput.focus();
      });
    }

    if (state.initialFindQuery) {
      requestAnimationFrame(function () {
        openFindBar(state.initialFindQuery);
      });
    }
  }

  /* ------------------------------------------------------------------------
     Global Keyboard Navigation (5-step Escape + VIM Motions + inert-hardened)
     ------------------------------------------------------------------------ */
  function resolveEventTarget(evOrTarget) {
    if (!evOrTarget) return null;
    if (typeof evOrTarget.composedPath === "function") {
      const path = evOrTarget.composedPath();
      if (path && path.length > 0) return path[0];
      return evOrTarget.target || null;
    }
    if (evOrTarget.target && !evOrTarget.tagName) {
      return evOrTarget.target;
    }
    return evOrTarget;
  }

  function isTextEditable(evOrTarget) {
    const target = resolveEventTarget(evOrTarget);
    if (!target || !target.tagName) return false;
    if (typeof target.closest === "function") {
      if (target.closest("[inert], [hidden], .history-drawer:not(.is-open)")) {
        return false;
      }
    }
    const tag = target.tagName.toLowerCase();
    if (tag === "textarea" || tag === "select") {
      return true;
    }
    if (tag === "input") {
      const inputType = String(target.type || "text").toLowerCase();
      return !NON_TEXT_INPUT_TYPES[inputType];
    }
    return Boolean(target.isContentEditable);
  }

  window.addEventListener("keydown", function (ev) {
    /* Exact 5-step Escape precedence chain */
    if (ev.key === "Escape") {
      // Step 1: Focused text-editable input
      const eventEditable = isTextEditable(ev) ? resolveEventTarget(ev) : null;
      const activeEditable =
        eventEditable || (isTextEditable(document.activeElement) ? document.activeElement : null);
      if (activeEditable) {
        ev.preventDefault();
        ev.stopPropagation();
        if (activeEditable === dom.findInput) {
          closeFindBar(true);
        } else {
          if (typeof activeEditable.blur === "function") activeEditable.blur();
        }
        return;
      }

      // Step 2: Open popover (`exportPopover`) or modal (`vaultModal` / `keysModal`)
      if (isExportPopoverOpen()) {
        ev.preventDefault();
        ev.stopPropagation();
        closeExportPopover();
        return;
      }

      if (isModalOpen()) {
        ev.preventDefault();
        ev.stopPropagation();
        closeModals();
        return;
      }

      // Step 3: Open slide-over drawer (`historyDrawer`)
      if (isHistoryDrawerOpen()) {
        ev.preventDefault();
        ev.stopPropagation();
        toggleHistoryDrawer(false);
        return;
      }

      // Step 4: Active `/` search bar or active FindController highlights
      if (isFindBarOpen() || state.findActive) {
        ev.preventDefault();
        ev.stopPropagation();
        closeFindBar(true);
        return;
      }

      // Step 5: Normal reading state -> close window
      ev.preventDefault();
      ev.stopPropagation();
      hostCloseWindow();
      return;
    }

    const lowerKey = typeof ev.key === "string" ? ev.key.toLowerCase() : "";

    /* Ctrl-* bindings MUST run BEFORE the modifier early-return */
    if (ev.ctrlKey && !ev.altKey && !ev.metaKey) {
      if (lowerKey === "q" && !ev.shiftKey) {
        ev.preventDefault();
        hostCloseWindow();
        return;
      }
      if (lowerKey === "w" && !ev.shiftKey) {
        if (isTextEditable(ev)) {
          const target = resolveEventTarget(ev);
          if (target && (target.tagName === "TEXTAREA" || target.tagName === "INPUT")) {
            ev.preventDefault();
            ev.stopPropagation();
            deleteWordBackward(target);
            return;
          }
        } else {
          ev.preventDefault();
          hostCloseWindow();
          return;
        }
      }
      if (lowerKey === "s" && isHistoryDrawerOpen() && state.drawerTab === "memory") {
        ev.preventDefault();
        saveMemoryFromEditor();
        return;
      }
      if (lowerKey === "s" && !isHistoryDrawerOpen() && state.viewMode === "project_detail" && dom.projectMemoryTextarea) {
        ev.preventDefault();
        saveProjectMemoryFromEditor();
        return;
      }
      if (lowerKey === "f" && !isModalOpen()) {
        ev.preventDefault();
        if (isHistoryDrawerOpen() && state.drawerTab !== "memory" && dom.drawerSearch) {
          dom.drawerSearch.focus();
          dom.drawerSearch.select();
        } else {
          openFindBar();
        }
        return;
      }

      if (isHistoryDrawerOpen() && state.drawerTab !== "memory" && !isModalOpen()) {
        if (lowerKey === "n") {
          ev.preventDefault();
          moveDrawerSelection(1);
          return;
        }
        if (lowerKey === "p") {
          ev.preventDefault();
          moveDrawerSelection(-1);
          return;
        }
      }

      if (!isTextEditable(ev) && !isModalOpen() && !isHistoryDrawerOpen()) {
        if (lowerKey === "e") {
          ev.preventDefault();
          toggleExportPopover();
          return;
        }
        if (lowerKey === "y") {
          ev.preventDefault();
          cancelScrollAnim();
          window.scrollBy({ top: -36, behavior: "instant" });
          return;
        }
        if (lowerKey === "d") {
          ev.preventDefault();
          vimScrollBy(halfPageDelta(), ev.repeat);
          return;
        }
        if (lowerKey === "u") {
          ev.preventDefault();
          vimScrollBy(-halfPageDelta(), ev.repeat);
          return;
        }
        if (lowerKey === "o") {
          ev.preventDefault();
          jumpListBack();
          return;
        }
        if (lowerKey === "i") {
          ev.preventDefault();
          jumpListForward();
          return;
        }
      }
    }

    if (isTextEditable(ev) || ev.metaKey || ev.ctrlKey || ev.altKey) {
      return;
    }

    /* Export popover open guard */
    if (isExportPopoverOpen()) {
      if (ev.key === "q") {
        ev.preventDefault();
        closeExportPopover();
      }
      return;
    }

    /* Modal-open guard */
    if (isModalOpen()) {
      if (ev.key === "?" && dom.keysModal && !dom.keysModal.hidden) {
        ev.preventDefault();
        toggleKeysModal(false);
      } else if (ev.key === "q") {
        ev.preventDefault();
        closeModals();
      }
      return;
    }

    /* Drawer-open keyboard navigation */
    if (isHistoryDrawerOpen()) {
      switch (ev.key) {
        case "h":
          ev.preventDefault();
          if (state.drawerTab !== "history") {
            setDrawerTab("history");
          } else {
            toggleHistoryDrawer(false);
          }
          return;
        case "p":
          ev.preventDefault();
          if (state.drawerTab !== "projects") {
            setDrawerTab("projects");
          } else {
            openProjectsOverviewView();
            toggleHistoryDrawer(false);
          }
          return;
        case "s":
          ev.preventDefault();
          if (state.drawerTab !== "schedules") {
            setDrawerTab("schedules");
          } else {
            openSchedulesOverviewView();
            toggleHistoryDrawer(false);
          }
          return;
        case "m":
          ev.preventDefault();
          if (state.drawerTab !== "memory") {
            setDrawerTab("memory");
          } else if (dom.memoryTextarea) {
            dom.memoryTextarea.focus();
          }
          return;
        case "i":
          if (state.drawerTab === "memory" && dom.memoryTextarea) {
            ev.preventDefault();
            dom.memoryTextarea.focus();
          }
          return;
        case "q":
          ev.preventDefault();
          toggleHistoryDrawer(false);
          return;
        case "/":
          if (state.drawerTab !== "memory") {
            ev.preventDefault();
            if (dom.drawerSearch) {
              dom.drawerSearch.focus();
              dom.drawerSearch.select();
            }
          }
          return;
        case "ArrowDown":
        case "j":
          if (state.drawerTab !== "memory") {
            ev.preventDefault();
            moveDrawerSelection(1);
          }
          return;
        case "ArrowUp":
        case "k":
          if (state.drawerTab !== "memory") {
            ev.preventDefault();
            moveDrawerSelection(-1);
          }
          return;
        case "Enter":
          if (state.drawerTab !== "memory") {
            ev.preventDefault();
            activateSelectedDrawerItem();
          }
          return;
        default:
          return;
      }
    }

    /* Normal-mode VIM & Viewer bindings */
    switch (ev.key) {
      case "j":
        ev.preventDefault();
        vimScrollBy(64, ev.repeat);
        break;
      case "k":
        ev.preventDefault();
        vimScrollBy(-64, ev.repeat);
        break;
      case "G":
        ev.preventDefault();
        pushJumpPoint();
        cancelScrollAnim();
        window.scrollTo({ top: maxScrollY(), behavior: "instant" });
        break;
      case "g": {
        const now = Date.now();
        if (now - lastGKeyTime < 380) {
          ev.preventDefault();
          pushJumpPoint();
          cancelScrollAnim();
          window.scrollTo({ top: 0, behavior: "instant" });
          lastGKeyTime = 0;
        } else {
          lastGKeyTime = now;
        }
        break;
      }
      case "/":
        ev.preventDefault();
        openFindBar();
        break;
      case "n":
        if (state.findQuery) {
          ev.preventDefault();
          hostFindNext();
        }
        break;
      case "N":
        if (state.findQuery) {
          ev.preventDefault();
          hostFindPrev();
        }
        break;
      case "i":
      case "c":
        ev.preventDefault();
        if (dom.composerInput) {
          dom.composerInput.focus();
        }
        break;
      case "I":
        ev.preventDefault();
        toggleTurnInfo();
        break;
      case "D":
        ev.preventDefault();
        toggleDropCap();
        break;
      case "s":
        ev.preventDefault();
        toggleSpeakCurrent();
        break;
      case "h":
        ev.preventDefault();
        toggleHistoryDrawer();
        break;
      case "M":
        ev.preventDefault();
        toggleHistoryDrawer(true, { tab: "memory", focusMemory: true });
        break;
      case "y":
        ev.preventDefault();
        copySelectionOrMarkdown(false);
        break;
      case "Y":
        ev.preventDefault();
        copySelectionOrMarkdown(true);
        break;
      case "#":
        ev.preventDefault();
        copyActiveThreadId();
        break;
      case "v":
        ev.preventDefault();
        saveCurrentToVault();
        break;
      case "?":
        ev.preventDefault();
        toggleKeysModal();
        break;
      case "q":
        ev.preventDefault();
        hostCloseWindow();
        break;
      default:
        break;
    }
  });

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", mountApp);
  } else {
    mountApp();
  }
})();
