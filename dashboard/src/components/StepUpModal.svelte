<script lang="ts">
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
</script>

{#if open}
  <div class="modal-backdrop" role="presentation">
    <div
      class="modal stack"
      role="dialog"
      aria-modal="true"
      aria-labelledby="stepup-title"
    >
      <div class="modal-header">
        <h2 id="stepup-title">Passkey Verification Required</h2>
        <button type="button" class="btn btn-ghost btn-sm" disabled={busy} onclick={cancel}>
          Close
        </button>
      </div>

      <p class="muted small" style="margin: 0">
        {reason}
      </p>
      <p class="xs dim" style="margin: 0">
        Step-up elevates your active session briefly for credential setup, device enrollment,
        revocation, OAuth flows, QR pairing, and interactive coding PTY access.
      </p>

      {#if error}
        <div class="alert alert-err">{error}</div>
      {/if}

      <div class="row" style="justify-content: flex-end; margin-top: 0.25rem">
        <button type="button" class="btn" disabled={busy} onclick={cancel}>
          Cancel
        </button>
        <button type="button" class="btn btn-primary" disabled={busy} onclick={verify}>
          {busy ? 'Verifying…' : 'Verify with Passkey'}
        </button>
      </div>
    </div>
  </div>
{/if}
