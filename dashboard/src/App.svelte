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
  import type { AuthStatusResponse } from './lib/types';
  import Connections from './routes/Connections.svelte';
  import Devices from './routes/Devices.svelte';

  interface NavItem {
    key: RouteKey;
    label: string;
    icon: IconName;
  }

  const NAV_ITEMS: ReadonlyArray<NavItem> = [
    { key: 'connections', label: 'Connections', icon: 'connections' },
    { key: 'devices', label: 'Devices', icon: 'devices' },
  ];

  let authStatus = $state<AuthStatusResponse | null>(null);
  let bootError = $state<string | null>(null);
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

  let effectiveStepUpActive = $derived(
    Boolean(authStatus?.step_up_active) &&
      (stepUpUntilMs === null || Date.now() < stepUpUntilMs)
  );

  // Global Step-Up modal promise bridge
  let stepUpOpen = $state(false);
  let stepUpReason = $state('Fresh Passkey verification is required for this privileged action.');
  let stepUpResolver: ((verified: boolean) => void) | null = null;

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
      }
    } catch (err) {
      bootError = err instanceof Error ? err.message : 'Unable to reach dashboard server.';
    }
  }

  async function handleLogout() {
    moreSheetOpen = false;
    await logout().catch(() => {});
    await refreshAuthStatus();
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
    const targetHash = window.location.hash || '#/connections';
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
        <a class="brand" href="#/connections">
          <span class="brand-mark">&gt;_</span>
          <span>Hey Computer</span>
        </a>
      </div>

      <nav class="sidebar-nav" aria-label="Primary navigation">
        <div class="nav-group">
          <div class="nav-group-label">System</div>
          {#each NAV_ITEMS as item (item.key)}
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
          <a class="brand" href="#/connections" aria-label="Hey Computer Home">
            <span class="brand-mark">&gt;_</span>
          </a>
          <span class="mobile-route-name">{activeNavItem.label}</span>
        </div>

        <div class="mobile-topbar-right">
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

      <main class="main-content">
        {#if parsedRoute.route === 'connections'}
          <Connections routeParams={parsedRoute.params} />
        {:else if parsedRoute.route === 'devices'}
          <Devices />
        {/if}
      </main>
    </div>

    <!-- Mobile 5-Slot Ergonomic Bottom Nav Bar -->
    <nav class="mobile-nav" aria-label="Mobile navigation">
      {#each NAV_ITEMS as item (item.key)}
        <a
          class="mobile-nav-link {parsedRoute.route === item.key ? 'active' : ''}"
          href="#/{item.key}"
          aria-current={parsedRoute.route === item.key ? 'page' : undefined}
        >
          <Icon name={item.icon} size={19} />
          <span>{item.label}</span>
        </a>
      {/each}

      <button
        type="button"
        class="mobile-nav-link {moreSheetOpen ? 'active' : ''}"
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

          <div class="sheet-controls">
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

  .util-btn {
    flex: 1;
    justify-content: center;
  }

  .mobile-verified-btn {
    background: var(--ok-bg);
    border-color: var(--ok-border);
    color: var(--ok-text);
  }

  .sheet-controls {
    display: flex;
    flex-direction: column;
    gap: 0.55rem;
  }
</style>
