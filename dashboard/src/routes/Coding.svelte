<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import Icon from '../components/Icon.svelte';
  import TerminalModal from '../components/TerminalModal.svelte';
  import { ApiError, rpc } from '../lib/api';
  import { formatRelativeTime } from '../lib/format';
  import type { DiscoveredCodingSession, HostSummary } from '../lib/types';
  import { dashboardWs } from '../lib/ws';

  interface Props {
    stepUpActive: boolean;
    stepUpUntilMs?: number | null;
  }

  let { stepUpActive, stepUpUntilMs = null }: Props = $props();

  let sessions = $state<DiscoveredCodingSession[]>([]);
  let warnings = $state<string[]>([]);
  let hosts = $state<HostSummary[]>([]);
  let loading = $state(true);
  let error = $state<string | null>(null);
  let notice = $state<string | null>(null);

  // Start form
  let showStartForm = $state(false);
  let startTarget = $state('auto');
  let startCli = $state('claude');
  let startRepo = $state('');
  let startCwd = $state('');
  let startTitle = $state('');
  let startPrompt = $state('');
  let startBusy = $state(false);

  // Output viewer modal
  let outputModal = $state<{
    id: string;
    title: string;
    text: string;
    lastOutputPath?: string;
    truncated?: boolean;
  } | null>(null);
  let outputLoadingId = $state<string | null>(null);

  // Follow-up input per managed session
  let sendSessionId = $state<string | null>(null);
  let sendPrompt = $state('');
  let actionBusyId = $state<string | null>(null);

  // Interactive PTY modal
  let terminalSession = $state<{ id: string; title: string } | null>(null);

  let unsubWs: (() => void) | null = null;

  let codingHosts = $derived(hosts.filter((h) => h.online && h.capabilities.coding));
  let runningCount = $derived(
    sessions.filter((s) => s.status === 'running' || s.status === 'handed_off').length
  );

  async function loadData() {
    error = null;
    try {
      const [codingRes, hostRes] = await Promise.all([
        rpc<{
          type: 'coding_list';
          sessions: DiscoveredCodingSession[];
          warnings?: string[];
        }>({
          type: 'coding_list',
          include_terminal: true,
          limit: 50,
        }),
        rpc<{ type: 'host_list'; hosts: HostSummary[] }>({ type: 'host_list' }).catch(() => ({
          type: 'host_list' as const,
          hosts: [],
        })),
      ]);
      sessions = codingRes.sessions;
      warnings = codingRes.warnings ?? [];
      hosts = hostRes.hosts;
    } catch (err) {
      error =
        err instanceof ApiError || err instanceof Error
          ? err.message
          : 'Failed to load coding sessions.';
    } finally {
      loading = false;
    }
  }

  async function handleStart(event: SubmitEvent) {
    event.preventDefault();
    if (!startPrompt.trim()) return;
    startBusy = true;
    error = null;
    notice = null;
    try {
      await rpc({
        type: 'coding_start',
        cli: startCli,
        target: startTarget,
        prompt: startPrompt.trim(),
        ...(startRepo.trim() ? { repo: startRepo.trim() } : {}),
        ...(startCwd.trim() ? { cwd: startCwd.trim() } : {}),
        ...(startTitle.trim() ? { title: startTitle.trim() } : {}),
      });
      startPrompt = '';
      startTitle = '';
      showStartForm = false;
      notice = 'Coding session started.';
      await loadData();
    } catch (err) {
      error =
        err instanceof ApiError || err instanceof Error
          ? err.message
          : 'Failed to start coding session.';
    } finally {
      startBusy = false;
    }
  }

  async function viewOutput(session: DiscoveredCodingSession) {
    const id = session.managed?.id ?? session.session_id;
    outputLoadingId = id;
    error = null;
    try {
      const res = await rpc<{
        type: 'coding_output';
        text: string;
        last_output_path?: string;
        truncated?: boolean;
      }>({
        type: 'coding_output',
        id,
        tail: 200,
      });
      outputModal = {
        id,
        title: session.title || id,
        text: res.text,
        lastOutputPath: res.last_output_path,
        truncated: res.truncated,
      };
    } catch (err) {
      error =
        err instanceof ApiError || err instanceof Error
          ? err.message
          : 'Failed to fetch coding output.';
    } finally {
      outputLoadingId = null;
    }
  }

  async function sendFollowup(id: string) {
    if (!sendPrompt.trim()) return;
    actionBusyId = id;
    error = null;
    try {
      await rpc({ type: 'coding_send', id, prompt: sendPrompt.trim() });
      sendPrompt = '';
      sendSessionId = null;
      notice = `Sent follow-up to ${id}.`;
      await loadData();
    } catch (err) {
      error = err instanceof Error ? err.message : 'Failed to send follow-up.';
    } finally {
      actionBusyId = null;
    }
  }

  async function handleHandback(id: string) {
    actionBusyId = id;
    error = null;
    try {
      await rpc({ type: 'coding_handback', id });
      notice = `Handed ${id} back to orchestrator.`;
      await loadData();
    } catch (err) {
      error = err instanceof Error ? err.message : 'Handback failed.';
    } finally {
      actionBusyId = null;
    }
  }

  async function handleStop(id: string) {
    if (!window.confirm(`Stop coding session ${id}?`)) return;
    actionBusyId = id;
    error = null;
    try {
      await rpc({ type: 'coding_stop', id });
      notice = `Stopped coding session ${id}.`;
      await loadData();
    } catch (err) {
      error = err instanceof Error ? err.message : 'Failed to stop session.';
    } finally {
      actionBusyId = null;
    }
  }

  function targetLabel(s: DiscoveredCodingSession): string {
    if (s.target_host === 'sandbox' || s.sandbox_id) return 'sandbox';
    if (s.target_host_name) return `local:${s.target_host_name}`;
    if (s.target_host) return s.target_host;
    return 'local';
  }

  function statusBadgeClass(status: string): string {
    switch (status) {
      case 'running':
        return 'badge-info';
      case 'idle':
        return 'badge-ok';
      case 'handed_off':
        return 'badge-warn';
      case 'needs_attention':
        return 'badge-auth';
      case 'failed':
        return 'badge-err';
      default:
        return 'badge-muted';
    }
  }

  onMount(() => {
    void loadData();
    unsubWs = dashboardWs.onDashboardEvent((ev) => {
      if (ev === 'coding_changed' || ev === 'devices_changed') {
        void loadData();
      }
    });
  });

  onDestroy(() => {
    unsubWs?.();
  });
</script>

<div class="stack-lg">
  <div class="page-header" style="margin-bottom: 0">
    <div>
      <h1 class="page-title">Coding Sessions</h1>
      <p class="page-subtitle">
        Orchestrated local host-node and server sandbox sessions with live PTY takeover.
      </p>
    </div>
    <div class="row">
      <button
        type="button"
        class="btn btn-primary btn-sm"
        onclick={() => (showStartForm = !showStartForm)}
      >
        <Icon name={showStartForm ? 'x' : 'plus'} size={14} />
        <span>{showStartForm ? 'Close Form' : 'Start Session'}</span>
      </button>
      <button type="button" class="btn btn-sm" onclick={loadData}>
        <Icon name="refresh" size={14} />
        <span>Refresh</span>
      </button>
    </div>
  </div>

  {#if notice}
    <div class="alert alert-ok">
      <span class="alert-body">
        <Icon name="check" size={15} />
        <span>{notice}</span>
      </span>
      <button type="button" class="btn btn-ghost btn-sm" onclick={() => (notice = null)}>
        Dismiss
      </button>
    </div>
  {/if}

  {#if error}
    <div class="alert alert-err">
      <span class="alert-body">
        <Icon name="alert" size={15} />
        <span>{error}</span>
      </span>
      <button type="button" class="btn btn-ghost btn-sm" onclick={() => (error = null)}>
        Dismiss
      </button>
    </div>
  {/if}

  {#each warnings as warn, idx (idx)}
    <div class="alert alert-warn">
      <span class="alert-body">
        <Icon name="alert" size={15} />
        <span>{warn}</span>
      </span>
    </div>
  {/each}

  {#if showStartForm}
    <form class="card stack" onsubmit={handleStart}>
      <div class="row-between">
        <span class="section-kicker">Launch Orchestrated Coding Session</span>
        <span class="xs muted tabular">{codingHosts.length} online host(s)</span>
      </div>

      <div class="form-grid">
        <div class="field">
          <label for="coding-target">Target</label>
          <select id="coding-target" class="select" bind:value={startTarget}>
            <option value="auto">auto</option>
            <option value="sandbox">sandbox</option>
            <option value="local">local</option>
            {#each codingHosts as host (host.device_id)}
              <option value="local:{host.name}">
                local:{host.name} ({host.location_tag || host.platform})
              </option>
            {/each}
          </select>
        </div>

        <div class="field">
          <label for="coding-cli">CLI</label>
          <select id="coding-cli" class="select" bind:value={startCli}>
            <option value="claude">claude</option>
            <option value="agy">agy</option>
          </select>
        </div>

        <div class="field">
          <label for="coding-repo">Repo Slug (optional)</label>
          <input
            id="coding-repo"
            class="input mono"
            type="text"
            placeholder="e.g. my-project"
            bind:value={startRepo}
          />
        </div>

        <div class="field">
          <label for="coding-cwd">Working Directory (optional)</label>
          <input
            id="coding-cwd"
            class="input mono"
            type="text"
            placeholder="/path/to/repo"
            bind:value={startCwd}
          />
        </div>
      </div>

      <div class="field">
        <label for="coding-title">Title (optional)</label>
        <input
          id="coding-title"
          class="input"
          type="text"
          placeholder="Short description"
          bind:value={startTitle}
        />
      </div>

      <div class="field">
        <label for="coding-prompt">Prompt</label>
        <textarea
          id="coding-prompt"
          class="textarea"
          rows="3"
          placeholder="Describe the coding task…"
          bind:value={startPrompt}
          required
        ></textarea>
      </div>

      <div class="modal-footer" style="padding-top: 0.65rem">
        <button type="button" class="btn btn-sm" onclick={() => (showStartForm = false)}>
          Cancel
        </button>
        <button
          type="submit"
          class="btn btn-primary btn-sm"
          disabled={startBusy || !startPrompt.trim()}
        >
          <Icon name="play" size={13} />
          <span>{startBusy ? 'Starting…' : 'Launch Session'}</span>
        </button>
      </div>
    </form>
  {/if}

  {#if loading}
    <div class="empty-card">
      <span class="spinner" aria-hidden="true"></span>
      <p class="empty-card-title">Discovering coding sessions…</p>
    </div>
  {:else if sessions.length === 0}
    <div class="empty-card">
      <span class="empty-card-icon"><Icon name="terminal" size={18} /></span>
      <p class="empty-card-title">No coding sessions found</p>
      <p class="empty-card-desc">
        Launch a local host-node or sandbox session above to stream live output and attach via PTY.
      </p>
    </div>
  {:else}
    <div class="summary-strip">
      <span class="chip mono tabular">{sessions.length} session(s)</span>
      {#if runningCount > 0}
        <span class="badge badge-info tabular">
          <span class="dot dot-pulse"></span>
          {runningCount} active
        </span>
      {/if}
      <span class="chip mono tabular">{codingHosts.length} coding host(s) online</span>
    </div>

    <div class="stack">
      {#each sessions as s (s.managed?.id ?? `${s.target_host}:${s.session_id}`)}
        <article class="card session-card">
          <div class="row-between">
            <div class="row" style="gap: 0.45rem">
              <strong class="session-title">{s.title || s.managed?.id || s.session_id}</strong>
              <span class="badge {statusBadgeClass(s.status)}">
                <span class="dot {s.status === 'running' ? 'dot-pulse' : ''}"></span>
                {s.status.replace('_', ' ')}
              </span>
              <span class="chip mono">{targetLabel(s)}</span>
              <span class="chip mono">{s.cli}</span>
              {#if s.project_slug}
                <span class="chip mono">{s.project_slug}</span>
              {/if}
            </div>
            <span class="xs muted tabular">{formatRelativeTime(s.updated_at_ms)}</span>
          </div>

          <div class="session-path-bar xs mono">
            <span class="session-cwd">
              <Icon name="folder" size={13} />
              <span>{s.cwd}</span>
            </span>
            <span class="muted tabular">{s.managed?.id ?? s.session_id}</span>
          </div>

          {#if s.managed?.last_summary}
            <p class="small secondary" style="margin: 0">{s.managed.last_summary}</p>
          {/if}

          <div class="session-actions">
            <div class="row">
              {#if s.managed}
                <button
                  type="button"
                  class="btn btn-primary btn-sm"
                  onclick={() =>
                    s.managed &&
                    (terminalSession = {
                      id: s.managed.id,
                      title: s.title || s.managed.id,
                    })}
                >
                  <Icon name="terminal" size={14} />
                  <span>Open Terminal (PTY)</span>
                </button>

                <button
                  type="button"
                  class="btn btn-sm"
                  disabled={outputLoadingId === s.managed.id}
                  onclick={() => viewOutput(s)}
                >
                  {outputLoadingId === s.managed.id ? 'Loading…' : 'Output'}
                </button>

                <button
                  type="button"
                  class="btn btn-sm"
                  onclick={() =>
                    s.managed &&
                    (sendSessionId = sendSessionId === s.managed.id ? null : s.managed.id)}
                >
                  Follow-up
                </button>

                {#if s.status === 'handed_off'}
                  <button
                    type="button"
                    class="btn btn-sm"
                    disabled={actionBusyId === s.managed.id}
                    onclick={() => s.managed && handleHandback(s.managed.id)}
                  >
                    Handback
                  </button>
                {/if}
              {:else}
                <button
                  type="button"
                  class="btn btn-sm"
                  disabled={outputLoadingId === s.session_id}
                  onclick={() => viewOutput(s)}
                >
                  Output
                </button>
              {/if}
            </div>

            {#if s.managed && s.status !== 'stopped' && s.status !== 'failed'}
              <button
                type="button"
                class="btn btn-danger btn-sm"
                disabled={actionBusyId === s.managed.id}
                onclick={() => s.managed && handleStop(s.managed.id)}
              >
                <Icon name="stop" size={13} />
                <span>Stop</span>
              </button>
            {/if}
          </div>

          {#if s.managed && sendSessionId === s.managed.id}
            <form
              class="followup-bar"
              onsubmit={(e) => {
                e.preventDefault();
                if (s.managed) void sendFollowup(s.managed.id);
              }}
            >
              <input
                class="input"
                style="flex: 1 1 220px"
                type="text"
                placeholder="Send follow-up prompt to session…"
                bind:value={sendPrompt}
                disabled={actionBusyId === s.managed.id}
              />
              <button
                type="submit"
                class="btn btn-primary btn-sm"
                disabled={actionBusyId === s.managed.id || !sendPrompt.trim()}
              >
                <Icon name="send" size={13} />
                <span>Send</span>
              </button>
            </form>
          {/if}
        </article>
      {/each}
    </div>
  {/if}
</div>

<!-- Output Viewer Modal -->
{#if outputModal}
  <div
    class="modal-backdrop"
    role="presentation"
    onclick={(e) => {
      if (e.target === e.currentTarget) outputModal = null;
    }}
  >
    <div class="modal modal-wide stack" role="dialog" aria-modal="true" aria-labelledby="output-title">
      <div class="modal-header">
        <div class="row">
          <h2 id="output-title">Coding Output — {outputModal.title}</h2>
          {#if outputModal.truncated}
            <span class="badge badge-warn">Truncated</span>
          {/if}
        </div>
        <button
          type="button"
          class="btn btn-ghost btn-icon"
          aria-label="Close"
          onclick={() => (outputModal = null)}
        >
          <Icon name="x" size={16} />
        </button>
      </div>

      {#if outputModal.lastOutputPath}
        <div class="xs muted mono">{outputModal.lastOutputPath}</div>
      {/if}

      <pre class="code-box output-pre">{outputModal.text || '(No output recorded yet.)'}</pre>
    </div>
  </div>
{/if}

<!-- Interactive xterm.js PTY Modal -->
{#if terminalSession}
  <TerminalModal
    sessionId={terminalSession.id}
    title={terminalSession.title}
    {stepUpActive}
    {stepUpUntilMs}
    onClose={() => (terminalSession = null)}
    onHandbackDone={() => {
      notice = 'Handed session back to orchestrator.';
      void loadData();
    }}
  />
{/if}

<style>
  .summary-strip {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.45rem;
  }

  .form-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(220px, 1fr));
    gap: 0.8rem;
  }

  .session-card {
    display: flex;
    flex-direction: column;
    gap: 0.72rem;
  }

  .session-title {
    font-size: 0.96rem;
    font-weight: 650;
    color: var(--text-primary);
  }

  .session-path-bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 0.5rem;
    padding: 0.45rem 0.68rem;
    border-radius: var(--radius-xs);
    background: var(--bg-input);
    border: 1px solid var(--border-subtle);
    color: var(--text-secondary);
  }

  .session-cwd {
    display: inline-flex;
    align-items: center;
    gap: 0.4rem;
    min-width: 0;
    word-break: break-all;
  }

  .session-actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 0.5rem;
    padding-top: 0.65rem;
    border-top: 1px solid var(--border-subtle);
  }

  .followup-bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.5rem;
    padding-top: 0.5rem;
    border-top: 1px solid var(--border-subtle);
  }

  .output-pre {
    max-height: 62dvh;
    overflow-y: auto;
    white-space: pre-wrap;
    word-break: break-word;
  }
</style>
