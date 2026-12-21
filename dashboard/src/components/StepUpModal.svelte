<script lang="ts">
  import Icon from './Icon.svelte';
  import { ApiError, performPasskeyStepUp } from '../lib/api';

  interface Props {
    open: boolean;
    reason?: string;
    onComplete: (verified: boolean) => void;
  }

  let { open, reason = 'Privileged action requires fresh Passkey verification.', onComplete }: Props =
    $props();

  let busy = $state(false);
  let error = $state<string | null>(null);

  $effect(() => {
    if (open) {
      error = null;
      busy = false;
    }
  });

  async function verify() {
    error = null;
    busy = true;
    try {
      await performPasskeyStepUp();
      onComplete(true);
    } catch (err) {
      error =
        err instanceof ApiError || err instanceof Error
          ? err.message
          : 'Passkey step-up failed.';
    } finally {
      busy = false;
    }
  }

  function cancel() {
    if (busy) return;
    onComplete(false);
  }

  function handleKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape' && open && !busy) {
      cancel();
    }
  }
</script>

<svelte:window onkeydown={handleKeydown} />

{#if open}
  <div
    class="modal-backdrop"
    role="presentation"
    onclick={(e) => {
      if (e.target === e.currentTarget) cancel();
    }}
  >
    <div
      class="modal stack"
      role="dialog"
      aria-modal="true"
      aria-labelledby="stepup-title"
    >
      <div class="modal-header">
        <div class="row">
          <span class="stepup-icon" aria-hidden="true">
            <Icon name="shield" size={18} />
          </span>
          <h2 id="stepup-title">Passkey Verification Required</h2>
        </div>
        <button
          type="button"
          class="btn btn-ghost btn-icon"
          aria-label="Close dialog"
          disabled={busy}
          onclick={cancel}
        >
          <Icon name="x" size={16} />
        </button>
      </div>

      <p class="small stepup-reason">
        {reason}
      </p>

      <div class="stepup-note xs muted">
        Step-up elevates your active session briefly for credential setup, device enrollment,
        revocation, OAuth flows, QR pairing, and interactive coding PTY access.
      </div>

      {#if error}
        <div class="alert alert-err">
          <span class="alert-body">
            <Icon name="alert" size={15} />
            <span>{error}</span>
          </span>
        </div>
      {/if}

      <div class="modal-footer">
        <button type="button" class="btn" disabled={busy} onclick={cancel}>
          Cancel
        </button>
        <button type="button" class="btn btn-primary" disabled={busy} onclick={verify}>
          {#if busy}
            <span class="spinner" aria-hidden="true"></span>
            <span>Verifying…</span>
          {:else}
            <Icon name="shield-check" size={15} />
            <span>Verify with Passkey</span>
          {/if}
        </button>
      </div>
    </div>
  </div>
{/if}

<style>
  .stepup-icon {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 32px;
    height: 32px;
    border-radius: 8px;
    background: var(--auth-bg);
    border: 1px solid var(--auth-border);
    color: var(--auth-text);
    flex-shrink: 0;
  }

  .stepup-reason {
    margin: 0;
    color: var(--text-primary);
    line-height: 1.55;
  }

  .stepup-note {
    padding: 0.7rem 0.85rem;
    border-radius: var(--radius-sm);
    background: var(--bg-elevated);
    border: 1px solid var(--border-subtle);
    line-height: 1.5;
  }
</style>
