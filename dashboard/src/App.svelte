<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import AuthGate from './components/AuthGate.svelte';
  import Icon, { type IconName } from './components/Icon.svelte';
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

  interface NavItem {
    key: RouteKey;
    label: string;
    mobileLabel: string;
    icon: IconName;
    group: 'workspace' | 'system';
  }

  const NAV_ITEMS: ReadonlyArray<NavItem> = [
    { key: 'threads', label: 'Threads', mobileLabel: 'Threads', icon: 'threads', group: 'workspace' },
    { key: 'coding', label: 'Coding', mobileLabel: 'Coding', icon: 'coding', group: 'workspace' },
    { key: 'drafts', label: 'Drafts', mobileLabel: 'Drafts', icon: 'drafts', group: 'workspace' },
    { key: 'connections', label: 'Connections', mobileLabel: 'Connect', icon: 'connections', group: 'system' },
    { key: 'schedules', label: 'Schedules', mobileLabel: 'Schedules', icon: 'schedules', group: 'system' },
    { key: 'memory', label: 'Memory', mobileLabel: 'Memory', icon: 'memory', group: 'system' },
    { key: 'devices', label: 'Devices', mobileLabel: 'Devices', icon: 'devices', group: 'system' },
  ];

  const WORKSPACE_NAV = NAV_ITEMS.filter((i) => i.group === 'workspace');
  const SYSTEM_NAV = NAV_ITEMS.filter((i) => i.group === 'system');

  const MOBILE_PRIMARY_KEYS: ReadonlyArray<RouteKey> = ['threads', 'connections', 'coding', 'drafts'];
  const MOBILE_PRIMARY_NAV = MOBILE_PRIMARY_KEYS.map(
    (k) => NAV_ITEMS.find((i) => i.key === k) as NavItem
  );
  const MOBILE_MORE_KEYS: ReadonlyArray<RouteKey> = ['memory', 'schedules', 'devices'];
  const MOBILE_MORE_NAV = MOBILE_MORE_KEYS.map(
    (k) => NAV_ITEMS.find((i) => i.key === k) as NavItem
  );

  let authStatus = $state<AuthStatusResponse | null>(null);
  let bootError = $state<string | null>(null);
  let wsState = $state<WsConnectionState>('disconnected');
  let initialBootstrapToken = $state<string | null>(null);
  let stepUpUntilMs = $state<number | null>(null);
  let stepUpExpiryTimer: ReturnType<typeof setTimeout> | null = null;
  let moreSheetOpen = $state(false);

  // In-memory theme override (zero persistence; defaults to OS prefers-color-scheme)
  let themeOverride = $state<'dark' | 'light' | null>(null);
  let systemPrefersLight = $state(false);

  let effectiveTheme = $derived<'dark' | 'light'>(
    themeOverride ?? (systemPrefersLight ? 'light' : 'dark')
  );

  let parsedRoute = $state(parseHashRoute(typeof window !== 'undefined' ? window.location.hash : ''));

  let activeNavItem = $derived(
    NAV_ITEMS.find((i) => i.key === parsedRoute.route) ?? NAV_ITEMS[0]
  );

  let isMoreRouteActive = $derived(MOBILE_MORE_KEYS.includes(parsedRoute.route));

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
  let colorSchemeMedia: MediaQueryList | null = null;

  function applyThemeAttribute(mode: 'dark' | 'light' | null) {
    if (typeof document === 'undefined') return;
    if (mode === null) {
      delete document.documentElement.dataset.theme;
    } else {
      document.documentElement.dataset.theme = mode;
    }
  }

  function toggleTheme() {
    const next: 'dark' | 'light' = effectiveTheme === 'dark' ? 'light' : 'dark';
    themeOverride = next;
    applyThemeAttribute(next);
  }

  function clearAuthState() {
    dashboardWs.disconnect();
    scheduleStepUpExpiry(null);
    moreSheetOpen = false;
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
    moreSheetOpen = false;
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
    moreSheetOpen = false;
  }

  function onMediaChange(e: MediaQueryListEvent) {
    systemPrefersLight = e.matches;
  }

  function onWindowKeydown(e: KeyboardEvent) {
    if (e.key === 'Escape' && moreSheetOpen) {
      moreSheetOpen = false;
    }
  }

  onMount(() => {
    if (typeof window !== 'undefined' && typeof window.matchMedia === 'function') {
      colorSchemeMedia = window.matchMedia('(prefers-color-scheme: light)');
      systemPrefersLight = colorSchemeMedia.matches;
      colorSchemeMedia.addEventListener('change', onMediaChange);
    }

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
    window.addEventListener('keydown', onWindowKeydown);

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
    window.removeEventListener('keydown', onWindowKeydown);
    colorSchemeMedia?.removeEventListener('change', onMediaChange);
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
      <div class="row">
        <span class="brand-mark">&gt;_</span>
        <h1 class="boot-heading">Dashboard Unavailable</h1>
      </div>
      <div class="alert alert-err">
        <span class="alert-body">
          <Icon name="alert" size={16} />
          <span>{bootError}</span>
        </span>
      </div>
      <button type="button" class="btn btn-primary btn-lg" onclick={refreshAuthStatus}>
        <Icon name="refresh" size={15} />
        <span>Retry Connection</span>
      </button>
    </div>
  </div>
{:else if !authStatus}
  <div class="auth-wrap">
    <div class="auth-card boot-loading">
      <span class="brand-mark">&gt;_</span>
      <div class="row">
        <span class="spinner" aria-hidden="true"></span>
        <span class="secondary small">Checking Passkey session…</span>
      </div>
    </div>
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
    <!-- Desktop Left Sidebar -->
    <aside class="sidebar" aria-label="Dashboard navigation">
      <div class="sidebar-brand">
        <a class="brand" href="#/threads">
          <span class="brand-mark">&gt;_</span>
          <span>Hey Computer</span>
        </a>
        <span
          class="badge {wsState === 'connected'
            ? 'badge-ok'
            : wsState === 'connecting'
              ? 'badge-warn'
              : 'badge-err'}"
          title="Live WebSocket stream"
        >
          <span class="dot {wsState === 'connected' ? 'dot-pulse' : ''}"></span>
          {wsState === 'connected' ? 'Live' : wsState === 'connecting' ? 'Sync' : 'Offline'}
        </span>
      </div>

      <nav class="sidebar-nav" aria-label="Primary navigation">
        <div class="nav-group">
          <div class="nav-group-label">Workspace</div>
          {#each WORKSPACE_NAV as item (item.key)}
            <a
              class="nav-link {parsedRoute.route === item.key ? 'active' : ''}"
              href="#/{item.key}"
              aria-current={parsedRoute.route === item.key ? 'page' : undefined}
            >
              <Icon name={item.icon} size={16} />
              <span>{item.label}</span>
            </a>
          {/each}
        </div>

        <div class="nav-group">
          <div class="nav-group-label">System</div>
          {#each SYSTEM_NAV as item (item.key)}
            <a
              class="nav-link {parsedRoute.route === item.key ? 'active' : ''}"
              href="#/{item.key}"
              aria-current={parsedRoute.route === item.key ? 'page' : undefined}
            >
              <Icon name={item.icon} size={16} />
              <span>{item.label}</span>
            </a>
          {/each}
        </div>
      </nav>

      <div class="sidebar-footer">
        <button
          type="button"
          class="sidebar-action {effectiveStepUpActive ? 'is-active' : ''}"
          title="Passkey step-up verification status"
          onclick={() => {
            if (!effectiveStepUpActive) {
              void requestStepUpModal('Verify your Passkey to elevate this session for 5 minutes.');
            }
          }}
        >
          <span class="sidebar-action-left">
            <Icon name={effectiveStepUpActive ? 'shield-check' : 'shield'} size={15} />
            <span>{effectiveStepUpActive ? 'Session Verified' : 'Step-Up Passkey'}</span>
          </span>
          <span class="dot {effectiveStepUpActive ? 'dot-ok' : 'dot-warn'}"></span>
        </button>

        {#if pushStatus.supported && pushStatus.serverEnabled}
          <div class="push-control-row">
            <button
              type="button"
              class="sidebar-action {pushStatus.subscribed ? 'is-active' : ''}"
              disabled={pushBusy}
              title={pushStatus.subscribed ? 'Disable Web Push notifications' : 'Enable Web Push notifications'}
              onclick={togglePush}
            >
              <span class="sidebar-action-left">
                <Icon name={pushStatus.subscribed ? 'bell' : 'bell-off'} size={15} />
                <span>{pushStatus.subscribed ? 'Push Active' : 'Enable Push'}</span>
              </span>
              <span class="dot {pushStatus.subscribed ? 'dot-ok' : ''}"></span>
            </button>
            {#if pushStatus.subscribed}
              <button
                type="button"
                class="btn btn-ghost btn-sm"
                disabled={pushBusy}
                title="Send test push notification"
                onclick={handleTestPush}
              >
                Test
              </button>
            {/if}
          </div>
        {/if}

        <div class="sidebar-utility-row">
          <button
            type="button"
            class="btn btn-ghost btn-sm util-btn"
            title={effectiveTheme === 'dark' ? 'Switch to Warm Paper light theme' : 'Switch to Warm Ink dark theme'}
            onclick={toggleTheme}
          >
            <Icon name={effectiveTheme === 'dark' ? 'sun' : 'moon'} size={15} />
            <span>{effectiveTheme === 'dark' ? 'Light' : 'Dark'}</span>
          </button>

          <button type="button" class="btn btn-ghost btn-sm util-btn" onclick={handleLogout}>
            <Icon name="log-out" size={15} />
            <span>Sign Out</span>
          </button>
        </div>
      </div>
    </aside>

    <!-- Main Workspace Column -->
    <div class="workspace">
      <!-- Compact Mobile Top Header (<= 860px) -->
      <header class="mobile-topbar">
        <div class="mobile-topbar-left">
          <a class="brand" href="#/threads" aria-label="Hey Computer Home">
            <span class="brand-mark">&gt;_</span>
          </a>
          <span class="mobile-route-name">{activeNavItem.label}</span>
        </div>

        <div class="mobile-topbar-right">
          <span
            class="badge {wsState === 'connected'
              ? 'badge-ok'
              : wsState === 'connecting'
                ? 'badge-warn'
                : 'badge-err'}"
            title="Live WebSocket status"
          >
            <span class="dot {wsState === 'connected' ? 'dot-pulse' : ''}"></span>
            {wsState === 'connected' ? 'Live' : wsState === 'connecting' ? 'Sync' : 'Offline'}
          </span>

          <button
            type="button"
            class="btn btn-sm {effectiveStepUpActive ? 'mobile-verified-btn' : ''}"
            title="Passkey step-up verification status"
            onclick={() => {
              if (!effectiveStepUpActive) {
                void requestStepUpModal('Verify your Passkey to elevate this session for 5 minutes.');
              }
            }}
          >
            <Icon name={effectiveStepUpActive ? 'shield-check' : 'shield'} size={14} />
            <span>{effectiveStepUpActive ? 'Verified' : 'Step-Up'}</span>
          </button>
        </div>
      </header>

      <main class="main-content {parsedRoute.route === 'threads' ? 'is-wide' : ''}">
        {#if pushToast}
          <div class="alert alert-ok" style="margin-bottom: 1rem">
            <span class="alert-body">
              <Icon name="bell" size={15} />
              <span>{pushToast}</span>
            </span>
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
    </div>

    <!-- Mobile 5-Slot Ergonomic Bottom Nav Bar -->
    <nav class="mobile-nav" aria-label="Mobile navigation">
      {#each MOBILE_PRIMARY_NAV as item (item.key)}
        <a
          class="mobile-nav-link {parsedRoute.route === item.key ? 'active' : ''}"
          href="#/{item.key}"
          aria-current={parsedRoute.route === item.key ? 'page' : undefined}
        >
          <Icon name={item.icon} size={19} />
          <span>{item.mobileLabel}</span>
        </a>
      {/each}

      <button
        type="button"
        class="mobile-nav-link {isMoreRouteActive || moreSheetOpen ? 'active' : ''}"
        aria-expanded={moreSheetOpen}
        aria-controls="mobile-more-sheet"
        onclick={() => (moreSheetOpen = !moreSheetOpen)}
      >
        <Icon name="more" size={19} />
        <span>More</span>
      </button>
    </nav>

    <!-- Mobile "More" Navigation & Controls Sheet -->
    {#if moreSheetOpen}
      <div
        class="mobile-sheet-backdrop"
        role="presentation"
        onclick={(e) => {
          if (e.target === e.currentTarget) moreSheetOpen = false;
        }}
      >
        <div
          id="mobile-more-sheet"
          class="mobile-sheet"
          role="dialog"
          aria-modal="true"
          aria-label="More navigation and session controls"
        >
          <div class="row-between">
            <span class="section-kicker">System &amp; Session</span>
            <button
              type="button"
              class="btn btn-ghost btn-icon"
              aria-label="Close menu"
              onclick={() => (moreSheetOpen = false)}
            >
              <Icon name="x" size={16} />
            </button>
          </div>

          <div class="sheet-nav-grid">
            {#each MOBILE_MORE_NAV as item (item.key)}
              <a
                class="sheet-nav-tile {parsedRoute.route === item.key ? 'active' : ''}"
                href="#/{item.key}"
                onclick={() => (moreSheetOpen = false)}
              >
                <Icon name={item.icon} size={18} />
                <span>{item.label}</span>
              </a>
            {/each}
          </div>

          <div class="sheet-controls">
            {#if pushStatus.supported && pushStatus.serverEnabled}
              <div class="row">
                <button
                  type="button"
                  class="btn btn-sm"
                  style="flex: 1"
                  disabled={pushBusy}
                  onclick={togglePush}
                >
                  <Icon name={pushStatus.subscribed ? 'bell' : 'bell-off'} size={15} />
                  <span>{pushStatus.subscribed ? 'Disable Push' : 'Enable Push'}</span>
                </button>
                {#if pushStatus.subscribed}
                  <button
                    type="button"
                    class="btn btn-sm"
                    disabled={pushBusy}
                    onclick={handleTestPush}
                  >
                    Test Push
                  </button>
                {/if}
              </div>
            {/if}

            <div class="row">
              <button type="button" class="btn btn-sm" style="flex: 1" onclick={toggleTheme}>
                <Icon name={effectiveTheme === 'dark' ? 'sun' : 'moon'} size={15} />
                <span>{effectiveTheme === 'dark' ? 'Light Theme' : 'Dark Theme'}</span>
              </button>
              <button type="button" class="btn btn-danger btn-sm" style="flex: 1" onclick={handleLogout}>
                <Icon name="log-out" size={15} />
                <span>Sign Out</span>
              </button>
            </div>
          </div>
        </div>
      </div>
    {/if}
  </div>

  <StepUpModal
    open={stepUpOpen}
    reason={stepUpReason}
    onComplete={handleStepUpComplete}
  />
{/if}

<style>
  .boot-heading {
    margin: 0;
    font-size: 1.15rem;
    font-weight: 650;
  }

  .boot-loading {
    display: flex;
    flex-direction: column;
    align-items: center;
    gap: 0.9rem;
    padding: 2rem;
    text-align: center;
  }

  .push-control-row {
    display: flex;
    align-items: center;
    gap: 0.25rem;
  }

  .push-control-row .sidebar-action {
    flex: 1;
    min-width: 0;
  }

  .util-btn {
    flex: 1;
    justify-content: center;
  }

  .mobile-verified-btn {
    background: var(--ok-bg);
    border-color: var(--ok-border);
    color: var(--ok-text);
  }

  .sheet-nav-grid {
    display: grid;
    grid-template-columns: repeat(3, 1fr);
    gap: 0.55rem;
  }

  .sheet-nav-tile {
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 0.4rem;
    padding: 0.85rem 0.5rem;
    border-radius: var(--radius-md);
    background: var(--bg-elevated);
    border: 1px solid var(--border);
    color: var(--text-primary);
    font-size: 0.82rem;
    font-weight: 600;
    text-align: center;
  }

  .sheet-nav-tile:hover {
    text-decoration: none;
    background: var(--bg-hover);
  }

  .sheet-nav-tile.active {
    background: var(--accent-bg);
    border-color: var(--accent-border);
    color: var(--accent-text);
  }

  .sheet-controls {
    display: flex;
    flex-direction: column;
    gap: 0.55rem;
    padding-top: 0.65rem;
    border-top: 1px solid var(--border-subtle);
  }
</style>
