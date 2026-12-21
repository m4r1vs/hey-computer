<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import Icon from '../components/Icon.svelte';
  import { ApiError, rpc } from '../lib/api';
  import { formatRelativeTime, formatTimestamp, truncateText } from '../lib/format';
  import type { FailureDeliver, ScheduleRecord, TurnRecord } from '../lib/types';
  import { dashboardWs } from '../lib/ws';

  let schedules = $state<ScheduleRecord[]>([]);
  let loading = $state(true);
  let error = $state<string | null>(null);
  let notice = $state<string | null>(null);
  let busyId = $state<number | null>(null);

  // Add schedule form
  let showAddForm = $state(false);
  let newName = $state('');
  let newSpec = $state('every 1h');
  let newPrompt = $state('');
  let newProfile = $state('');
  let newScript = $state('');
  let newNoAgent = $state(false);
  let newSuppress = $state('');
  let newFailureDeliver = $state<FailureDeliver>('notify');
  let adding = $state(false);

  // Schedule detail modal
  let detailModal = $state<{ schedule: ScheduleRecord; recentTurns: TurnRecord[] } | null>(null);

  let unsubWs: (() => void) | null = null;

  async function loadSchedules() {
    error = null;
    try {
      const res = await rpc<{ type: 'schedule_list'; schedules: ScheduleRecord[] }>({
        type: 'schedule_list',
        include_disabled: true,
      });
      schedules = res.schedules;
    } catch (err) {
      error =
        err instanceof ApiError || err instanceof Error
          ? err.message
          : 'Failed to load schedules.';
    } finally {
      loading = false;
    }
  }

  async function toggleEnabled(sched: ScheduleRecord) {
    busyId = sched.id;
    error = null;
    try {
      await rpc({
        type: 'schedule_set_enabled',
        target: String(sched.id),
        enabled: !sched.enabled,
      });
      notice = `${sched.name} ${sched.enabled ? 'disabled' : 'enabled'}.`;
      await loadSchedules();
    } catch (err) {
      error = err instanceof Error ? err.message : 'Failed to toggle schedule.';
    } finally {
      busyId = null;
    }
  }

  async function runNow(sched: ScheduleRecord) {
    busyId = sched.id;
    error = null;
    try {
      const res = await rpc<{ type: 'ok'; message: string }>({
        type: 'schedule_run',
        target: String(sched.id),
      });
      notice = res.message || `Triggered "${sched.name}".`;
      await loadSchedules();
    } catch (err) {
      error = err instanceof Error ? err.message : 'Failed to trigger schedule.';
    } finally {
      busyId = null;
    }
  }

  async function inspectSchedule(sched: ScheduleRecord) {
    busyId = sched.id;
    error = null;
    try {
      const res = await rpc<{
        type: 'schedule_detail';
        schedule: ScheduleRecord | null;
        recent_turns?: TurnRecord[];
      }>({
        type: 'schedule_get',
        target: String(sched.id),
        recent_turns_limit: 10,
      });
      if (res.schedule) {
        detailModal = {
          schedule: res.schedule,
          recentTurns: res.recent_turns ?? [],
        };
      }
    } catch (err) {
      error = err instanceof Error ? err.message : 'Failed to inspect schedule.';
    } finally {
      busyId = null;
    }
  }

  async function removeSchedule(sched: ScheduleRecord) {
    if (!window.confirm(`Delete schedule "${sched.name}"?`)) return;
    busyId = sched.id;
    error = null;
    try {
      await rpc({ type: 'schedule_remove', target: String(sched.id) });
      notice = `Deleted schedule "${sched.name}".`;
      await loadSchedules();
    } catch (err) {
      error = err instanceof Error ? err.message : 'Failed to remove schedule.';
    } finally {
      busyId = null;
    }
  }

  async function handleAdd(event: SubmitEvent) {
    event.preventDefault();
    if (!newName.trim() || !newSpec.trim()) return;
    adding = true;
    error = null;
    notice = null;
    try {
      await rpc({
        type: 'schedule_add',
        name: newName.trim(),
        schedule_spec: newSpec.trim(),
        prompt: newPrompt.trim(),
        profile: newProfile.trim(),
        script: newScript.trim(),
        no_agent: newNoAgent,
        ...(newSuppress.trim() ? { suppress_token: newSuppress.trim() } : {}),
        failure_deliver: newFailureDeliver,
      });
      newName = '';
      newPrompt = '';
      newScript = '';
      newSuppress = '';
      newNoAgent = false;
      showAddForm = false;
      notice = 'Schedule created.';
      await loadSchedules();
    } catch (err) {
      error = err instanceof Error ? err.message : 'Failed to create schedule.';
    } finally {
      adding = false;
    }
  }

  onMount(() => {
    void loadSchedules();
    unsubWs = dashboardWs.onDashboardEvent((ev) => {
      if (ev === 'schedules_changed') {
        void loadSchedules();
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
      <h1 class="page-title">Schedules</h1>
      <p class="page-subtitle">
        Manage recurring assistant jobs, run checks on demand, and inspect recent execution output.
      </p>
    </div>
    <div class="row">
      <button
        type="button"
        class="btn btn-primary btn-sm"
        onclick={() => (showAddForm = !showAddForm)}
      >
        <Icon name={showAddForm ? 'x' : 'plus'} size={14} />
        <span>{showAddForm ? 'Close Form' : 'Add Schedule'}</span>
      </button>
      <button type="button" class="btn btn-sm" onclick={loadSchedules}>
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

  {#if showAddForm}
    <form class="card stack" onsubmit={handleAdd}>
      <span class="section-kicker">New Scheduled Job</span>
      <div class="sched-grid">
        <div class="field">
          <label for="sched-name">Name</label>
          <input
            id="sched-name"
            class="input"
            type="text"
            placeholder="morning-brief"
            bind:value={newName}
            required
          />
        </div>
        <div class="field">
          <label for="sched-spec">Schedule Spec</label>
          <input
            id="sched-spec"
            class="input mono"
            type="text"
            placeholder="daily 08:30 or every 30m"
            bind:value={newSpec}
            required
          />
        </div>
        <div class="field">
          <label for="sched-profile">Profile (optional)</label>
          <input
            id="sched-profile"
            class="input"
            type="text"
            placeholder="fast"
            bind:value={newProfile}
          />
        </div>
        <div class="field">
          <label for="sched-failure">Failure Delivery</label>
          <select id="sched-failure" class="select" bind:value={newFailureDeliver}>
            <option value="notify">notify</option>
            <option value="log">log</option>
            <option value="silent">silent</option>
          </select>
        </div>
      </div>

      <div class="field">
        <label for="sched-prompt">Prompt</label>
        <textarea
          id="sched-prompt"
          class="textarea"
          rows="3"
          placeholder="Instructions for the automated agent…"
          bind:value={newPrompt}
        ></textarea>
      </div>

      <div class="sched-grid">
        <div class="field">
          <label for="sched-script">Collector Script (optional)</label>
          <input
            id="sched-script"
            class="input mono"
            type="text"
            placeholder="/path/to/collector.sh"
            bind:value={newScript}
          />
        </div>
        <div class="field">
          <label for="sched-suppress">Suppress Token (optional)</label>
          <input
            id="sched-suppress"
            class="input mono"
            type="text"
            placeholder="HEARTBEAT_OK"
            bind:value={newSuppress}
          />
        </div>
      </div>

      <label class="checkbox-row small secondary">
        <input type="checkbox" bind:checked={newNoAgent} />
        <span>Run collector script only (<code>no_agent</code>)</span>
      </label>

      <div class="modal-footer" style="padding-top: 0.65rem">
        <button type="button" class="btn btn-sm" onclick={() => (showAddForm = false)}>
          Cancel
        </button>
        <button type="submit" class="btn btn-primary btn-sm" disabled={adding}>
          <Icon name="plus" size={14} />
          <span>{adding ? 'Creating…' : 'Create Schedule'}</span>
        </button>
      </div>
    </form>
  {/if}

  {#if loading}
    <div class="empty-card">
      <span class="spinner" aria-hidden="true"></span>
      <p class="empty-card-title">Loading schedules…</p>
    </div>
  {:else if schedules.length === 0}
    <div class="empty-card">
      <span class="empty-card-icon"><Icon name="schedules" size={18} /></span>
      <p class="empty-card-title">No schedules configured</p>
      <p class="empty-card-desc">
        Create a recurring job to run morning briefings, collectors, or periodic checks automatically.
      </p>
    </div>
  {:else}
    <div class="stack">
      {#each schedules as sched (sched.id)}
        <article
          class="card sched-card {!sched.enabled ? 'is-disabled' : ''} {sched.consecutive_failures > 0 ? 'has-error' : ''}"
        >
          <div class="row-between">
            <div class="row" style="gap: 0.5rem">
              <strong class="sched-name">{sched.name}</strong>
              <span class="chip mono">{sched.schedule_spec}</span>
              <span class="badge {sched.enabled ? 'badge-ok' : 'badge-muted'}">
                <span class="dot"></span>
                {sched.enabled ? 'Enabled' : 'Paused'}
              </span>
              {#if sched.managed}
                <span class="chip">Config-Managed</span>
              {/if}
              {#if sched.consecutive_failures > 0}
                <span class="badge badge-err tabular">
                  {sched.consecutive_failures} failure(s)
                </span>
              {/if}
            </div>
            <span class="xs muted mono tabular">#{sched.id}</span>
          </div>

          {#if sched.prompt}
            <p class="small secondary" style="margin: 0">{truncateText(sched.prompt, 190)}</p>
          {/if}

          <div class="sched-metrics xs tabular">
            <span><span class="muted">Runs</span> <strong class="mono">{sched.run_count}</strong></span>
            <span><span class="muted">Next</span> <strong class="mono">{formatRelativeTime(sched.next_run_at)}</strong></span>
            <span>
              <span class="muted">Last</span>
              <strong class="mono">{formatRelativeTime(sched.last_run_at)}</strong>
              {#if sched.last_status}
                <span class="muted">({sched.last_status})</span>
              {/if}
            </span>
            {#if sched.profile}
              <span><span class="muted">Profile</span> <strong class="mono">{sched.profile}</strong></span>
            {/if}
          </div>

          {#if sched.last_error}
            <div class="alert alert-err xs">
              <span class="alert-body">
                <Icon name="alert" size={14} />
                <span>{sched.last_error}</span>
              </span>
            </div>
          {/if}

          <div class="sched-actions">
            <div class="row">
              <button
                type="button"
                class="btn btn-primary btn-sm"
                disabled={busyId === sched.id}
                onclick={() => runNow(sched)}
              >
                <Icon name="play" size={13} />
                <span>Run Now</span>
              </button>
              <button
                type="button"
                class="btn btn-sm"
                disabled={busyId === sched.id}
                onclick={() => toggleEnabled(sched)}
              >
                <Icon name={sched.enabled ? 'pause' : 'play'} size={13} />
                <span>{sched.enabled ? 'Pause' : 'Enable'}</span>
              </button>
              <button
                type="button"
                class="btn btn-sm"
                disabled={busyId === sched.id}
                onclick={() => inspectSchedule(sched)}
              >
                Details
              </button>
            </div>

            {#if !sched.managed}
              <button
                type="button"
                class="btn btn-danger btn-sm"
                disabled={busyId === sched.id}
                onclick={() => removeSchedule(sched)}
              >
                <Icon name="trash" size={13} />
                <span>Remove</span>
              </button>
            {/if}
          </div>
        </article>
      {/each}
    </div>
  {/if}
</div>

{#if detailModal}
  <div
    class="modal-backdrop"
    role="presentation"
    onclick={(e) => {
      if (e.target === e.currentTarget) detailModal = null;
    }}
  >
    <div
      class="modal modal-wide stack"
      role="dialog"
      aria-modal="true"
      aria-labelledby="sched-detail-title"
    >
      <div class="modal-header">
        <div class="row">
          <h2 id="sched-detail-title">{detailModal.schedule.name}</h2>
          <span class="chip mono">{detailModal.schedule.schedule_spec}</span>
        </div>
        <button
          type="button"
          class="btn btn-ghost btn-icon"
          aria-label="Close"
          onclick={() => (detailModal = null)}
        >
          <Icon name="x" size={16} />
        </button>
      </div>

      <div class="row xs secondary tabular">
        <span>Failure policy: <strong class="mono">{detailModal.schedule.failure_deliver}</strong></span>
        <span>·</span>
        <span>Total runs: <strong class="mono">{detailModal.schedule.run_count}</strong></span>
      </div>

      {#if detailModal.schedule.prompt}
        <div class="field">
          <span class="field-label">Prompt</span>
          <pre class="code-box">{detailModal.schedule.prompt}</pre>
        </div>
      {/if}

      <div class="stack">
        <span class="section-kicker">Recent Runs ({detailModal.recentTurns.length})</span>
        {#if detailModal.recentTurns.length === 0}
          <div class="small muted">No runs recorded yet.</div>
        {:else}
          {#each detailModal.recentTurns as turn (turn.id)}
            <div class="run-card stack-sm">
              <div class="row-between xs">
                <span class="mono secondary tabular">Turn #{turn.id} · {turn.status}</span>
                <span class="muted tabular">{formatTimestamp(turn.created_at_ms)}</span>
              </div>
              <pre class="small run-output">{turn.answer || turn.error_message || '(no output)'}</pre>
            </div>
          {/each}
        {/if}
      </div>
    </div>
  </div>
{/if}

<style>
  .sched-grid {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(205px, 1fr));
    gap: 0.8rem;
  }

  .checkbox-row {
    display: inline-flex;
    align-items: center;
    gap: 0.5rem;
    cursor: pointer;
  }

  .sched-card {
    display: flex;
    flex-direction: column;
    gap: 0.72rem;
    border-left: 3px solid var(--border);
  }

  .sched-card.has-error {
    border-left-color: var(--err);
  }

  .sched-card.is-disabled {
    border-left-color: var(--border-subtle);
  }

  .sched-name {
    font-size: 0.96rem;
    font-weight: 650;
    color: var(--text-primary);
  }

  .sched-metrics {
    display: flex;
    flex-wrap: wrap;
    gap: 0.55rem 1.25rem;
    padding: 0.45rem 0.7rem;
    border-radius: var(--radius-xs);
    background: var(--bg-input);
    border: 1px solid var(--border-subtle);
    color: var(--text-secondary);
  }

  .sched-metrics strong {
    color: var(--text-primary);
    font-weight: 600;
  }

  .sched-actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 0.5rem;
    padding-top: 0.65rem;
    border-top: 1px solid var(--border-subtle);
  }

  .run-card {
    padding: 0.75rem 0.9rem;
    border-radius: var(--radius-sm);
    background: var(--bg-elevated);
    border: 1px solid var(--border);
  }

  .run-output {
    font-family: var(--font-sans);
    line-height: 1.55;
    color: var(--text-primary);
  }
</style>
