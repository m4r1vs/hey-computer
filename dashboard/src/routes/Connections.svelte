<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import Icon from '../components/Icon.svelte';
  import QrCode from '../components/QrCode.svelte';
  import {
    ApiError,
    cancelAgyLogin,
    cancelPlatformPair,
    finishAgyLogin,
    generateTabletPairCode,
    getIntegrationsHealth,
    saveClaudeToken,
    startAgyLogin,
    startOAuth,
    startPlatformPair,
  } from '../lib/api';
  import {
    formatExpiryCountdown,
    formatRelativeTime,
    isSafeHttpUrl,
  } from '../lib/format';
  import type { IntegrationId, IntegrationState, IntegrationStatus, PairEvent } from '../lib/types';
  import { dashboardWs } from '../lib/ws';

  interface Props {
    routeParams: URLSearchParams;
  }

  interface IntegrationGroup {
    id: string;
    label: string;
    items: IntegrationStatus[];
  }

  const GROUP_DEFS: ReadonlyArray<{ id: string; label: string; ids: ReadonlyArray<IntegrationId> }> = [
    { id: 'ai', label: 'AI Agents & Models', ids: ['agy', 'claude'] },
    { id: 'services', label: 'Connected Services', ids: ['google_workspace', 'linear', 'spotify', 'mcp_slack'] },
    { id: 'bridges', label: 'Read-Only Messengers', ids: ['whatsapp', 'signal'] },
    { id: 'infra', label: 'Vault, Devices & Network', ids: ['obsidian', 'tablet', 'vpn_gitlab'] },
  ];

  let { routeParams }: Props = $props();

  let integrations = $state<IntegrationStatus[]>([]);
  let loading = $state(true);
  let refreshing = $state(false);
  let error = $state<string | null>(null);
  let toast = $state<string | null>(null);
  let nowMs = $state(Date.now());
  let filterMode = $state<'all' | 'attention' | 'ok'>('all');

  // Agy 2-step modal state
  let agyModalOpen = $state(false);
  let agyActive = $state(false);
  let agyBusy = $state(false);
  let agyAuthorizeUrl = $state<string | null>(null);
  let agyCode = $state('');
  let agyError = $state<string | null>(null);

  // Claude token modal state
  let claudeModalOpen = $state(false);
  let claudeBusy = $state(false);
  let claudeToken = $state('');
  let claudeError = $state<string | null>(null);

  // QR pairing modal state (WhatsApp / Signal)
  let qrModalPlatform = $state<'whatsapp' | 'signal' | null>(null);
  let qrStatus = $state<'starting' | 'qr' | 'paired' | 'error' | 'cancelled' | 'timeout'>('starting');
  let qrData = $state<string | null>(null);
  let qrMessage = $state<string>('Starting pairing helper…');
  let qrSecondsLeft = $state(120);
  let qrBusy = $state(false);
  let qrEventSource: EventSource | null = null;
  let qrCountdownTimer: ReturnType<typeof setInterval> | null = null;

  // Tablet pair code modal state
  let tabletModalOpen = $state(false);
  let tabletBusy = $state(false);
  let tabletCode = $state<string | null>(null);
  let tabletError = $state<string | null>(null);

  // OAuth launch busy state
  let oauthBusyId = $state<string | null>(null);

  let clockTimer: ReturnType<typeof setInterval> | null = null;
  let unsubWs: (() => void) | null = null;

  let counts = $derived.by(() => {
    let ok = 0;
    let attention = 0;
    let warn = 0;
    let offline = 0;
    for (const item of integrations) {
      if (item.state === 'ok') ok += 1;
      else if (item.state === 'auth_required') attention += 1;
      else if (item.state === 'warn') warn += 1;
      else if (item.state === 'offline') offline += 1;
    }
    return {
      total: integrations.length,
      ok,
      attention,
      warn,
      offline,
      needsCare: attention + warn + offline,
    };
  });

  let groupedIntegrations = $derived.by((): IntegrationGroup[] => {
    const filtered = integrations.filter((item) => {
      if (filterMode === 'ok') return item.state === 'ok';
      if (filterMode === 'attention') return item.state !== 'ok' && item.state !== 'unconfigured';
      return true;
    });

    const assigned = new Set<string>();
    const groups: IntegrationGroup[] = [];

    for (const def of GROUP_DEFS) {
      const matched = def.ids
        .map((id) => filtered.find((it) => it.id === id))
        .filter((it): it is IntegrationStatus => Boolean(it));
      for (const it of matched) assigned.add(it.id);
      if (matched.length > 0) {
        groups.push({ id: def.id, label: def.label, items: matched });
      }
    }

    const leftovers = filtered.filter((it) => !assigned.has(it.id));
    if (leftovers.length > 0) {
      groups.push({ id: 'other', label: 'Other Integrations', items: leftovers });
    }
    return groups;
  });

  $effect(() => {
    const oauthState = routeParams.get('oauth');
    const provider = routeParams.get('provider');
    if (oauthState === 'ok') {
      toast = provider
        ? `Connected ${provider.replace('_', ' ')} successfully.`
        : 'OAuth connection completed successfully.';
      try {
        window.history.replaceState(null, '', '#/connections');
      } catch {
        // Ignore history restrictions.
      }
      void loadHealth(false);
    }
  });

  async function loadHealth(showSpinner = true) {
    if (showSpinner) {
      refreshing = true;
    }
    error = null;
    try {
      const res = await getIntegrationsHealth();
      integrations = res.integrations;
      nowMs = Date.now();
    } catch (err) {
      error =
        err instanceof ApiError || err instanceof Error
          ? err.message
          : 'Failed to load integration health.';
    } finally {
      loading = false;
      refreshing = false;
    }
  }

  function stateBadgeClass(state: IntegrationState): string {
    switch (state) {
      case 'ok':
        return 'badge-ok';
      case 'warn':
        return 'badge-warn';
      case 'auth_required':
        return 'badge-auth';
      case 'offline':
        return 'badge-err';
      case 'unconfigured':
      default:
        return 'badge-muted';
    }
  }

  function cardAccentClass(state: IntegrationState): string {
    switch (state) {
      case 'auth_required':
        return 'accent-auth';
      case 'offline':
        return 'accent-err';
      case 'warn':
        return 'accent-warn';
      default:
        return '';
    }
  }

  function stateLabel(state: IntegrationState): string {
    switch (state) {
      case 'ok':
        return 'Healthy';
      case 'warn':
        return 'Warning';
      case 'auth_required':
        return 'Auth Required';
      case 'offline':
        return 'Offline';
      case 'unconfigured':
        return 'Unconfigured';
    }
  }

  // --- Agy login modal ---
  async function openAgyModal() {
    agyModalOpen = true;
    agyActive = true;
    agyAuthorizeUrl = null;
    agyCode = '';
    agyError = null;
    agyBusy = true;
    try {
      const res = await startAgyLogin();
      if (!agyModalOpen) {
        agyActive = false;
        void cancelAgyLogin().catch(() => {});
        return;
      }
      agyAuthorizeUrl = res.authorize_url;
    } catch (err) {
      agyActive = false;
      agyError =
        err instanceof ApiError || err instanceof Error
          ? err.message
          : 'Failed to start headless agy login.';
    } finally {
      agyBusy = false;
    }
  }

  async function submitAgyCode(event: SubmitEvent) {
    event.preventDefault();
    const code = agyCode.trim();
    if (!code) return;
    agyBusy = true;
    agyError = null;
    try {
      await finishAgyLogin(code);
      agyActive = false;
      agyCode = '';
      agyAuthorizeUrl = null;
      agyModalOpen = false;
      toast = 'Antigravity (agy) authentication completed.';
      await loadHealth(false);
    } catch (err) {
      agyError =
        err instanceof ApiError || err instanceof Error
          ? err.message
          : 'Failed to submit authorization code.';
    } finally {
      agyBusy = false;
    }
  }

  function closeAgyModal() {
    if (agyActive) {
      agyActive = false;
      void cancelAgyLogin().catch(() => {});
    }
    agyCode = '';
    agyAuthorizeUrl = null;
    agyError = null;
    agyModalOpen = false;
  }

  // --- Claude token modal ---
  function openClaudeModal() {
    claudeToken = '';
    claudeError = null;
    claudeModalOpen = true;
  }

  async function submitClaudeToken(event: SubmitEvent) {
    event.preventDefault();
    const token = claudeToken.trim();
    if (!token) return;
    claudeBusy = true;
    claudeError = null;
    try {
      await saveClaudeToken(token);
      claudeToken = '';
      claudeModalOpen = false;
      toast = 'Claude OAuth token saved with 0600 permissions.';
      await loadHealth(false);
    } catch (err) {
      claudeError =
        err instanceof ApiError || err instanceof Error
          ? err.message
          : 'Failed to save Claude OAuth token.';
    } finally {
      claudeBusy = false;
    }
  }

  function closeClaudeModal() {
    claudeToken = '';
    claudeError = null;
    claudeModalOpen = false;
  }

  // --- OAuth launch ---
  async function launchOAuth(provider: 'google_workspace' | 'linear' | 'spotify') {
    oauthBusyId = provider;
    error = null;
    try {
      const res = await startOAuth(provider);
      if (!isSafeHttpUrl(res.authorize_url)) {
        throw new Error('Server returned an invalid OAuth authorization URL.');
      }
      window.location.assign(res.authorize_url);
    } catch (err) {
      error =
        err instanceof ApiError || err instanceof Error
          ? err.message
          : `Failed to start ${provider} OAuth flow.`;
      oauthBusyId = null;
    }
  }

  // --- WhatsApp / Signal QR SSE pairing ---
  function cleanupQrResources() {
    if (qrEventSource) {
      qrEventSource.close();
      qrEventSource = null;
    }
    if (qrCountdownTimer !== null) {
      clearInterval(qrCountdownTimer);
      qrCountdownTimer = null;
    }
  }

  async function openQrPairModal(platform: 'whatsapp' | 'signal') {
    cleanupQrResources();
    qrModalPlatform = platform;
    qrStatus = 'starting';
    qrData = null;
    qrMessage = `Starting strictly read-only ${platform} pairing session…`;
    qrSecondsLeft = 120;
    qrBusy = true;

    try {
      await startPlatformPair(platform);
      qrCountdownTimer = setInterval(() => {
        qrSecondsLeft = Math.max(0, qrSecondsLeft - 1);
      }, 1000);

      const es = new EventSource(`/api/v1/integrations/${platform}/pair/stream`, {
        withCredentials: true,
      });
      qrEventSource = es;

      const handlePairEvent = (raw: string) => {
        let ev: PairEvent;
        try {
          ev = JSON.parse(raw) as PairEvent;
        } catch {
          return;
        }
        switch (ev.type) {
          case 'started':
            qrStatus = 'starting';
            qrMessage = `Waiting for QR payload from ${ev.platform} helper…`;
            break;
          case 'qr':
            qrStatus = 'qr';
            qrData = ev.data;
            qrMessage =
              platform === 'whatsapp'
                ? 'Open WhatsApp → Linked Devices → Link a Device and scan this QR code.'
                : 'Open Signal → Settings → Linked Devices and scan this QR code.';
            break;
          case 'paired':
            qrStatus = 'paired';
            qrData = null;
            qrMessage = ev.detail || `${platform} linked successfully.`;
            cleanupQrResources();
            toast = qrMessage;
            void loadHealth(false);
            break;
          case 'error':
            qrStatus = 'error';
            qrMessage = ev.message;
            cleanupQrResources();
            break;
          case 'cancelled':
            qrStatus = 'cancelled';
            qrMessage = 'Pairing cancelled.';
            cleanupQrResources();
            break;
          case 'timeout':
            qrStatus = 'timeout';
            qrMessage = 'Pairing timed out after 120 seconds.';
            cleanupQrResources();
            break;
        }
      };

      for (const name of ['started', 'qr', 'paired', 'error', 'cancelled', 'timeout']) {
        es.addEventListener(name, (e) => {
          handlePairEvent((e as MessageEvent).data);
        });
      }

      es.onerror = () => {
        if (qrStatus === 'starting' || qrStatus === 'qr') {
          qrStatus = 'error';
          qrMessage = 'Lost connection to pairing event stream.';
          cleanupQrResources();
        }
      };
    } catch (err) {
      qrStatus = 'error';
      qrMessage =
        err instanceof ApiError || err instanceof Error
          ? err.message
          : `Failed to start ${platform} pairing.`;
    } finally {
      qrBusy = false;
    }
  }

  async function cancelAndCloseQrModal() {
    const plat = qrModalPlatform;
    cleanupQrResources();
    if (plat && (qrStatus === 'starting' || qrStatus === 'qr')) {
      try {
        await cancelPlatformPair(plat);
      } catch {
        // Ignore cancel errors if already finished.
      }
    }
    qrData = null;
    qrModalPlatform = null;
  }

  // --- Tablet pairing code modal ---
  async function openTabletModal() {
    tabletModalOpen = true;
    tabletCode = null;
    tabletError = null;
    tabletBusy = true;
    try {
      const res = await generateTabletPairCode();
      tabletCode = res.code;
    } catch (err) {
      tabletError =
        err instanceof ApiError || err instanceof Error
          ? err.message
          : 'Failed to generate tablet pairing code.';
    } finally {
      tabletBusy = false;
    }
  }

  function closeTabletModal() {
    tabletCode = null;
    tabletError = null;
    tabletModalOpen = false;
  }

  async function copyText(text: string, label: string) {
    try {
      await navigator.clipboard.writeText(text);
      toast = `Copied ${label} to clipboard.`;
    } catch {
      error = `Unable to copy ${label} to clipboard.`;
    }
  }

  function triggerAction(item: IntegrationStatus) {
    switch (item.action_kind) {
      case 'agy_login':
        void openAgyModal();
        break;
      case 'claude_token':
        openClaudeModal();
        break;
      case 'oauth':
        if (
          item.id === 'google_workspace' ||
          item.id === 'linear' ||
          item.id === 'spotify'
        ) {
          void launchOAuth(item.id);
        }
        break;
      case 'qr_pair':
        if (item.id === 'whatsapp' || item.id === 'signal') {
          void openQrPairModal(item.id);
        }
        break;
      case 'tablet_code':
        void openTabletModal();
        break;
      default:
        break;
    }
  }

  function actionButtonLabel(item: IntegrationStatus): string {
    switch (item.action_kind) {
      case 'agy_login':
        return item.state === 'ok' ? 'Re-authenticate' : 'Login (No-Browser)';
      case 'claude_token':
        return 'Update Token';
      case 'oauth':
        return item.state === 'ok' ? 'Reconnect OAuth' : 'Connect OAuth';
      case 'qr_pair':
        return 'Pair via QR';
      case 'tablet_code':
        return 'Generate Pair Code';
      case 'external_link':
        return 'Open Sign-In';
      default:
        return '';
    }
  }

  onMount(() => {
    void loadHealth(false);
    clockTimer = setInterval(() => {
      nowMs = Date.now();
    }, 1000);
    unsubWs = dashboardWs.onDashboardEvent((ev) => {
      if (ev === 'health_changed') {
        void loadHealth(false);
      }
    });
  });

  onDestroy(() => {
    cleanupQrResources();
    if (agyActive) {
      agyActive = false;
      void cancelAgyLogin({ allowStepUpRetry: false }).catch(() => {});
    }
    if (qrModalPlatform && (qrStatus === 'starting' || qrStatus === 'qr')) {
      const plat = qrModalPlatform;
      qrModalPlatform = null;
      void cancelPlatformPair(plat, { allowStepUpRetry: false }).catch(() => {});
    }
    if (clockTimer !== null) clearInterval(clockTimer);
    unsubWs?.();
  });
</script>

<div class="stack-lg">
  <div class="page-header" style="margin-bottom: 0">
    <div>
      <h1 class="page-title">Connections</h1>
      <p class="page-subtitle">
        Live credential health, OAuth PKCE flows, read-only messenger bridges, and vault status.
      </p>
    </div>
    <button
      type="button"
      class="btn btn-sm"
      disabled={refreshing}
      onclick={() => loadHealth(true)}
    >
      <Icon name="refresh" size={14} />
      <span>{refreshing ? 'Refreshing…' : 'Refresh Health'}</span>
    </button>
  </div>

  {#if toast}
    <div class="alert alert-ok">
      <span class="alert-body">
        <Icon name="check" size={15} />
        <span>{toast}</span>
      </span>
      <button type="button" class="btn btn-ghost btn-sm" onclick={() => (toast = null)}>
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
      <p class="empty-card-title">Probing integrations…</p>
    </div>
  {:else}
    <!-- Health Summary & Filter Toolbar -->
    <div class="health-bar">
      <div class="health-metrics">
        <span class="badge badge-ok tabular">
          <span class="dot"></span>
          {counts.ok} Healthy
        </span>
        {#if counts.attention > 0}
          <span class="badge badge-auth tabular">
            <span class="dot"></span>
            {counts.attention} Auth Required
          </span>
        {/if}
        {#if counts.warn > 0}
          <span class="badge badge-warn tabular">
            <span class="dot"></span>
            {counts.warn} Warning
          </span>
        {/if}
        {#if counts.offline > 0}
          <span class="badge badge-err tabular">
            <span class="dot"></span>
            {counts.offline} Offline
          </span>
        {/if}
      </div>

      <div class="segmented" role="tablist" aria-label="Filter integrations by health">
        <button
          type="button"
          class="segmented-btn {filterMode === 'all' ? 'active' : ''}"
          onclick={() => (filterMode = 'all')}
        >
          All ({counts.total})
        </button>
        <button
          type="button"
          class="segmented-btn {filterMode === 'attention' ? 'active' : ''}"
          onclick={() => (filterMode = 'attention')}
        >
          Attention ({counts.needsCare})
        </button>
        <button
          type="button"
          class="segmented-btn {filterMode === 'ok' ? 'active' : ''}"
          onclick={() => (filterMode = 'ok')}
        >
          Healthy ({counts.ok})
        </button>
      </div>
    </div>

    {#if groupedIntegrations.length === 0}
      <div class="empty-card">
        <span class="empty-card-icon"><Icon name="check" size={18} /></span>
        <p class="empty-card-title">All clear</p>
        <p class="empty-card-desc">No integrations match the selected health filter.</p>
      </div>
    {:else}
      {#each groupedIntegrations as group (group.id)}
        <section class="stack">
          <div class="section-heading">
            <h2 class="section-kicker">{group.label}</h2>
            <span class="xs muted mono tabular">{group.items.length}</span>
          </div>

          <div class="card-grid">
            {#each group.items as item (item.id)}
              <article class="card integration-card {cardAccentClass(item.state)}">
                <div class="integration-top">
                  <div class="integration-title-col">
                    <strong class="card-title">{item.name}</strong>
                    {#if item.id === 'whatsapp' || item.id === 'signal'}
                      <span class="badge badge-cyan">Read-Only · SEC-9</span>
                    {/if}
                  </div>
                  <span class="badge {stateBadgeClass(item.state)}">
                    <span class="dot"></span>
                    {stateLabel(item.state)}
                  </span>
                </div>

                <p class="small secondary integration-summary">{item.summary}</p>

                <div class="integration-footer">
                  <div class="integration-meta xs muted tabular">
                    <span>Checked {formatRelativeTime(item.last_checked_ms, nowMs)}</span>
                    {#if formatExpiryCountdown(item.expires_at_ms, nowMs)}
                      <span class="mono">{formatExpiryCountdown(item.expires_at_ms, nowMs)}</span>
                    {/if}
                  </div>

                  <div class="row">
                    {#if item.action_kind === 'external_link' && isSafeHttpUrl(item.action_url)}
                      <a
                        class="btn btn-sm"
                        href={item.action_url}
                        target="_blank"
                        rel="noopener noreferrer"
                      >
                        <span>{actionButtonLabel(item)}</span>
                        <Icon name="external" size={13} />
                      </a>
                    {:else if item.action_kind !== 'none'}
                      <button
                        type="button"
                        class="btn btn-sm {item.state === 'auth_required' ? 'btn-primary' : ''}"
                        disabled={oauthBusyId === item.id}
                        onclick={() => triggerAction(item)}
                      >
                        {#if item.action_kind === 'qr_pair' || item.action_kind === 'tablet_code'}
                          <Icon name="qr" size={13} />
                        {/if}
                        <span>{oauthBusyId === item.id ? 'Redirecting…' : actionButtonLabel(item)}</span>
                      </button>
                    {/if}
                  </div>
                </div>
              </article>
            {/each}
          </div>
        </section>
      {/each}
    {/if}
  {/if}
</div>

<!-- Agy 2-Step Login Modal -->
{#if agyModalOpen}
  <div class="modal-backdrop" role="presentation">
    <div class="modal stack" role="dialog" aria-modal="true" aria-labelledby="agy-modal-title">
      <div class="modal-header">
        <h2 id="agy-modal-title">Antigravity (agy) Headless Login</h2>
        <button
          type="button"
          class="btn btn-ghost btn-icon"
          aria-label="Close"
          onclick={closeAgyModal}
        >
          <Icon name="x" size={16} />
        </button>
      </div>

      {#if agyError}
        <div class="alert alert-err">
          <span class="alert-body">
            <Icon name="alert" size={15} />
            <span>{agyError}</span>
          </span>
        </div>
      {/if}

      {#if agyBusy && !agyAuthorizeUrl}
        <div class="row secondary small" style="padding: 0.75rem 0">
          <span class="spinner" aria-hidden="true"></span>
          <span>Starting <code>agy login --no-browser</code> and waiting for URL…</span>
        </div>
      {:else if agyAuthorizeUrl}
        <div class="stack">
          <div class="field">
            <label for="agy-url-box">Step 1 — Open authorization URL</label>
            <div id="agy-url-box" class="code-box">{agyAuthorizeUrl}</div>
            <div class="row">
              {#if isSafeHttpUrl(agyAuthorizeUrl)}
                <a
                  class="btn btn-primary btn-sm"
                  href={agyAuthorizeUrl}
                  target="_blank"
                  rel="noopener noreferrer"
                >
                  <span>Open Sign-In Page</span>
                  <Icon name="external" size={13} />
                </a>
              {/if}
              <button
                type="button"
                class="btn btn-sm"
                onclick={() => agyAuthorizeUrl && copyText(agyAuthorizeUrl, 'authorization URL')}
              >
                <Icon name="copy" size={13} />
                <span>Copy URL</span>
              </button>
            </div>
          </div>

          <form class="stack" onsubmit={submitAgyCode}>
            <div class="field">
              <label for="agy-code-input">Step 2 — Paste authorization code</label>
              <input
                id="agy-code-input"
                class="input mono"
                type="password"
                autocomplete="off"
                spellcheck="false"
                placeholder="Paste code from browser"
                bind:value={agyCode}
                disabled={agyBusy}
                required
              />
            </div>
            <div class="modal-footer">
              <button type="button" class="btn" disabled={agyBusy} onclick={closeAgyModal}>
                Cancel
              </button>
              <button type="submit" class="btn btn-primary" disabled={agyBusy || !agyCode.trim()}>
                {agyBusy ? 'Submitting…' : 'Complete Login'}
              </button>
            </div>
          </form>
        </div>
      {/if}
    </div>
  </div>
{/if}

<!-- Claude Token Modal -->
{#if claudeModalOpen}
  <div class="modal-backdrop" role="presentation">
    <div class="modal stack" role="dialog" aria-modal="true" aria-labelledby="claude-modal-title">
      <div class="modal-header">
        <h2 id="claude-modal-title">Update Claude Code OAuth Token</h2>
        <button
          type="button"
          class="btn btn-ghost btn-icon"
          aria-label="Close"
          onclick={closeClaudeModal}
        >
          <Icon name="x" size={16} />
        </button>
      </div>

      <p class="small secondary" style="margin: 0">
        The token is written atomically with mode <code>0600</code> and never logged or echoed back.
      </p>

      {#if claudeError}
        <div class="alert alert-err">
          <span class="alert-body">
            <Icon name="alert" size={15} />
            <span>{claudeError}</span>
          </span>
        </div>
      {/if}

      <form class="stack" onsubmit={submitClaudeToken}>
        <div class="field">
          <label for="claude-token-input">Claude OAuth Token</label>
          <input
            id="claude-token-input"
            class="input mono"
            type="password"
            autocomplete="off"
            spellcheck="false"
            placeholder="Paste token"
            bind:value={claudeToken}
            disabled={claudeBusy}
            required
          />
        </div>
        <div class="modal-footer">
          <button type="button" class="btn" disabled={claudeBusy} onclick={closeClaudeModal}>
            Cancel
          </button>
          <button type="submit" class="btn btn-primary" disabled={claudeBusy || !claudeToken.trim()}>
            {claudeBusy ? 'Saving…' : 'Save Token'}
          </button>
        </div>
      </form>
    </div>
  </div>
{/if}

<!-- WhatsApp / Signal QR Pairing Modal -->
{#if qrModalPlatform}
  <div class="modal-backdrop" role="presentation">
    <div class="modal stack" role="dialog" aria-modal="true" aria-labelledby="qr-modal-title">
      <div class="modal-header">
        <div class="row">
          <h2 id="qr-modal-title">
            Pair {qrModalPlatform === 'whatsapp' ? 'WhatsApp' : 'Signal'}
          </h2>
          <span class="badge badge-cyan">Read-Only · SEC-9</span>
        </div>
        <button
          type="button"
          class="btn btn-ghost btn-icon"
          aria-label="Close"
          onclick={cancelAndCloseQrModal}
        >
          <Icon name="x" size={16} />
        </button>
      </div>

      <p class="xs muted" style="margin: 0">
        This linked-device bridge is strictly read-only (<code>SEC-9</code>) and never sends
        outgoing messages.
      </p>

      <div class="row-between small">
        <span class="secondary">{qrMessage}</span>
        {#if qrStatus === 'starting' || qrStatus === 'qr'}
          <span class="badge badge-warn mono tabular">{qrSecondsLeft}s</span>
        {/if}
      </div>

      {#if qrStatus === 'qr' && qrData}
        <div class="qr-center">
          <QrCode value={qrData} label="{qrModalPlatform} pairing QR code" sizePx={240} />
        </div>
      {:else if qrStatus === 'paired'}
        <div class="alert alert-ok">{qrMessage}</div>
      {:else if qrStatus === 'error' || qrStatus === 'timeout'}
        <div class="alert alert-err">{qrMessage}</div>
      {/if}

      <div class="modal-footer">
        {#if qrStatus === 'starting' || qrStatus === 'qr'}
          <button
            type="button"
            class="btn btn-danger"
            disabled={qrBusy}
            onclick={cancelAndCloseQrModal}
          >
            Cancel Pairing
          </button>
        {:else}
          <button
            type="button"
            class="btn"
            onclick={() => qrModalPlatform && openQrPairModal(qrModalPlatform)}
          >
            Retry
          </button>
          <button type="button" class="btn btn-primary" onclick={cancelAndCloseQrModal}>
            Done
          </button>
        {/if}
      </div>
    </div>
  </div>
{/if}

<!-- Tablet Pairing Code Modal -->
{#if tabletModalOpen}
  <div class="modal-backdrop" role="presentation">
    <div class="modal stack" role="dialog" aria-modal="true" aria-labelledby="tablet-modal-title">
      <div class="modal-header">
        <h2 id="tablet-modal-title">Tablet Pairing Code</h2>
        <button
          type="button"
          class="btn btn-ghost btn-icon"
          aria-label="Close"
          onclick={closeTabletModal}
        >
          <Icon name="x" size={16} />
        </button>
      </div>

      {#if tabletBusy}
        <div class="row secondary small" style="padding: 0.75rem 0">
          <span class="spinner" aria-hidden="true"></span>
          <span>Generating single-use tablet pairing code…</span>
        </div>
      {:else if tabletError}
        <div class="alert alert-err">{tabletError}</div>
      {:else if tabletCode}
        <div class="stack" style="align-items: center">
          <div class="code-box tablet-code">{tabletCode}</div>
          <QrCode value={tabletCode} label="Tablet pairing code QR" sizePx={200} />
          <div class="modal-footer" style="width: 100%">
            <button
              type="button"
              class="btn btn-sm"
              onclick={() => tabletCode && copyText(tabletCode, 'pairing code')}
            >
              <Icon name="copy" size={13} />
              <span>Copy Code</span>
            </button>
            <button type="button" class="btn btn-primary btn-sm" onclick={closeTabletModal}>
              Done
            </button>
          </div>
        </div>
      {/if}
    </div>
  </div>
{/if}

<style>
  .health-bar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 0.75rem;
    padding: 0.75rem 1rem;
    border-radius: var(--radius-md);
    background: var(--bg-surface);
    border: 1px solid var(--border);
  }

  .health-metrics {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.45rem;
  }

  .integration-card {
    display: flex;
    flex-direction: column;
    justify-content: space-between;
    gap: 0.75rem;
    border-left: 3px solid var(--border);
    transition: border-color 140ms var(--ease);
  }

  .integration-card.accent-auth {
    border-left-color: var(--auth);
  }

  .integration-card.accent-err {
    border-left-color: var(--err);
  }

  .integration-card.accent-warn {
    border-left-color: var(--warn);
  }

  .integration-top {
    display: flex;
    align-items: flex-start;
    justify-content: space-between;
    gap: 0.6rem;
  }

  .integration-title-col {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.45rem;
    min-width: 0;
  }

  .card-title {
    font-size: 0.96rem;
    font-weight: 650;
    letter-spacing: -0.01em;
    color: var(--text-primary);
  }

  .integration-summary {
    margin: 0;
    line-height: 1.5;
    flex: 1;
  }

  .integration-footer {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 0.6rem;
    padding-top: 0.7rem;
    border-top: 1px solid var(--border-subtle);
  }

  .integration-meta {
    display: flex;
    flex-direction: column;
    gap: 0.12rem;
  }

  .qr-center {
    display: flex;
    justify-content: center;
    padding: 0.5rem 0;
  }

  .tablet-code {
    font-size: 1.35rem;
    font-weight: 700;
    letter-spacing: 0.1em;
    text-align: center;
    width: 100%;
  }
</style>
