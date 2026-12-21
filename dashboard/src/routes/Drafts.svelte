<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import { ApiError, rpc } from '../lib/api';
  import { formatExpiryCountdown, formatTimestamp } from '../lib/format';
  import type { DraftCheckpoint, DraftStatus } from '../lib/types';
  import { dashboardWs } from '../lib/ws';

  let drafts = $state<DraftCheckpoint[]>([]);
  let showAll = $state(false);
  let loading = $state(true);
  let busyToken = $state<string | null>(null);
  let inspectedDraft = $state<DraftCheckpoint | null>(null);
  let error = $state<string | null>(null);
  let notice = $state<string | null>(null);

  let unsubWs: (() => void) | null = null;

  let visibleDrafts = $derived(
    showAll ? drafts : drafts.filter((d) => d.status === 'pending')
  );

  async function loadDrafts() {
    error = null;
    try {
      const res = await rpc<{ type: 'draft_list'; drafts: DraftCheckpoint[] }>({
        type: 'draft_list',
        include_all: true,
        limit: 50,
      });
      drafts = res.drafts;
    } catch (err) {
      error =
        err instanceof ApiError || err instanceof Error
          ? err.message
          : 'Failed to load drafts.';
    } finally {
      loading = false;
    }
  }

  async function inspectDraft(token: string) {
    error = null;
    try {
      const res = await rpc<{ type: 'draft'; draft: DraftCheckpoint | null }>({
        type: 'draft_get',
        target: token,
      });
      inspectedDraft = res.draft;
    } catch (err) {
      error = err instanceof Error ? err.message : 'Failed to load draft details.';
    }
  }

  async function handleCopy(draft: DraftCheckpoint) {
    busyToken = draft.token;
    error = null;
    notice = null;
    try {
      if (draft.draft_text) {
        await navigator.clipboard.writeText(draft.draft_text).catch(() => {});
      }
      await rpc({
        type: 'draft_resume',
        token: draft.token,
        action: 'copy',
      });
      notice = `Copied and claimed draft #${draft.id}.`;
      await loadDrafts();
    } catch (err) {
      error = err instanceof Error ? err.message : 'Failed to claim draft.';
    } finally {
      busyToken = null;
    }
  }

  async function handleDismiss(draft: DraftCheckpoint) {
    busyToken = draft.token;
    error = null;
    notice = null;
    try {
      await rpc({
        type: 'draft_resume',
        token: draft.token,
        action: 'dismiss',
      });
      notice = `Dismissed draft #${draft.id}.`;
      await loadDrafts();
    } catch (err) {
      error = err instanceof Error ? err.message : 'Failed to dismiss draft.';
    } finally {
      busyToken = null;
    }
  }

  function statusBadgeClass(status: DraftStatus): string {
    switch (status) {
      case 'pending':
        return 'badge-warn';
      case 'consumed':
        return 'badge-ok';
      case 'dismissed':
      case 'expired':
      default:
        return 'badge-muted';
    }
  }

  onMount(() => {
    void loadDrafts();
    unsubWs = dashboardWs.onDashboardEvent((ev) => {
      if (ev === 'drafts_changed') {
        void loadDrafts();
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
      <h1 class="page-title">Drafts</h1>
      <p class="page-subtitle">
        Suggested reply checkpoints from enriched notifications. Copy to clipboard or dismiss.
      </p>
    </div>
    <div class="row">
      <button
        type="button"
        class="btn btn-sm"
        onclick={() => (showAll = !showAll)}
      >
        {showAll ? 'Show Pending Only' : 'Show All History'}
      </button>
      <button type="button" class="btn btn-sm" onclick={loadDrafts}>Refresh</button>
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

  {#if loading}
    <div class="card muted">Loading draft checkpoints…</div>
  {:else if visibleDrafts.length === 0}
    <div class="card muted">
      {showAll ? 'No draft checkpoints found.' : 'No pending drafts right now.'}
    </div>
  {:else}
    <div class="stack">
      {#each visibleDrafts as draft (draft.id)}
        <article class="card stack">
          <div class="row-between">
            <div class="row">
              <strong>{draft.sender || draft.app_name}</strong>
              <span class="badge badge-info">{draft.app_name}</span>
              {#if draft.channel}
                <span class="badge badge-muted">{draft.channel}</span>
              {/if}
              <span class="badge {statusBadgeClass(draft.status)}">{draft.status}</span>
              {#if draft.consumed_action}
                <span class="badge badge-muted">{draft.consumed_action}</span>
              {/if}
            </div>
            <span class="xs dim">
              {formatTimestamp(draft.created_at_ms)}
              {#if draft.status === 'pending' && formatExpiryCountdown(draft.expires_at_ms)}· {formatExpiryCountdown(draft.expires_at_ms)}{/if}
            </span>
          </div>

          {#if draft.context_note}
            <p class="small muted" style="margin: 0">{draft.context_note}</p>
          {/if}

          {#if draft.draft_text}
            <pre class="code-box">{draft.draft_text}</pre>
          {/if}

          <div class="row">
            {#if draft.status === 'pending'}
              <button
                type="button"
                class="btn btn-primary btn-sm"
                disabled={busyToken === draft.token}
                onclick={() => handleCopy(draft)}
              >
                Copy &amp; Claim
              </button>
              <button
                type="button"
                class="btn btn-danger btn-sm"
                disabled={busyToken === draft.token}
                onclick={() => handleDismiss(draft)}
              >
                Dismiss
              </button>
            {/if}
            <button
              type="button"
              class="btn btn-sm"
              onclick={() => inspectDraft(draft.token)}
            >
              Inspect
            </button>
          </div>
        </article>
      {/each}
    </div>
  {/if}
</div>

{#if inspectedDraft}
  <div class="modal-backdrop" role="presentation">
    <div class="modal stack" role="dialog" aria-modal="true" aria-labelledby="draft-detail-title">
      <div class="modal-header">
        <h2 id="draft-detail-title">Draft #{inspectedDraft.id}</h2>
        <button type="button" class="btn btn-ghost btn-sm" onclick={() => (inspectedDraft = null)}>
          Close
        </button>
      </div>
      <div class="stack small">
        <div><strong>Sender:</strong> {inspectedDraft.sender}</div>
        <div><strong>App / Channel:</strong> {inspectedDraft.app_name} / {inspectedDraft.channel}</div>
        {#if inspectedDraft.chat_target}
          <div><strong>Target:</strong> {inspectedDraft.chat_target}</div>
        {/if}
        <div><strong>Status:</strong> {inspectedDraft.status}</div>
        {#if inspectedDraft.context_note}
          <div><strong>Context:</strong> {inspectedDraft.context_note}</div>
        {/if}
        {#if inspectedDraft.draft_text}
          <pre class="code-box">{inspectedDraft.draft_text}</pre>
        {/if}
      </div>
    </div>
  </div>
{/if}
