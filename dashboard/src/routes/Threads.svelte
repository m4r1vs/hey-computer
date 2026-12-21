<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import Icon from '../components/Icon.svelte';
  import { ApiError, rpc } from '../lib/api';
  import { formatDurationSeconds, formatTimestamp, truncateText } from '../lib/format';
  import type {
    HistoryActiveThread,
    HistoryItem,
    PendingQuestion,
    StatusNote,
    TurnRecord,
  } from '../lib/types';
  import { dashboardWs, type StreamHandle } from '../lib/ws';

  interface Props {
    initialThreadId?: string;
  }

  let { initialThreadId }: Props = $props();

  let activeThreads = $state<HistoryActiveThread[]>([]);
  let items = $state<HistoryItem[]>([]);
  let searchQuery = $state('');
  let loadingFeed = $state(true);
  let error = $state<string | null>(null);

  let selectedConvId = $state<number | null>(null);
  let lastDeepLinkedThreadId = $state<string | null>(null);
  let turns = $state<TurnRecord[]>([]);
  let loadingDetail = $state(false);

  function parseDeepLinkConvId(raw: string | undefined): number | null {
    if (!raw) return null;
    const trimmed = raw.trim();
    if (!/^\d+$/.test(trimmed)) return null;
    const n = Number(trimmed);
    return Number.isSafeInteger(n) && n > 0 ? n : null;
  }

  $effect(() => {
    if (initialThreadId && initialThreadId !== lastDeepLinkedThreadId) {
      lastDeepLinkedThreadId = initialThreadId;
      const cid = parseDeepLinkConvId(initialThreadId);
      if (cid !== null && selectedConvId !== cid) {
        void selectConversation(cid);
      }
    }
  });

  // Inline question answer state
  let answerInput = $state('');
  let answering = $state(false);

  // Streaming composer state
  let promptText = $state('');
  let composerMode = $state<'reply' | 'new'>('new');
  let composerProfile = $state('');
  let streaming = $state(false);
  let streamTurnId = $state<number | null>(null);
  let streamRequestText = $state('');
  let streamProgress = $state<string | null>(null);
  let streamText = $state('');
  let streamNotes = $state<StatusNote[]>([]);
  let streamQuestion = $state<{ conversation_id: number; question: PendingQuestion } | null>(null);
  let activeStream: StreamHandle | null = null;

  let unsubWs: (() => void) | null = null;

  let filteredItems = $derived.by(() => {
    const q = searchQuery.trim().toLowerCase();
    if (!q) return items;
    return items.filter(
      (it) =>
        it.title.toLowerCase().includes(q) ||
        it.request_preview.toLowerCase().includes(q) ||
        it.answer_preview.toLowerCase().includes(q) ||
        (it.project_slug?.toLowerCase().includes(q) ?? false)
    );
  });

  let selectedActiveThread = $derived(
    selectedConvId !== null
      ? activeThreads.find((t) => t.conversation_id === selectedConvId) ?? null
      : null
  );

  let selectedHistoryItem = $derived(
    selectedConvId !== null
      ? items.find((it) => it.conversation_id === selectedConvId) ?? null
      : null
  );

  let selectedTitle = $derived.by(() => {
    if (selectedActiveThread?.title) return selectedActiveThread.title;
    if (selectedHistoryItem?.title) return selectedHistoryItem.title;
    if (turns.length > 0) return truncateText(turns[0].request, 80);
    return selectedConvId !== null ? `Conversation #${selectedConvId}` : 'New Conversation';
  });

  let pendingQuestionForView = $derived.by(
    (): { conversation_id: number; question: PendingQuestion } | null => {
      if (streamQuestion) return streamQuestion;
      if (selectedActiveThread?.pending_question) {
        return {
          conversation_id: selectedActiveThread.conversation_id,
          question: selectedActiveThread.pending_question,
        };
      }
      const turnWithQ = [...turns].reverse().find((t) => t.pending_question);
      if (turnWithQ?.pending_question) {
        return {
          conversation_id: turnWithQ.conversation_id,
          question: turnWithQ.pending_question,
        };
      }
      return null;
    }
  );

  let latestTurnId = $derived(turns.length > 0 ? turns[turns.length - 1].id : null);

  async function loadFeed() {
    error = null;
    try {
      const res = await rpc<{
        type: 'history_feed';
        now_ms: number;
        items: HistoryItem[];
        active_threads: HistoryActiveThread[];
      }>({
        type: 'history_feed',
        limit: 50,
        include_failed: true,
      });
      activeThreads = res.active_threads;
      items = res.items;

      if (selectedConvId === null) {
        const deepLinked = parseDeepLinkConvId(initialThreadId);
        if (deepLinked !== null) {
          void selectConversation(deepLinked);
        } else if (res.active_threads.length > 0) {
          void selectConversation(res.active_threads[0].conversation_id);
        } else if (res.items.length > 0) {
          void selectConversation(res.items[0].conversation_id);
        }
      }
    } catch (err) {
      error =
        err instanceof ApiError || err instanceof Error
          ? err.message
          : 'Failed to load threads.';
    } finally {
      loadingFeed = false;
    }
  }

  async function selectConversation(convId: number) {
    selectedConvId = convId;
    composerMode = 'reply';
    loadingDetail = true;
    error = null;
    try {
      const res = await rpc<{ type: 'conversation'; turns: TurnRecord[] }>({
        type: 'conversation_get',
        id: convId,
        limit: 100,
      });
      turns = res.turns;
    } catch (err) {
      error =
        err instanceof ApiError || err instanceof Error
          ? err.message
          : 'Failed to load conversation.';
    } finally {
      loadingDetail = false;
    }
  }

  async function submitQuestionAnswer(conversationId: number, answer: string) {
    const trimmed = answer.trim();
    if (!trimmed) return;
    answering = true;
    error = null;
    try {
      await rpc({
        type: 'answer_question',
        conversation_id: conversationId,
        answer: trimmed,
      });
      answerInput = '';
      if (streamQuestion?.conversation_id === conversationId) {
        streamQuestion = null;
      }
      await loadFeed();
      if (selectedConvId === conversationId) {
        await selectConversation(conversationId);
      }
    } catch (err) {
      error =
        err instanceof ApiError || err instanceof Error
          ? err.message
          : 'Failed to submit answer.';
    } finally {
      answering = false;
    }
  }

  async function sendAsk(event: SubmitEvent) {
    event.preventDefault();
    const text = promptText.trim();
    if (!text || streaming) return;

    error = null;
    promptText = '';
    streaming = true;
    streamTurnId = null;
    streamRequestText = text;
    streamProgress = 'Sending…';
    streamText = '';
    streamNotes = [];
    streamQuestion = null;

    const replyTo = composerMode === 'reply' && latestTurnId !== null ? latestTurnId : undefined;
    const req = {
      type: 'ask' as const,
      text,
      wait: true,
      stream: true,
      source: 'typed' as const,
      ...(replyTo ? { reply_to: replyTo } : { new: true }),
      ...(composerProfile ? { profile: composerProfile } : {}),
    };

    if (dashboardWs.getState() !== 'connected') {
      try {
        const res = await rpc({ ...req, stream: false });
        if (res.type === 'answer') {
          const cid = res.conversation_id ?? selectedConvId;
          await loadFeed();
          if (cid) await selectConversation(cid);
        }
      } catch (err) {
        error = err instanceof Error ? err.message : 'Request failed.';
      } finally {
        streaming = false;
        streamProgress = null;
      }
      return;
    }

    const handle = dashboardWs.streamRequest(req, (reply) => {
      switch (reply.type) {
        case 'accepted':
          streamTurnId = reply.id;
          streamProgress = `Turn #${reply.id} running…`;
          break;
        case 'progress':
          streamProgress = reply.status;
          break;
        case 'chunk':
          streamText += reply.text;
          break;
        case 'reset':
          streamText = '';
          break;
        case 'status_note':
          streamNotes = [...streamNotes, reply.note];
          break;
        case 'question':
          streamQuestion = {
            conversation_id: reply.conversation_id,
            question: reply.question,
          };
          streamProgress = 'Waiting for your answer…';
          break;
        case 'question_cleared':
          streamQuestion = null;
          streamProgress = 'Continuing…';
          break;
        case 'answer': {
          const cid = reply.conversation_id ?? selectedConvId;
          streamText = reply.text;
          streamProgress = null;
          void loadFeed().then(() => {
            if (cid) void selectConversation(cid);
          });
          break;
        }
        case 'failed':
          error = `${reply.reason}: ${reply.message}`;
          streamProgress = null;
          break;
        case 'error':
          error = reply.message;
          streamProgress = null;
          break;
      }
    });

    activeStream = handle;
    try {
      await handle.done;
    } catch (err) {
      error = err instanceof Error ? err.message : 'Live stream interrupted.';
    } finally {
      if (activeStream === handle) {
        activeStream = null;
      }
      streaming = false;
      streamProgress = null;
      streamTurnId = null;
    }
  }

  async function cancelActiveTurn(turnId?: number) {
    error = null;
    activeStream?.cancel();
    try {
      await rpc({ type: 'cancel', ...(turnId ? { id: turnId } : {}) });
      await loadFeed();
      if (selectedConvId !== null) {
        await selectConversation(selectedConvId);
      }
    } catch (err) {
      error = err instanceof Error ? err.message : 'Failed to cancel turn.';
    }
  }

  function statusClass(status: string): string {
    switch (status) {
      case 'needs_attention':
        return 'badge-auth';
      case 'running':
        return 'badge-info';
      case 'queued':
        return 'badge-warn';
      case 'completed':
        return 'badge-ok';
      case 'failed':
      case 'cancelled':
        return 'badge-err';
      default:
        return 'badge-muted';
    }
  }

  function originLine(turn: TurnRecord): string | null {
    const parts = [turn.origin_host, turn.origin_platform, turn.origin_location].filter(Boolean);
    return parts.length > 0 ? parts.join(' · ') : null;
  }

  onMount(() => {
    void loadFeed();
    unsubWs = dashboardWs.onDashboardEvent((ev) => {
      if (ev === 'threads_changed') {
        void loadFeed();
        if (selectedConvId !== null) {
          void selectConversation(selectedConvId);
        }
      }
    });
  });

  onDestroy(() => {
    activeStream?.cancel();
    unsubWs?.();
  });
</script>

<div class="stack">
  <div class="page-header">
    <div>
      <h1 class="page-title">Threads</h1>
      <p class="page-subtitle">
        Live assistant turns, conversation history, origin provenance, and streaming composer.
      </p>
    </div>
    <div class="row">
      <button
        type="button"
        class="btn btn-primary btn-sm"
        onclick={() => {
          composerMode = 'new';
          selectedConvId = null;
          turns = [];
        }}
      >
        <Icon name="plus" size={14} />
        <span>New Thread</span>
      </button>
      <button type="button" class="btn btn-sm" onclick={loadFeed}>
        <Icon name="refresh" size={14} />
        <span>Refresh</span>
      </button>
    </div>
  </div>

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

  <div class="threads-shell">
    <!-- Left Rail: Active + History Feed -->
    <aside class="threads-rail" aria-label="Conversation history">
      <div class="rail-toolbar">
        <div class="search-wrap">
          <span class="search-icon"><Icon name="search" size={14} /></span>
          <input
            class="input rail-search"
            type="search"
            placeholder="Filter conversations…"
            bind:value={searchQuery}
          />
        </div>
      </div>

      {#if activeThreads.length > 0}
        <div class="rail-section">
          <div class="rail-section-head">
            <span class="section-kicker">Active</span>
            <span class="badge badge-info tabular">{activeThreads.length}</span>
          </div>

          <div class="rail-items">
            {#each activeThreads as thr (thr.conversation_id)}
              <button
                type="button"
                class="thread-row {selectedConvId === thr.conversation_id ? 'selected' : ''}"
                onclick={() => selectConversation(thr.conversation_id)}
              >
                <div class="row-between">
                  <span class="badge {statusClass(thr.status)}">
                    <span class="dot dot-pulse"></span>
                    {thr.status.replace('_', ' ')}
                  </span>
                  <span class="xs muted mono tabular">{formatDurationSeconds(thr.elapsed_secs)}</span>
                </div>
                <div class="thread-row-title">{truncateText(thr.title || thr.request, 76)}</div>
                {#if thr.latest_status}
                  <div class="xs secondary thread-row-preview">
                    {truncateText(thr.latest_status, 80)}
                  </div>
                {/if}
              </button>
            {/each}
          </div>
        </div>
      {/if}

      <div class="rail-section rail-history">
        <div class="rail-section-head">
          <span class="section-kicker">History</span>
          <span class="xs muted mono tabular">{filteredItems.length}</span>
        </div>

        {#if loadingFeed}
          <div class="rail-empty">
            <span class="spinner" aria-hidden="true"></span>
            <span class="small muted">Loading history…</span>
          </div>
        {:else if filteredItems.length === 0}
          <div class="rail-empty">
            <span class="small muted">
              {searchQuery.trim() ? 'No matching conversations.' : 'No conversations yet.'}
            </span>
          </div>
        {:else}
          <div class="rail-items">
            {#each filteredItems as item (item.conversation_id)}
              <button
                type="button"
                class="thread-row {selectedConvId === item.conversation_id ? 'selected' : ''}"
                onclick={() => selectConversation(item.conversation_id)}
              >
                <div class="row-between">
                  <span class="xs muted">{item.relative_time}</span>
                  <div class="row" style="gap: 0.35rem">
                    {#if item.project_slug}
                      <span class="chip mono">{item.project_slug}</span>
                    {/if}
                    <span class="xs muted mono tabular">#{item.conversation_id}</span>
                  </div>
                </div>
                <div class="thread-row-title">
                  {truncateText(item.title || item.request_preview, 74)}
                </div>
                {#if item.answer_preview}
                  <div class="xs secondary thread-row-preview">
                    {truncateText(item.answer_preview, 92)}
                  </div>
                {/if}
              </button>
            {/each}
          </div>
        {/if}
      </div>
    </aside>

    <!-- Right Pane: Conversation Editorial Flow + Docked Composer -->
    <section class="threads-detail">
      <!-- Detail Header -->
      <header class="detail-header">
        <div class="detail-title-wrap">
          <h2 class="detail-title">{selectedTitle}</h2>
          <div class="row xs muted">
            {#if selectedConvId !== null}
              <span class="mono tabular">Conversation #{selectedConvId}</span>
            {:else}
              <span>Start a fresh prompt below</span>
            {/if}
            {#if selectedHistoryItem?.project_slug}
              <span class="chip mono">{selectedHistoryItem.project_slug}</span>
            {/if}
          </div>
        </div>

        {#if selectedActiveThread}
          <button
            type="button"
            class="btn btn-danger btn-sm"
            onclick={() => cancelActiveTurn(selectedActiveThread?.id)}
          >
            <Icon name="stop" size={13} />
            <span>Cancel Active Turn</span>
          </button>
        {/if}
      </header>

      <!-- Scrollable Conversation Stream -->
      <div class="detail-scroll">
        <!-- Pending Question Attention Card -->
        {#if pendingQuestionForView}
          <div class="question-card stack">
            <div class="row-between">
              <span class="badge badge-auth">
                <span class="dot dot-pulse"></span>
                Needs Attention — Question
              </span>
              <span class="xs muted mono tabular">
                Conversation #{pendingQuestionForView.conversation_id}
              </span>
            </div>
            <p class="question-prompt">{pendingQuestionForView.question.question}</p>

            {#if pendingQuestionForView.question.kind === 'yes_no'}
              <div class="row">
                <button
                  type="button"
                  class="btn btn-primary btn-sm"
                  disabled={answering}
                  onclick={() =>
                    pendingQuestionForView &&
                    submitQuestionAnswer(pendingQuestionForView.conversation_id, 'yes')}
                >
                  <Icon name="check" size={14} />
                  <span>Yes</span>
                </button>
                <button
                  type="button"
                  class="btn btn-sm"
                  disabled={answering}
                  onclick={() =>
                    pendingQuestionForView &&
                    submitQuestionAnswer(pendingQuestionForView.conversation_id, 'no')}
                >
                  <Icon name="x" size={14} />
                  <span>No</span>
                </button>
              </div>
            {/if}

            <form
              class="row"
              onsubmit={(e) => {
                e.preventDefault();
                if (pendingQuestionForView) {
                  void submitQuestionAnswer(pendingQuestionForView.conversation_id, answerInput);
                }
              }}
            >
              <input
                class="input"
                style="flex: 1 1 200px"
                type="text"
                placeholder="Type a custom reply…"
                bind:value={answerInput}
                disabled={answering}
              />
              <button
                type="submit"
                class="btn btn-primary btn-sm"
                disabled={answering || !answerInput.trim()}
              >
                <Icon name="send" size={14} />
                <span>Answer</span>
              </button>
            </form>
          </div>
        {/if}

        <!-- Selected Conversation Turns -->
        {#if selectedConvId !== null}
          {#if loadingDetail}
            <div class="detail-empty">
              <span class="spinner" aria-hidden="true"></span>
              <span class="small muted">Loading conversation turns…</span>
            </div>
          {:else if turns.length === 0 && !streaming && !streamText}
            <div class="detail-empty">
              <span class="empty-card-icon"><Icon name="threads" size={18} /></span>
              <p class="empty-card-title">No turns recorded yet</p>
              <p class="empty-card-desc">Send a prompt below to begin this conversation.</p>
            </div>
          {:else}
            <div class="turns-flow">
              {#each turns as turn (turn.id)}
                <article class="turn-entry">
                  <div class="turn-meta-bar">
                    <div class="row" style="gap: 0.4rem">
                      <span class="mono xs muted tabular">#{turn.id}</span>
                      <span class="badge {statusClass(turn.status)}">{turn.status.replace('_', ' ')}</span>
                      {#if turn.profile}
                        <span class="chip mono">{turn.profile}</span>
                      {/if}
                      {#if turn.project_slug}
                        <span class="chip mono">{turn.project_slug}</span>
                      {/if}
                      {#if originLine(turn)}
                        <span class="xs muted">{originLine(turn)}</span>
                      {/if}
                    </div>
                    <span class="xs muted tabular">{formatTimestamp(turn.created_at_ms)}</span>
                  </div>

                  <div class="turn-prompt-block">
                    <div class="turn-role-label">Prompt</div>
                    <div class="turn-prompt-text">{turn.request}</div>
                  </div>

                  {#if turn.status_notes && turn.status_notes.length > 0}
                    <details class="turn-notes">
                      <summary class="turn-notes-summary">
                        <Icon name="chevron-right" size={13} class="notes-chevron" />
                        <span>Activity log ({turn.status_notes.length})</span>
                      </summary>
                      <div class="notes-list">
                        {#each turn.status_notes as note, idx (idx)}
                          <div class="note-item xs">
                            <span class="mono muted">[{note.kind}]</span>
                            <span class="secondary">{note.text}</span>
                            {#if note.answer}
                              <span class="note-answer">→ {note.answer}</span>
                            {/if}
                          </div>
                        {/each}
                      </div>
                    </details>
                  {/if}

                  {#if turn.answer}
                    <div class="turn-answer-body">{turn.answer}</div>
                  {:else if turn.error_message}
                    <div class="alert alert-err">
                      <span class="alert-body">
                        <Icon name="alert" size={15} />
                        <span>{turn.error_message}</span>
                      </span>
                    </div>
                  {/if}

                  {#if turn.denied && turn.denied.length > 0}
                    <div class="alert alert-warn xs">
                      <span class="alert-body">
                        <Icon name="shield" size={14} />
                        <span>Refused commands: {turn.denied.join(', ')}</span>
                      </span>
                    </div>
                  {/if}
                </article>
              {/each}
            </div>
          {/if}
        {:else if !streaming && !streamText}
          <div class="detail-empty">
            <span class="empty-card-icon"><Icon name="sparkle" size={18} /></span>
            <p class="empty-card-title">Ask Hey Computer</p>
            <p class="empty-card-desc">
              Select a conversation from the left rail or compose a new live-streaming prompt below.
            </p>
          </div>
        {/if}

        <!-- Live Streaming Turn -->
        {#if streaming || streamText}
          <article class="turn-entry stream-entry">
            <div class="turn-meta-bar">
              <div class="row" style="gap: 0.45rem">
                <span class="badge badge-info">
                  <span class="dot {streaming ? 'dot-pulse' : ''}"></span>
                  {streaming ? 'Live Stream' : 'Latest Stream Result'}
                </span>
                {#if streamTurnId}
                  <span class="xs muted mono tabular">Turn #{streamTurnId}</span>
                {/if}
              </div>
              {#if streamProgress}
                <span class="xs secondary">{streamProgress}</span>
              {/if}
            </div>

            {#if streamRequestText}
              <div class="turn-prompt-block">
                <div class="turn-role-label">Prompt</div>
                <div class="turn-prompt-text">{streamRequestText}</div>
              </div>
            {/if}

            {#if streamNotes.length > 0}
              <div class="notes-list">
                {#each streamNotes as note, idx (idx)}
                  <div class="note-item xs secondary">• {note.text}</div>
                {/each}
              </div>
            {/if}

            <div class="turn-answer-body">{streamText || (streaming ? 'Thinking…' : '')}</div>
          </article>
        {/if}
      </div>

      <!-- Docked Command Composer -->
      <form class="composer-dock" onsubmit={sendAsk}>
        <div class="composer-top">
          <div class="row" style="gap: 0.45rem">
            {#if selectedConvId !== null}
              <div class="segmented" role="group" aria-label="Composer mode">
                <button
                  type="button"
                  class="segmented-btn {composerMode === 'reply' ? 'active' : ''}"
                  onclick={() => (composerMode = 'reply')}
                >
                  Reply #{selectedConvId}
                </button>
                <button
                  type="button"
                  class="segmented-btn {composerMode === 'new' ? 'active' : ''}"
                  onclick={() => (composerMode = 'new')}
                >
                  New Thread
                </button>
              </div>
            {:else}
              <span class="xs secondary" style="font-weight: 600">New Conversation</span>
            {/if}
          </div>

          <select class="select profile-select" bind:value={composerProfile} aria-label="Profile">
            <option value="">Default profile</option>
            <option value="fast">fast</option>
            <option value="deep">deep</option>
          </select>
        </div>

        <textarea
          class="textarea composer-textarea"
          rows="2"
          placeholder="Ask anything… (Ctrl/Cmd+Enter to stream)"
          bind:value={promptText}
          disabled={streaming}
          onkeydown={(e) => {
            if ((e.ctrlKey || e.metaKey) && e.key === 'Enter' && !streaming && promptText.trim()) {
              e.preventDefault();
              e.currentTarget.form?.requestSubmit();
            }
          }}
        ></textarea>

        <div class="row-between">
          <span class="xs muted">
            {#if streamProgress}
              {streamProgress}
            {:else}
              Streams live over WebSocket
            {/if}
          </span>
          <div class="row">
            {#if streaming}
              <button
                type="button"
                class="btn btn-danger btn-sm"
                onclick={() => cancelActiveTurn(streamTurnId ?? undefined)}
              >
                <Icon name="stop" size={13} />
                <span>Cancel</span>
              </button>
            {/if}
            <button
              type="submit"
              class="btn btn-primary btn-sm"
              disabled={streaming || !promptText.trim()}
            >
              <Icon name="send" size={14} />
              <span>{streaming ? 'Streaming…' : 'Send'}</span>
            </button>
          </div>
        </div>
      </form>
    </section>
  </div>
</div>

<style>
  .threads-shell {
    display: grid;
    grid-template-columns: 332px minmax(0, 1fr);
    background: var(--bg-surface);
    border: 1px solid var(--border);
    border-radius: var(--radius-md);
    overflow: hidden;
    min-height: min(74dvh, 780px);
    box-shadow: var(--shadow-sm);
  }

  /* Left Rail */
  .threads-rail {
    display: flex;
    flex-direction: column;
    border-right: 1px solid var(--border);
    background: var(--bg-sidebar);
    max-height: 78dvh;
    overflow: hidden;
  }

  .rail-toolbar {
    padding: 0.75rem;
    border-bottom: 1px solid var(--border-subtle);
  }

  .rail-search {
    font-size: 0.84rem;
    padding-top: 0.42rem;
    padding-bottom: 0.42rem;
  }

  .rail-section {
    display: flex;
    flex-direction: column;
    min-height: 0;
  }

  .rail-history {
    flex: 1;
    border-top: 1px solid var(--border-subtle);
  }

  .rail-section-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 0.55rem 0.85rem;
    background: var(--bg-sidebar);
    border-bottom: 1px solid var(--border-subtle);
  }

  .rail-items {
    overflow-y: auto;
    display: flex;
    flex-direction: column;
  }

  .rail-empty {
    display: flex;
    align-items: center;
    justify-content: center;
    gap: 0.5rem;
    padding: 2rem 1rem;
  }

  .thread-row {
    width: 100%;
    text-align: left;
    display: flex;
    flex-direction: column;
    gap: 0.28rem;
    padding: 0.72rem 0.85rem;
    border: none;
    border-left: 3px solid transparent;
    border-bottom: 1px solid var(--border-subtle);
    background: transparent;
    cursor: pointer;
    transition: background 120ms var(--ease), border-left-color 120ms var(--ease);
  }

  .thread-row:hover {
    background: var(--bg-hover);
  }

  .thread-row.selected {
    background: var(--bg-surface);
    border-left-color: var(--accent);
  }

  .thread-row-title {
    font-weight: 600;
    font-size: 0.87rem;
    line-height: 1.35;
    color: var(--text-primary);
  }

  .thread-row-preview {
    line-height: 1.4;
    display: -webkit-box;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    -webkit-box-orient: vertical;
    overflow: hidden;
  }

  /* Right Detail Pane */
  .threads-detail {
    display: flex;
    flex-direction: column;
    min-width: 0;
    max-height: 78dvh;
    background: var(--bg-surface);
  }

  .detail-header {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 0.75rem;
    padding: 0.9rem 1.25rem;
    border-bottom: 1px solid var(--border-subtle);
    background: var(--bg-surface);
  }

  .detail-title-wrap {
    display: flex;
    flex-direction: column;
    gap: 0.2rem;
    min-width: 0;
  }

  .detail-title {
    margin: 0;
    font-size: 1.02rem;
    font-weight: 650;
    letter-spacing: -0.015em;
    color: var(--text-primary);
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .detail-scroll {
    flex: 1;
    overflow-y: auto;
    padding: 1.25rem 1.35rem;
    display: flex;
    flex-direction: column;
    gap: 1.35rem;
  }

  .detail-empty {
    margin: auto;
    display: flex;
    flex-direction: column;
    align-items: center;
    text-align: center;
    gap: 0.55rem;
    padding: 3rem 1.5rem;
  }

  .turns-flow {
    display: flex;
    flex-direction: column;
    gap: 1.75rem;
  }

  .turn-entry {
    display: flex;
    flex-direction: column;
    gap: 0.8rem;
    padding-bottom: 1.5rem;
    border-bottom: 1px solid var(--border-subtle);
  }

  .turn-entry:last-child {
    border-bottom: none;
    padding-bottom: 0;
  }

  .stream-entry {
    padding: 1rem 1.1rem;
    border-radius: var(--radius-md);
    background: var(--bg-elevated);
    border: 1px solid var(--info-border);
  }

  .turn-meta-bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 0.5rem;
  }

  .turn-prompt-block {
    padding: 0.72rem 0.95rem;
    border-radius: var(--radius-sm);
    background: var(--bg-elevated);
    border: 1px solid var(--border);
  }

  .turn-role-label {
    font-size: 0.69rem;
    font-weight: 650;
    text-transform: uppercase;
    letter-spacing: 0.07em;
    color: var(--text-muted);
    margin-bottom: 0.25rem;
  }

  .turn-prompt-text {
    font-size: 0.92rem;
    font-weight: 500;
    line-height: 1.5;
    color: var(--text-primary);
    white-space: pre-wrap;
    word-break: break-word;
  }

  .turn-notes {
    margin: 0;
  }

  .turn-notes-summary {
    display: inline-flex;
    align-items: center;
    gap: 0.35rem;
    font-size: 0.78rem;
    font-weight: 550;
    color: var(--text-muted);
    cursor: pointer;
    list-style: none;
    user-select: none;
  }

  .turn-notes-summary::-webkit-details-marker {
    display: none;
  }

  .turn-notes-summary:hover {
    color: var(--text-primary);
  }

  .turn-notes :global(.notes-chevron) {
    transition: transform 130ms var(--ease);
  }

  .turn-notes[open] :global(.notes-chevron) {
    transform: rotate(90deg);
  }

  .notes-list {
    display: flex;
    flex-direction: column;
    gap: 0.3rem;
    margin-top: 0.45rem;
    padding-left: 0.85rem;
    border-left: 2px solid var(--border);
  }

  .note-item {
    display: flex;
    flex-wrap: wrap;
    gap: 0.35rem;
    line-height: 1.45;
  }

  .note-answer {
    color: var(--ok-text);
    font-weight: 600;
  }

  .turn-answer-body {
    max-width: 74ch;
    font-size: 0.93rem;
    line-height: 1.68;
    color: var(--text-primary);
    white-space: pre-wrap;
    word-break: break-word;
    padding: 0.1rem 0.15rem;
  }

  /* Pending Question Card */
  .question-card {
    padding: 1rem 1.1rem;
    border-radius: var(--radius-md);
    border: 1px solid var(--auth-border);
    background: var(--auth-bg);
  }

  .question-prompt {
    margin: 0;
    font-size: 0.96rem;
    font-weight: 600;
    color: var(--text-primary);
    line-height: 1.48;
  }

  /* Docked Bottom Composer */
  .composer-dock {
    display: flex;
    flex-direction: column;
    gap: 0.6rem;
    padding: 0.85rem 1.25rem 1rem;
    border-top: 1px solid var(--border);
    background: var(--bg-sidebar);
  }

  .composer-top {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 0.5rem;
  }

  .profile-select {
    width: auto;
    min-width: 140px;
    padding: 0.3rem 1.85rem 0.3rem 0.65rem;
    font-size: 0.8rem;
  }

  .composer-textarea {
    min-height: 62px;
    max-height: 180px;
    background: var(--bg-input);
  }

  @media (max-width: 960px) {
    .threads-shell {
      grid-template-columns: 1fr;
      min-height: auto;
    }

    .threads-rail {
      border-right: none;
      border-bottom: 1px solid var(--border);
      max-height: 40dvh;
    }

    .threads-detail {
      max-height: none;
    }

    .detail-scroll {
      padding: 1rem;
    }

    .composer-dock {
      padding: 0.85rem 1rem;
    }
  }
</style>
