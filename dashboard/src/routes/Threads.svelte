<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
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
      // Fallback to single HTTP RPC if WS is temporarily offline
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
        Active turns, conversation history, origin context, and live streaming composer.
      </p>
    </div>
    <div class="row">
      <button
        type="button"
        class="btn btn-sm"
        onclick={() => {
          composerMode = 'new';
          selectedConvId = null;
          turns = [];
        }}
      >
        + New Thread
      </button>
      <button type="button" class="btn btn-sm" onclick={loadFeed}>Refresh</button>
    </div>
  </div>

  {#if error}
    <div class="alert alert-err">
      <span>{error}</span>
      <button type="button" class="btn btn-ghost btn-sm" onclick={() => (error = null)}>
        Dismiss
      </button>
    </div>
  {/if}

  <div class="split-layout">
    <!-- Left column: Active + History Feed -->
    <aside class="stack">
      {#if activeThreads.length > 0}
        <section class="card stack">
          <div class="row-between">
            <strong class="small">Active Threads ({activeThreads.length})</strong>
          </div>
          {#each activeThreads as thr (thr.conversation_id)}
            <button
              type="button"
              class="thread-row {selectedConvId === thr.conversation_id ? 'selected' : ''}"
              onclick={() => selectConversation(thr.conversation_id)}
            >
              <div class="row-between">
                <span class="badge {statusClass(thr.status)}">{thr.status.replace('_', ' ')}</span>
                <span class="xs dim mono">{formatDurationSeconds(thr.elapsed_secs)}</span>
              </div>
              <div class="thread-row-title">{truncateText(thr.title || thr.request, 72)}</div>
              {#if thr.latest_status}
                <div class="xs muted">{truncateText(thr.latest_status, 72)}</div>
              {/if}
            </button>
          {/each}
        </section>
      {/if}

      <section class="card stack">
        <input
          class="input"
          type="search"
          placeholder="Filter conversations…"
          bind:value={searchQuery}
        />

        {#if loadingFeed}
          <div class="muted small">Loading history…</div>
        {:else if filteredItems.length === 0}
          <div class="muted small">No conversations found.</div>
        {:else}
          <div class="thread-list">
            {#each filteredItems as item (item.conversation_id)}
              <button
                type="button"
                class="thread-row {selectedConvId === item.conversation_id ? 'selected' : ''}"
                onclick={() => selectConversation(item.conversation_id)}
              >
                <div class="row-between">
                  <span class="xs dim">{item.relative_time}</span>
                  <div class="row">
                    {#if item.project_slug}
                      <span class="badge badge-purple">{item.project_slug}</span>
                    {/if}
                    <span class="xs dim">#{item.conversation_id}</span>
                  </div>
                </div>
                <div class="thread-row-title">{truncateText(item.title || item.request_preview, 72)}</div>
                {#if item.answer_preview}
                  <div class="xs muted">{truncateText(item.answer_preview, 84)}</div>
                {/if}
              </button>
            {/each}
          </div>
        {/if}
      </section>
    </aside>

    <!-- Right column: Conversation detail + Live Composer -->
    <section class="stack">
      <!-- Live Composer -->
      <form class="card stack" onsubmit={sendAsk}>
        <div class="row-between">
          <div class="row">
            <strong class="small">
              {composerMode === 'reply' && selectedConvId !== null
                ? `Reply to Conversation #${selectedConvId}`
                : 'New Conversation'}
            </strong>
            {#if selectedConvId !== null}
              <button
                type="button"
                class="btn btn-ghost btn-sm"
                onclick={() => (composerMode = composerMode === 'reply' ? 'new' : 'reply')}
              >
                {composerMode === 'reply' ? 'Switch to New' : `Reply to #${selectedConvId}`}
              </button>
            {/if}
          </div>

          <select class="select profile-select" bind:value={composerProfile} aria-label="Profile">
            <option value="">Default profile</option>
            <option value="fast">fast</option>
            <option value="deep">deep</option>
          </select>
        </div>

        <textarea
          class="textarea"
          rows="3"
          placeholder="Ask anything… (streams live over /api/v1/ws)"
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
          <span class="xs dim">
            {#if streamProgress}
              {streamProgress}
            {:else}
              Ctrl/Cmd+Enter or Send to stream response
            {/if}
          </span>
          <div class="row">
            {#if streaming}
              <button
                type="button"
                class="btn btn-danger btn-sm"
                onclick={() => cancelActiveTurn(streamTurnId ?? undefined)}
              >
                Cancel
              </button>
            {/if}
            <button
              type="submit"
              class="btn btn-primary btn-sm"
              disabled={streaming || !promptText.trim()}
            >
              {streaming ? 'Streaming…' : 'Send'}
            </button>
          </div>
        </div>
      </form>

      <!-- Pending Question Attention Banner -->
      {#if pendingQuestionForView}
        <div class="card stack question-card">
          <div class="row-between">
            <span class="badge badge-auth">Needs Attention — Question</span>
            <span class="xs dim">Conversation #{pendingQuestionForView.conversation_id}</span>
          </div>
          <p style="margin: 0; font-weight: 600">{pendingQuestionForView.question.question}</p>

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
                Yes
              </button>
              <button
                type="button"
                class="btn btn-sm"
                disabled={answering}
                onclick={() =>
                  pendingQuestionForView &&
                  submitQuestionAnswer(pendingQuestionForView.conversation_id, 'no')}
              >
                No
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
              style="flex: 1"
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
              Answer
            </button>
          </form>
        </div>
      {/if}

      <!-- Live Streaming Output Card -->
      {#if streaming || streamText}
        <article class="card stack stream-card">
          <div class="row-between">
            <span class="badge badge-info">
              {streaming ? 'Live Stream' : 'Latest Stream Result'}
            </span>
            {#if streamTurnId}
              <span class="xs dim mono">Turn #{streamTurnId}</span>
            {/if}
          </div>
          {#if streamRequestText}
            <div class="turn-request">{streamRequestText}</div>
          {/if}
          {#if streamNotes.length > 0}
            <div class="notes-list">
              {#each streamNotes as note, idx (idx)}
                <div class="xs muted">• {note.text}</div>
              {/each}
            </div>
          {/if}
          <pre class="turn-answer">{streamText || (streaming ? 'Thinking…' : '')}</pre>
        </article>
      {/if}

      <!-- Selected Conversation Turns -->
      {#if selectedConvId !== null}
        <div class="stack">
          <div class="row-between">
            <strong class="small">Conversation #{selectedConvId}</strong>
            {#if selectedActiveThread}
              <button
                type="button"
                class="btn btn-danger btn-sm"
                onclick={() => cancelActiveTurn(selectedActiveThread?.id)}
              >
                Cancel Active Turn
              </button>
            {/if}
          </div>

          {#if loadingDetail}
            <div class="card muted small">Loading conversation turns…</div>
          {:else if turns.length === 0}
            <div class="card muted small">No turns recorded for this conversation yet.</div>
          {:else}
            {#each turns as turn (turn.id)}
              <article class="card stack">
                <div class="row-between">
                  <div class="row">
                    <span class="xs dim mono">Turn #{turn.id}</span>
                    <span class="badge {statusClass(turn.status)}">{turn.status}</span>
                    {#if turn.profile}
                      <span class="badge badge-muted">{turn.profile}</span>
                    {/if}
                    {#if turn.project_slug}
                      <span class="badge badge-purple">{turn.project_slug}</span>
                    {/if}
                    {#if turn.origin_host}
                      <span class="badge badge-cyan">{turn.origin_host}</span>
                    {/if}
                    {#if turn.origin_platform}
                      <span class="badge badge-muted">{turn.origin_platform}</span>
                    {/if}
                    {#if turn.origin_location}
                      <span class="badge badge-info">{turn.origin_location}</span>
                    {/if}
                  </div>
                  <span class="xs dim">{formatTimestamp(turn.created_at_ms)}</span>
                </div>

                <div class="turn-request">{turn.request}</div>

                {#if turn.status_notes && turn.status_notes.length > 0}
                  <div class="notes-list">
                    {#each turn.status_notes as note, idx (idx)}
                      <div class="xs muted">
                        [{note.kind}] {note.text}{note.answer ? ` → ${note.answer}` : ''}
                      </div>
                    {/each}
                  </div>
                {/if}

                {#if turn.answer}
                  <pre class="turn-answer">{turn.answer}</pre>
                {:else if turn.error_message}
                  <div class="alert alert-err">{turn.error_message}</div>
                {/if}

                {#if turn.denied && turn.denied.length > 0}
                  <div class="alert alert-warn xs">
                    Refused commands: {turn.denied.join(', ')}
                  </div>
                {/if}
              </article>
            {/each}
          {/if}
        </div>
      {/if}
    </section>
  </div>
</div>

<style>
  .thread-list {
    display: flex;
    flex-direction: column;
    gap: 0.4rem;
    max-height: 62dvh;
    overflow-y: auto;
  }

  .thread-row {
    width: 100%;
    text-align: left;
    display: flex;
    flex-direction: column;
    gap: 0.25rem;
    padding: 0.6rem 0.7rem;
    border-radius: var(--radius-sm);
    border: 1px solid var(--border);
    background: var(--bg);
    cursor: pointer;
    transition: border-color 0.14s ease, background 0.14s ease;
  }

  .thread-row:hover {
    background: var(--bg-subtle);
  }

  .thread-row.selected {
    border-color: var(--accent);
    background: var(--accent-bg);
  }

  .thread-row-title {
    font-weight: 600;
    font-size: 0.86rem;
    color: var(--text);
  }

  .profile-select {
    width: auto;
    min-width: 135px;
    padding: 0.3rem 0.55rem;
    font-size: 0.8rem;
  }

  .question-card {
    border-color: rgba(218, 112, 44, 0.5);
    background: rgba(218, 112, 44, 0.08);
  }

  .stream-card {
    border-color: rgba(67, 133, 190, 0.5);
  }

  .turn-request {
    background: var(--bg-subtle);
    border-radius: var(--radius-sm);
    padding: 0.55rem 0.75rem;
    font-weight: 500;
    white-space: pre-wrap;
    word-break: break-word;
  }

  .turn-answer {
    background: var(--bg);
    border: 1px solid var(--border);
    border-radius: var(--radius-sm);
    padding: 0.75rem 0.85rem;
    font-family: var(--font-sans);
    font-size: 0.9rem;
    line-height: 1.55;
  }

  .notes-list {
    display: flex;
    flex-direction: column;
    gap: 0.2rem;
    padding-left: 0.5rem;
    border-left: 2px solid var(--border-strong);
  }
</style>
