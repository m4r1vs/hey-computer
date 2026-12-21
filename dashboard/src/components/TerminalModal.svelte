<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import { Terminal } from '@xterm/xterm';
  import { FitAddon } from '@xterm/addon-fit';
  import '@xterm/xterm/css/xterm.css';
  import Icon from './Icon.svelte';
  import { ApiError, ensureStepUp, getStepUpUntilMs, rpc } from '../lib/api';
  import { buildWsUrl } from '../lib/ws';
  import type { PtyServerControl } from '../lib/types';

  interface Props {
    sessionId: string;
    title: string;
    stepUpActive: boolean;
    stepUpUntilMs?: number | null;
    onClose: () => void;
    onHandbackDone?: () => void;
  }

  let {
    sessionId,
    title,
    stepUpActive,
    stepUpUntilMs = null,
    onClose,
    onHandbackDone,
  }: Props = $props();

  const MAX_CHUNK_BYTES = 32 * 1024;
  const encoder = new TextEncoder();

  let containerEl = $state<HTMLDivElement | null>(null);
  let connState = $state<'connecting' | 'connected' | 'exited' | 'closed' | 'error'>('connecting');
  let exitCode = $state<number | null>(null);
  let errorMsg = $state<string | null>(null);
  let handbackBusy = $state(false);
  let handbackPrompt = $state('');

  let term: Terminal | null = null;
  let fitAddon: FitAddon | null = null;
  let resizeObserver: ResizeObserver | null = null;
  let ws: WebSocket | null = null;
  let destroyed = false;

  function sendBinaryBytes(bytes: Uint8Array) {
    if (!ws || ws.readyState !== WebSocket.OPEN) return;
    for (let offset = 0; offset < bytes.length; offset += MAX_CHUNK_BYTES) {
      const slice = bytes.subarray(offset, Math.min(bytes.length, offset + MAX_CHUNK_BYTES));
      ws.send(slice);
    }
  }

  function sendResize(cols: number, rows: number) {
    if (!ws || ws.readyState !== WebSocket.OPEN) return;
    ws.send(JSON.stringify({ op: 'resize', cols, rows }));
  }

  function closeSocket() {
    if (ws) {
      const s = ws;
      ws = null;
      s.onopen = null;
      s.onmessage = null;
      s.onerror = null;
      s.onclose = null;
      try {
        s.close(1000, 'terminal modal closed');
      } catch {
        // Ignore close errors.
      }
    }
  }

  async function connectPty(forceFreshStepUp = false) {
    closeSocket();
    errorMsg = null;
    exitCode = null;
    connState = 'connecting';

    const effectiveUntilMs = stepUpUntilMs ?? getStepUpUntilMs();
    const hasFreshStepUp =
      !forceFreshStepUp &&
      stepUpActive &&
      (effectiveUntilMs !== null ? Date.now() < effectiveUntilMs : false);
    const verified = await ensureStepUp(hasFreshStepUp);
    if (destroyed) return;
    if (!verified) {
      connState = 'error';
      errorMsg = 'Fresh Passkey step-up verification is required to attach to the coding PTY.';
      return;
    }

    if (fitAddon) {
      try {
        fitAddon.fit();
      } catch {
        // Ignore early layout fit error.
      }
    }
    const cols = term?.cols ?? 80;
    const rows = term?.rows ?? 24;
    const path = `/api/v1/coding/${encodeURIComponent(sessionId)}/pty?cols=${cols}&rows=${rows}`;
    const url = buildWsUrl(path);

    try {
      const sock = new WebSocket(url);
      sock.binaryType = 'arraybuffer';
      ws = sock;

      sock.onopen = () => {
        if (ws !== sock || destroyed) return;
        connState = 'connected';
        if (term) {
          term.focus();
          sendResize(term.cols, term.rows);
        }
      };

      sock.onmessage = (ev) => {
        if (ws !== sock || destroyed) return;
        if (ev.data instanceof ArrayBuffer) {
          term?.write(new Uint8Array(ev.data));
          return;
        }
        if (typeof ev.data === 'string') {
          try {
            const ctrl = JSON.parse(ev.data) as PtyServerControl;
            if (ctrl.op === 'exit') {
              exitCode = ctrl.code;
              connState = 'exited';
              term?.writeln(`\r\n\x1b[90m[PTY exited with code ${ctrl.code}]\x1b[0m`);
            } else if (ctrl.op === 'error') {
              errorMsg = ctrl.message;
              connState = 'error';
              term?.writeln(`\r\n\x1b[31m[PTY error: ${ctrl.message}]\x1b[0m`);
            }
          } catch {
            // Ignore malformed control message.
          }
        }
      };

      sock.onerror = () => {
        if (ws !== sock || destroyed) return;
        if (connState === 'connecting') {
          errorMsg = 'Failed to open PTY WebSocket (verify session is attachable and step-up is active).';
          connState = 'error';
        }
      };

      sock.onclose = (ev) => {
        if (ws !== sock || destroyed) return;
        ws = null;
        if (connState === 'connected' || connState === 'connecting') {
          if (ev.code === 4401) {
            errorMsg = 'Connection closed: session expired or logged out.';
            connState = 'error';
          } else if (ev.code === 4403) {
            errorMsg = 'Connection closed: device revoked.';
            connState = 'error';
          } else if (connState === 'connecting') {
            errorMsg = ev.reason || `PTY connection closed (${ev.code}).`;
            connState = 'error';
          } else {
            connState = 'closed';
          }
        }
      };
    } catch (err) {
      connState = 'error';
      errorMsg = err instanceof Error ? err.message : 'Unable to connect PTY WebSocket.';
    }
  }

  async function handleHandback() {
    handbackBusy = true;
    errorMsg = null;
    try {
      closeSocket();
      await rpc({
        type: 'coding_handback',
        id: sessionId,
        ...(handbackPrompt.trim() ? { prompt: handbackPrompt.trim() } : {}),
      });
      onHandbackDone?.();
      onClose();
    } catch (err) {
      errorMsg =
        err instanceof ApiError || err instanceof Error ? err.message : 'Handback failed.';
    } finally {
      handbackBusy = false;
    }
  }

  onMount(() => {
    // Full 16-color Flexoki Dark ANSI palette (all colors >= 5.74:1 on #0d0c0b)
    const t = new Terminal({
      cursorBlink: true,
      fontFamily: "'JetBrains Mono', ui-monospace, SFMono-Regular, Menlo, Monaco, Consolas, monospace",
      fontSize: 13,
      lineHeight: 1.28,
      scrollback: 5000,
      theme: {
        background: '#0d0c0b',
        foreground: '#f0eee6',
        cursor: '#a5ba52',
        cursorAccent: '#0d0c0b',
        selectionBackground: '#383531',
        selectionForeground: '#f0eee6',
        black: '#191816',
        red: '#e66b60',
        green: '#a5ba52',
        yellow: '#e0b32b',
        blue: '#6da8e0',
        magenta: '#dc77ac',
        cyan: '#4cc4b8',
        white: '#d5d2c7',
        brightBlack: '#8e8b82',
        brightRed: '#f59087',
        brightGreen: '#c4d973',
        brightYellow: '#f2cc59',
        brightBlue: '#8dc4f5',
        brightMagenta: '#eb9ac4',
        brightCyan: '#6ed8ce',
        brightWhite: '#f5f3ec',
      },
    });
    const fit = new FitAddon();
    t.loadAddon(fit);
    term = t;
    fitAddon = fit;

    if (containerEl) {
      t.open(containerEl);
      fit.fit();
      resizeObserver = new ResizeObserver(() => {
        try {
          fit.fit();
        } catch {
          // Ignore transient resize errors.
        }
      });
      resizeObserver.observe(containerEl);
    }

    t.onData((data) => {
      sendBinaryBytes(encoder.encode(data));
    });

    t.onBinary((data) => {
      const bytes = new Uint8Array(data.length);
      for (let i = 0; i < data.length; i += 1) {
        bytes[i] = data.charCodeAt(i) & 0xff;
      }
      sendBinaryBytes(bytes);
    });

    t.onResize(({ cols, rows }) => {
      sendResize(cols, rows);
    });

    void connectPty(false);
  });

  onDestroy(() => {
    destroyed = true;
    closeSocket();
    resizeObserver?.disconnect();
    resizeObserver = null;
    term?.dispose();
    term = null;
    fitAddon = null;
  });
</script>

<div class="modal-backdrop" role="presentation">
  <div
    class="modal modal-wide term-modal stack"
    role="dialog"
    aria-modal="true"
    aria-labelledby="term-modal-title"
  >
    <div class="modal-header term-header">
      <div class="term-title-group">
        <span class="term-icon" aria-hidden="true">
          <Icon name="terminal" size={16} />
        </span>
        <div class="term-title-text">
          <div class="row">
            <h2 id="term-modal-title">Terminal Takeover</h2>
            <span class="chip mono tabular">{sessionId}</span>
            {#if connState === 'connected'}
              <span class="badge badge-ok"><span class="dot dot-pulse"></span>Attached</span>
            {:else if connState === 'connecting'}
              <span class="badge badge-warn"><span class="dot"></span>Connecting…</span>
            {:else if connState === 'exited'}
              <span class="badge badge-info">Exited ({exitCode ?? '?'})</span>
            {:else if connState === 'error'}
              <span class="badge badge-err">Error</span>
            {:else}
              <span class="badge badge-muted">Disconnected</span>
            {/if}
          </div>
          <div class="xs muted term-subtitle">{title}</div>
        </div>
      </div>

      <div class="row">
        <button
          type="button"
          class="btn btn-sm"
          disabled={connState === 'connecting'}
          onclick={() => connectPty(false)}
        >
          <Icon name="refresh" size={14} />
          <span>Reconnect</span>
        </button>
        <button
          type="button"
          class="btn btn-ghost btn-icon"
          aria-label="Close terminal"
          onclick={onClose}
        >
          <Icon name="x" size={16} />
        </button>
      </div>
    </div>

    {#if errorMsg}
      <div class="alert alert-err">
        <span class="alert-body">
          <Icon name="alert" size={15} />
          <span>{errorMsg}</span>
        </span>
        <button
          type="button"
          class="btn btn-sm"
          onclick={() => connectPty(true)}
        >
          Verify &amp; Retry
        </button>
      </div>
    {/if}

    <div class="xterm-stage" bind:this={containerEl}></div>

    <div class="handback-bar">
      <input
        class="input handback-input"
        type="text"
        placeholder="Optional handback instruction for the assistant…"
        bind:value={handbackPrompt}
        disabled={handbackBusy}
      />
      <button
        type="button"
        class="btn btn-primary"
        disabled={handbackBusy}
        onclick={handleHandback}
      >
        <Icon name="send" size={14} />
        <span>{handbackBusy ? 'Handing back…' : 'Handback to Assistant'}</span>
      </button>
    </div>
  </div>
</div>

<style>
  .term-modal {
    max-width: 1080px;
    padding: 1.1rem 1.2rem;
  }

  .term-header {
    align-items: flex-start;
  }

  .term-title-group {
    display: flex;
    align-items: flex-start;
    gap: 0.7rem;
    min-width: 0;
  }

  .term-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 32px;
    height: 32px;
    border-radius: 8px;
    background: var(--bg-elevated);
    border: 1px solid var(--border-strong);
    color: var(--accent-text);
    flex-shrink: 0;
  }

  .term-title-text {
    display: flex;
    flex-direction: column;
    gap: 0.2rem;
    min-width: 0;
  }

  .term-subtitle {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .xterm-stage {
    width: 100%;
    height: min(62dvh, 560px);
    min-height: 280px;
    background: #0d0c0b;
    border: 1px solid var(--border-strong);
    border-radius: var(--radius-md);
    padding: 8px;
    overflow: hidden;
  }

  .handback-bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.6rem;
    padding-top: 0.25rem;
  }

  .handback-input {
    flex: 1 1 240px;
  }
</style>
