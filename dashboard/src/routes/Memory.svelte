<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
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

<div class="stack">
  <div class="page-header">
    <div>
      <h1 class="page-title">Memory</h1>
      <p class="page-subtitle">
        Two-tier durable user memory: inspect read-only sources and edit mutable memory within budget.
      </p>
    </div>
    <button type="button" class="btn btn-sm" onclick={() => loadMemory(false)}>Reload</button>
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
    <div class="card muted">Loading memory snapshot…</div>
  {:else if snapshot}
    <!-- Character Budget Card -->
    <section class="card stack">
      <div class="row-between">
        <strong class="small">Character Budget</strong>
        <span class="mono small">
          {projectedCombined} / {snapshot.max_chars} chars ({budgetPct}%)
        </span>
      </div>
      <div class="meter-track">
        <div class="meter-fill {meterClass}" style:width="{budgetPct}%"></div>
      </div>
      <div class="row-between xs muted">
        <span>Writable target: {draftChars} / {snapshot.target_max_chars} chars</span>
        <span class="mono">{snapshot.target_file}</span>
      </div>
    </section>

    <!-- Quick Append -->
    <form class="card stack" onsubmit={handleAppend}>
      <strong class="small">Quick Append Bullet</strong>
      <div class="row">
        <input
          class="input"
          style="max-width: 220px"
          type="text"
          placeholder="Section (optional)"
          bind:value={appendSection}
          disabled={appending}
        />
        <input
          class="input"
          style="flex: 1; min-width: 200px"
          type="text"
          placeholder="Fact or preference to remember…"
          bind:value={appendText}
          disabled={appending}
          required
        />
        <button
          type="submit"
          class="btn btn-primary btn-sm"
          disabled={appending || !appendText.trim()}
        >
          {appending ? 'Appending…' : 'Append'}
        </button>
      </div>
    </form>

    <!-- Mutable Target Editor -->
    <section class="card stack">
      <div class="row-between">
        <div class="row">
          <strong class="small">Mutable Memory</strong>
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
            Revert
          </button>
          <button
            type="button"
            class="btn btn-primary btn-sm"
            disabled={!isDirty || saving}
            onclick={handleSave}
          >
            {saving ? 'Saving…' : 'Save Memory'}
          </button>
        </div>
      </div>

      <textarea
        class="textarea mono memory-editor"
        rows="14"
        bind:value={draftContent}
        disabled={saving}
      ></textarea>
    </section>

    <!-- Read-Only Sources -->
    {#if snapshot.read_only.length > 0}
      <section class="stack">
        <strong class="small muted">Read-Only Memory Tiers ({snapshot.read_only.length})</strong>
        {#each snapshot.read_only as ro (ro.path)}
          <details class="card">
            <summary class="row-between ro-summary">
              <span class="mono small">{ro.path}</span>
              <span class="badge badge-muted">{ro.chars} chars · Read-Only</span>
            </summary>
            <pre class="code-box" style="margin-top: 0.75rem">{ro.content || '(empty)'}</pre>
          </details>
        {/each}
      </section>
    {/if}
  {/if}
</div>

<style>
  .memory-editor {
    min-height: 260px;
    font-size: 0.85rem;
    line-height: 1.5;
  }

  .ro-summary {
    cursor: pointer;
    list-style: none;
  }
</style>
