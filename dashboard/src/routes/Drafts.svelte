<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import Icon from '../components/Icon.svelte';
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

  let pendingCount = $derived(drafts.filter((d) => d.status === 'pending').length);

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

<div class="stack-lg">
  <div class="page-header" style="margin-bottom: 0">
    <div>
      <h1 class="page-title">Drafts</h1>
      <p class="page-subtitle">
        Suggested reply checkpoints from enriched notifications. Copy to clipboard or dismiss.
      </p>
    </div>
    <div class="row">
      <div class="segmented" role="tablist" aria-label="Filter drafts">
        <button
          type="button"
          class="segmented-btn {!showAll ? 'active' : ''}"
          onclick={() => (showAll = false)}
        >
          Pending ({pendingCount})
        </button>
        <button
          type="button"
          class="segmented-btn {showAll ? 'active' : ''}"
          onclick={() => (showAll = true)}
        >
          All History ({drafts.length})
        </button>
      </div>
      <button type="button" class="btn btn-sm" onclick={loadDrafts}>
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

  {#if loading}
    <div class="empty-card">
      <span class="spinner" aria-hidden="true"></span>
      <p class="empty-card-title">Loading draft checkpoints…</p>
    </div>
  {:else if visibleDrafts.length === 0}
    <div class="empty-card">
      <span class="empty-card-icon"><Icon name="drafts" size={18} /></span>
      <p class="empty-card-title">
        {showAll ? 'No draft checkpoints found' : 'Inbox clear'}
      </p>
      <p class="empty-card-desc">
        {showAll
          ? 'Draft reply suggestions from incoming notifications will appear here.'
          : 'No pending reply drafts need your review right now.'}
      </p>
    </div>
  {:else}
    <div class="stack">
      {#each visibleDrafts as draft (draft.id)}
        <article class="card draft-card {draft.status === 'pending' ? 'is-pending' : ''}">
          <div class="row-between">
            <div class="row" style="gap: 0.45rem">
              <strong class="draft-sender">{draft.sender || draft.app_name}</strong>
              <span class="chip">{draft.app_name}</span>
              {#if draft.channel}
                <span class="chip">{draft.channel}</span>
              {/if}
              <span class="badge {statusBadgeClass(draft.status)}">
                <span class="dot"></span>
                {draft.status}
              </span>
              {#if draft.consumed_action}
                <span class="chip mono">{draft.consumed_action}</span>
              {/if}
            </div>
            <span class="xs muted tabular">
              {formatTimestamp(draft.created_at_ms)}
              {#if draft.status === 'pending' && formatExpiryCountdown(draft.expires_at_ms)}
                · {formatExpiryCountdown(draft.expires_at_ms)}
              {/if}
            </span>
          </div>

          {#if draft.context_note}
            <p class="small secondary" style="margin: 0">{draft.context_note}</p>
          {/if}

          {#if draft.draft_text}
            <div class="draft-quote">{draft.draft_text}</div>
          {/if}

          <div class="draft-actions">
            <div class="row">
              {#if draft.status === 'pending'}
                <button
                  type="button"
                  class="btn btn-primary btn-sm"
                  disabled={busyToken === draft.token}
                  onclick={() => handleCopy(draft)}
                >
                  <Icon name="copy" size={13} />
                  <span>Copy &amp; Claim</span>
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

            {#if draft.status === 'pending'}
              <button
                type="button"
                class="btn btn-danger btn-sm"
                disabled={busyToken === draft.token}
                onclick={() => handleDismiss(draft)}
              >
                <Icon name="x" size={13} />
                <span>Dismiss</span>
              </button>
            {/if}
          </div>
        </article>
      {/each}
    </div>
  {/if}
</div>

{#if inspectedDraft}
  <div
    class="modal-backdrop"
    role="presentation"
    onclick={(e) => {
      if (e.target === e.currentTarget) inspectedDraft = null;
    }}
  >
    <div class="modal stack" role="dialog" aria-modal="true" aria-labelledby="draft-detail-title">
      <div class="modal-header">
        <h2 id="draft-detail-title">Draft #{inspectedDraft.id}</h2>
        <button
          type="button"
          class="btn btn-ghost btn-icon"
          aria-label="Close"
          onclick={() => (inspectedDraft = null)}
        >
          <Icon name="x" size={16} />
        </button>
      </div>

      <dl class="meta-grid small">
        <dt class="muted">Sender</dt>
        <dd>{inspectedDraft.sender}</dd>
        <dt class="muted">App / Channel</dt>
        <dd>{inspectedDraft.app_name} / {inspectedDraft.channel}</dd>
        {#if inspectedDraft.chat_target}
          <dt class="muted">Target</dt>
          <dd class="mono xs">{inspectedDraft.chat_target}</dd>
        {/if}
        <dt class="muted">Status</dt>
        <dd><span class="badge {statusBadgeClass(inspectedDraft.status)}">{inspectedDraft.status}</span></dd>
        {#if inspectedDraft.context_note}
          <dt class="muted">Context</dt>
          <dd class="secondary">{inspectedDraft.context_note}</dd>
        {/if}
      </dl>

      {#if inspectedDraft.draft_text}
        <div class="draft-quote">{inspectedDraft.draft_text}</div>
      {/if}
    </div>
  </div>
{/if}

<style>
  .draft-card {
    display: flex;
    flex-direction: column;
    gap: 0.72rem;
    border-left: 3px solid var(--border);
  }

  .draft-card.is-pending {
    border-left-color: var(--warn);
  }

  .draft-sender {
    font-size: 0.96rem;
    font-weight: 650;
    color: var(--text-primary);
  }

  .draft-quote {
    padding: 0.8rem 1rem;
    border-radius: var(--radius-sm);
    background: var(--bg-elevated);
    border: 1px solid var(--border);
    border-left: 3px solid var(--accent);
    font-family: var(--font-sans);
    font-size: 0.92rem;
    line-height: 1.6;
    color: var(--text-primary);
    white-space: pre-wrap;
    word-break: break-word;
  }

  .draft-actions {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 0.5rem;
    padding-top: 0.65rem;
    border-top: 1px solid var(--border-subtle);
  }

  .meta-grid {
    display: grid;
    grid-template-columns: 115px minmax(0, 1fr);
    gap: 0.45rem 0.75rem;
    margin: 0;
  }

  .meta-grid dt {
    font-weight: 600;
  }

  .meta-grid dd {
    margin: 0;
    color: var(--text-primary);
  }
</style>
