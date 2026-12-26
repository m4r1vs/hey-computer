/* ==========================================================================
   What a turn looks like around its answer in the Hey Computer desktop shell:
   the prompt, the wave and the steps of a running turn, a question, and an end
   without an answer.

   The words come from copy.json (<script type="application/json" id="hc-copy">)
   and the wave motion comes from turn.json (<script type="application/json"
   id="hc-turn-look">), both shared across the desktop and Android apps because
   the page's CSP lets it fetch nothing. The styles are in turn.css.

   Exports: window.HCTurn = { words, createPrompt, createProgress,
                              createQuestion, unlockQuestions, createCancelled,
                              createNotice, leaveOutWave }
   ========================================================================== */

(function () {
  "use strict";

  const copyEl = document.getElementById("hc-copy");
  const copy = copyEl && copyEl.textContent ? JSON.parse(copyEl.textContent) : {};
  const lookEl = document.getElementById("hc-turn-look");
  const look = lookEl && lookEl.textContent ? JSON.parse(lookEl.textContent) : {};
  const words = copy.turn || {};
  const waveLook = look.wave;
  const SVG_NS = "http://www.w3.org/2000/svg";
  const SAMPLE_PX = 3;
  const INK_DROP_PX = 7;
  const INK_PACE = 0.7;

  function el(tag, cls, text) {
    const node = document.createElement(tag);
    if (cls) node.className = cls;
    if (text !== undefined) node.textContent = text;
    return node;
  }

  function icon(cls, path) {
    const svg = document.createElementNS(SVG_NS, "svg");
    svg.setAttribute("viewBox", "0 0 16 16");
    svg.setAttribute("class", cls);
    svg.setAttribute("aria-hidden", "true");
    const line = document.createElementNS(SVG_NS, "path");
    line.setAttribute("d", path);
    svg.appendChild(line);
    return svg;
  }

  const stillness = window.matchMedia("(prefers-reduced-motion: reduce)");

  /* ------------------------------------------------------------------------
     Prompt
     ------------------------------------------------------------------------ */
  function createPrompt(text) {
    const node = el("div", "hc-prompt");
    const inner = el("p", "hc-prompt-text", text);
    node.appendChild(inner);
    return {
      el: node,
      setText: function (next) {
        inner.textContent = next;
      }
    };
  }

  /* ------------------------------------------------------------------------
     Wave: a crest runs to and fro, and jumps at each new step. How, turn.json
     says for every app. What the wave is made of belongs to its host: Material's
     shapes on Android (ThinkingWave.kt), Liquid Glass on macOS
     (GlassWaveView.swift), and ink here. A host that has its wave elsewhere
     calls `leaveOutWave`.
     ------------------------------------------------------------------------ */
  /* A stroke of ink that swells into a drop. */
  function createInkPen(canvas) {
    const pen = canvas.getContext("2d");
    const height = waveLook.height;
    const middle = height * waveLook.middle;
    const radius = INK_DROP_PX;

    function draw(moment) {
      const width = moment.width;
      const x = moment.x;
      const time = moment.time;
      const near = function (at) {
        const far = (at - x) / waveLook.reach;
        return Math.exp(-far * far);
      };
      const shore = function (at) {
        return Math.min(1, Math.max(0, Math.min(at, width - at) / waveLook.length));
      };
      const surface = function (at) {
        const swell = waveLook.calm + (1 - waveLook.calm) * near(at);
        const phase = at / (waveLook.length * 1.9) - time / waveLook.waveMs;
        return middle + waveLook.amplitude * shore(at) * swell * Math.sin(2 * Math.PI * phase);
      };
      // A broad nib: thin on the way up, thick on the way down.
      const thickness = function (at) {
        const slope = (surface(at + 1) - surface(at - 1)) / 2;
        return 0.4 + shore(at) * near(at) * (0.9 + 2.6 * Math.max(0, slope + 0.1));
      };

      pen.setTransform(moment.scale, 0, 0, moment.scale, 0, 0);
      pen.clearRect(0, 0, width, height);
      pen.fillStyle = getComputedStyle(canvas).color;
      pen.beginPath();
      for (let at = 0; at <= width; at += SAMPLE_PX) pen.lineTo(at, surface(at) - thickness(at));
      for (let at = width; at >= 0; at -= SAMPLE_PX) pen.lineTo(at, surface(at) + thickness(at));
      pen.fill();

      // The drop is never quite round, and stretches as it leaves the stroke.
      const stretch = Math.max(-0.2, Math.min(0.35, moment.lift / 30));
      pen.save();
      pen.translate(x, surface(x) - moment.lift);
      pen.scale(1 - stretch * 0.5, 1 + stretch);
      pen.beginPath();
      for (let i = 0; i < 48; i += 1) {
        const angle = (Math.PI * i) / 24;
        const r =
          radius *
          (1 +
            0.07 * Math.sin(2 * angle + time / 420) +
            0.05 * Math.sin(3 * angle - time / 610 + x / radius));
        pen.lineTo(r * Math.cos(angle), r * Math.sin(angle));
      }
      pen.fill();
      pen.restore();
    }

    return draw;
  }

  /* The way of a spring back to 0. */
  function createJump() {
    const spring = waveLook.jump;
    const pull = Math.sqrt(spring.stiffness);
    const decay = spring.damping * pull;
    const pace = pull * Math.sqrt(1 - spring.damping * spring.damping);
    let start = null;
    let from = 0;
    function at(now) {
      if (start === null) return 0;
      const t = (now - start) / 1000;
      if (decay * t > 7) {
        start = null;
        return 0;
      }
      const push = (spring.velocity + decay * from) / pace;
      return Math.exp(-decay * t) * (from * Math.cos(pace * t) + push * Math.sin(pace * t));
    }
    return {
      at: at,
      begin: function (now) {
        from = at(now);
        start = now;
      }
    };
  }

  function createInkWave() {
    const canvas = el("canvas", "hc-wave");
    const drawInk = createInkPen(canvas);
    canvas.style.height = waveLook.height + "px";
    canvas.setAttribute("role", "progressbar");
    canvas.setAttribute("aria-label", words.thinking);
    const jump = createJump();
    let width = 0;
    let began = null;
    let frame = null;

    function draw(ms, lift) {
      if (width <= 0) return;
      const time = ms * INK_PACE;
      const way = width - 2 * INK_DROP_PX;
      drawInk({
        width: width,
        scale: window.devicePixelRatio || 1,
        time: time,
        // Slower at the ends, where it turns around.
        x: INK_DROP_PX + (way * (1 - Math.cos((Math.PI * time) / waveLook.crossingMs))) / 2,
        lift: lift * waveLook.jump.height
      });
    }

    function tick(now) {
      frame = null;
      if (!canvas.isConnected) {
        // The app moved on to another conversation.
        remove();
        return;
      }
      if (stillness.matches) {
        draw(waveLook.startMs, 0);
        return;
      }
      if (began === null) began = now - waveLook.startMs;
      draw(now - began, jump.at(now));
      frame = requestAnimationFrame(tick);
    }

    function wake() {
      if (frame === null) frame = requestAnimationFrame(tick);
    }

    const sizes = new ResizeObserver(function () {
      const scale = window.devicePixelRatio || 1;
      width = canvas.clientWidth;
      canvas.width = Math.round(width * scale);
      canvas.height = Math.round(waveLook.height * scale);
      wake();
    });
    // A still wave has no next frame that would take the colors of a new theme.
    const themes = new MutationObserver(wake);
    sizes.observe(canvas);
    themes.observe(document.documentElement, { attributes: true });
    stillness.addEventListener("change", wake);

    function remove() {
      if (frame !== null) cancelAnimationFrame(frame);
      frame = null;
      sizes.disconnect();
      themes.disconnect();
      stillness.removeEventListener("change", wake);
      canvas.remove();
    }

    return {
      el: canvas,
      jump: function () {
        jump.begin(performance.now());
      },
      remove: remove
    };
  }

  let hasWave = true;

  /* ------------------------------------------------------------------------
     Progress: the wave of a running turn, and a pill that names its step. The
     pill opens into the list of all steps, and stays when the turn is over.
     ------------------------------------------------------------------------ */
  function countLabel(count) {
    return count === 1 ? words.oneStep : words.steps.replace("{n}", String(count));
  }

  function clockTime(ms) {
    const date = new Date(Number(ms) || 0);
    if (!(date.getTime() > 0)) return "";
    return [date.getHours(), date.getMinutes(), date.getSeconds()]
      .map(function (part) {
        return String(part).padStart(2, "0");
      })
      .join(":");
  }

  function stepItem(note) {
    const item = el("li", "hc-step");
    const answer = note.answer === null || note.answer === undefined ? "" : String(note.answer).trim();
    item.appendChild(el("span", "hc-step-text", answer ? note.text + " → " + answer : note.text));
    const time = clockTime(note.at_ms);
    if (time) item.appendChild(el("time", "hc-step-time", time));
    return item;
  }

  function createProgress(options) {
    const node = el("div", "hc-progress");
    const pill = el("div", "hc-steps");
    const button = el("button", "hc-steps-button");
    button.type = "button";
    const label = el("span", "hc-steps-label");
    label.setAttribute("role", "status");
    button.appendChild(label);
    button.appendChild(icon("hc-steps-chevron", "M4 6.5 8 10.5 12 6.5"));
    const list = el("ul", "hc-steps-list");
    pill.appendChild(button);
    pill.appendChild(list);
    node.appendChild(pill);

    let wave = null;
    let running = Boolean(options.running);
    let current = options.label || "";
    let notes = options.notes || [];
    let open = Boolean(options.open);

    function render() {
      const canOpen = notes.length > 0;
      const isOpen = open && canOpen;
      node.hidden = !running && !canOpen;
      if (running && !wave && hasWave) {
        wave = createInkWave();
        node.insertBefore(wave.el, pill);
      } else if (!running && wave) {
        wave.remove();
        wave = null;
      }
      const text = running ? current || words.thinking : countLabel(notes.length);
      if (label.textContent !== text) {
        const isFirst = !label.textContent;
        label.textContent = text;
        if (!isFirst && !stillness.matches) {
          label.animate(
            [
              { transform: "translateY(70%)", opacity: 0 },
              { transform: "none", opacity: 1 }
            ],
            { duration: 220, easing: "cubic-bezier(0.2, 0, 0, 1)" }
          );
        }
      }
      pill.classList.toggle("is-running", running);
      pill.classList.toggle("is-open", isOpen);
      button.disabled = !canOpen;
      button.setAttribute("aria-expanded", String(isOpen));
      button.title = canOpen ? (isOpen ? words.hideSteps : words.showSteps) : "";
      list.hidden = !isOpen;
      list.replaceChildren.apply(list, isOpen ? notes.map(stepItem) : []);
    }

    button.addEventListener("click", function () {
      open = !open;
      render();
    });
    render();

    return {
      el: node,
      isOpen: function () {
        return open;
      },
      setLabel: function (next) {
        if (next === current) return;
        current = next;
        if (running && wave) wave.jump();
        render();
      },
      setNotes: function (next) {
        notes = Array.isArray(next) ? next : [];
        render();
      },
      finish: function () {
        running = false;
        render();
      }
    };
  }

  /* ------------------------------------------------------------------------
     Question. `onAnswer(text)` says whether the answer is on its way.
     ------------------------------------------------------------------------ */
  function createQuestion(question, onAnswer) {
    const card = el("section", "hc-question");
    card.setAttribute("aria-label", words.question);
    card.appendChild(el("div", "hc-question-title", words.question));
    card.appendChild(el("p", "hc-question-text", question.question));

    const controls = [];
    function setLocked(locked) {
      controls.forEach(function (control) {
        control.disabled = locked;
      });
    }
    function answer(text) {
      const clean = String(text || "").trim();
      if (!clean) return;
      setLocked(true);
      if (!onAnswer(clean)) setLocked(false);
    }

    const isYesNo = String(question.kind || "").toLowerCase() === "yes_no";
    const given = Array.isArray(question.options) ? question.options : [];
    const options = given.length > 0 ? given : isYesNo ? [words.yes, words.no] : [];
    if (options.length > 0) {
      const row = el("div", "hc-question-options");
      options.forEach(function (option) {
        const button = el("button", "hc-question-control hc-question-option", option);
        button.type = "button";
        button.addEventListener("click", function () {
          answer(option);
        });
        controls.push(button);
        row.appendChild(button);
      });
      card.appendChild(row);
    }

    const form = el("form", "hc-question-form");
    const input = el("input", "hc-question-control hc-question-input");
    input.type = "text";
    input.placeholder = options.length > 0 ? words.otherAnswerHint : words.answerHint;
    input.setAttribute("aria-label", input.placeholder);
    const send = el("button", "hc-question-control hc-question-send");
    send.type = "submit";
    send.title = words.sendAnswer;
    send.setAttribute("aria-label", words.sendAnswer);
    send.appendChild(icon("hc-question-send-icon", "M8 13V3.5M3.8 7.5 8 3.3l4.2 4.2"));
    controls.push(input, send);
    form.addEventListener("submit", function (ev) {
      ev.preventDefault();
      answer(input.value);
    });
    form.appendChild(input);
    form.appendChild(send);
    card.appendChild(form);
    return card;
  }

  /* After an answer that did not arrive. */
  function unlockQuestions() {
    document.querySelectorAll(".hc-question-control:disabled").forEach(function (control) {
      control.disabled = false;
    });
  }

  /* ------------------------------------------------------------------------
     An end without an answer. Cancelling is the user's own doing, so it is no
     more than a note. `message` is what the daemon says about it.
     ------------------------------------------------------------------------ */
  function createCancelled(message) {
    const node = el("div", "hc-cancelled");
    node.setAttribute("role", "status");
    node.appendChild(icon("hc-cancelled-icon", "M8 1.8a6.2 6.2 0 1 0 0 12.4A6.2 6.2 0 0 0 8 1.8M3.7 3.7l8.6 8.6"));
    const reason = String(message || "").replace(/^request cancelled:\s*/i, "").trim();
    // The daemon's usual sentence repeats the word.
    const saysMore = reason && !/^(the|this) (request|turn) was cancelled\b/i.test(reason);
    node.appendChild(el("span", "", saysMore ? words.cancelled + " · " + reason : words.cancelled));
    return node;
  }

  function createNotice(kind, title, message) {
    const card = el("aside", "hc-notice hc-notice-" + kind);
    card.setAttribute("role", kind === "failed" ? "alert" : "status");
    card.appendChild(el("div", "hc-notice-title", title));
    if (message) card.appendChild(el("p", "hc-notice-text", message));
    return card;
  }

  window.HCTurn = {
    words: words,
    createPrompt: createPrompt,
    createProgress: createProgress,
    createQuestion: createQuestion,
    unlockQuestions: unlockQuestions,
    createCancelled: createCancelled,
    createNotice: createNotice,
    leaveOutWave: function () {
      hasWave = false;
    }
  };
})();
