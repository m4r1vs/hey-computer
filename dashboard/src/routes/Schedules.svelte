<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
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

<div class="stack">
  <div class="page-header">
    <div>
      <h1 class="page-title">Schedules</h1>
      <p class="page-subtitle">Manage recurring assistant jobs, run tests on demand, and inspect history.</p>
    </div>
    <div class="row">
      <button
        type="button"
        class="btn btn-primary btn-sm"
        onclick={() => (showAddForm = !showAddForm)}
      >
        {showAddForm ? 'Hide Form' : '+ Add Schedule'}
      </button>
      <button type="button" class="btn btn-sm" onclick={loadSchedules}>Refresh</button>
    </div>
  </div>

  {#if notice}
    <div class="alert alert-ok">
      <span>{notice}</span>
      <button type="button" class="btn btn-ghost btn-sm" onclick={() => (notice = null)}>
        Dismiss
      </button>
    </div>
  {/if}

  {#if error}
    <div class="alert alert-err">
      <span>{error}</span>
      <button type="button" class="btn btn-ghost btn-sm" onclick={() => (error = null)}>
        Dismiss
      </button>
    </div>
  {/if}

  {#if showAddForm}
    <form class="card stack" onsubmit={handleAdd}>
      <strong class="small">New Scheduled Job</strong>
      <div class="sched-grid">
        <div class="field">
          <label for="sched-name">Name</label>
          <input id="sched-name" class="input" type="text" placeholder="morning-brief" bind:value={newName} required />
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
          <input id="sched-profile" class="input" type="text" placeholder="fast" bind:value={newProfile} />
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
          <input id="sched-script" class="input mono" type="text" placeholder="/path/to/collector.sh" bind:value={newScript} />
        </div>
        <div class="field">
          <label for="sched-suppress">Suppress Token (optional)</label>
          <input id="sched-suppress" class="input mono" type="text" placeholder="HEARTBEAT_OK" bind:value={newSuppress} />
        </div>
      </div>

      <label class="row small" style="cursor: pointer">
        <input type="checkbox" bind:checked={newNoAgent} />
        <span>Run collector script only (<code>no_agent</code>)</span>
      </label>

      <div class="row" style="justify-content: flex-end">
        <button type="button" class="btn btn-sm" onclick={() => (showAddForm = false)}>Cancel</button>
        <button type="submit" class="btn btn-primary btn-sm" disabled={adding}>
          {adding ? 'Creating…' : 'Create Schedule'}
        </button>
      </div>
    </form>
  {/if}

  {#if loading}
    <div class="card muted">Loading schedules…</div>
  {:else if schedules.length === 0}
    <div class="card muted">No schedules configured.</div>
  {:else}
    <div class="stack">
      {#each schedules as sched (sched.id)}
        <article class="card stack">
          <div class="row-between">
            <div class="row">
              <strong>{sched.name}</strong>
              <span class="badge mono badge-muted">{sched.schedule_spec}</span>
              <span class="badge {sched.enabled ? 'badge-ok' : 'badge-muted'}">
                {sched.enabled ? 'Enabled' : 'Disabled'}
              </span>
              {#if sched.managed}
                <span class="badge badge-info">Config-Managed</span>
              {/if}
              {#if sched.consecutive_failures > 0}
                <span class="badge badge-err">{sched.consecutive_failures} failure(s)</span>
              {/if}
            </div>
            <span class="xs dim mono">#{sched.id}</span>
          </div>

          {#if sched.prompt}
            <p class="small muted" style="margin: 0">{truncateText(sched.prompt, 180)}</p>
          {/if}

          <div class="row-between xs dim">
            <span>
              Runs: {sched.run_count} · Next: {formatRelativeTime(sched.next_run_at)} · Last: {formatRelativeTime(sched.last_run_at)}
              {#if sched.last_status}({sched.last_status}){/if}
            </span>
            {#if sched.profile}
              <span class="mono">profile: {sched.profile}</span>
            {/if}
          </div>

          {#if sched.last_error}
            <div class="alert alert-err xs">{sched.last_error}</div>
          {/if}

          <div class="row">
            <button
              type="button"
              class="btn btn-sm"
              disabled={busyId === sched.id}
              onclick={() => toggleEnabled(sched)}
            >
              {sched.enabled ? 'Disable' : 'Enable'}
            </button>
            <button
              type="button"
              class="btn btn-primary btn-sm"
              disabled={busyId === sched.id}
              onclick={() => runNow(sched)}
            >
              Run Now
            </button>
            <button
              type="button"
              class="btn btn-sm"
              disabled={busyId === sched.id}
              onclick={() => inspectSchedule(sched)}
            >
              Details
            </button>
            {#if !sched.managed}
              <button
                type="button"
                class="btn btn-danger btn-sm"
                disabled={busyId === sched.id}
                onclick={() => removeSchedule(sched)}
              >
                Remove
              </button>
            {/if}
          </div>
        </article>
      {/each}
    </div>
  {/if}
</div>

{#if detailModal}
  <div class="modal-backdrop" role="presentation">
    <div class="modal modal-wide stack" role="dialog" aria-modal="true" aria-labelledby="sched-detail-title">
      <div class="modal-header">
        <h2 id="sched-detail-title">Schedule: {detailModal.schedule.name}</h2>
        <button type="button" class="btn btn-ghost btn-sm" onclick={() => (detailModal = null)}>
          Close
        </button>
      </div>

      <div class="row xs muted">
        <span class="badge badge-muted mono">{detailModal.schedule.schedule_spec}</span>
        <span>Failure policy: {detailModal.schedule.failure_deliver}</span>
        <span>Runs: {detailModal.schedule.run_count}</span>
      </div>

      {#if detailModal.schedule.prompt}
        <div class="field">
          <span class="xs muted">Prompt</span>
          <pre class="code-box">{detailModal.schedule.prompt}</pre>
        </div>
      {/if}

      <div class="stack">
        <strong class="small">Recent Runs ({detailModal.recentTurns.length})</strong>
        {#if detailModal.recentTurns.length === 0}
          <div class="muted small">No runs recorded yet.</div>
        {:else}
          {#each detailModal.recentTurns as turn (turn.id)}
            <div class="card stack">
              <div class="row-between xs">
                <span class="mono">Turn #{turn.id} · {turn.status}</span>
                <span class="dim">{formatTimestamp(turn.created_at_ms)}</span>
              </div>
              <pre class="small">{turn.answer || turn.error_message || '(no output)'}</pre>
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
    grid-template-columns: repeat(auto-fit, minmax(200px, 1fr));
    gap: 0.75rem;
  }
</style>
