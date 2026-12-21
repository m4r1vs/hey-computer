<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import Icon from '../components/Icon.svelte';
  import { ApiError, rpc } from '../lib/api';
  import type { MemorySnapshot } from '../lib/types';
  import { dashboardWs } from '../lib/ws';

  let snapshot = $state<MemorySnapshot | null>(null);
  let draftContent = $state('');
  let appendSection = $state('');
  let appendText = $state('');
  let loading = $state(true);
  let saving = $state(false);
  let appending = $state(false);
  let error = $state<string | null>(null);
  let notice = $state<string | null>(null);

  let unsubWs: (() => void) | null = null;

  let draftChars = $derived(draftContent.trim().length);
  let isDirty = $derived(snapshot !== null && draftContent !== snapshot.target_content);

  let projectedCombined = $derived.by(() => {
    if (!snapshot) return 0;
    const roChars = snapshot.combined_used_chars - snapshot.target_used_chars;
    return Math.max(0, roChars) + draftChars;
  });

  let budgetPct = $derived.by(() => {
    if (!snapshot || snapshot.max_chars <= 0) return 0;
    return Math.min(100, Math.round((projectedCombined / snapshot.max_chars) * 100));
  });

  let meterClass = $derived.by(() => {
    if (!snapshot) return '';
    if (projectedCombined > snapshot.max_chars) return 'over';
    if (budgetPct >= 85) return 'warn';
    return '';
  });

  async function loadMemory(preserveDraft = false) {
    error = null;
    try {
      const res = await rpc<{ type: 'memory_snapshot'; snapshot: MemorySnapshot }>({
        type: 'memory_inspect',
      });
      snapshot = res.snapshot;
      if (!preserveDraft || !isDirty) {
        draftContent = res.snapshot.target_content;
      }
    } catch (err) {
      error =
        err instanceof ApiError || err instanceof Error
          ? err.message
          : 'Failed to inspect memory.';
    } finally {
      loading = false;
    }
  }

  async function handleSave() {
    saving = true;
    error = null;
    notice = null;
    try {
      const res = await rpc<{
        type: 'memory_written';
        bytes_written: number;
        total_chars: number;
        max_chars: number;
      }>({
        type: 'memory_write',
        content: draftContent,
      });
      notice = `Saved ${res.bytes_written} bytes (${res.total_chars} / ${res.max_chars} chars).`;
      await loadMemory(false);
    } catch (err) {
      error =
        err instanceof ApiError || err instanceof Error ? err.message : 'Failed to save memory.';
    } finally {
      saving = false;
    }
  }

  async function handleAppend(event: SubmitEvent) {
    event.preventDefault();
    if (!appendText.trim()) return;
    appending = true;
    error = null;
    notice = null;
    try {
      const res = await rpc<{
        type: 'memory_written';
        bytes_written: number;
        total_chars: number;
        max_chars: number;
      }>({
        type: 'memory_append',
        ...(appendSection.trim() ? { section: appendSection.trim() } : {}),
        text: appendText.trim(),
      });
      appendText = '';
      notice = `Appended memory bullet (${res.total_chars} / ${res.max_chars} chars).`;
      await loadMemory(false);
    } catch (err) {
      error =
        err instanceof ApiError || err instanceof Error
          ? err.message
          : 'Failed to append memory entry.';
    } finally {
      appending = false;
    }
  }

  onMount(() => {
    void loadMemory(false);
    unsubWs = dashboardWs.onDashboardEvent((ev) => {
      if (ev === 'memory_changed') {
        void loadMemory(true);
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
      <h1 class="page-title">Memory</h1>
      <p class="page-subtitle">
        Two-tier durable user memory: inspect read-only sources and edit mutable memory within budget.
      </p>
    </div>
    <button type="button" class="btn btn-sm" onclick={() => loadMemory(false)}>
      <Icon name="refresh" size={14} />
      <span>Reload</span>
    </button>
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
      <p class="empty-card-title">Loading memory snapshot…</p>
    </div>
  {:else if snapshot}
    <!-- Character Budget Card -->
    <section class="card stack">
      <div class="row-between">
        <div>
          <span class="section-kicker">Character Budget</span>
          <div class="budget-readout mono tabular">
            <strong>{projectedCombined.toLocaleString()}</strong>
            <span class="muted">/ {snapshot.max_chars.toLocaleString()} chars</span>
          </div>
        </div>
        <span
          class="badge tabular {meterClass === 'over'
            ? 'badge-err'
            : meterClass === 'warn'
              ? 'badge-warn'
              : 'badge-ok'}"
        >
          {budgetPct}% used
        </span>
      </div>

      <div class="meter-track">
        <div class="meter-fill {meterClass}" style:width="{budgetPct}%"></div>
      </div>

      <div class="row-between xs muted">
        <span class="tabular">Writable target: {draftChars.toLocaleString()} / {snapshot.target_max_chars.toLocaleString()} chars</span>
        <span class="mono">{snapshot.target_file}</span>
      </div>
    </section>

    <!-- Quick Append -->
    <form class="card stack" onsubmit={handleAppend}>
      <span class="section-kicker">Quick Append Bullet</span>
      <div class="append-grid">
        <input
          class="input"
          type="text"
          placeholder="Section (optional)"
          bind:value={appendSection}
          disabled={appending}
        />
        <input
          class="input"
          type="text"
          placeholder="Fact or preference to remember…"
          bind:value={appendText}
          disabled={appending}
          required
        />
        <button
          type="submit"
          class="btn btn-primary"
          disabled={appending || !appendText.trim()}
        >
          <Icon name="plus" size={14} />
          <span>{appending ? 'Appending…' : 'Append'}</span>
        </button>
      </div>
    </form>

    <!-- Mutable Target Editor -->
    <section class="card stack">
      <div class="row-between">
        <div class="row">
          <span class="section-kicker">Mutable Memory</span>
          <span class="badge badge-ok">Writable</span>
          {#if isDirty}
            <span class="badge badge-warn">Unsaved changes</span>
          {/if}
        </div>
        <div class="row">
          <button
            type="button"
            class="btn btn-sm"
            disabled={!isDirty || saving}
            onclick={() => {
              if (snapshot) draftContent = snapshot.target_content;
            }}
          >
            <Icon name="undo" size={13} />
            <span>Revert</span>
          </button>
          <button
            type="button"
            class="btn btn-primary btn-sm"
            disabled={!isDirty || saving}
            onclick={handleSave}
          >
            <Icon name="check" size={14} />
            <span>{saving ? 'Saving…' : 'Save Memory'}</span>
          </button>
        </div>
      </div>

      <textarea
        class="textarea mono memory-editor"
        rows="15"
        bind:value={draftContent}
        disabled={saving}
      ></textarea>
    </section>

    <!-- Read-Only Sources -->
    {#if snapshot.read_only.length > 0}
      <section class="stack">
        <div class="section-heading">
          <h2 class="section-kicker">Read-Only Memory Tiers</h2>
          <span class="xs muted mono tabular">{snapshot.read_only.length}</span>
        </div>

        {#each snapshot.read_only as ro (ro.path)}
          <details class="card ro-details">
            <summary class="row-between ro-summary">
              <span class="row" style="gap: 0.45rem">
                <Icon name="chevron-right" size={14} class="ro-chevron" />
                <span class="mono small">{ro.path}</span>
              </span>
              <span class="chip mono tabular">{ro.chars.toLocaleString()} chars · Read-Only</span>
            </summary>
            <pre class="code-box ro-preview">{ro.content || '(empty)'}</pre>
          </details>
        {/each}
      </section>
    {/if}
  {/if}
</div>

<style>
  .budget-readout {
    margin-top: 0.2rem;
    font-size: 1.15rem;
    color: var(--text-primary);
  }

  .append-grid {
    display: grid;
    grid-template-columns: minmax(150px, 210px) minmax(0, 1fr) auto;
    gap: 0.6rem;
    align-items: center;
  }

  .memory-editor {
    min-height: 280px;
    font-size: 0.85rem;
    line-height: 1.6;
  }

  .ro-summary {
    cursor: pointer;
    list-style: none;
    user-select: none;
  }

  .ro-summary::-webkit-details-marker {
    display: none;
  }

  .ro-details :global(.ro-chevron) {
    color: var(--text-muted);
    transition: transform 140ms var(--ease);
  }

  .ro-details[open] :global(.ro-chevron) {
    transform: rotate(90deg);
    color: var(--accent-text);
  }

  .ro-preview {
    margin-top: 0.8rem;
  }

  @media (max-width: 720px) {
    .append-grid {
      grid-template-columns: 1fr;
    }
  }
</style>
