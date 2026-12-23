/* ==========================================================================
   Ask Computer — macOS SwiftUI Liquid Glass Editorial & Widget Canvas
   Minimal WKWebView controller for prose rendering, streaming turns,
   interactive code blocks, reMarkable chips, and HCWidgets mounting.
   Strict CSP safe: no eval, no inline handlers, no network calls.
   ========================================================================== */

(function () {
  "use strict";

  const VALID_THEMES = ["auto", "light", "dark"];
  const SCROLL_THROTTLE_MS = 250;
  const NEAR_BOTTOM_THRESHOLD_PX = 160;
  const MAX_JUMP_LIST = 100;
  const SCROLL_LERP_MS = 90;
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

  const READING_SECTION_HEADING_RE =
    /\b(news|headlines|reading|reads|articles|essays|digest|nachrichten|lekt[uü]re|leseliste|artikel)\b/i;

  /* ------------------------------------------------------------------------
     DOM & Formatting Helpers (textContent-only for untrusted text)
     ------------------------------------------------------------------------ */
  function el(tag, className, text) {
    const node = document.createElement(tag);
    if (className) node.className = className;
    if (text !== undefined && text !== null) node.textContent = String(text);
    return node;
  }

  function pad2(n) {
    return n < 10 ? "0" + String(n) : String(n);
  }

  function localTodayJournalPath() {
    const now = new Date();
    const y = String(now.getFullYear());
    const m = pad2(now.getMonth() + 1);
    const d = pad2(now.getDate());
    return "Journal/" + y + "-" + m + "-" + d + ".md";
  }

  function parsePositiveId(val) {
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

  function formatDurationLabel(ms) {
    if (typeof ms !== "number" || !Number.isFinite(ms) || ms < 0) return "";
    if (ms < 1000) return Math.round(ms) + " ms";
    return (ms / 1000).toFixed(1) + " s";
  }

  function countWords(text) {
    const trimmed = String(text || "").trim();
    if (!trimmed) return 0;
    return trimmed.split(/\s+/).filter(Boolean).length;
  }

  function formatReadingTime(wordCount) {
    if (!wordCount || wordCount <= 0) return "";
    return Math.max(1, Math.ceil(wordCount / 210)) + " min read";
  }

  function formatThreadRef(convId, turnId) {
    if (convId !== null && turnId !== null && convId !== turnId) {
      return "thread:#" + convId + " (turn #" + turnId + ")";
    }
    if (turnId !== null) return "#" + turnId;
    if (convId !== null) return "thread:#" + convId;
    return "";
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
    if (!turn) return true;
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

  function isMorningBriefHeuristic(turn, threadTitle) {
    if (!turn) return false;
    if (turn.isMorningBrief || turn.is_morning_brief) return true;
    const origin = String(turn.origin || "").toLowerCase();
    if (origin === "schedule" || origin === "schedule_script") return true;
    if (turn.scheduleId !== undefined && turn.scheduleId !== null) return true;
    const combined =
      String(turn.prompt || turn.request || "") + " " + String(threadTitle || "");
    return /morning[\s-]+(brief|digest)/i.test(combined);
  }

  function isTurnActiveStatus(status) {
    const st = String(status || "").toLowerCase();
    return (
      st === "running" ||
      st === "waiting_coding" ||
      st === "queued" ||
      st === "needs_attention"
    );
  }

  function isTurnActivelyThinking(turn) {
    if (!turn) return false;
    const hasProse = Boolean(
      String(turn.markdown || "").trim() || hasRenderedProseHtml(turn.html)
    );
    return isTurnActiveStatus(turn.status) && !hasProse;
  }

  function hasRenderedProseHtml(html) {
    const trimmed = String(html || "").trim();
    if (!trimmed) return false;
    return trimmed !== '<div class="markdown-content"></div>';
  }

  function isWaitingCodingStatusText(text) {
    return /^waiting for (?:\d+\s+)?coding sessions?/i.test(String(text || "").trim());
  }

  /* ------------------------------------------------------------------------
     Host Bridge Wrapper (START_BRIDGE_JS compatible)
     ------------------------------------------------------------------------ */
  function hostPost(msg) {
    if (window.heyComputer && typeof window.heyComputer.post === "function") {
      window.heyComputer.post(msg);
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
    if (!text) return false;
    if (window.heyComputer && typeof window.heyComputer.copy === "function") {
      window.heyComputer.copy({ text: String(text), label: label || "" });
      return true;
    }
    return hostPost({ type: "copy", text: String(text), label: label || "" });
  }

  function hostRunCode(payload) {
    if (window.heyComputer && typeof window.heyComputer.runCode === "function") {
      window.heyComputer.runCode(payload);
      return true;
    }
    return hostPost(Object.assign({ type: "run_code" }, payload));
  }

  function hostSendToRemarkable(payload) {
    if (!payload || !payload.url) return false;
    if (window.heyComputer && typeof window.heyComputer.sendToRemarkable === "function") {
      window.heyComputer.sendToRemarkable(payload);
      return true;
    }
    return hostPost(Object.assign({ type: "send_to_remarkable" }, payload));
  }

  function hostAnswerQuestion(conversationId, answer) {
    return hostPost({
      type: "answer_question",
      conversationId: conversationId,
      answer: String(answer || "")
    });
  }

  function hostCancelThread(conversationId) {
    return hostPost({
      type: "cancel_thread",
      conversationId: conversationId
    });
  }

  function hostOpenProject(slug) {
    if (!slug) return false;
    if (window.heyComputer && typeof window.heyComputer.openProject === "function") {
      window.heyComputer.openProject({ slug: String(slug) });
      return true;
    }
    return hostPost({ type: "open_project", slug: String(slug) });
  }

  function hostOpenSchedule(target) {
    if (!target) return false;
    if (window.heyComputer && typeof window.heyComputer.openSchedule === "function") {
      window.heyComputer.openSchedule(String(target));
      return true;
    }
    return hostPost({ type: "open_schedule", target: String(target) });
  }

  // Expose HCViewer for widgets.js (`day_plan` -> "Iterate in Chat")
  window.HCViewer = {
    focusComposer: function (hint) {
      hostPost({
        type: "focus_composer",
        hint: typeof hint === "string" ? hint : ""
      });
    }
  };

  /* ------------------------------------------------------------------------
     Boot Data Initialization & Canvas State
     ------------------------------------------------------------------------ */
  function readInitialBootData() {
    let parsed = null;
    if (window.__HC_BOOT__ && typeof window.__HC_BOOT__ === "object") {
      parsed = window.__HC_BOOT__;
    } else {
      const node = document.getElementById("hc-boot-data");
      if (node && node.textContent) {
        try {
          parsed = JSON.parse(node.textContent);
        } catch (err) {
          console.error("[hc-canvas] failed to parse hc-boot-data", err);
        }
      }
    }
    const boot = parsed && typeof parsed === "object" ? Object.assign({}, parsed) : {};
    if (!boot.todayJournalPath || typeof boot.todayJournalPath !== "string") {
      boot.todayJournalPath = boot.today_journal_path || localTodayJournalPath();
    }
    boot.remarkableAvailable = Boolean(
      boot.remarkableAvailable || boot.remarkable_available
    );
    if (!boot.remarkableDir || typeof boot.remarkableDir !== "string") {
      boot.remarkableDir =
        (typeof boot.remarkable_dir === "string" && boot.remarkable_dir.trim()) ||
        "/Reading/Morning Brief";
    }
    const rawDates = boot.activatedDayPlanDates || boot.activated_day_plan_dates;
    boot.activatedDayPlanDates = Array.isArray(rawDates)
      ? rawDates.filter(function (d) {
          return typeof d === "string" && d.trim();
        })
      : [];

    window.__HC_BOOT__ = boot;
    window.__HC_ACTIVATED_DAY_PLAN_DATES__ = boot.activatedDayPlanDates.slice();
    return boot;
  }

  const initialBoot = readInitialBootData();

  const state = {
    viewMode: "empty",
    theme:
      VALID_THEMES.indexOf(initialBoot.forceTheme || initialBoot.theme) !== -1
        ? (initialBoot.forceTheme || initialBoot.theme)
        : "auto",
    systemDark:
      typeof initialBoot.systemDark === "boolean"
        ? initialBoot.systemDark
        : (typeof initialBoot.system_dark === "boolean" ? initialBoot.system_dark : null),
    dropCap: Boolean(initialBoot.dropCap || initialBoot.drop_cap || initialBoot.dropCapEnabled),
    showTurnInfo: Boolean(initialBoot.showTurnInfo || initialBoot.show_turn_info),
    todayJournalPath: initialBoot.todayJournalPath,
    remarkableAvailable: Boolean(initialBoot.remarkableAvailable),
    remarkableDir: initialBoot.remarkableDir,
    activatedDayPlanDates: initialBoot.activatedDayPlanDates.slice(),
    profileThinkingLabels: Object.assign(
      {
        carbon: "Diving deep into this rabbit hole...",
        deep: "Pondering Hard…"
      },
      initialBoot.profileThinkingLabels || initialBoot.profile_thinking_labels || {}
    ),
    thread: null
  };

  let readingColumn = null;
  let activeStreamRef = null;
  let lastRunCodeBlock = null;
  let mounted = false;
  const pendingBootEvents = [];
  const codeBlocksByKey = new Map();

  let remarkableRequestSeq = 0;
  const remarkableRequestsById = new Map();
  const remarkableStateByUrl = new Map();

  function syncBootGlobals() {
    if (!window.__HC_BOOT__ || typeof window.__HC_BOOT__ !== "object") {
      window.__HC_BOOT__ = {};
    }
    window.__HC_BOOT__.todayJournalPath = state.todayJournalPath;
    window.__HC_BOOT__.remarkableAvailable = state.remarkableAvailable;
    window.__HC_BOOT__.remarkableDir = state.remarkableDir;
    window.__HC_BOOT__.activatedDayPlanDates = state.activatedDayPlanDates.slice();
    window.__HC_ACTIVATED_DAY_PLAN_DATES__ = state.activatedDayPlanDates.slice();
  }

  function updateActivatedDayPlanDates(dates, replace) {
    if (Array.isArray(dates)) {
      const set = replace ? new Set() : new Set(state.activatedDayPlanDates);
      dates.forEach(function (d) {
        if (typeof d === "string" && d.trim()) set.add(d.trim());
      });
      state.activatedDayPlanDates = Array.from(set);
      syncBootGlobals();
    }
    if (window.HCWidgets && typeof window.HCWidgets.syncDayPlanStates === "function") {
      window.HCWidgets.syncDayPlanStates(state.activatedDayPlanDates);
    }
  }

  /* ------------------------------------------------------------------------
     Normalization (Turns, Threads, Status Notes, Questions, Queued Prompts)
     ------------------------------------------------------------------------ */
  function normalizeStatusNote(n) {
    if (typeof n === "string") {
      const trimmed = n.trim();
      if (!trimmed) return null;
      return { at_ms: Date.now(), kind: "status", text: trimmed, answer: null };
    }
    if (!n || typeof n !== "object") return null;
    const text = String(n.text || n.message || n.label || "").trim();
    if (!text) return null;
    return {
      at_ms: Number(n.at_ms !== undefined ? n.at_ms : (n.atMs || 0)),
      kind: String(n.kind || "status").toLowerCase(),
      text: text,
      answer: n.answer !== undefined && n.answer !== null ? String(n.answer) : null
    };
  }

  function normalizePendingQuestion(rawQ) {
    if (!rawQ) return null;
    if (typeof rawQ === "string") {
      const q = rawQ.trim();
      return q ? { question: q, kind: "open", options: [], asked_at_ms: Date.now() } : null;
    }
    if (typeof rawQ !== "object") return null;
    const questionText = String(rawQ.question || rawQ.prompt || rawQ.text || "").trim();
    if (!questionText) return null;
    const rawOptions = Array.isArray(rawQ.options) ? rawQ.options : [];
    const options = rawOptions
      .map(function (opt) {
        if (typeof opt === "string") return opt.trim();
        if (opt && typeof opt === "object") {
          return String(opt.label || opt.value || opt.text || "").trim();
        }
        return "";
      })
      .filter(Boolean);
    return {
      question: questionText,
      kind: String(rawQ.kind || "open").toLowerCase(),
      options: options,
      asked_at_ms: Number(
        rawQ.asked_at_ms !== undefined ? rawQ.asked_at_ms : (rawQ.askedAtMs || 0)
      )
    };
  }

  function normalizeQueuedItem(item) {
    if (typeof item === "string") {
      const text = item.trim();
      return text ? { at_ms: 0, from: "user", text: text } : null;
    }
    if (!item || typeof item !== "object") return null;
    const text = String(item.text || item.prompt || "").trim();
    if (!text) return null;
    return {
      at_ms: Number(item.at_ms !== undefined ? item.at_ms : (item.atMs || 0)),
      from: String(item.from || "user"),
      text: text
    };
  }

  function normalizeQueuedList(rawA, rawB) {
    const src = Array.isArray(rawA) ? rawA : (Array.isArray(rawB) ? rawB : []);
    return src.map(normalizeQueuedItem).filter(Boolean);
  }

  function normalizeTurn(rawTurn, idx, defaults) {
    const t = rawTurn && typeof rawTurn === "object" ? rawTurn : {};
    const defs = defaults || {};
    const html = String(
      t.html || t.renderedHtml || t.rendered_html || t.answerHtml || t.answer_html || ""
    );
    const markdown = String(
      t.markdown || t.rawMarkdown || t.raw_markdown || t.answer || ""
    );
    const wordCount =
      typeof t.wordCount === "number"
        ? t.wordCount
        : (typeof t.word_count === "number" ? t.word_count : countWords(markdown));
    const readingTime =
      t.readingTime || t.reading_time || formatReadingTime(wordCount);
    const numericTurnId = parsePositiveId(
      t.turnId !== undefined ? t.turnId : (t.turn_id !== undefined ? t.turn_id : t.id)
    );
    const convId = parsePositiveId(t.conversationId || t.conversation_id);
    const localId = t.localId || t.local_id || null;

    const rawNotes = t.statusNotes || t.status_notes;
    const statusNotes = Array.isArray(rawNotes)
      ? rawNotes.map(normalizeStatusNote).filter(Boolean)
      : [];

    const pendingQuestion = normalizePendingQuestion(
      t.pendingQuestion || t.pending_question
    );

    const queuedMessages = normalizeQueuedList(
      t.queuedMessages || t.queued_messages,
      t.queuedPrompts || t.queued_prompts
    );

    const isBrief =
      Boolean(t.isMorningBrief || t.is_morning_brief) ||
      (idx === 0 && isMorningBriefHeuristic(t, defs.title));

    return {
      id:
        t.id !== undefined && t.id !== null
          ? String(t.id)
          : (numericTurnId !== null
              ? String(numericTurnId)
              : (localId ? String(localId) : ((defs.id || "turn") + "-" + (idx + 1)))),
      localId: localId ? String(localId) : null,
      turnId: numericTurnId,
      conversationId: convId,
      prompt: String(
        t.prompt || t.request || t.question || t.userPrompt || defs.prompt || ""
      ),
      hidePrompt: Boolean(t.hidePrompt || t.hide_prompt),
      badge: String(t.badge || t.profile || defs.badge || ""),
      profile: String(t.profile || ""),
      lane: String(t.lane || defs.lane || "thread"),
      origin: String(t.origin || "cli"),
      status: String(t.status || "completed").toLowerCase(),
      errorMessage: t.errorMessage || t.error_message || null,
      failReason: t.failReason || t.fail_reason || null,
      suppressedToken: t.suppressedToken || t.suppressed_token || null,
      scheduleId: t.scheduleId !== undefined ? t.scheduleId : (t.schedule_id || null),
      scheduleName: t.scheduleName || t.schedule_name || null,
      projectSlug: t.projectSlug || t.project_slug || defs.projectSlug || null,
      durationMs:
        typeof t.durationMs === "number"
          ? t.durationMs
          : (typeof t.duration_ms === "number" ? t.duration_ms : null),
      wordCount: wordCount,
      readingTime: String(readingTime || ""),
      createdAt: String(
        t.createdAt || t.created_at || t.timestamp || defs.createdAt || "Now"
      ),
      denied: Array.isArray(t.denied)
        ? t.denied.map(function (d) { return String(d); })
        : [],
      widgets: Array.isArray(t.widgets) ? t.widgets.slice() : [],
      toolIcons: Array.isArray(t.toolIcons || t.tool_icons)
        ? (t.toolIcons || t.tool_icons).map(function (ic) { return String(ic); })
        : [],
      statusNotes: statusNotes,
      pendingQuestion: pendingQuestion,
      queuedMessages: queuedMessages,
      html: html,
      markdown: markdown,
      isMorningBrief: isBrief,
      dropCapHint: Boolean(t.dropCapHint || t.drop_cap_hint || defs.dropCapHint)
    };
  }

  function normalizeThread(rawThread) {
    const th = rawThread && typeof rawThread === "object" ? rawThread : {};
    const id = String(th.id || "thread");
    const title = String(th.title || "Ask Computer");
    const rawTurns = Array.isArray(th.turns) ? th.turns : [];
    let threadProjectSlug = th.projectSlug || th.project_slug || null;
    if (!threadProjectSlug) {
      for (let i = rawTurns.length - 1; i >= 0; i -= 1) {
        const candidate = rawTurns[i] && (rawTurns[i].projectSlug || rawTurns[i].project_slug);
        if (candidate) {
          threadProjectSlug = String(candidate);
          break;
        }
      }
    }
    const defaults = {
      id: id,
      title: title,
      prompt: th.prompt || "",
      badge: th.badge || th.profile || "",
      lane: th.lane || "thread",
      createdAt: th.createdAt || th.created_at || "",
      projectSlug: threadProjectSlug,
      dropCapHint: Boolean(th.dropCapHint || th.drop_cap_hint)
    };
    return {
      id: id,
      title: title,
      badge: defaults.badge,
      createdAt: defaults.createdAt,
      projectSlug: threadProjectSlug,
      activeConversationId: parsePositiveId(
        th.activeConversationId || th.active_conversation_id
      ),
      dropCapHint: defaults.dropCapHint,
      turns: rawTurns.map(function (t, idx) {
        return normalizeTurn(t, idx, defaults);
      })
    };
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
    return null;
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
    if (lower === "carbon") return "Diving deep into this rabbit hole...";
    if (lower === "deep") return "Pondering Hard…";
    return "Thinking…";
  }

  function streamStatusLabelForTurn(turn, progressText) {
    const st = String((turn && turn.status) || "running").toLowerCase();
    if (st === "needs_attention") return "Needs your reply";
    if (st === "queued") return "Queued…";
    const cleanProgress = String(progressText || "").trim();
    if (st === "waiting_coding") {
      if (cleanProgress && cleanProgress !== "Thinking…") return cleanProgress;
      return "Waiting for coding session…";
    }
    if (cleanProgress && cleanProgress !== "Thinking…") return cleanProgress;
    if (turn && (String(turn.markdown || "").trim() || hasRenderedProseHtml(turn.html))) {
      return "Streaming…";
    }
    return thinkingLabelForProfile((turn && (turn.profile || turn.badge)) || "");
  }

  /* ------------------------------------------------------------------------
     Safe Body Rendering (Sanitized Rust HTML ONLY via innerHTML; plain text via DOM)
     ------------------------------------------------------------------------ */
  function setBodyPlaceholder(bodyEl, label) {
    if (!bodyEl) return;
    const wrap = el("div", "markdown-content");
    const p = el("p");
    p.appendChild(el("em", "", label || "Thinking…"));
    wrap.appendChild(p);
    bodyEl.replaceChildren(wrap);
  }

  function renderPlainMarkdownFallback(bodyEl, md) {
    const wrap = el("div", "markdown-content");
    const paragraphs = String(md || "").split(/\n{2,}/);
    paragraphs.forEach(function (chunk) {
      const trimmed = chunk.trim();
      if (!trimmed) return;
      wrap.appendChild(el("p", "", trimmed));
    });
    bodyEl.replaceChildren(wrap);
  }

  /* The answer is replaced while it streams: what was unfolded stays so. */
  function replaceBodyHtml(bodyEl, html) {
    const open = Array.from(bodyEl.querySelectorAll("details.md-details"), (d) => d.open);
    bodyEl.innerHTML = html;
    bodyEl.querySelectorAll("details.md-details").forEach(function (d, i) {
      if (i < open.length) d.open = open[i];
    });
  }

  function setBodySanitizedHtml(bodyEl, html, fallbackMd) {
    if (!bodyEl) return;
    const trimmed = String(html || "").trim();
    if (!trimmed) {
      if (fallbackMd && String(fallbackMd).trim()) {
        renderPlainMarkdownFallback(bodyEl, fallbackMd);
      } else {
        bodyEl.replaceChildren(el("div", "markdown-content"));
      }
      return;
    }
    if (trimmed.indexOf("markdown-content") !== -1) {
      // Pre-rendered sanitized HTML from Rust `render_markdown`
      replaceBodyHtml(bodyEl, trimmed);
    } else {
      const wrap = el("div", "markdown-content");
      wrap.innerHTML = trimmed;
      bodyEl.replaceChildren(wrap);
    }
  }

  /* ------------------------------------------------------------------------
     reMarkable Reading Chips (matching viewer.js)
     ------------------------------------------------------------------------ */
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

    const lines = [
      ["5.25", "5", "10.75", "5"],
      ["5.25", "7.8", "10.75", "7.8"],
      ["5.25", "10.6", "8.6", "10.6"]
    ];
    lines.forEach(function (coords) {
      const line = document.createElementNS(ns, "line");
      line.setAttribute("x1", coords[0]);
      line.setAttribute("y1", coords[1]);
      line.setAttribute("x2", coords[2]);
      line.setAttribute("y2", coords[3]);
      svg.appendChild(line);
    });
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
        (detailMessage ? detailMessage + " — " : "") +
        "Click to retry sending to reMarkable";
    } else {
      btn.disabled = false;
      btn.setAttribute("aria-busy", "false");
      if (labelEl) labelEl.textContent = "reMarkable";
      btn.title = "Read on reMarkable (" + targetDir + ")";
    }
  }

  function syncRemarkableButtonsForUrl(url, status, detailMessage) {
    if (!url) return;
    const all = document.querySelectorAll(".remarkable-send-btn");
    Array.prototype.forEach.call(all, function (btn) {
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
    btn.setAttribute("aria-label", "Read on reMarkable" + (title ? ": " + title : ""));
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
        title: title || "",
        requestId: requestId
      });
      if (!sent) {
        remarkableRequestsById.delete(requestId);
        const errMsg = "Host bridge is not available";
        remarkableStateByUrl.set(url, { status: "error", message: errMsg });
        syncRemarkableButtonsForUrl(url, "error", errMsg);
      }
    });

    return btn;
  }

  function enhanceRemarkableReadingLinks(container) {
    if (!state.remarkableAvailable || !container) return;
    let roots = Array.prototype.slice.call(container.querySelectorAll(".markdown-content"));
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

  function removeRemarkableReadingLinks(container) {
    if (!container) return;
    Array.prototype.forEach.call(
      container.querySelectorAll(".remarkable-send-btn"),
      function (btn) {
        btn.remove();
      }
    );
    Array.prototype.forEach.call(
      container.querySelectorAll("a[data-remarkable-bound]"),
      function (a) {
        delete a.dataset.remarkableBound;
      }
    );
  }

  function handleRemarkableResult(ev) {
    if (!ev || typeof ev !== "object") return;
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
  }

  /* ------------------------------------------------------------------------
     Content Hydration (Code Blocks, Disarmed & Local Images, Links, reMarkable)
     ------------------------------------------------------------------------ */
  function replaceBrokenImage(img) {
    if (!img || !img.parentNode || img.dataset.fallbackApplied === "1") return;
    img.dataset.fallbackApplied = "1";
    const alt = String(img.getAttribute("alt") || "").trim();
    const src = String(img.getAttribute("src") || "").trim();
    let label = alt;
    if (!label && src) {
      const cleaned = src.split(/[?#]/)[0];
      const parts = cleaned.split("/");
      const tail = parts[parts.length - 1] || "";
      try {
        label = decodeURIComponent(tail);
      } catch (_) {
        label = tail;
      }
    }
    const chip = el("span", "hc-img-fallback");
    chip.setAttribute("role", "img");
    chip.setAttribute("aria-label", label ? "Unavailable image: " + label : "Unavailable image");
    chip.appendChild(el("span", "", "🖼"));
    chip.appendChild(el("span", "", label ? "Image unavailable: " + label : "Image unavailable"));
    if (src) chip.title = src;
    img.replaceWith(chip);
  }

  function hydrateTurnContent(container, turnKey, numericTurnId) {
    if (!container) return;

    // 1. Disarmed images & external links
    const links = container.querySelectorAll("a");
    Array.prototype.forEach.call(links, function (a) {
      const href = (a.getAttribute("href") || "").trim();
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
      }
    });

    // 2. Local hc://local/... and broken <img> error fallback
    const imgs = container.querySelectorAll("img");
    Array.prototype.forEach.call(imgs, function (img) {
      if (img.dataset.fallbackBound === "1") return;
      img.dataset.fallbackBound = "1";
      img.addEventListener("error", function () {
        replaceBrokenImage(img);
      });
      if (img.complete && img.naturalWidth === 0) {
        replaceBrokenImage(img);
      }
    });

    // 3. reMarkable reading chips
    enhanceRemarkableReadingLinks(container);

    // 4. Interactive code blocks (Copy & Run)
    const blocks = container.querySelectorAll(".code-block");
    Array.prototype.forEach.call(blocks, function (block, idx) {
      const codeIndexAttr = block.getAttribute("data-code-index");
      const numericIndex =
        codeIndexAttr !== null &&
        codeIndexAttr !== "" &&
        !Number.isNaN(Number(codeIndexAttr))
          ? Number(codeIndexAttr)
          : idx;

      const prefix = String(turnKey || "turn");
      const runKey = prefix + "-code-" + numericIndex;
      block.dataset.runKey = runKey;

      codeBlocksByKey.set(runKey, block);
      if (numericTurnId !== null && numericTurnId !== undefined) {
        codeBlocksByKey.set("turn:" + String(numericTurnId) + ":" + numericIndex, block);
      }
      codeBlocksByKey.set("idx:" + String(numericIndex), block);

      const lang = block.getAttribute("data-lang") || "sh";
      const getRawCode = function () {
        const attrRaw = block.getAttribute("data-raw");
        if (attrRaw !== null && attrRaw !== "") return attrRaw;
        const codeNode = block.querySelector("pre code");
        return codeNode ? codeNode.textContent || "" : "";
      };

      const copyBtn = block.querySelector('[data-action="copy-code"], .code-copy-btn');
      if (copyBtn && copyBtn.dataset.bound !== "1") {
        copyBtn.dataset.bound = "1";
        copyBtn.addEventListener("click", function () {
          const raw = getRawCode();
          hostCopy(raw, "Copied " + lang + " snippet");
          const prev = copyBtn.textContent;
          copyBtn.textContent = "Copied ✓";
          setTimeout(function () {
            if (copyBtn.isConnected) copyBtn.textContent = prev;
          }, 1400);
        });
      }

      const runBtn = block.querySelector('[data-action="run-code"], .code-run-btn');
      if (runBtn && runBtn.dataset.bound !== "1") {
        runBtn.dataset.bound = "1";
        runBtn.addEventListener("click", function () {
          const raw = getRawCode();
          lastRunCodeBlock = block;
          codeBlocksByKey.set(runKey, block);
          if (numericTurnId !== null && numericTurnId !== undefined) {
            codeBlocksByKey.set("turn:" + String(numericTurnId) + ":" + numericIndex, block);
          }
          codeBlocksByKey.set("idx:" + String(numericIndex), block);
          markCodeRunning(block, lang);
          hostRunCode({
            code: raw,
            lang: lang,
            codeIndex: numericIndex,
            turnId: numericTurnId !== undefined ? numericTurnId : null,
            blockId: runKey
          });
        });
      }
    });
  }

  function resolveCodeBlockForEvent(ev) {
    if (!ev || typeof ev !== "object") return lastRunCodeBlock;
    if (ev.blockId && codeBlocksByKey.has(String(ev.blockId))) {
      return codeBlocksByKey.get(String(ev.blockId));
    }
    const codeIndex =
      ev.codeIndex !== undefined
        ? ev.codeIndex
        : (ev.code_index !== undefined ? ev.code_index : undefined);
    const turnId = parsePositiveId(
      ev.turnId !== undefined ? ev.turnId : ev.turn_id
    );
    if (turnId !== null && codeIndex !== undefined) {
      const exactKey = "turn:" + String(turnId) + ":" + String(codeIndex);
      if (codeBlocksByKey.has(exactKey)) {
        return codeBlocksByKey.get(exactKey);
      }
    }
    if (codeIndex !== undefined && codeBlocksByKey.has("idx:" + String(codeIndex))) {
      return codeBlocksByKey.get("idx:" + String(codeIndex));
    }
    if (ev.id !== undefined && codeBlocksByKey.has(String(ev.id))) {
      return codeBlocksByKey.get(String(ev.id));
    }
    return lastRunCodeBlock;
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

    const head = el("div", "code-output-header");
    const status = el("div", "code-output-status");
    status.appendChild(
      el("span", "exit-badge is-running", "◌ Running " + (lang || "snippet") + "…")
    );
    head.appendChild(status);
    out.replaceChildren(head);
  }

  function renderCodeFinished(block, ev) {
    if (!block || !ev) return;
    block.classList.remove("is-running");
    let out = block.querySelector(".code-output");
    if (!out) {
      out = el("div", "code-output");
      block.appendChild(out);
    }
    out.hidden = false;

    const exitCode =
      ev.exitCode !== undefined && ev.exitCode !== null
        ? Number(ev.exitCode)
        : (ev.exit_code !== undefined && ev.exit_code !== null ? Number(ev.exit_code) : 0);
    const durationMs =
      ev.durationMs !== undefined && ev.durationMs !== null
        ? Number(ev.durationMs)
        : (ev.duration_ms !== undefined && ev.duration_ms !== null
            ? Number(ev.duration_ms)
            : null);
    const stdout = ev.stdout !== undefined && ev.stdout !== null ? String(ev.stdout) : "";
    const stderrParts = [];
    if (ev.stderr !== undefined && ev.stderr !== null && String(ev.stderr)) {
      stderrParts.push(String(ev.stderr));
    }
    if (ev.error !== undefined && ev.error !== null && String(ev.error)) {
      const errText = String(ev.error);
      if (stderrParts.indexOf(errText) === -1) stderrParts.push(errText);
    }
    const stderr = stderrParts.join("\n");

    const timedOut = Boolean(ev.timedOut || ev.timed_out);
    const denied = Boolean(ev.denied);
    const cancelled = Boolean(ev.cancelled);
    const ok =
      ev.ok !== undefined
        ? Boolean(ev.ok) && !timedOut && !denied && !cancelled
        : (exitCode === 0 && !timedOut && !denied && !cancelled);

    let badgeText = ok ? "✓ exit 0" : ("✗ exit " + exitCode);
    if (denied) badgeText = "⊘ denied";
    else if (timedOut) badgeText = "⊘ timed out";
    else if (cancelled) badgeText = "⊘ cancelled";

    const head = el("div", "code-output-header");
    const status = el("div", "code-output-status");
    status.appendChild(
      el("span", "exit-badge " + (ok ? "is-ok" : "is-err"), badgeText)
    );
    if (durationMs !== null && Number.isFinite(durationMs)) {
      status.appendChild(el("span", "duration-label", formatDurationLabel(durationMs)));
    }

    const actions = el("div", "code-output-actions");
    const followBtn = el("button", "w-btn", "Ask Follow-up with Output");
    followBtn.type = "button";
    followBtn.addEventListener("click", function () {
      const combined = (stdout + (stderr ? "\n" + stderr : "")).trim();
      const promptText =
        "Analyze this command output (exit " +
        exitCode +
        ") and suggest next steps:\n\n```\n" +
        combined +
        "\n```";
      if (typeof window.sendPrompt === "function") {
        window.sendPrompt(promptText, { hidePrompt: true, skipDayPlanDelta: true });
      } else {
        hostPost({
          type: "send_prompt",
          prompt: promptText,
          hidePrompt: true,
          skipDayPlanDelta: true
        });
      }
    });

    const clearBtn = el("button", "w-btn", "×");
    clearBtn.type = "button";
    clearBtn.title = "Hide output";
    clearBtn.setAttribute("aria-label", "Hide code output");
    clearBtn.addEventListener("click", function () {
      out.hidden = true;
    });

    actions.appendChild(followBtn);
    actions.appendChild(clearBtn);
    head.appendChild(status);
    head.appendChild(actions);

    const bodyPre = el("pre", "code-output-body");
    if (stdout) {
      bodyPre.appendChild(document.createTextNode(stdout));
    } else if (!stderr) {
      bodyPre.appendChild(
        document.createTextNode(
          denied
            ? "Execution denied."
            : timedOut
            ? "Command timed out."
            : "(no output)"
        )
      );
    }
    if (stderr) {
      bodyPre.appendChild(el("span", "code-output-stderr", stderr));
    }

    out.replaceChildren(head, bodyPre);
  }

  /* ------------------------------------------------------------------------
     Turn Subcomponents: Activity Log, Question Card, Banners, Widgets, Info Strip
     ------------------------------------------------------------------------ */
  function formatActivitySummary(notes) {
    let statusCount = 0;
    let questionCount = 0;
    notes.forEach(function (n) {
      if (!n) return;
      if (String(n.kind || "").toLowerCase() === "question") {
        questionCount += 1;
      } else {
        statusCount += 1;
      }
    });
    const parts = [];
    if (statusCount > 0) {
      parts.push(
        statusCount +
          (questionCount > 0
            ? (statusCount === 1 ? " update" : " updates")
            : (statusCount === 1 ? " status update" : " status updates"))
      );
    }
    if (questionCount > 0) {
      parts.push(
        questionCount + (questionCount === 1 ? " question answered" : " questions answered")
      );
    }
    return parts.length > 0 ? "Activity · " + parts.join(", ") : ("Activity · " + notes.length);
  }

  function formatActivityTimestamp(note) {
    const rawMs = Number((note && (note.at_ms || note.atMs)) || 0);
    if (Number.isFinite(rawMs) && rawMs > 0) {
      const d = new Date(rawMs);
      if (!Number.isNaN(d.getTime())) {
        return pad2(d.getHours()) + ":" + pad2(d.getMinutes()) + ":" + pad2(d.getSeconds());
      }
    }
    const k = String((note && note.kind) || "status").toLowerCase();
    if (k === "narration") return "note";
    if (k === "question") return "question";
    return "status";
  }

  function renderTurnActivityLog(wrapEl, notes, opts) {
    if (!wrapEl) return;
    const list = Array.isArray(notes) ? notes : [];
    if (list.length === 0) {
      wrapEl.replaceChildren();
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
      delete wrapEl.dataset.userToggled;
      shouldOpen = nextPhase === "thinking";
    } else if (wrapEl.dataset.userToggled === "1") {
      shouldOpen = wasOpen;
    } else {
      shouldOpen = nextPhase === "thinking";
    }
    wrapEl.dataset.activityPhase = nextPhase;
    wrapEl.hidden = false;

    const details = el("details", "turn-activity-log");
    if (shouldOpen) details.open = true;

    const summary = el("summary", "turn-activity-summary", formatActivitySummary(list));
    summary.addEventListener("click", function () {
      wrapEl.dataset.userToggled = "1";
    });
    details.appendChild(summary);

    const ul = el("ul", "turn-activity-list");
    list.forEach(function (note) {
      if (!note || !note.text) return;
      const li = el("li", "turn-activity-item");
      const badge = el("span", "turn-activity-badge", formatActivityTimestamp(note));
      badge.dataset.kind = String(note.kind || "status").toLowerCase();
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
    wrapEl.replaceChildren(details);
  }

  function renderTurnQuestionBanner(wrapEl, turn) {
    if (!wrapEl) return;
    const pq = turn && turn.pendingQuestion;
    if (!pq || !pq.question) {
      wrapEl.replaceChildren();
      wrapEl.hidden = true;
      refreshEditableFocus();
      return;
    }
    wrapEl.hidden = false;

    const card = el("section", "turn-question-card");
    card.setAttribute("role", "region");
    card.setAttribute("aria-label", "Runtime question");

    const header = el("div", "turn-question-header");
    header.appendChild(el("span", "turn-question-dot"));
    header.appendChild(el("span", "turn-question-title", "Needs your reply"));
    card.appendChild(header);

    card.appendChild(el("p", "turn-question-text", pq.question));

    const convId =
      (turn && (turn.conversationId || turn.turnId)) || resolveActiveConversationId();

    const controls = [];
    function lockAndSubmit(answerText) {
      const clean = String(answerText || "").trim();
      if (!clean || !convId) return;
      controls.forEach(function (c) {
        if (c) c.disabled = true;
      });
      refreshEditableFocus();
      if (!hostAnswerQuestion(convId, clean)) {
        controls.forEach(function (c) {
          if (c) c.disabled = false;
        });
      }
    }

    // Quick option buttons (explicit options[] or yes_no kind)
    const optionLabels =
      Array.isArray(pq.options) && pq.options.length > 0
        ? pq.options
        : (String(pq.kind || "").toLowerCase() === "yes_no" ? ["Yes", "No"] : []);

    if (optionLabels.length > 0) {
      const actions = el("div", "turn-question-actions");
      optionLabels.forEach(function (optLabel, idx) {
        const cls =
          idx === 0 && String(pq.kind || "").toLowerCase() === "yes_no"
            ? "w-btn w-btn-primary turn-question-btn"
            : "w-btn turn-question-btn";
        const btn = el("button", cls, optLabel);
        btn.type = "button";
        btn.addEventListener("click", function () {
          lockAndSubmit(optLabel);
        });
        controls.push(btn);
        actions.appendChild(btn);
      });
      card.appendChild(actions);
    }

    // Inline text reply form
    const form = el("form", "turn-question-form");
    const input = el("input", "turn-question-input");
    input.type = "text";
    input.placeholder =
      optionLabels.length > 0 ? "Or type a custom reply…" : "Type your reply…";
    input.setAttribute("aria-label", "Reply to question");

    const submitBtn = el("button", "w-btn w-btn-primary turn-question-submit", "Reply");
    submitBtn.type = "submit";

    controls.push(input, submitBtn);
    form.addEventListener("submit", function (ev) {
      ev.preventDefault();
      lockAndSubmit(input.value);
    });
    form.appendChild(input);
    form.appendChild(submitBtn);
    card.appendChild(form);

    wrapEl.replaceChildren(card);
  }

  function renderTurnQueuedInbox(wrapEl, messages) {
    if (!wrapEl) return;
    const list = Array.isArray(messages) ? messages : [];
    if (list.length === 0) {
      wrapEl.replaceChildren();
      wrapEl.hidden = true;
      return;
    }
    wrapEl.hidden = false;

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
      li.appendChild(el("span", "turn-queued-from", String(msg.from || "user")));
      li.appendChild(el("span", "turn-queued-text", String(msg.text)));
      ul.appendChild(li);
    });
    box.appendChild(ul);
    wrapEl.replaceChildren(box);
  }

  function renderTurnBanners(bannersSlot, turn, isStreaming) {
    if (!bannersSlot) return;
    const nodes = [];

    const status = String((turn && turn.status) || "completed").toLowerCase();
    const errorMsg = turn && turn.errorMessage ? String(turn.errorMessage).trim() : "";

    if (errorMsg || (!isStreaming && (status === "failed" || status === "cancelled"))) {
      const banner = el("aside", "turn-error-banner");
      banner.setAttribute("role", "alert");

      const title = el("div", "turn-banner-title");
      const icon = el("span", "", status === "cancelled" ? "⊘" : "✗");
      icon.setAttribute("aria-hidden", "true");
      title.appendChild(icon);
      const label =
        status === "cancelled"
          ? "Turn Cancelled"
          : ("Turn Failed" + (turn && turn.failReason ? " · " + turn.failReason : ""));
      title.appendChild(el("span", "", label));
      banner.appendChild(title);

      const message =
        errorMsg ||
        (status === "cancelled"
          ? "This turn was cancelled before completing."
          : "The agent could not complete this request.");
      banner.appendChild(el("p", "turn-banner-message", message));
      nodes.push(banner);
    }

    if (turn && Array.isArray(turn.denied) && turn.denied.length > 0) {
      const deniedBanner = el("aside", "turn-denied-banner");
      deniedBanner.setAttribute("role", "status");

      const title = el("div", "turn-banner-title");
      const icon = el("span", "", "⚠");
      icon.setAttribute("aria-hidden", "true");
      title.appendChild(icon);
      title.appendChild(el("span", "", "Refused Commands"));
      deniedBanner.appendChild(title);

      deniedBanner.appendChild(
        el("p", "turn-banner-message", turn.denied.join(" · "))
      );
      nodes.push(deniedBanner);
    }

    bannersSlot.replaceChildren.apply(bannersSlot, nodes);
    bannersSlot.hidden = nodes.length === 0;
  }

  function populateTurnInfoStrip(stripEl, turn) {
    if (!stripEl || !turn) return;
    const nodes = [];

    function addKv(label, value) {
      if (!value) return;
      const kv = el("span", "info-kv");
      kv.appendChild(el("span", "info-kv-label", label + ":"));
      kv.appendChild(el("span", "", value));
      nodes.push(kv);
    }

    const dur = formatDurationLabel(turn.durationMs);
    if (dur) addKv("time", dur);
    if (typeof turn.wordCount === "number" && turn.wordCount > 0) {
      addKv("words", String(turn.wordCount));
    }
    if (Array.isArray(turn.toolIcons) && turn.toolIcons.length > 0) {
      addKv("tools", turn.toolIcons.join(" "));
    }

    stripEl.replaceChildren.apply(stripEl, nodes);
  }

  function mountWidgetSafe(widgetsWrap, widget) {
    if (!widgetsWrap || !widget || !window.HCWidgets) return;
    if (typeof window.HCWidgets.renderWidget !== "function") return;
    try {
      const node = window.HCWidgets.renderWidget(widget);
      if (node) widgetsWrap.appendChild(node);
    } catch (err) {
      const errBanner = el("aside", "turn-error-banner");
      errBanner.setAttribute("role", "alert");
      const title = el("div", "turn-banner-title");
      const icon = el("span", "", "✗");
      icon.setAttribute("aria-hidden", "true");
      title.appendChild(icon);
      title.appendChild(el("span", "", "Widget Render Error"));
      errBanner.appendChild(title);
      errBanner.appendChild(
        el("p", "turn-banner-message", err && err.message ? err.message : String(err))
      );
      widgetsWrap.appendChild(errBanner);
      hostPost({
        type: "widget_error",
        kind: "render_error",
        message: err && err.message ? String(err.message) : String(err),
        widgetKind: String(widget.kind || widget.type || "")
      });
    }
  }

  function renderWidgetsIntoWrap(widgetsWrap, widgets) {
    if (!widgetsWrap) return;
    widgetsWrap.replaceChildren();
    if (!Array.isArray(widgets) || widgets.length === 0) return;
    widgets.forEach(function (w) {
      mountWidgetSafe(widgetsWrap, w);
    });
  }

  /* ------------------------------------------------------------------------
     Turn Card Assembly
     ------------------------------------------------------------------------ */
  function createTurnElement(turn, isStreaming) {
    const article = el("article", "turn-card");
    if (turn.turnId !== null && turn.turnId !== undefined) {
      article.dataset.turnId = String(turn.turnId);
    } else if (turn.id) {
      article.dataset.turnId = String(turn.id);
    }
    if (turn.localId) {
      article.dataset.localId = String(turn.localId);
    }
    if (turn.isMorningBrief || turn.dropCapHint) {
      article.classList.add("always-drop-cap");
    }

    // Header
    const header = el("header", "turn-header");
    const metaRow = el("div", "turn-meta-row");
    const metaLeft = el("div", "turn-meta-left");

    metaLeft.appendChild(el("span", "turn-brand", "Ask Computer"));

    const badgeSlot = el("span", "turn-badge-slot");
    function renderProfileBadge(targetTurn) {
      badgeSlot.replaceChildren();
      const raw = String((targetTurn && (targetTurn.profile || targetTurn.badge)) || "").trim();
      if (!raw || raw.toLowerCase() === "default") return;
      const badgeEl = el("span", "profile-badge", raw);
      badgeEl.dataset.badge = raw.toLowerCase();
      badgeSlot.appendChild(badgeEl);
    }
    renderProfileBadge(turn);
    metaLeft.appendChild(badgeSlot);

    metaLeft.appendChild(el("span", "meta-sep", "·"));
    const tsSpan = el("span", "turn-created-at", turn.createdAt || "Now");
    metaLeft.appendChild(tsSpan);

    const readingTimeSlot = el("span", "turn-reading-time-slot");
    function renderReadingTime(rt) {
      readingTimeSlot.replaceChildren();
      if (!rt) return;
      readingTimeSlot.appendChild(el("span", "meta-sep", "·"));
      readingTimeSlot.appendChild(el("span", "turn-reading-time", " " + rt));
    }
    renderReadingTime(turn.readingTime);
    metaLeft.appendChild(readingTimeSlot);

    const turnIdSlot = el("span", "turn-id-slot");
    function renderTurnIdChip(targetTurn) {
      turnIdSlot.replaceChildren();
      const t = targetTurn || turn;
      const tid = parsePositiveId(t && (t.turnId !== null ? t.turnId : t.id));
      const cid = parsePositiveId(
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
      const schedTarget = String(turn.scheduleName || turn.scheduleId);
      const chip = el("button", "schedule-chip", "⟳ " + schedTarget);
      chip.type = "button";
      chip.title = 'Open schedule "' + schedTarget + '"';
      chip.addEventListener("click", function () {
        hostOpenSchedule(schedTarget);
      });
      metaLeft.appendChild(chip);
    }

    const projectBadgeSlot = el("span", "turn-project-slot");
    function renderProjectBadge(slug) {
      projectBadgeSlot.replaceChildren();
      if (!slug) return;
      const pChip = el("button", "project-badge-chip", "[" + slug + "]");
      pChip.type = "button";
      pChip.title = 'Open project "' + slug + '"';
      pChip.addEventListener("click", function () {
        hostOpenProject(slug);
      });
      projectBadgeSlot.appendChild(pChip);
    }
    renderProjectBadge(turn.projectSlug || null);
    metaLeft.appendChild(projectBadgeSlot);

    const metaRight = el("div", "turn-meta-right");
    let streamIndicator = null;
    let streamStatusSpan = null;
    let cancelBtn = null;

    if (isStreaming) {
      streamIndicator = el("span", "streaming-indicator");
      streamIndicator.dataset.status = String(turn.status || "running").toLowerCase();
      streamIndicator.appendChild(el("span", "streaming-dot"));
      streamStatusSpan = el("span", "", streamStatusLabelForTurn(turn, null));
      streamIndicator.appendChild(streamStatusSpan);
      metaRight.appendChild(streamIndicator);

      cancelBtn = el("button", "turn-cancel-btn", "Cancel");
      cancelBtn.type = "button";
      cancelBtn.title = "Cancel this running thread";
      cancelBtn.addEventListener("click", function () {
        const convId =
          (turn && (turn.conversationId || turn.turnId)) || resolveActiveConversationId();
        if (!convId) return;
        cancelBtn.disabled = true;
        cancelBtn.textContent = "Cancelling…";
        if (!hostCancelThread(convId)) {
          cancelBtn.disabled = false;
          cancelBtn.textContent = "Cancel";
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

    article.appendChild(header);

    // Collapsible Activity Log
    const activityWrap = el("div", "turn-activity-slot");
    renderTurnActivityLog(activityWrap, turn.statusNotes, {
      thinking: isTurnActivelyThinking(turn)
    });
    article.appendChild(activityWrap);

    // Pending Runtime Question Card
    const questionWrap = el("div", "turn-question-slot");
    renderTurnQuestionBanner(questionWrap, turn);
    article.appendChild(questionWrap);

    // Body (Flexoki HTML or Thinking Placeholder)
    const body = el("div", "turn-body");
    if (isStreaming && !hasRenderedProseHtml(turn.html) && !String(turn.markdown || "").trim()) {
      setBodyPlaceholder(body, streamStatusLabelForTurn(turn, null));
    } else {
      setBodySanitizedHtml(body, turn.html, turn.markdown);
      hydrateTurnContent(body, turn.id, turn.turnId);
    }
    article.appendChild(body);

    // Error & Denied Banners
    const bannersSlot = el("div", "turn-banners-slot");
    renderTurnBanners(bannersSlot, turn, isStreaming);
    article.appendChild(bannersSlot);

    // Widgets
    const widgetsWrap = el("div", "turn-widgets");
    renderWidgetsIntoWrap(widgetsWrap, turn.widgets);
    article.appendChild(widgetsWrap);

    // Queued Inbox Prompts
    const queuedWrap = el("div", "turn-queued-slot");
    renderTurnQueuedInbox(queuedWrap, turn.queuedMessages);
    article.appendChild(queuedWrap);

    // Quiet Turn Colophon / Info Strip
    const infoStrip = el("div", "turn-info-strip");
    populateTurnInfoStrip(infoStrip, turn);
    article.appendChild(infoStrip);

    return {
      article: article,
      header: header,
      promptBox: promptBox,
      activityWrap: activityWrap,
      questionWrap: questionWrap,
      body: body,
      bannersSlot: bannersSlot,
      widgetsWrap: widgetsWrap,
      queuedWrap: queuedWrap,
      infoStrip: infoStrip,
      tsSpan: tsSpan,
      renderProfileBadge: renderProfileBadge,
      renderReadingTime: renderReadingTime,
      renderTurnIdChip: renderTurnIdChip,
      renderProjectBadge: renderProjectBadge,
      streamIndicator: streamIndicator,
      streamStatusSpan: streamStatusSpan,
      cancelBtn: cancelBtn
    };
  }

  /* ------------------------------------------------------------------------
     Smart Auto-Scroll & View Modes (Thread, Markdown, Project Hub, Empty)
     ------------------------------------------------------------------------ */
  function isNearBottom(thresholdPx) {
    const t = typeof thresholdPx === "number" ? thresholdPx : NEAR_BOTTOM_THRESHOLD_PX;
    const docEl = document.documentElement;
    const scrollHeight = Math.max(
      docEl ? docEl.scrollHeight : 0,
      document.body ? document.body.scrollHeight : 0
    );
    const viewportBottom = window.scrollY + window.innerHeight;
    return scrollHeight - viewportBottom <= t;
  }

  function scrollToDocumentBottom(behavior) {
    const docEl = document.documentElement;
    const targetTop = Math.max(
      docEl ? docEl.scrollHeight : 0,
      document.body ? document.body.scrollHeight : 0
    );
    window.scrollTo({ top: targetTop, behavior: behavior || "auto" });
  }

  function cancelStreamRenderRaf(streamRef) {
    if (streamRef && streamRef.renderRaf !== null && streamRef.renderRaf !== undefined) {
      cancelAnimationFrame(streamRef.renderRaf);
      streamRef.renderRaf = null;
    }
  }

  function clearEmptyPlaceholder() {
    if (!readingColumn) return;
    const empty = readingColumn.querySelector(".hc-canvas-empty");
    if (empty) empty.remove();
  }

  function renderEmptyState(opts) {
    if (!readingColumn) return;
    const options = opts || {};
    const title = String(options.title || "Ask Computer");
    const subtitle = String(
      options.subtitle || "Ask a question below to begin a new thread."
    );

    const section = el("section", "hc-canvas-empty");
    section.appendChild(el("div", "hc-canvas-empty-mark"));
    section.appendChild(el("h1", "hc-canvas-empty-title", title));
    if (subtitle) {
      section.appendChild(el("p", "hc-canvas-empty-subtitle", subtitle));
    }
    readingColumn.replaceChildren(section);
  }

  function renderStandaloneDocument(opts) {
    if (!readingColumn) return;
    cancelScrollAnim();
    cancelStreamRenderRaf(activeStreamRef);
    activeStreamRef = null;
    codeBlocksByKey.clear();

    const kicker = String(opts.kicker || "Document");
    const title = String(opts.title || "Document");
    const pathText = String(opts.pathText || "");
    const html = String(opts.html || "");

    const wrapper = el("article", "hc-doc-view" + (opts.extraClass ? " " + opts.extraClass : ""));
    const header = el("header", "hc-doc-header");
    header.appendChild(el("span", "hc-doc-kicker", kicker));
    header.appendChild(el("h1", "hc-doc-title", title));
    if (pathText) {
      header.appendChild(el("div", "hc-doc-path", pathText));
    }
    wrapper.appendChild(header);

    const body = el("div", "turn-body");
    setBodySanitizedHtml(body, html, "");
    hydrateTurnContent(body, "doc", null);
    wrapper.appendChild(body);

    readingColumn.replaceChildren(wrapper);
    refreshEditableFocus();
    window.scrollTo({ top: 0, behavior: "instant" });
  }

  function renderThreadProjectBreadcrumb(slug) {
    if (!readingColumn || !slug) return;
    const banner = el("div", "thread-project-banner");
    const left = el("div", "thread-project-banner-left");
    const btn = el("button", "project-badge-chip is-breadcrumb", "← Project: [" + slug + "]");
    btn.type = "button";
    btn.title = 'Open project "' + slug + '"';
    btn.addEventListener("click", function () {
      hostOpenProject(slug);
    });
    left.appendChild(btn);
    banner.appendChild(left);
    readingColumn.appendChild(banner);
  }

  function handleThreadLoaded(ev) {
    if (!readingColumn || !ev) return;
    const prevDocKey = currentCanvasDocKey();
    cancelScrollAnim();
    cancelStreamRenderRaf(activeStreamRef);
    activeStreamRef = null;
    codeBlocksByKey.clear();
    state.viewMode = "thread";

    if (Array.isArray(ev.activatedDayPlanDates || ev.activated_day_plan_dates)) {
      updateActivatedDayPlanDates(
        ev.activatedDayPlanDates || ev.activated_day_plan_dates,
        false
      );
    }

    const thread = normalizeThread(ev.thread);
    state.thread = thread;
    if (currentCanvasDocKey() !== prevDocKey) {
      resetJumpList();
    }
    readingColumn.replaceChildren();
    refreshEditableFocus();

    if (thread.projectSlug) {
      renderThreadProjectBreadcrumb(thread.projectSlug);
    }

    if (!thread.turns || thread.turns.length === 0) {
      renderEmptyState({
        title: thread.title && thread.title !== "Ask Computer" ? thread.title : "Ask Computer",
        subtitle: "Ask a question below to begin this thread."
      });
      return;
    }

    const activeTargetId =
      ev.activeTurnId !== undefined && ev.activeTurnId !== null
        ? String(ev.activeTurnId)
        : (ev.turnId !== undefined && ev.turnId !== null ? String(ev.turnId) : null);

    let scrollTargetEl = null;
    let lastArticle = null;
    const lastIdx = thread.turns.length - 1;

    thread.turns.forEach(function (turn, idx) {
      const isTrailingActive =
        idx === lastIdx &&
        Boolean(thread.activeConversationId || isTurnActiveStatus(turn.status)) &&
        isTurnActiveStatus(turn.status);

      const refs = createTurnElement(turn, isTrailingActive);
      readingColumn.appendChild(refs.article);
      lastArticle = refs.article;

      if (isTrailingActive) {
        activeStreamRef = {
          turn: turn,
          refs: refs,
          localId: turn.localId || null,
          boundId: turn.turnId !== null ? String(turn.turnId) : String(turn.id),
          conversationId:
            thread.activeConversationId || turn.conversationId || turn.turnId || null,
          rawBuffer: turn.markdown || "",
          pendingHtml: null,
          renderRaf: null
        };
      }

      if (
        activeTargetId !== null &&
        (String(turn.turnId !== null ? turn.turnId : turn.id) === activeTargetId ||
          String(turn.id) === activeTargetId ||
          (turn.localId && String(turn.localId) === activeTargetId))
      ) {
        scrollTargetEl = refs.article;
      }
    });

    updateActivatedDayPlanDates(null, false);

    if (typeof ev.scrollY === "number" && Number.isFinite(ev.scrollY)) {
      window.scrollTo({ top: Math.max(0, ev.scrollY), behavior: "instant" });
    } else if (scrollTargetEl) {
      scrollTargetEl.scrollIntoView({ behavior: "instant", block: "start" });
    } else if (thread.turns.length > 1 && lastArticle) {
      lastArticle.scrollIntoView({ behavior: "instant", block: "start" });
    } else {
      window.scrollTo({ top: 0, behavior: "instant" });
    }
  }

  /* ------------------------------------------------------------------------
     Streaming Turn Handlers
     ------------------------------------------------------------------------ */
  function streamMatchesEvent(streamRef, ev) {
    if (!streamRef) return false;
    if (!ev || typeof ev !== "object") return true;

    const evLocal = ev.localId || ev.local_id || null;
    if (evLocal && streamRef.localId && String(evLocal) === String(streamRef.localId)) {
      return true;
    }

    const evTurnId = parsePositiveId(
      ev.turnId !== undefined ? ev.turnId : ev.turn_id
    );
    const refTurnId = streamRef.turn ? streamRef.turn.turnId : null;
    if (evTurnId !== null && refTurnId !== null && evTurnId !== refTurnId) {
      return false;
    }

    const evConvId = parsePositiveId(ev.conversationId || ev.conversation_id);
    const refConvId = streamRef.conversationId;
    if (evConvId !== null && refConvId !== null && evConvId !== refConvId) {
      return false;
    }

    return true;
  }

  function adoptStreamIds(streamRef, ev) {
    if (!streamRef || !ev) return;
    const evTurnId = parsePositiveId(
      ev.turnId !== undefined ? ev.turnId : (ev.turn_id !== undefined ? ev.turn_id : ev.id)
    );
    const evConvId = parsePositiveId(ev.conversationId || ev.conversation_id);
    if (evTurnId !== null && streamRef.turn.turnId === null) {
      streamRef.turn.turnId = evTurnId;
      streamRef.turn.id = String(evTurnId);
      streamRef.boundId = String(evTurnId);
      streamRef.refs.article.dataset.turnId = String(evTurnId);
      if (streamRef.refs.renderTurnIdChip) {
        streamRef.refs.renderTurnIdChip(streamRef.turn);
      }
    }
    if (evConvId !== null && !streamRef.conversationId) {
      streamRef.conversationId = evConvId;
      streamRef.turn.conversationId = evConvId;
      if (state.thread) state.thread.activeConversationId = evConvId;
    }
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

  function syncActiveStreamIndicator(streamRef) {
    if (!streamRef || !streamRef.refs || !streamRef.refs.streamIndicator) return;
    streamRef.refs.streamIndicator.dataset.status = String(
      (streamRef.turn && streamRef.turn.status) || "running"
    ).toLowerCase();
  }

  function ensureThreadContainer(ev) {
    if (state.viewMode !== "thread" || !state.thread) {
      if (state.viewMode !== "thread" && readingColumn) {
        readingColumn.replaceChildren();
        codeBlocksByKey.clear();
      }
      state.viewMode = "thread";
      const convId = parsePositiveId(ev && (ev.conversationId || ev.conversation_id));
      state.thread = {
        id: convId ? ("thread-" + convId) : ("stream-" + Date.now()),
        title: String((ev && ev.prompt) || "Ask Computer").slice(0, 68),
        badge: String((ev && ev.profile) || ""),
        createdAt: "Just now",
        projectSlug: (ev && (ev.projectSlug || ev.project_slug)) || null,
        activeConversationId: convId,
        dropCapHint: Boolean(ev && (ev.dropCapHint || ev.drop_cap_hint)),
        turns: []
      };
    }
  }

  function upsertTurnInThread(turn) {
    if (!state.thread) return;
    const turns = state.thread.turns;
    const idx = turns.findIndex(function (existing) {
      if (!existing) return false;
      if (turn.turnId !== null && existing.turnId === turn.turnId) return true;
      if (turn.localId && existing.localId === turn.localId) return true;
      return String(existing.id) === String(turn.id);
    });
    if (idx >= 0) {
      turns[idx] = turn;
    } else {
      turns.push(turn);
    }
  }

  function handleStreamSnapshot(ev) {
    if (!readingColumn || !ev || typeof ev !== "object") return;
    ensureThreadContainer(ev);

    const convId = parsePositiveId(ev.conversationId || ev.conversation_id);
    const turnId = parsePositiveId(
      ev.turnId !== undefined ? ev.turnId : (ev.turn_id !== undefined ? ev.turn_id : ev.id)
    );
    const evHidePrompt = Boolean(
      ev.hidePrompt || ev.hide_prompt || isSyntheticSystemPrompt(ev.prompt)
    );

    const snapTurn = normalizeTurn(
      {
        id: turnId !== null ? String(turnId) : (ev.localId || ev.id || ("stream-" + Date.now())),
        localId: ev.localId || ev.local_id || null,
        turnId: turnId,
        conversationId: convId,
        prompt: ev.prompt || "",
        hidePrompt: evHidePrompt,
        badge: ev.profile || ev.badge || "",
        profile: ev.profile || "",
        lane: ev.lane || "thread",
        origin: ev.origin || "typed",
        status: ev.status || (ev.pendingQuestion ? "needs_attention" : "running"),
        projectSlug: ev.projectSlug || ev.project_slug || state.thread.projectSlug || null,
        widgets: Array.isArray(ev.widgets) ? ev.widgets : [],
        statusNotes: ev.statusNotes || ev.status_notes || [],
        pendingQuestion: ev.pendingQuestion || ev.pending_question || null,
        queuedMessages: ev.queuedMessages || ev.queued_messages,
        queuedPrompts: ev.queuedPrompts || ev.queued_prompts,
        markdown: ev.markdown || "",
        html: ev.html || ""
      },
      state.thread.turns.length,
      {
        id: state.thread.id,
        projectSlug: state.thread.projectSlug,
        dropCapHint: Boolean(state.thread && state.thread.dropCapHint)
      }
    );

    const statusLabel = streamStatusLabelForTurn(snapTurn, ev.progress || ev.label);
    const incomingId = snapTurn.id;

    if (
      activeStreamRef &&
      (!activeStreamRef.boundId ||
        String(activeStreamRef.boundId) === String(incomingId) ||
        (turnId !== null && activeStreamRef.turn.turnId === turnId) ||
        (convId !== null && activeStreamRef.conversationId === convId))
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
      if (evHidePrompt) hideActiveStreamPromptBox();
      if (snapTurn.profile) {
        t.profile = snapTurn.profile;
        t.badge = snapTurn.profile;
        if (activeStreamRef.refs.renderProfileBadge) {
          activeStreamRef.refs.renderProfileBadge(t);
        }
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
      if (activeStreamRef.refs.renderTurnIdChip) {
        activeStreamRef.refs.renderTurnIdChip(t);
      }

      if (hasRenderedProseHtml(snapTurn.html) || snapTurn.markdown.trim()) {
        setBodySanitizedHtml(activeStreamRef.refs.body, snapTurn.html, snapTurn.markdown);
        hydrateTurnContent(activeStreamRef.refs.body, t.id, t.turnId);
      } else {
        setBodyPlaceholder(activeStreamRef.refs.body, statusLabel);
      }

      t.widgets = snapTurn.widgets;
      renderWidgetsIntoWrap(activeStreamRef.refs.widgetsWrap, t.widgets);
      renderTurnActivityLog(activeStreamRef.refs.activityWrap, t.statusNotes, {
        thinking: isTurnActivelyThinking(t)
      });
      renderTurnQuestionBanner(activeStreamRef.refs.questionWrap, t);
      renderTurnQueuedInbox(activeStreamRef.refs.queuedWrap, t.queuedMessages);
      renderTurnBanners(activeStreamRef.refs.bannersSlot, t, true);
      populateTurnInfoStrip(activeStreamRef.refs.infoStrip, t);
      if (activeStreamRef.refs.streamStatusSpan) {
        activeStreamRef.refs.streamStatusSpan.textContent = statusLabel;
      }
      syncActiveStreamIndicator(activeStreamRef);
    } else {
      if (activeStreamRef) {
        cancelStreamRenderRaf(activeStreamRef);
        if (activeStreamRef.refs.streamIndicator) activeStreamRef.refs.streamIndicator.remove();
        if (activeStreamRef.refs.cancelBtn) activeStreamRef.refs.cancelBtn.remove();
        activeStreamRef = null;
      }
      clearEmptyPlaceholder();
      const refs = createTurnElement(snapTurn, true);
      if (refs.streamStatusSpan) {
        refs.streamStatusSpan.textContent = statusLabel;
      }
      readingColumn.appendChild(refs.article);
      activeStreamRef = {
        turn: snapTurn,
        refs: refs,
        localId: snapTurn.localId,
        boundId: String(incomingId),
        conversationId: convId,
        rawBuffer: snapTurn.markdown || "",
        pendingHtml: null,
        renderRaf: null
      };
      refs.article.scrollIntoView({ behavior: "instant", block: "end" });
    }

    if (convId !== null && state.thread) {
      state.thread.activeConversationId = convId;
    }
    updateActivatedDayPlanDates(null, false);
  }

  function handleStreamStart(ev) {
    if (!readingColumn || !ev || typeof ev !== "object") return;
    ensureThreadContainer(ev);

    const localId = ev.localId || ev.local_id || null;
    const rawTurnId =
      ev.turnId !== undefined ? ev.turnId : (ev.turn_id !== undefined ? ev.turn_id : ev.id);
    const parsedTurnId = parsePositiveId(rawTurnId);
    const incomingConv = parsePositiveId(ev.conversationId || ev.conversation_id);
    const evHidePrompt = Boolean(
      ev.hidePrompt || ev.hide_prompt || isSyntheticSystemPrompt(ev.prompt)
    );

    // Bind onto an existing unbound/local optimistic streaming card
    if (
      activeStreamRef &&
      ((localId && activeStreamRef.localId && String(localId) === String(activeStreamRef.localId)) ||
        (!activeStreamRef.boundId && parsedTurnId !== null) ||
        (parsedTurnId !== null && activeStreamRef.turn.turnId === parsedTurnId))
    ) {
      if (parsedTurnId !== null) {
        activeStreamRef.boundId = String(parsedTurnId);
        activeStreamRef.turn.id = String(parsedTurnId);
        activeStreamRef.turn.turnId = parsedTurnId;
        activeStreamRef.refs.article.dataset.turnId = String(parsedTurnId);
      }
      if (localId) {
        activeStreamRef.localId = String(localId);
        activeStreamRef.turn.localId = String(localId);
        activeStreamRef.refs.article.dataset.localId = String(localId);
      }
      if (incomingConv !== null) {
        activeStreamRef.conversationId = incomingConv;
        activeStreamRef.turn.conversationId = incomingConv;
        if (state.thread) state.thread.activeConversationId = incomingConv;
      }
      if (evHidePrompt) hideActiveStreamPromptBox();
      if (ev.profile || ev.badge) {
        activeStreamRef.turn.profile = String(ev.profile || "");
        activeStreamRef.turn.badge = String(ev.profile || ev.badge || "");
        if (activeStreamRef.refs.renderProfileBadge) {
          activeStreamRef.refs.renderProfileBadge(activeStreamRef.turn);
        }
      }
      if (ev.createdAt || ev.created_at) {
        activeStreamRef.turn.createdAt = String(ev.createdAt || ev.created_at);
        activeStreamRef.refs.tsSpan.textContent = activeStreamRef.turn.createdAt;
      }
      if (activeStreamRef.refs.renderTurnIdChip) {
        activeStreamRef.refs.renderTurnIdChip(activeStreamRef.turn);
      }
      if (activeStreamRef.refs.streamStatusSpan) {
        activeStreamRef.refs.streamStatusSpan.textContent = streamStatusLabelForTurn(
          activeStreamRef.turn,
          null
        );
      }
      return;
    }

    if (activeStreamRef) {
      cancelStreamRenderRaf(activeStreamRef);
      if (activeStreamRef.refs.streamIndicator) activeStreamRef.refs.streamIndicator.remove();
      if (activeStreamRef.refs.cancelBtn) activeStreamRef.refs.cancelBtn.remove();
      activeStreamRef = null;
    }

    clearEmptyPlaceholder();
    const idStr =
      parsedTurnId !== null
        ? String(parsedTurnId)
        : (localId ? String(localId) : ("stream-" + Date.now()));

    const turn = normalizeTurn(
      {
        id: idStr,
        localId: localId,
        turnId: parsedTurnId,
        conversationId: incomingConv || resolveActiveConversationId() || parsedTurnId,
        prompt: ev.prompt || "",
        hidePrompt: evHidePrompt,
        badge: ev.profile || ev.badge || "",
        profile: ev.profile || "",
        lane: ev.lane || "thread",
        origin: ev.origin || "typed",
        status: "running",
        projectSlug: ev.projectSlug || ev.project_slug || (state.thread && state.thread.projectSlug) || null,
        createdAt: ev.createdAt || ev.created_at || "Just now",
        html: "",
        markdown: ""
      },
      state.thread.turns.length,
      {
        id: state.thread.id,
        projectSlug: state.thread.projectSlug,
        dropCapHint: Boolean(state.thread && state.thread.dropCapHint)
      }
    );

    const refs = createTurnElement(turn, true);
    readingColumn.appendChild(refs.article);

    activeStreamRef = {
      turn: turn,
      refs: refs,
      localId: localId ? String(localId) : null,
      boundId: parsedTurnId !== null ? String(parsedTurnId) : null,
      conversationId: turn.conversationId,
      rawBuffer: "",
      pendingHtml: null,
      renderRaf: null
    };
    if (turn.conversationId && state.thread) {
      state.thread.activeConversationId = turn.conversationId;
    }
    refs.article.scrollIntoView({ behavior: "smooth", block: "end" });
  }

  function handleStreamProgress(ev) {
    if (!activeStreamRef || !streamMatchesEvent(activeStreamRef, ev)) return;
    adoptStreamIds(activeStreamRef, ev);

    const labelPart = String((ev && (ev.label || ev.status)) || "").trim();
    const detailPart = String((ev && ev.detail) || "").trim();
    const combined =
      labelPart && detailPart
        ? labelPart + " · " + detailPart
        : (labelPart || detailPart);

    const curStatus = String(activeStreamRef.turn.status || "").toLowerCase();
    let transitioned = false;
    let resumedFromWaiting = false;

    if (isWaitingCodingStatusText(combined)) {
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

    const nextLabel = streamStatusLabelForTurn(activeStreamRef.turn, combined);
    if (transitioned) {
      syncActiveStreamIndicator(activeStreamRef);
    }
    if (activeStreamRef.refs.streamStatusSpan) {
      activeStreamRef.refs.streamStatusSpan.textContent = nextLabel;
    }

    const hasProse = Boolean(
      activeStreamRef.rawBuffer || hasRenderedProseHtml(activeStreamRef.turn.html)
    );
    if (!hasProse && combined) {
      const placeholderText =
        transitioned && resumedFromWaiting
          ? (combined !== "Thinking…" ? combined : "Resuming…")
          : nextLabel;
      setBodyPlaceholder(activeStreamRef.refs.body, placeholderText);
    }
  }

  function handleStreamStatusNote(ev) {
    if (!activeStreamRef || !streamMatchesEvent(activeStreamRef, ev)) return;
    adoptStreamIds(activeStreamRef, ev);
    const note = normalizeStatusNote(ev && ev.note);
    if (!note) return;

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
      activeStreamRef.turn.statusNotes.push(note);
    }

    renderTurnActivityLog(
      activeStreamRef.refs.activityWrap,
      activeStreamRef.turn.statusNotes,
      { thinking: isTurnActivelyThinking(activeStreamRef.turn) }
    );

    if (
      note.text &&
      isWaitingCodingStatusText(note.text) &&
      activeStreamRef.turn.status !== "waiting_coding"
    ) {
      activeStreamRef.turn.status = "waiting_coding";
      syncActiveStreamIndicator(activeStreamRef);
      if (!activeStreamRef.rawBuffer && !hasRenderedProseHtml(activeStreamRef.turn.html)) {
        setBodyPlaceholder(
          activeStreamRef.refs.body,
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
    if (!activeStreamRef || !streamMatchesEvent(activeStreamRef, ev)) return;
    adoptStreamIds(activeStreamRef, ev);
    const q = normalizePendingQuestion(ev && ev.question);
    if (!q) return;

    activeStreamRef.turn.pendingQuestion = q;
    activeStreamRef.turn.status = "needs_attention";
    syncActiveStreamIndicator(activeStreamRef);
    renderTurnQuestionBanner(activeStreamRef.refs.questionWrap, activeStreamRef.turn);

    if (activeStreamRef.refs.streamStatusSpan) {
      activeStreamRef.refs.streamStatusSpan.textContent = "Needs your reply";
    }
    if (activeStreamRef.refs.questionWrap) {
      activeStreamRef.refs.questionWrap.scrollIntoView({
        behavior: "smooth",
        block: "nearest"
      });
    }
  }

  function handleStreamQuestionCleared(ev) {
    if (!activeStreamRef || !streamMatchesEvent(activeStreamRef, ev)) return;
    const prevQ = activeStreamRef.turn.pendingQuestion;
    const answerText =
      ev && ev.answer !== undefined && ev.answer !== null ? String(ev.answer) : "";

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
        "Resuming…"
      );
    }
    if (!activeStreamRef.rawBuffer && !hasRenderedProseHtml(activeStreamRef.turn.html)) {
      setBodyPlaceholder(activeStreamRef.refs.body, "Resuming…");
    }
  }

  function handleStreamInboxQueued(ev) {
    if (!activeStreamRef || !streamMatchesEvent(activeStreamRef, ev)) return;
    adoptStreamIds(activeStreamRef, ev);

    const item = normalizeQueuedItem(
      ev && (ev.message !== undefined ? ev.message : ev.prompt)
    );
    if (!item) return;

    if (!Array.isArray(activeStreamRef.turn.queuedMessages)) {
      activeStreamRef.turn.queuedMessages = [];
    }
    const list = activeStreamRef.turn.queuedMessages;
    const duplicate = list.some(function (m) {
      return (
        m &&
        Number(m.at_ms || 0) === item.at_ms &&
        String(m.from || "") === item.from &&
        String(m.text || "") === item.text
      );
    });
    if (!duplicate) {
      list.push(item);
    }
    renderTurnQueuedInbox(activeStreamRef.refs.queuedWrap, list);
  }

  function handleStreamChunk(ev) {
    if (!ev || typeof ev !== "object") return;
    if (!activeStreamRef) {
      handleStreamStart(ev);
    }
    if (!activeStreamRef || !streamMatchesEvent(activeStreamRef, ev)) return;
    adoptStreamIds(activeStreamRef, ev);

    const hadText = Boolean(
      activeStreamRef.rawBuffer || hasRenderedProseHtml(activeStreamRef.turn.html)
    );
    const html = String(
      ev.html || ev.renderedHtml || ev.rendered_html || ev.answerHtml || ""
    );
    const fullMd = ev.markdown !== undefined ? String(ev.markdown) : String(ev.accumulated || "");
    const delta = ev.chunk || ev.delta || ev.text || "";

    if (fullMd) {
      activeStreamRef.rawBuffer = fullMd;
    } else if (delta) {
      activeStreamRef.rawBuffer += String(delta);
    }

    const hasNow = Boolean(activeStreamRef.rawBuffer || hasRenderedProseHtml(html));
    if (hasNow && activeStreamRef.turn.status === "waiting_coding") {
      activeStreamRef.turn.status = "running";
      syncActiveStreamIndicator(activeStreamRef);
    }

    if (!hadText && hasNow) {
      if (activeStreamRef.refs.streamStatusSpan) {
        activeStreamRef.refs.streamStatusSpan.textContent = "Streaming…";
      }
      activeStreamRef.turn.markdown = activeStreamRef.rawBuffer;
      activeStreamRef.turn.html = html;
      renderTurnActivityLog(
        activeStreamRef.refs.activityWrap,
        activeStreamRef.turn.statusNotes,
        { thinking: false }
      );
    }

    activeStreamRef.turn.markdown = activeStreamRef.rawBuffer;
    if (html || fullMd || delta) {
      activeStreamRef.turn.html = html;
      activeStreamRef.pendingHtml = html;
      activeStreamRef.pendingMarkdown = activeStreamRef.rawBuffer;
    }

    if (!activeStreamRef.renderRaf) {
      const ref = activeStreamRef;
      ref.renderRaf = requestAnimationFrame(function () {
        ref.renderRaf = null;
        if (activeStreamRef !== ref) return;
        // Preserve user scroll position if they scrolled up to read earlier prose
        const shouldFollow = isNearBottom(NEAR_BOTTOM_THRESHOLD_PX);
        setBodySanitizedHtml(ref.refs.body, ref.pendingHtml, ref.pendingMarkdown);
        hydrateTurnContent(ref.refs.body, ref.turn.id, ref.turn.turnId);
        if (shouldFollow) {
          scrollToDocumentBottom("auto");
        }
      });
    }
  }

  function handleStreamWidget(ev) {
    if (!activeStreamRef || !streamMatchesEvent(activeStreamRef, ev)) return;
    adoptStreamIds(activeStreamRef, ev);

    const shouldFollow = isNearBottom(NEAR_BOTTOM_THRESHOLD_PX);
    if (Array.isArray(ev.widgets)) {
      activeStreamRef.turn.widgets = ev.widgets.slice();
      renderWidgetsIntoWrap(activeStreamRef.refs.widgetsWrap, activeStreamRef.turn.widgets);
    } else if (ev.widget) {
      activeStreamRef.turn.widgets.push(ev.widget);
      mountWidgetSafe(activeStreamRef.refs.widgetsWrap, ev.widget);
    }
    updateActivatedDayPlanDates(null, false);
    if (shouldFollow) {
      scrollToDocumentBottom("auto");
    }
  }

  function handleStreamReset(ev) {
    if (!activeStreamRef || !streamMatchesEvent(activeStreamRef, ev)) return;
    cancelStreamRenderRaf(activeStreamRef);
    activeStreamRef.pendingHtml = null;
    activeStreamRef.pendingMarkdown = "";
    activeStreamRef.rawBuffer = "";
    activeStreamRef.turn.markdown = "";
    activeStreamRef.turn.html = "";
    activeStreamRef.turn.widgets = [];
    setBodyPlaceholder(activeStreamRef.refs.body, "Retrying with deep profile…");
    activeStreamRef.refs.widgetsWrap.replaceChildren();
    if (activeStreamRef.refs.streamStatusSpan) {
      activeStreamRef.refs.streamStatusSpan.textContent = "Escalating to deep…";
    }
  }

  function handleStreamDone(ev) {
    if (!readingColumn || !ev || typeof ev !== "object") return;
    const shouldFollow = isNearBottom(NEAR_BOTTOM_THRESHOLD_PX);

    // Support both `{ turn: ViewerTurn }` and flat viewer.js-style payloads
    const rawTurn = ev.turn && typeof ev.turn === "object" ? ev.turn : ev;
    const existingStream = activeStreamRef;

    if (
      existingStream &&
      !streamMatchesEvent(existingStream, rawTurn) &&
      !streamMatchesEvent(existingStream, ev)
    ) {
      return;
    }

    if (existingStream) {
      cancelStreamRenderRaf(existingStream);
      existingStream.pendingHtml = null;
    }

    ensureThreadContainer(rawTurn);

    const baseTurn = existingStream ? existingStream.turn : {};
    const mergedRaw = Object.assign({}, baseTurn, rawTurn, {
      status: rawTurn.status || "completed",
      pendingQuestion: null,
      queuedMessages: [],
      queuedPrompts: []
    });

    // Preserve streamed notes/widgets/markdown if omitted on the done payload
    const incomingNotes = rawTurn.statusNotes || rawTurn.status_notes;
    if ((!Array.isArray(incomingNotes) || incomingNotes.length === 0) && Array.isArray(baseTurn.statusNotes)) {
      mergedRaw.statusNotes = baseTurn.statusNotes;
    }
    if ((!Array.isArray(rawTurn.widgets) || rawTurn.widgets.length === 0) && Array.isArray(baseTurn.widgets) && baseTurn.widgets.length > 0) {
      mergedRaw.widgets = baseTurn.widgets;
    }
    if (rawTurn.markdown === undefined && existingStream && existingStream.rawBuffer) {
      mergedRaw.markdown = existingStream.rawBuffer;
    }

    let turnIdx = state.thread.turns.length;
    if (existingStream && existingStream.turn) {
      const existingIdx = state.thread.turns.findIndex(function (existing) {
        if (!existing) return false;
        if (existingStream.turn.turnId !== null && existing.turnId === existingStream.turn.turnId) {
          return true;
        }
        if (existingStream.turn.localId && existing.localId === existingStream.turn.localId) {
          return true;
        }
        return String(existing.id) === String(existingStream.turn.id);
      });
      if (existingIdx >= 0) turnIdx = existingIdx;
    }

    const finalTurn = normalizeTurn(mergedRaw, turnIdx, {
      id: state.thread.id,
      title: state.thread.title,
      projectSlug: state.thread.projectSlug,
      dropCapHint: Boolean(state.thread && state.thread.dropCapHint)
    });

    const finalRefs = createTurnElement(finalTurn, false);

    if (existingStream && existingStream.refs && existingStream.refs.article && existingStream.refs.article.isConnected) {
      existingStream.refs.article.replaceWith(finalRefs.article);
    } else {
      clearEmptyPlaceholder();
      let replaced = false;
      if (finalTurn.turnId !== null) {
        const cards = readingColumn.querySelectorAll(".turn-card");
        Array.prototype.forEach.call(cards, function (card) {
          if (!replaced && card.dataset.turnId === String(finalTurn.turnId)) {
            card.replaceWith(finalRefs.article);
            replaced = true;
          }
        });
      }
      if (!replaced) {
        readingColumn.appendChild(finalRefs.article);
      }
    }

    upsertTurnInThread(finalTurn);
    refreshEditableFocus();
    if (state.thread) {
      state.thread.activeConversationId = null;
      if (finalTurn.projectSlug && !state.thread.projectSlug) {
        state.thread.projectSlug = finalTurn.projectSlug;
      }
    }

    activeStreamRef = null;
    updateActivatedDayPlanDates(
      ev.activatedDayPlanDates || ev.activated_day_plan_dates || null,
      false
    );

    if (shouldFollow) {
      scrollToDocumentBottom("auto");
    }
  }

  function handleStreamError(ev) {
    if (!ev || typeof ev !== "object") return;
    if (activeStreamRef && !streamMatchesEvent(activeStreamRef, ev)) return;

    const errMsg = String(ev.message || "Request failed.");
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
      activeStreamRef.turn.errorMessage = errMsg;

      renderTurnQuestionBanner(activeStreamRef.refs.questionWrap, null);
      renderTurnQueuedInbox(activeStreamRef.refs.queuedWrap, []);

      const hasProse = Boolean(
        activeStreamRef.rawBuffer || hasRenderedProseHtml(activeStreamRef.turn.html)
      );
      if (!hasProse) {
        activeStreamRef.refs.body.replaceChildren();
      }

      renderTurnBanners(activeStreamRef.refs.bannersSlot, activeStreamRef.turn, false);
      if (activeStreamRef.turn.turnId !== null) {
        upsertTurnInThread(activeStreamRef.turn);
      }
      activeStreamRef = null;
    } else if (readingColumn) {
      // Standalone error banner when no stream card was active
      clearEmptyPlaceholder();
      const wrap = el("div", "turn-banners-slot");
      renderTurnBanners(
        wrap,
        { status: isCancelled ? "cancelled" : "failed", errorMessage: errMsg, denied: [] },
        false
      );
      readingColumn.appendChild(wrap);
    }

    if (state.thread) {
      state.thread.activeConversationId = null;
    }
  }

  function handleStreamAttachEnded(ev) {
    if (!activeStreamRef || !streamMatchesEvent(activeStreamRef, ev)) return;
    cancelStreamRenderRaf(activeStreamRef);
    activeStreamRef.pendingHtml = null;
    if (activeStreamRef.refs.streamIndicator) {
      activeStreamRef.refs.streamIndicator.remove();
    }
    if (activeStreamRef.refs.cancelBtn) {
      activeStreamRef.refs.cancelBtn.remove();
    }
    activeStreamRef = null;
    if (state.thread) {
      state.thread.activeConversationId = null;
    }
  }

  /* ------------------------------------------------------------------------
     Theme, Palette, Insets, Boot Flags & Scroll Commands
     ------------------------------------------------------------------------ */
  function applyTheme(ev) {
    if (!ev || typeof ev !== "object") return;
    const root = document.documentElement;
    if (ev.theme && VALID_THEMES.indexOf(ev.theme) !== -1) {
      state.theme = ev.theme;
    }
    root.dataset.theme = state.theme;

    const sysDark =
      typeof ev.systemDark === "boolean"
        ? ev.systemDark
        : (typeof ev.system_dark === "boolean" ? ev.system_dark : undefined);

    let resolved = ev.resolvedTheme || ev.resolved_theme || "";
    if (resolved !== "dark" && resolved !== "light") {
      if (state.theme === "dark") {
        resolved = "dark";
      } else if (state.theme === "light") {
        resolved = "light";
      } else if (typeof sysDark === "boolean") {
        resolved = sysDark ? "dark" : "light";
      } else if (typeof state.systemDark === "boolean") {
        resolved = state.systemDark ? "dark" : "light";
      } else if (typeof window.matchMedia === "function") {
        resolved = window.matchMedia("(prefers-color-scheme: dark)").matches
          ? "dark"
          : "light";
      } else {
        resolved = "light";
      }
    }

    if (typeof sysDark === "boolean") {
      state.systemDark = sysDark;
      root.dataset.systemDark = sysDark ? "true" : "false";
    } else if (state.theme === "auto" && (resolved === "dark" || resolved === "light")) {
      state.systemDark = resolved === "dark";
      root.dataset.systemDark = resolved === "dark" ? "true" : "false";
    }
    root.dataset.resolvedTheme = resolved;
    root.classList.toggle("theme-dark", resolved === "dark");
    root.classList.toggle("dark", resolved === "dark");
    root.classList.toggle("theme-light", resolved !== "dark");
    root.classList.toggle("light", resolved !== "dark");
  }

  function applyPalette(ev) {
    if (!ev || typeof ev !== "object") return;
    const src = ev.palette && typeof ev.palette === "object" ? ev.palette : ev;
    const primaryRgb =
      src.primaryRgb || src.primary_rgb || hexToRgbTriplet(src.primaryHex || src.primary_hex) || "";
    const secondaryRgb =
      src.secondaryRgb ||
      src.secondary_rgb ||
      hexToRgbTriplet(src.secondaryHex || src.secondary_hex) ||
      "";
    const onPrimaryHex = src.onPrimaryHex || src.on_primary_hex || "";

    const rootStyle = document.documentElement.style;
    if (primaryRgb) rootStyle.setProperty("--primary-color", String(primaryRgb));
    if (secondaryRgb) rootStyle.setProperty("--secondary-color", String(secondaryRgb));
    if (onPrimaryHex) {
      rootStyle.setProperty("--on-primary-color", String(onPrimaryHex));
      rootStyle.setProperty("--on-accent-color", String(onPrimaryHex));
    }
  }

  function formatCssLength(val) {
    if (typeof val === "number" && Number.isFinite(val)) {
      return Math.max(0, Math.round(val)) + "px";
    }
    if (typeof val === "string" && /^\d+(?:\.\d+)?(px|rem|em|vh|vw|%)$/.test(val.trim())) {
      return val.trim();
    }
    return null;
  }

  function applyInsets(ev) {
    if (!ev || typeof ev !== "object") return;
    const rootStyle = document.documentElement.style;
    const topVal = formatCssLength(ev.top);
    const bottomVal = formatCssLength(ev.bottom);
    if (topVal !== null) rootStyle.setProperty("--hc-top-inset", topVal);
    if (bottomVal !== null) rootStyle.setProperty("--hc-bottom-inset", bottomVal);
  }

  function applyBootFlags(ev) {
    if (!ev || typeof ev !== "object") return;
    let remarkableChanged = false;

    const nextRemarkable =
      ev.remarkableAvailable !== undefined
        ? ev.remarkableAvailable
        : ev.remarkable_available;
    if (typeof nextRemarkable === "boolean" && nextRemarkable !== state.remarkableAvailable) {
      state.remarkableAvailable = nextRemarkable;
      remarkableChanged = true;
    }

    const nextRemarkableDir = ev.remarkableDir || ev.remarkable_dir;
    if (typeof nextRemarkableDir === "string" && nextRemarkableDir.trim()) {
      state.remarkableDir = nextRemarkableDir.trim();
    }

    const nextJournal = ev.todayJournalPath || ev.today_journal_path;
    if (typeof nextJournal === "string" && nextJournal.trim()) {
      state.todayJournalPath = nextJournal.trim();
    }

    const nextDates = ev.activatedDayPlanDates || ev.activated_day_plan_dates;
    if (Array.isArray(nextDates)) {
      updateActivatedDayPlanDates(nextDates, true);
    }

    const nextDropCap =
      typeof ev.dropCap === "boolean"
        ? ev.dropCap
        : (typeof ev.drop_cap === "boolean" ? ev.drop_cap : undefined);
    if (typeof nextDropCap === "boolean") {
      state.dropCap = nextDropCap;
      if (document.body) {
        document.body.classList.toggle("drop-cap-enabled", state.dropCap);
      }
    }

    const nextShowTurnInfo =
      typeof ev.showTurnInfo === "boolean"
        ? ev.showTurnInfo
        : (typeof ev.show_turn_info === "boolean" ? ev.show_turn_info : undefined);
    if (typeof nextShowTurnInfo === "boolean") {
      applyShowTurnInfo(nextShowTurnInfo);
    }

    syncBootGlobals();

    if (remarkableChanged && readingColumn) {
      if (state.remarkableAvailable) {
        enhanceRemarkableReadingLinks(readingColumn);
      } else {
        removeRemarkableReadingLinks(readingColumn);
      }
    }
  }

  function handleScrollToTurn(ev) {
    if (!readingColumn || !ev) return;
    const targetId =
      ev.turnId !== undefined && ev.turnId !== null
        ? String(ev.turnId)
        : (ev.turn_id !== undefined && ev.turn_id !== null ? String(ev.turn_id) : "");
    if (!targetId) return;

    const cards = readingColumn.querySelectorAll(".turn-card");
    for (let i = 0; i < cards.length; i += 1) {
      const card = cards[i];
      if (card.dataset.turnId === targetId || card.dataset.localId === targetId) {
        pushJumpPoint();
        cancelScrollAnim();
        card.scrollIntoView({ behavior: ev.behavior || "smooth", block: "start" });
        return;
      }
    }
  }

  /* ------------------------------------------------------------------------
     Editable Focus Tracking (Mirrors viewer.js `isTextEditable`)
     ------------------------------------------------------------------------ */
  let lastEditableFocused = false;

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

  function getDeepActiveElement() {
    let active = document.activeElement;
    while (active && active.shadowRoot && active.shadowRoot.activeElement) {
      active = active.shadowRoot.activeElement;
    }
    return active;
  }

  function isTextEditable(evOrTarget) {
    const target = resolveEventTarget(evOrTarget);
    if (!target || !target.tagName) return false;
    if (target.disabled) return false;
    if (typeof target.closest === "function") {
      if (target.closest("[inert], [hidden]")) {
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

  function emitEditableFocusChanged(nextFocused) {
    const normalized = Boolean(nextFocused);
    if (normalized === lastEditableFocused) return;
    lastEditableFocused = normalized;
    hostPost({ type: "editable_focus_changed", focused: normalized });
  }

  function refreshEditableFocus() {
    emitEditableFocusChanged(isTextEditable(getDeepActiveElement()));
  }

  function onDocumentFocusIn(ev) {
    emitEditableFocusChanged(
      isTextEditable(ev) || isTextEditable(getDeepActiveElement())
    );
  }

  function onDocumentFocusOut(ev) {
    if (ev && ev.relatedTarget) {
      emitEditableFocusChanged(isTextEditable(ev.relatedTarget));
      return;
    }
    emitEditableFocusChanged(false);
  }

  function onWindowBlur() {
    emitEditableFocusChanged(false);
  }

  function onWindowFocus() {
    refreshEditableFocus();
  }

  function handleBlurEditable() {
    const active = getDeepActiveElement();
    if (active && isTextEditable(active) && typeof active.blur === "function") {
      active.blur();
    }
    refreshEditableFocus();
  }

  /* ------------------------------------------------------------------------
     VIM Scrolling & 100-Entry Jump List (Mirrors viewer.js)
     ------------------------------------------------------------------------ */
  let scrollAnimRaf = null;
  let scrollAnimStartY = 0;
  let scrollAnimTarget = null;
  let scrollAnimStartT = 0;
  let scrollAnimMaxY = null;
  let jumpList = [];
  let jumpIndex = 0;

  function cancelScrollAnim() {
    if (scrollAnimRaf !== null) {
      cancelAnimationFrame(scrollAnimRaf);
      scrollAnimRaf = null;
    }
    scrollAnimTarget = null;
    scrollAnimMaxY = null;
  }

  function maxScrollY() {
    const docEl = document.documentElement;
    const scrollHeight = Math.max(
      docEl ? (Number(docEl.scrollHeight) || 0) : 0,
      document.body ? (Number(document.body.scrollHeight) || 0) : 0
    );
    return Math.max(0, scrollHeight - (Number(window.innerHeight) || 0));
  }

  function halfPageDelta() {
    return Math.max(180, Math.round((window.innerHeight - 110) * 0.5));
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
    if (
      typeof window.matchMedia === "function" &&
      window.matchMedia("(prefers-reduced-motion: reduce)").matches
    ) {
      cancelScrollAnim();
      window.scrollTo({ top: target, behavior: "instant" });
      return;
    }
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

  function currentCanvasDocKey() {
    if (state.viewMode === "thread" && state.thread) {
      return "thread:" + String(state.thread.id || "");
    }
    return String(state.viewMode || "empty");
  }

  function resetJumpList() {
    jumpList = [];
    jumpIndex = 0;
  }

  function captureJumpEntry(overrideScrollY) {
    return {
      docKey: currentCanvasDocKey(),
      scrollY:
        typeof overrideScrollY === "number" && Number.isFinite(overrideScrollY)
          ? Math.max(0, Math.round(overrideScrollY))
          : Math.max(0, Math.round(window.scrollY || 0))
    };
  }

  function sameJumpLocation(a, b) {
    if (!a || !b) return false;
    return a.docKey === b.docKey && Math.abs(a.scrollY - b.scrollY) < 24;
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
    const targetY = Math.max(0, Math.min(maxScrollY(), entry.scrollY));
    window.scrollTo({ top: targetY, behavior: "instant" });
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

  function handleVimScroll(ev) {
    if (!ev || typeof ev !== "object") return;
    const action = typeof ev.action === "string" ? ev.action.trim().toLowerCase() : "";
    const isRepeat = Boolean(ev.repeat);
    const hasDelta =
      typeof ev.delta === "number" && Number.isFinite(ev.delta) && ev.delta !== 0;

    switch (action) {
      case "down":
        vimScrollBy(hasDelta ? Math.abs(ev.delta) : 64, isRepeat);
        break;
      case "up":
        vimScrollBy(-(hasDelta ? Math.abs(ev.delta) : 64), isRepeat);
        break;
      case "half_down":
        vimScrollBy(hasDelta ? Math.abs(ev.delta) : halfPageDelta(), isRepeat);
        break;
      case "half_up":
        vimScrollBy(-(hasDelta ? Math.abs(ev.delta) : halfPageDelta()), isRepeat);
        break;
      case "line_up":
        cancelScrollAnim();
        window.scrollBy({ top: -(hasDelta ? Math.abs(ev.delta) : 36), behavior: "instant" });
        break;
      case "line_down":
        cancelScrollAnim();
        window.scrollBy({ top: hasDelta ? Math.abs(ev.delta) : 36, behavior: "instant" });
        break;
      case "top":
        pushJumpPoint();
        cancelScrollAnim();
        window.scrollTo({ top: 0, behavior: "instant" });
        break;
      case "bottom":
        pushJumpPoint();
        cancelScrollAnim();
        window.scrollTo({ top: maxScrollY(), behavior: "instant" });
        break;
      case "jump_back":
        jumpListBack();
        break;
      case "jump_forward":
        jumpListForward();
        break;
      default:
        if (hasDelta) {
          vimScrollBy(ev.delta, isRepeat);
        }
        break;
    }
  }

  /* ------------------------------------------------------------------------
     Selection Copy & Visual Toggles (Turn Info, Editorial Drop Cap)
     ------------------------------------------------------------------------ */
  function handleCopySelectionOrAnswer(ev) {
    const selObj = window.getSelection ? window.getSelection() : null;
    const rawSel = selObj ? String(selObj.toString() || "") : "";
    if (rawSel.trim().length > 0) {
      hostPost({ type: "copy", text: rawSel, label: "Selection" });
      return;
    }
    hostPost({
      type: "copy_latest_fallback",
      plain: Boolean(ev && ev.plain)
    });
  }

  function applyShowTurnInfo(show) {
    state.showTurnInfo = Boolean(show);
    if (document.body) {
      document.body.classList.toggle("show-turn-info", state.showTurnInfo);
      document.body.classList.toggle("hide-turn-info", !state.showTurnInfo);
    }
  }

  function handleToggleTurnInfo(ev) {
    const explicit =
      ev && typeof ev.show === "boolean"
        ? ev.show
        : (ev && typeof ev.enabled === "boolean" ? ev.enabled : undefined);
    applyShowTurnInfo(typeof explicit === "boolean" ? explicit : !state.showTurnInfo);
  }

  function handleToggleDropCap(ev) {
    const explicit =
      ev && typeof ev.enabled === "boolean"
        ? ev.enabled
        : (ev && typeof ev.dropCap === "boolean"
            ? ev.dropCap
            : (ev && typeof ev.drop_cap === "boolean" ? ev.drop_cap : undefined));
    const hasAlwaysDropCap = Boolean(
      readingColumn && readingColumn.querySelector(".always-drop-cap")
    );
    const next =
      typeof explicit === "boolean"
        ? explicit
        : !(state.dropCap || hasAlwaysDropCap);
    state.dropCap = next;
    if (document.body) {
      document.body.classList.toggle("drop-cap-enabled", state.dropCap);
    }
    if (readingColumn) {
      Array.prototype.forEach.call(
        readingColumn.querySelectorAll(".turn-card, .hc-doc-view"),
        function (card) {
          if (!state.dropCap) {
            card.classList.remove("always-drop-cap");
          }
        }
      );
    }
  }

  /* ------------------------------------------------------------------------
     Central Host -> JS Event Router
     ------------------------------------------------------------------------ */
  function handleHostEvent(ev) {
    if (!ev || typeof ev !== "object" || typeof ev.type !== "string") return;
    if (!mounted) {
      pendingBootEvents.push(ev);
      return;
    }

    switch (ev.type) {
      case "thread_loaded":
        handleThreadLoaded(ev);
        break;

      case "markdown_loaded":
        state.viewMode = "markdown";
        state.thread = null;
        resetJumpList();
        renderStandaloneDocument({
          kicker: "Markdown",
          title: ev.title || "Markdown",
          pathText: ev.filePath || ev.file_path || "",
          html: ev.html || "",
          extraClass: "hc-markdown-view"
        });
        break;

      case "project_hub_loaded":
        state.viewMode = "project_hub";
        state.thread = null;
        resetJumpList();
        renderStandaloneDocument({
          kicker: "Project Hub",
          title: ev.title || "Project",
          pathText: ev.relPath || ev.rel_path || "",
          html: ev.html || ev.projectHubHtml || "",
          extraClass: "hc-project-hub-view"
        });
        break;

      case "clear_canvas":
        cancelScrollAnim();
        cancelStreamRenderRaf(activeStreamRef);
        activeStreamRef = null;
        state.thread = null;
        state.viewMode = "empty";
        resetJumpList();
        codeBlocksByKey.clear();
        renderEmptyState({ title: ev.title, subtitle: ev.subtitle });
        refreshEditableFocus();
        window.scrollTo({ top: 0, behavior: "instant" });
        break;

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

      case "stream_chunk":
        handleStreamChunk(ev);
        break;

      case "stream_widget":
        handleStreamWidget(ev);
        break;

      case "stream_reset":
        handleStreamReset(ev);
        break;

      case "stream_done":
        handleStreamDone(ev);
        break;

      case "stream_error":
        handleStreamError(ev);
        break;

      case "stream_attach_ended":
        handleStreamAttachEnded(ev);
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

      case "remarkable_result":
        handleRemarkableResult(ev);
        break;

      case "theme_changed":
        applyTheme(ev);
        break;

      case "palette_changed":
        applyPalette(ev);
        break;

      case "set_insets":
        applyInsets(ev);
        break;

      case "set_boot_flags":
        applyBootFlags(ev);
        break;

      case "scroll_to_turn":
        handleScrollToTurn(ev);
        break;

      case "scroll_to_bottom":
        cancelScrollAnim();
        scrollToDocumentBottom(ev.behavior || "smooth");
        break;

      case "scroll_y":
        cancelScrollAnim();
        window.scrollTo({
          top: Math.max(0, Number(ev.y) || 0),
          behavior: ev.behavior || "instant"
        });
        break;

      case "vim_scroll":
        handleVimScroll(ev);
        break;

      case "blur_editable":
        handleBlurEditable();
        break;

      case "copy_selection_or_answer":
        handleCopySelectionOrAnswer(ev);
        break;

      case "toggle_turn_info":
        handleToggleTurnInfo(ev);
        break;

      case "toggle_drop_cap":
        handleToggleDropCap(ev);
        break;

      case "widget_ack":
        if (Array.isArray(ev.activatedDayPlanDates || ev.activated_day_plan_dates)) {
          updateActivatedDayPlanDates(
            ev.activatedDayPlanDates || ev.activated_day_plan_dates,
            false
          );
        }
        break;

      case "question_answer_error":
        Array.prototype.forEach.call(
          document.querySelectorAll(
            ".turn-question-btn:disabled, .turn-question-input:disabled, .turn-question-submit:disabled"
          ),
          function (ctrl) {
            ctrl.disabled = false;
          }
        );
        break;

      case "cancel_thread_error":
        Array.prototype.forEach.call(
          document.querySelectorAll(".turn-cancel-btn:disabled"),
          function (btn) {
            btn.disabled = false;
            btn.textContent = "Cancel";
          }
        );
        break;

      default:
        break;
    }
  }

  /* ------------------------------------------------------------------------
     Throttled Scroll Reporting (250ms leading + trailing)
     ------------------------------------------------------------------------ */
  let lastScrollSentAt = 0;
  let lastReportedScrollY = -1;
  let scrollTrailingTimer = null;

  function emitScrollChanged() {
    const y = Math.max(0, Math.round(window.scrollY || 0));
    if (y === lastReportedScrollY) return;
    lastReportedScrollY = y;
    lastScrollSentAt = Date.now();
    hostPost({ type: "scroll_changed", scrollY: y });
  }

  function onWindowScroll() {
    const now = Date.now();
    const elapsed = now - lastScrollSentAt;
    if (elapsed >= SCROLL_THROTTLE_MS) {
      if (scrollTrailingTimer !== null) {
        clearTimeout(scrollTrailingTimer);
        scrollTrailingTimer = null;
      }
      emitScrollChanged();
      return;
    }
    if (scrollTrailingTimer === null) {
      scrollTrailingTimer = setTimeout(function () {
        scrollTrailingTimer = null;
        emitScrollChanged();
      }, SCROLL_THROTTLE_MS - elapsed);
    }
  }

  /* ------------------------------------------------------------------------
     Bridge Subscription & Mount Lifecycle
     ------------------------------------------------------------------------ */
  if (window.heyComputer && typeof window.heyComputer.onMessage === "function") {
    window.heyComputer.onMessage(handleHostEvent);
  } else {
    window.addEventListener("hc:message", function (ev) {
      if (ev && ev.detail) handleHostEvent(ev.detail);
    });
  }

  function ensureReadingColumn() {
    let col =
      document.getElementById("hc-reading-column") ||
      document.querySelector(".reading-column");
    if (col) return col;

    const shell = el("main", "reading-shell");
    shell.id = "hc-reading-shell";
    col = el("div", "reading-column");
    col.id = "hc-reading-column";
    shell.appendChild(col);

    const mountRoot = document.getElementById("app") || document.body;
    mountRoot.appendChild(shell);
    return col;
  }

  function mountCanvas() {
    if (mounted) return;
    readingColumn = ensureReadingColumn();
    mounted = true;

    if (document.body) {
      document.body.classList.toggle("drop-cap-enabled", state.dropCap);
      document.body.classList.toggle("show-turn-info", state.showTurnInfo);
      document.body.classList.toggle("hide-turn-info", !state.showTurnInfo);
    }
    if (initialBoot.palette) {
      applyPalette(initialBoot.palette);
    }
    if (initialBoot.insets && typeof initialBoot.insets === "object") {
      applyInsets(initialBoot.insets);
    }
    if (initialBoot.thread && typeof initialBoot.thread === "object") {
      handleThreadLoaded({
        thread: initialBoot.thread,
        scrollY:
          typeof initialBoot.initialScrollY === "number"
            ? initialBoot.initialScrollY
            : undefined
      });
    } else if (pendingBootEvents.length === 0) {
      renderEmptyState();
    }

    while (pendingBootEvents.length > 0) {
      handleHostEvent(pendingBootEvents.shift());
    }

    window.addEventListener("scroll", onWindowScroll, { passive: true });
    window.addEventListener("wheel", cancelScrollAnim, { passive: true });
    window.addEventListener("pointerdown", cancelScrollAnim, { passive: true });
    document.addEventListener("focusin", onDocumentFocusIn);
    document.addEventListener("focusout", onDocumentFocusOut);
    window.addEventListener("blur", onWindowBlur);
    window.addEventListener("focus", onWindowFocus);
    refreshEditableFocus();
    hostPost({ type: "canvas_ready" });
  }

  if (document.readyState === "loading") {
    document.addEventListener("DOMContentLoaded", mountCanvas, { once: true });
  } else {
    mountCanvas();
  }
})();
