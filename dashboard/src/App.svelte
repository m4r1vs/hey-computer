<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import AuthGate from './components/AuthGate.svelte';
  import StepUpModal from './components/StepUpModal.svelte';
  import {
    getAuthStatus,
    logout,
    setStepUpActiveListener,
    setStepUpHandler,
    setStepUpUntilListener,
    setUnauthenticatedHandler,
  } from './lib/api';
  import { parseHashRoute, type RouteKey } from './lib/format';
  import {
    disablePushNotifications,
    enablePushNotifications,
    getPushStatus,
    registerServiceWorker,
    triggerTestPush,
    type PushStatus,
  } from './lib/push';
  import type { AuthStatusResponse } from './lib/types';
  import { dashboardWs, type WsConnectionState } from './lib/ws';
  import Coding from './routes/Coding.svelte';
  import Connections from './routes/Connections.svelte';
  import Devices from './routes/Devices.svelte';
  import Drafts from './routes/Drafts.svelte';
  import Memory from './routes/Memory.svelte';
  import Schedules from './routes/Schedules.svelte';
  import Threads from './routes/Threads.svelte';

  const NAV_ITEMS: ReadonlyArray<{ key: RouteKey; label: string; shortLabel: string }> = [
    { key: 'threads', label: 'Threads', shortLabel: 'Threads' },
    { key: 'connections', label: 'Connections', shortLabel: 'Connect' },
    { key: 'coding', label: 'Coding', shortLabel: 'Coding' },
    { key: 'memory', label: 'Memory', shortLabel: 'Memory' },
    { key: 'schedules', label: 'Schedules', shortLabel: 'Sched' },
    { key: 'drafts', label: 'Drafts', shortLabel: 'Drafts' },
    { key: 'devices', label: 'Devices', shortLabel: 'Devices' },
  ];

  let authStatus = $state<AuthStatusResponse | null>(null);
  let bootError = $state<string | null>(null);
  let wsState = $state<WsConnectionState>('disconnected');
  let initialBootstrapToken = $state<string | null>(null);
  let stepUpUntilMs = $state<number | null>(null);
  let stepUpExpiryTimer: ReturnType<typeof setTimeout> | null = null;

  let parsedRoute = $state(parseHashRoute(typeof window !== 'undefined' ? window.location.hash : ''));

  let effectiveStepUpActive = $derived(
    Boolean(authStatus?.step_up_active) &&
      (stepUpUntilMs === null || Date.now() < stepUpUntilMs)
  );

  // Global Step-Up modal promise bridge
  let stepUpOpen = $state(false);
  let stepUpReason = $state('Fresh Passkey verification is required for this privileged action.');
  let stepUpResolver: ((verified: boolean) => void) | null = null;

  // Web Push UI state
  let pushStatus = $state<PushStatus>({
    supported: false,
    serverEnabled: false,
    permission: 'unsupported',
    subscribed: false,
  });
  let pushBusy = $state(false);
  let pushToast = $state<string | null>(null);

  let unsubWsState: (() => void) | null = null;
  let unsubWsUnauthorized: (() => void) | null = null;

  function clearAuthState() {
    dashboardWs.disconnect();
    scheduleStepUpExpiry(null);
    if (authStatus) {
      authStatus = {
        ...authStatus,
        authenticated: false,
        step_up_active: false,
        step_up_until_ms: undefined,
        csrf_token: undefined,
      };
    }
  }

  function scheduleStepUpExpiry(untilMs: number | null) {
    if (stepUpExpiryTimer !== null) {
      clearTimeout(stepUpExpiryTimer);
      stepUpExpiryTimer = null;
    }
    stepUpUntilMs = untilMs;
    if (untilMs !== null) {
      const remaining = untilMs - Date.now();
      if (remaining <= 0) {
        stepUpUntilMs = null;
        if (authStatus) {
          authStatus = { ...authStatus, step_up_active: false };
        }
      } else {
        stepUpExpiryTimer = setTimeout(() => {
          stepUpExpiryTimer = null;
          stepUpUntilMs = null;
          if (authStatus) {
            authStatus = { ...authStatus, step_up_active: false };
          }
        }, Math.min(remaining + 25, 2_147_483_000));
      }
    }
  }

  function requestStepUpModal(reason?: string): Promise<boolean> {
    if (reason) {
      stepUpReason = reason;
    } else {
      stepUpReason = 'Fresh Passkey verification is required for this privileged action.';
    }
    stepUpOpen = true;
    return new Promise<boolean>((resolve) => {
      stepUpResolver = resolve;
    });
  }

  function handleStepUpComplete(verified: boolean) {
    stepUpOpen = false;
    if (verified && authStatus) {
      authStatus = { ...authStatus, step_up_active: true };
    }
    const resolve = stepUpResolver;
    stepUpResolver = null;
    resolve?.(verified);
  }

  async function refreshAuthStatus() {
    bootError = null;
    try {
      const st = await getAuthStatus();
      authStatus = st;
      scheduleStepUpExpiry(st.step_up_active ? (st.step_up_until_ms ?? null) : null);
      if (st.authenticated) {
        // Clear any bootstrap token immediately once authenticated.
        initialBootstrapToken = null;
        dashboardWs.connect();
        pushStatus = await getPushStatus();
      } else {
        dashboardWs.disconnect();
      }
    } catch (err) {
      bootError = err instanceof Error ? err.message : 'Unable to reach dashboard server.';
    }
  }

  async function handleLogout() {
    dashboardWs.disconnect();
    await logout().catch(() => {});
    await refreshAuthStatus();
  }

  async function togglePush() {
    pushBusy = true;
    pushToast = null;
    try {
      if (pushStatus.subscribed) {
        pushStatus = await disablePushNotifications();
        pushToast = 'Web Push disabled for this browser.';
      } else {
        pushStatus = await enablePushNotifications();
        pushToast = 'Web Push notifications enabled.';
      }
    } catch (err) {
      pushToast = err instanceof Error ? err.message : 'Web Push update failed.';
    } finally {
      pushBusy = false;
    }
  }

  async function handleTestPush() {
    pushBusy = true;
    pushToast = null;
    try {
      const delivered = await triggerTestPush();
      pushToast =
        delivered > 0
          ? `Sent test notification to ${delivered} subscription(s).`
          : 'No active push subscriptions received the test notification.';
    } catch (err) {
      pushToast = err instanceof Error ? err.message : 'Test push failed.';
    } finally {
      pushBusy = false;
    }
  }

  function onHashChange() {
    parsedRoute = parseHashRoute(window.location.hash);
  }

  onMount(() => {
    // Capture `?bootstrap=` into component memory and strip query params BEFORE
    // touching the hash or calling getAuthStatus(), so the single-use token
    // NEVER lands in browser history via a hash-assignment push.
    const searchParams = new URLSearchParams(window.location.search);
    const boot = searchParams.get('bootstrap');
    if (boot && boot.trim()) {
      initialBootstrapToken = boot.trim();
    }
    const targetHash = window.location.hash || '#/threads';
    if (window.location.search || !window.location.hash) {
      try {
        window.history.replaceState(null, '', window.location.pathname + targetHash);
      } catch {
        // Ignore history restrictions.
      }
    }
    parsedRoute = parseHashRoute(targetHash);
    window.addEventListener('hashchange', onHashChange);

    setStepUpHandler(() => requestStepUpModal());
    setStepUpActiveListener((active) => {
      if (authStatus) {
        authStatus = { ...authStatus, step_up_active: active };
      }
      if (!active) {
        scheduleStepUpExpiry(null);
      }
    });
    setStepUpUntilListener((untilMs) => {
      scheduleStepUpExpiry(untilMs);
    });
    setUnauthenticatedHandler(clearAuthState);

    unsubWsState = dashboardWs.onStateChange((state) => {
      wsState = state;
    });
    unsubWsUnauthorized = dashboardWs.onUnauthorized(clearAuthState);

    void registerServiceWorker();
    void refreshAuthStatus();
  });

  onDestroy(() => {
    window.removeEventListener('hashchange', onHashChange);
    if (stepUpExpiryTimer !== null) {
      clearTimeout(stepUpExpiryTimer);
      stepUpExpiryTimer = null;
    }
    setStepUpHandler(null);
    setStepUpActiveListener(null);
    setStepUpUntilListener(null);
    setUnauthenticatedHandler(null);
    unsubWsState?.();
    unsubWsUnauthorized?.();
    dashboardWs.disconnect();
  });
</script>

{#if bootError}
  <div class="auth-wrap">
    <div class="auth-card stack">
      <h1 style="margin: 0; font-size: 1.15rem">Dashboard Unavailable</h1>
      <div class="alert alert-err">{bootError}</div>
      <button type="button" class="btn btn-primary" onclick={refreshAuthStatus}>Retry</button>
    </div>
  </div>
{:else if !authStatus}
  <div class="auth-wrap">
    <div class="auth-card muted">Checking Passkey session…</div>
  </div>
{:else if !authStatus.authenticated}
  <AuthGate
    status={authStatus}
    {initialBootstrapToken}
    onBootstrapTokenConsumed={() => (initialBootstrapToken = null)}
    onAuthenticated={refreshAuthStatus}
  />
{:else}
  <div class="shell">
    <header class="topbar">
      <div class="topbar-left">
        <a class="brand" href="#/threads">
          <span class="brand-mark">&gt;_</span>
          <span class="hide-mobile">Hey Computer</span>
        </a>

        <nav class="desktop-nav" aria-label="Primary navigation">
          {#each NAV_ITEMS as item (item.key)}
            <a
              class="nav-link {parsedRoute.route === item.key ? 'active' : ''}"
              href="#/{item.key}"
            >
              {item.label}
            </a>
          {/each}
        </nav>
      </div>

      <div class="topbar-right">
        <span class="pill" title="Live WebSocket status">
          <span
            class="dot {wsState === 'connected'
              ? 'dot-ok'
              : wsState === 'connecting'
                ? 'dot-warn'
                : 'dot-err'}"
          ></span>
          <span class="hide-mobile">
            {wsState === 'connected' ? 'Live' : wsState === 'connecting' ? 'Syncing' : 'Offline'}
          </span>
        </span>

        <button
          type="button"
          class="pill pill-btn"
          title="Passkey step-up verification status"
          onclick={() => {
            if (!effectiveStepUpActive) {
              void requestStepUpModal('Verify your Passkey to elevate this session for 5 minutes.');
            }
          }}
        >
          <span class="dot {effectiveStepUpActive ? 'dot-ok' : 'dot-warn'}"></span>
          <span>{effectiveStepUpActive ? 'Verified' : 'Step-Up'}</span>
        </button>

        {#if pushStatus.supported && pushStatus.serverEnabled}
          <button
            type="button"
            class="pill pill-btn"
            disabled={pushBusy}
            title={pushStatus.subscribed ? 'Disable Web Push notifications' : 'Enable Web Push notifications'}
            onclick={togglePush}
          >
            <span class="dot {pushStatus.subscribed ? 'dot-ok' : ''}"></span>
            <span>{pushStatus.subscribed ? 'Push On' : 'Push Off'}</span>
          </button>

          {#if pushStatus.subscribed}
            <button
              type="button"
              class="btn btn-ghost btn-sm hide-mobile"
              disabled={pushBusy}
              onclick={handleTestPush}
            >
              Test Push
            </button>
          {/if}
        {/if}

        <button type="button" class="btn btn-ghost btn-sm" onclick={handleLogout}>
          Logout
        </button>
      </div>
    </header>

    <main class="main-content">
      {#if pushToast}
        <div class="alert alert-ok" style="margin-bottom: 0.85rem">
          <span>{pushToast}</span>
          <button type="button" class="btn btn-ghost btn-sm" onclick={() => (pushToast = null)}>
            Dismiss
          </button>
        </div>
      {/if}

      {#if parsedRoute.route === 'connections'}
        <Connections routeParams={parsedRoute.params} />
      {:else if parsedRoute.route === 'threads'}
        <Threads initialThreadId={parsedRoute.threadId} />
      {:else if parsedRoute.route === 'coding'}
        <Coding stepUpActive={effectiveStepUpActive} {stepUpUntilMs} />
      {:else if parsedRoute.route === 'memory'}
        <Memory />
      {:else if parsedRoute.route === 'schedules'}
        <Schedules />
      {:else if parsedRoute.route === 'drafts'}
        <Drafts />
      {:else if parsedRoute.route === 'devices'}
        <Devices />
      {/if}
    </main>

    <nav class="mobile-nav" aria-label="Mobile navigation">
      {#each NAV_ITEMS as item (item.key)}
        <a
          class="mobile-nav-link {parsedRoute.route === item.key ? 'active' : ''}"
          href="#/{item.key}"
        >
          {item.shortLabel}
        </a>
      {/each}
    </nav>
  </div>

  <StepUpModal
    open={stepUpOpen}
    reason={stepUpReason}
    onComplete={handleStepUpComplete}
  />
{/if}
