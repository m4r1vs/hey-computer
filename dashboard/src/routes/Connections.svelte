<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import Icon from '../components/Icon.svelte';
  import QrCode from '../components/QrCode.svelte';
  import {
    ApiError,
    cancelAgyLogin,
    cancelPlatformPair,
    finishAgyLogin,
    finishGoogleWorkspaceOAuth,
    generateTabletPairCode,
    getIntegrationsHealth,
    getStremioInstallUrl,
    registerTabletDevice,
    saveClaudeToken,
    saveSpotifyCredentials,
    startAgyLogin,
    startGoogleWorkspaceOAuth,
    startOAuth,
    startPlatformPair,
    startVpnGitlabLogin,
  } from '../lib/api';
  import {
    actionButtonLabel,
    parseGoogleWorkspacePasteInput,
    resolveConnectionAction,
    shouldShowGuideButton,
    stremioInstallLink,
  } from '../lib/connections';
  import {
    formatExpiryCountdown,
    formatRelativeTime,
    isSafeHttpUrl,
  } from '../lib/format';
  import type {
    GoogleWorkspaceOAuthMode,
    IntegrationGuide,
    IntegrationId,
    IntegrationState,
    IntegrationStatus,
    PairEvent,
  } from '../lib/types';
  import { startVisiblePolling } from '../lib/poll';

  interface Props {
    routeParams: URLSearchParams;
  }

  interface IntegrationGroup {
    id: string;
    label: string;
    items: IntegrationStatus[];
  }

  const MAX_SPOTIFY_FILE_BYTES = 16 * 1024;

  const GROUP_DEFS: ReadonlyArray<{ id: string; label: string; ids: ReadonlyArray<IntegrationId> }> = [
    { id: 'ai', label: 'Models & Coding', ids: ['agy', 'claude'] },
    { id: 'services', label: 'Connected Services', ids: ['google_workspace', 'linear', 'spotify', 'mcp_slack', 'stremio'] },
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

  // Google Workspace OAuth modal state (Web 1-click OR Desktop paste fallback)
  let gwModalOpen = $state(false);
  let gwBusy = $state(false);
  let gwLoginHint = $state('');
  let gwMode = $state<GoogleWorkspaceOAuthMode | null>(null);
  let gwAuthorizeUrl = $state<string | null>(null);
  let gwState = $state('');
  let gwPasteInput = $state('');
  let gwError = $state<string | null>(null);

  // Spotify credentials modal state
  let spotifyModalOpen = $state(false);
  let spotifyBusy = $state(false);
  let spotifyJson = $state('');
  let spotifyFileName = $state<string | null>(null);
  let spotifyError = $state<string | null>(null);

  // QR pairing modal state (WhatsApp / Signal)
  let qrModalPlatform = $state<'whatsapp' | 'signal' | null>(null);
  let qrStatus = $state<'starting' | 'qr' | 'paired' | 'error' | 'cancelled' | 'timeout'>('starting');
  let qrData = $state<string | null>(null);
  let qrMessage = $state<string>('Starting pairing helper…');
  let qrSecondsLeft = $state(120);
  let qrBusy = $state(false);
  let qrEventSource: EventSource | null = null;
  let qrCountdownTimer: ReturnType<typeof setInterval> | null = null;

  // Tablet pairing code modal state
  let tabletModalOpen = $state(false);
  let tabletBusy = $state(false);
  let tabletCode = $state<string | null>(null);
  let tabletError = $state<string | null>(null);

  // Tablet registration modal state (reMarkable / one-time code -> stdin)
  let tabletRegModalOpen = $state(false);
  let tabletRegBusy = $state(false);
  let tabletRegUrl = $state<string | null>(null);
  let tabletRegCode = $state('');
  let tabletRegError = $state<string | null>(null);

  // VPN / GitLab SSO login modal state (Option 1B socket helper)
  let vpnModalOpen = $state(false);
  let vpnBusy = $state(false);
  let vpnStatus = $state<'idle' | 'already_connected' | 'url'>('idle');
  let vpnAuthorizeUrl = $state<string | null>(null);
  let vpnError = $state<string | null>(null);
  let vpnGuide = $state<IntegrationGuide | null>(null);

  // Stremio install modal state. The address is a secret, so it is dropped on closing.
  const STREMIO_INSTALL_POLL_MS = 3_000;
  let stremioModalOpen = $state(false);
  let stremioUrl = $state<string | null>(null);
  let stremioLink = $state<string | null>(null);
  let stremioError = $state<string | null>(null);
  let stopStremioPolling: (() => void) | null = null;

  // Guided instructions modal state (Obsidian, Slack/MCP, or any card's Guide button)
  let guideModalOpen = $state(false);
  let guideModalName = $state('');
  let guideModalData = $state<IntegrationGuide | null>(null);

  // OAuth launch busy state
  let oauthBusyId = $state<string | null>(null);

  let clockTimer: ReturnType<typeof setInterval> | null = null;
  let stopPolling: (() => void) | null = null;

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
      void loadHealth(false, true);
    }
  });

  async function loadHealth(showSpinner = true, forceRefresh = false) {
    if (showSpinner) {
      refreshing = true;
    }
    error = null;
    try {
      const res = await getIntegrationsHealth(forceRefresh);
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
      await loadHealth(false, true);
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
      await loadHealth(false, true);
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

  // --- Google Workspace OAuth modal (Web 1-click + Desktop paste fallback) ---
  function openGoogleWorkspaceModal() {
    gwLoginHint = '';
    gwMode = null;
    gwAuthorizeUrl = null;
    gwState = '';
    gwPasteInput = '';
    gwError = null;
    gwBusy = false;
    gwModalOpen = true;
  }

  async function beginGoogleWorkspaceOAuth(event: SubmitEvent) {
    event.preventDefault();
    gwBusy = true;
    gwError = null;
    try {
      const res = await startGoogleWorkspaceOAuth(gwLoginHint);
      if (!isSafeHttpUrl(res.authorize_url)) {
        throw new Error('Server returned an invalid Google OAuth authorization URL.');
      }
      if (res.mode === 'web_callback') {
        window.location.assign(res.authorize_url);
        return;
      }
      gwMode = res.mode;
      gwAuthorizeUrl = res.authorize_url;
      gwState = res.state;
      gwPasteInput = '';
    } catch (err) {
      gwError =
        err instanceof ApiError || err instanceof Error
          ? err.message
          : 'Failed to start Google Workspace OAuth flow.';
    } finally {
      gwBusy = false;
    }
  }

  async function submitGoogleWorkspacePaste(event: SubmitEvent) {
    event.preventDefault();
    const trimmed = gwPasteInput.trim();
    if (!trimmed) return;
    gwBusy = true;
    gwError = null;
    try {
      const payload = parseGoogleWorkspacePasteInput(trimmed, gwState);
      await finishGoogleWorkspaceOAuth(payload);
      closeGoogleWorkspaceModal();
      toast = 'Google Workspace account authenticated and saved (0600).';
      await loadHealth(false, true);
    } catch (err) {
      gwError =
        err instanceof ApiError || err instanceof Error
          ? err.message
          : 'Failed to complete Google Workspace OAuth handshake.';
    } finally {
      gwBusy = false;
    }
  }

  function closeGoogleWorkspaceModal() {
    gwLoginHint = '';
    gwMode = null;
    gwAuthorizeUrl = null;
    gwState = '';
    gwPasteInput = '';
    gwError = null;
    gwBusy = false;
    gwModalOpen = false;
  }

  // --- Spotify credentials modal ---
  function openSpotifyModal() {
    spotifyJson = '';
    spotifyFileName = null;
    spotifyError = null;
    spotifyBusy = false;
    spotifyModalOpen = true;
  }

  function handleSpotifyFileSelect(event: Event) {
    const input = event.currentTarget as HTMLInputElement;
    const file = input.files?.[0];
    spotifyError = null;
    if (!file) return;
    if (file.size === 0 || file.size > MAX_SPOTIFY_FILE_BYTES) {
      spotifyError = `Selected file must be between 1 byte and ${MAX_SPOTIFY_FILE_BYTES} bytes.`;
      input.value = '';
      return;
    }
    const reader = new FileReader();
    reader.onload = () => {
      input.value = '';
      if (!spotifyModalOpen) return;
      if (typeof reader.result === 'string') {
        spotifyJson = reader.result;
        spotifyFileName = file.name;
      } else {
        spotifyError = 'Failed to read selected JSON file as text.';
      }
    };
    reader.onerror = () => {
      input.value = '';
      if (!spotifyModalOpen) return;
      spotifyError = 'Failed to read selected JSON file.';
    };
    reader.readAsText(file);
  }

  async function submitSpotifyCredentials(event: SubmitEvent) {
    event.preventDefault();
    const payload = spotifyJson.trim();
    if (!payload) return;
    spotifyBusy = true;
    spotifyError = null;
    try {
      await saveSpotifyCredentials(payload);
      closeSpotifyModal();
      toast = 'Spotify credentials saved with 0600 permissions.';
      await loadHealth(false, true);
    } catch (err) {
      spotifyError =
        err instanceof ApiError || err instanceof Error
          ? err.message
          : 'Failed to save Spotify credentials.';
    } finally {
      spotifyBusy = false;
    }
  }

  function closeSpotifyModal() {
    spotifyJson = '';
    spotifyFileName = null;
    spotifyError = null;
    spotifyBusy = false;
    spotifyModalOpen = false;
  }

  // --- OAuth launch (Linear MCP DCR / generic OAuth) ---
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
            void loadHealth(false, true);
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

  // --- Tablet registration modal (reMarkable / one-time code -> stdin) ---
  function openTabletRegisterModal(registerUrl: string | null) {
    tabletRegUrl = registerUrl;
    tabletRegCode = '';
    tabletRegError = null;
    tabletRegBusy = false;
    tabletRegModalOpen = true;
  }

  async function submitTabletRegistration(event: SubmitEvent) {
    event.preventDefault();
    const code = tabletRegCode.trim();
    if (!code) return;
    tabletRegBusy = true;
    tabletRegError = null;
    try {
      await registerTabletDevice(code);
      closeTabletRegisterModal();
      toast = 'Tablet device registered successfully.';
      await loadHealth(false, true);
    } catch (err) {
      tabletRegError =
        err instanceof ApiError || err instanceof Error
          ? err.message
          : 'Failed to register tablet device.';
    } finally {
      tabletRegBusy = false;
    }
  }

  function closeTabletRegisterModal() {
    tabletRegCode = '';
    tabletRegError = null;
    tabletRegBusy = false;
    tabletRegModalOpen = false;
  }

  // --- VPN / GitLab SSO modal (Option 1B) ---
  function openVpnLoginModal(guide: IntegrationGuide | undefined) {
    vpnStatus = 'idle';
    vpnAuthorizeUrl = null;
    vpnError = null;
    vpnBusy = false;
    vpnGuide = guide ?? null;
    vpnModalOpen = true;
  }

  async function triggerVpnLoginStart() {
    vpnBusy = true;
    vpnError = null;
    vpnAuthorizeUrl = null;
    vpnStatus = 'idle';
    try {
      const res = await startVpnGitlabLogin();
      if (res.status === 'already_connected') {
        vpnStatus = 'already_connected';
        toast = 'VPN session is already connected — health refreshed.';
        void loadHealth(false, true);
      } else if (res.status === 'url' && isSafeHttpUrl(res.authorize_url)) {
        vpnStatus = 'url';
        vpnAuthorizeUrl = res.authorize_url;
      } else {
        throw new Error('VPN helper returned an invalid SSO authorization URL.');
      }
    } catch (err) {
      vpnError =
        err instanceof ApiError || err instanceof Error
          ? err.message
          : 'Failed to start NetBird SSO login.';
    } finally {
      vpnBusy = false;
    }
  }

  function closeVpnLoginModal() {
    vpnStatus = 'idle';
    vpnAuthorizeUrl = null;
    vpnError = null;
    vpnBusy = false;
    vpnGuide = null;
    vpnModalOpen = false;
  }

  // --- Stremio install modal ---
  async function openStremioModal() {
    closeStremioModal();
    stremioModalOpen = true;
    try {
      const { url } = await getStremioInstallUrl();
      if (!stremioModalOpen) return;
      stremioLink = stremioInstallLink(url);
      if (!stremioLink) throw new Error('The server returned an invalid add-on address.');
      stremioUrl = url;
      window.location.assign(stremioLink);
      stopStremioPolling = startVisiblePolling(checkStremioInstalled, STREMIO_INSTALL_POLL_MS);
    } catch (err) {
      stremioError =
        err instanceof ApiError || err instanceof Error
          ? err.message
          : 'Failed to get the add-on address.';
    }
  }

  async function checkStremioInstalled() {
    await loadHealth(false, true);
    const item = integrations.find((it) => it.id === 'stremio');
    if (stremioModalOpen && item && item.action_kind !== 'stremio_install' && item.state !== 'offline') {
      closeStremioModal();
      toast = 'The watchlist is installed in Stremio.';
    }
  }

  function closeStremioModal() {
    stopStremioPolling?.();
    stopStremioPolling = null;
    stremioUrl = null;
    stremioLink = null;
    stremioError = null;
    stremioModalOpen = false;
  }

  // --- Guided Instructions modal ---
  function openGuideModal(item: IntegrationStatus) {
    if (!item.guide) return;
    guideModalName = item.name;
    guideModalData = item.guide;
    guideModalOpen = true;
  }

  function closeGuideModal() {
    guideModalOpen = false;
    guideModalName = '';
    guideModalData = null;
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
    const resolved = resolveConnectionAction(item);
    switch (resolved.kind) {
      case 'agy_login':
        void openAgyModal();
        break;
      case 'claude_token':
        openClaudeModal();
        break;
      case 'oauth':
        void launchOAuth(resolved.provider);
        break;
      case 'google_workspace_oauth':
        openGoogleWorkspaceModal();
        break;
      case 'spotify_credentials':
        openSpotifyModal();
        break;
      case 'qr_pair':
        void openQrPairModal(resolved.platform);
        break;
      case 'tablet_code':
        void openTabletModal();
        break;
      case 'tablet_register':
        openTabletRegisterModal(resolved.registerUrl);
        break;
      case 'vpn_login':
        openVpnLoginModal(item.guide);
        break;
      case 'stremio_install':
        void openStremioModal();
        break;
      case 'guided_help':
        openGuideModal(item);
        break;
      default:
        break;
    }
  }

  onMount(() => {
    void loadHealth(false, false);
    clockTimer = setInterval(() => {
      nowMs = Date.now();
    }, 1000);
    // No `refresh`: the server caches health for 10 s; a forced refresh re-probes external services.
    stopPolling = startVisiblePolling(() => loadHealth(false, false), 30_000);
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
    stopPolling?.();
    stopPolling = null;
    closeStremioModal();
    // Clear all sensitive in-memory credential / token / code buffers on unmount.
    agyCode = '';
    agyAuthorizeUrl = null;
    claudeToken = '';
    gwLoginHint = '';
    gwAuthorizeUrl = null;
    gwState = '';
    gwPasteInput = '';
    spotifyJson = '';
    spotifyFileName = null;
    tabletCode = null;
    tabletRegCode = '';
    vpnAuthorizeUrl = null;
    qrData = null;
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
      onclick={() => loadHealth(true, true)}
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
                    {#if shouldShowGuideButton(item)}
                      <button
                        type="button"
                        class="btn btn-ghost btn-sm"
                        onclick={() => openGuideModal(item)}
                      >
                        Guide
                      </button>
                    {/if}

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
                    {:else if item.action_kind !== 'none' && item.action_kind !== 'external_link'}
                      <button
                        type="button"
                        class="btn btn-sm {item.state === 'auth_required' || item.action_kind === 'stremio_install' ? 'btn-primary' : ''}"
                        disabled={oauthBusyId === item.id}
                        onclick={() => triggerAction(item)}
                      >
                        {#if item.action_kind === 'qr_pair' || item.action_kind === 'tablet_code'}
                          <Icon name="qr" size={13} />
                        {:else if item.action_kind === 'vpn_login'}
                          <Icon name="shield" size={13} />
                        {:else if item.action_kind === 'claude_token' || item.action_kind === 'spotify_credentials' || item.action_kind === 'tablet_register'}
                          <Icon name="key" size={13} />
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

      <p class="xs muted" style="margin: 0">
        Sign in with the opened link on any browser. Google will display a one-time authorization
        code — copy and paste it below to sign in Computer.
      </p>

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
              <button
                type="button"
                class="btn btn-ghost btn-sm"
                disabled={refreshing}
                onclick={() => loadHealth(true, true)}
              >
                <Icon name="refresh" size={13} />
                <span>Re-check Health</span>
              </button>
              <button type="button" class="btn" disabled={agyBusy} onclick={closeAgyModal}>
                Cancel
              </button>
              <button type="submit" class="btn btn-primary" disabled={agyBusy || !agyCode.trim()}>
                {agyBusy ? 'Submitting…' : 'Complete Login'}
              </button>
            </div>
          </form>
        </div>
      {:else}
        <div class="modal-footer">
          <button
            type="button"
            class="btn btn-sm"
            disabled={refreshing}
            onclick={() => loadHealth(true, true)}
          >
            <Icon name="refresh" size={13} />
            <span>Re-check Health</span>
          </button>
          <button type="button" class="btn" onclick={closeAgyModal}>Close</button>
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
        Generate a fresh token on a trusted workstation and paste it below. The token is written
        atomically with mode <code>0600</code> and never logged or echoed back.
      </p>

      <div class="field">
        <span class="field-label">Command to mint a token</span>
        <div class="cmd-row">
          <div class="code-box" style="flex: 1">claude setup-token</div>
          <button
            type="button"
            class="btn btn-sm"
            onclick={() => copyText('claude setup-token', 'command')}
          >
            <Icon name="copy" size={13} />
            <span>Copy</span>
          </button>
        </div>
      </div>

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
          <button
            type="button"
            class="btn btn-ghost btn-sm"
            disabled={refreshing}
            onclick={() => loadHealth(true, true)}
          >
            <Icon name="refresh" size={13} />
            <span>Re-check Health</span>
          </button>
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

<!-- Google Workspace OAuth Modal (Web 1-click + Desktop paste fallback) -->
{#if gwModalOpen}
  <div class="modal-backdrop" role="presentation">
    <div class="modal stack" role="dialog" aria-modal="true" aria-labelledby="gw-modal-title">
      <div class="modal-header">
        <h2 id="gw-modal-title">Connect Google Workspace Account</h2>
        <button
          type="button"
          class="btn btn-ghost btn-icon"
          aria-label="Close"
          onclick={closeGoogleWorkspaceModal}
        >
          <Icon name="x" size={16} />
        </button>
      </div>

      {#if gwError}
        <div class="alert alert-err">
          <span class="alert-body">
            <Icon name="alert" size={15} />
            <span>{gwError}</span>
          </span>
        </div>
      {/if}

      {#if gwMode !== 'paste_redirect'}
        <p class="small secondary" style="margin: 0">
          Authenticate a Google account for Gmail, Calendar, Contacts, Drive, and Tasks. Credentials
          are saved atomically with mode <code>0600</code>.
        </p>

        <form class="stack" onsubmit={beginGoogleWorkspaceOAuth}>
          <div class="field">
            <label for="gw-hint-input">Account Email Hint (optional)</label>
            <input
              id="gw-hint-input"
              class="input"
              type="email"
              autocomplete="off"
              spellcheck="false"
              placeholder="name@example.com (optional)"
              bind:value={gwLoginHint}
              disabled={gwBusy}
            />
            <span class="xs muted">
              Pre-selects the Google account on the sign-in screen; leave blank to choose in Google.
            </span>
          </div>

          <div class="modal-footer">
            <button
              type="button"
              class="btn btn-ghost btn-sm"
              disabled={refreshing}
              onclick={() => loadHealth(true, true)}
            >
              <Icon name="refresh" size={13} />
              <span>Re-check Health</span>
            </button>
            <button type="button" class="btn" disabled={gwBusy} onclick={closeGoogleWorkspaceModal}>
              Cancel
            </button>
            <button type="submit" class="btn btn-primary" disabled={gwBusy}>
              {gwBusy ? 'Starting…' : 'Connect Account'}
            </button>
          </div>
        </form>
      {:else}
        <div class="stack">
          <div class="field">
            <label for="gw-url-box">Step 1 — Open Google authorization URL</label>
            {#if gwAuthorizeUrl}
              <div id="gw-url-box" class="code-box">{gwAuthorizeUrl}</div>
              <div class="row">
                {#if isSafeHttpUrl(gwAuthorizeUrl)}
                  <a
                    class="btn btn-primary btn-sm"
                    href={gwAuthorizeUrl}
                    target="_blank"
                    rel="noopener noreferrer"
                  >
                    <span>Open Google Sign-In</span>
                    <Icon name="external" size={13} />
                  </a>
                {/if}
                <button
                  type="button"
                  class="btn btn-sm"
                  onclick={() => gwAuthorizeUrl && copyText(gwAuthorizeUrl, 'Google sign-in URL')}
                >
                  <Icon name="copy" size={13} />
                  <span>Copy URL</span>
                </button>
              </div>
            {/if}
          </div>

          <form class="stack" onsubmit={submitGoogleWorkspacePaste}>
            <div class="field">
              <label for="gw-paste-input">Step 2 — Paste redirected localhost URL</label>
              <span class="xs muted">
                After approving in Google, your browser will redirect to a
                <code>http://127.0.0.1:…/oauth2callback?…</code> address that fails to load — that
                is expected for Desktop OAuth clients. Copy the entire URL from the browser address
                bar and paste it below.
              </span>
              <input
                id="gw-paste-input"
                class="input mono"
                type="password"
                autocomplete="off"
                spellcheck="false"
                placeholder="http://127.0.0.1:18766/oauth2callback?state=…&code=…"
                bind:value={gwPasteInput}
                disabled={gwBusy}
                required
              />
            </div>

            <div class="modal-footer">
              <button
                type="button"
                class="btn btn-ghost btn-sm"
                disabled={refreshing}
                onclick={() => loadHealth(true, true)}
              >
                <Icon name="refresh" size={13} />
                <span>Re-check Health</span>
              </button>
              <button type="button" class="btn" disabled={gwBusy} onclick={closeGoogleWorkspaceModal}>
                Cancel
              </button>
              <button
                type="submit"
                class="btn btn-primary"
                disabled={gwBusy || !gwPasteInput.trim()}
              >
                {gwBusy ? 'Exchanging…' : 'Complete Connection'}
              </button>
            </div>
          </form>
        </div>
      {/if}
    </div>
  </div>
{/if}

<!-- Spotify Credentials Modal -->
{#if spotifyModalOpen}
  <div class="modal-backdrop" role="presentation">
    <div class="modal stack" role="dialog" aria-modal="true" aria-labelledby="spotify-modal-title">
      <div class="modal-header">
        <h2 id="spotify-modal-title">Upload Spotify Credentials</h2>
        <button
          type="button"
          class="btn btn-ghost btn-icon"
          aria-label="Close"
          onclick={closeSpotifyModal}
        >
          <Icon name="x" size={16} />
        </button>
      </div>

      <p class="small secondary" style="margin: 0">
        Upload or paste your librespot <code>credentials.json</code> from an authenticated
        <code>spotify-player</code> installation. Validated server-side and saved atomically with
        mode <code>0600</code>.
      </p>

      <p class="xs muted" style="margin: 0">
        Headless <code>spotify_player</code> needs both <code>credentials.json</code> (upload/paste
        below) and the Web API OAuth token (<code>*_token.json</code>, created via
        <code>spotify_player authenticate</code> on port <code>8989</code>).
      </p>

      <div class="field">
        <span class="field-label">Read credentials on your workstation</span>
        <div class="cmd-row">
          <div class="code-box" style="flex: 1">cat ~/.cache/spotify-player/credentials.json</div>
          <button
            type="button"
            class="btn btn-sm"
            onclick={() =>
              copyText('cat ~/.cache/spotify-player/credentials.json', 'credentials command')}
          >
            <Icon name="copy" size={13} />
            <span>Copy</span>
          </button>
        </div>
      </div>

      {#if spotifyError}
        <div class="alert alert-err">
          <span class="alert-body">
            <Icon name="alert" size={15} />
            <span>{spotifyError}</span>
          </span>
        </div>
      {/if}

      <form class="stack" onsubmit={submitSpotifyCredentials}>
        <div class="field">
          <label for="spotify-file-input">Pick credentials.json (client-side only)</label>
          <input
            id="spotify-file-input"
            class="input"
            type="file"
            accept=".json,application/json"
            disabled={spotifyBusy}
            onchange={handleSpotifyFileSelect}
          />
          {#if spotifyFileName}
            <span class="xs muted">Loaded: {spotifyFileName}</span>
          {/if}
        </div>

        <div class="field">
          <label for="spotify-json-input">Or paste credentials.json</label>
          <textarea
            id="spotify-json-input"
            class="textarea mono"
            rows={5}
            autocomplete="off"
            spellcheck="false"
            placeholder={'{"username":"...","auth_type":1,"auth_data":"..."}'}
            bind:value={spotifyJson}
            disabled={spotifyBusy}
            required
          ></textarea>
        </div>

        <div class="modal-footer">
          <button
            type="button"
            class="btn btn-ghost btn-sm"
            disabled={refreshing}
            onclick={() => loadHealth(true, true)}
          >
            <Icon name="refresh" size={13} />
            <span>Re-check Health</span>
          </button>
          <button type="button" class="btn" disabled={spotifyBusy} onclick={closeSpotifyModal}>
            Cancel
          </button>
          <button
            type="submit"
            class="btn btn-primary"
            disabled={spotifyBusy || !spotifyJson.trim()}
          >
            {spotifyBusy ? 'Saving…' : 'Save Credentials (0600)'}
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
        <button
          type="button"
          class="btn btn-ghost btn-sm"
          disabled={refreshing}
          onclick={() => loadHealth(true, true)}
        >
          <Icon name="refresh" size={13} />
          <span>Re-check Health</span>
        </button>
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
{#if stremioModalOpen}
  <div class="modal-backdrop" role="presentation">
    <div class="modal stack" role="dialog" aria-modal="true" aria-labelledby="stremio-modal-title">
      <div class="modal-header">
        <h2 id="stremio-modal-title">Add to Stremio</h2>
        <button
          type="button"
          class="btn btn-ghost btn-icon"
          aria-label="Close"
          onclick={closeStremioModal}
        >
          <Icon name="x" size={16} />
        </button>
      </div>

      {#if stremioError}
        <div class="alert alert-err">{stremioError}</div>
      {:else if stremioLink}
        <p class="secondary small">
          Click <strong>Install</strong> in Stremio. This closes by itself once the watchlist is
          installed, and your other devices get it through your Stremio account.
        </p>
        <p class="muted xs">
          If Stremio did not open, copy the address and add it in Stremio under Add-ons. Keep it
          private: whoever has it can change your watchlist.
        </p>
        <div class="modal-footer">
          <button
            type="button"
            class="btn btn-sm"
            onclick={() => stremioUrl && copyText(stremioUrl, 'add-on address')}
          >
            <Icon name="copy" size={13} />
            <span>Copy Address</span>
          </button>
          <a class="btn btn-primary btn-sm" href={stremioLink}>Open Stremio</a>
        </div>
      {:else}
        <div class="row secondary small" style="padding: 0.75rem 0">
          <span class="spinner" aria-hidden="true"></span>
          <span>Getting the add-on address…</span>
        </div>
      {/if}
    </div>
  </div>
{/if}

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
              class="btn btn-ghost btn-sm"
              disabled={refreshing}
              onclick={() => loadHealth(true, true)}
            >
              <Icon name="refresh" size={13} />
              <span>Re-check Health</span>
            </button>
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

<!-- Tablet / reMarkable Registration Modal -->
{#if tabletRegModalOpen}
  <div class="modal-backdrop" role="presentation">
    <div
      class="modal stack"
      role="dialog"
      aria-modal="true"
      aria-labelledby="tablet-reg-modal-title"
    >
      <div class="modal-header">
        <h2 id="tablet-reg-modal-title">Register Tablet Device</h2>
        <button
          type="button"
          class="btn btn-ghost btn-icon"
          aria-label="Close"
          onclick={closeTabletRegisterModal}
        >
          <Icon name="x" size={16} />
        </button>
      </div>

      {#if tabletRegError}
        <div class="alert alert-err">
          <span class="alert-body">
            <Icon name="alert" size={15} />
            <span>{tabletRegError}</span>
          </span>
        </div>
      {/if}

      <div class="field">
        <span class="field-label">Step 1 — Generate one-time device code</span>
        <p class="xs muted" style="margin: 0">
          Open the tablet registration portal to obtain an 8-letter one-time code, then paste it
          below. The code is piped strictly over stdin and never logged.
        </p>
        {#if isSafeHttpUrl(tabletRegUrl)}
          <div class="row" style="margin-top: 0.25rem">
            <a
              class="btn btn-sm"
              href={tabletRegUrl}
              target="_blank"
              rel="noopener noreferrer"
            >
              <span>Open reMarkable Connect</span>
              <Icon name="external" size={13} />
            </a>
          </div>
        {/if}
      </div>

      <form class="stack" onsubmit={submitTabletRegistration}>
        <div class="field">
          <label for="tablet-reg-code-input">Step 2 — Enter one-time registration code</label>
          <input
            id="tablet-reg-code-input"
            class="input mono"
            type="password"
            autocomplete="off"
            spellcheck="false"
            maxlength={64}
            placeholder="Paste 8-letter one-time code"
            bind:value={tabletRegCode}
            disabled={tabletRegBusy}
            required
          />
        </div>

        <div class="modal-footer">
          <button
            type="button"
            class="btn btn-ghost btn-sm"
            disabled={refreshing}
            onclick={() => loadHealth(true, true)}
          >
            <Icon name="refresh" size={13} />
            <span>Re-check Health</span>
          </button>
          <button
            type="button"
            class="btn"
            disabled={tabletRegBusy}
            onclick={closeTabletRegisterModal}
          >
            Cancel
          </button>
          <button
            type="submit"
            class="btn btn-primary"
            disabled={tabletRegBusy || !tabletRegCode.trim()}
          >
            {tabletRegBusy ? 'Registering…' : 'Register Device'}
          </button>
        </div>
      </form>
    </div>
  </div>
{/if}

<!-- VPN / GitLab NetBird SSO Modal (Option 1B) -->
{#if vpnModalOpen}
  <div class="modal-backdrop" role="presentation">
    <div class="modal stack" role="dialog" aria-modal="true" aria-labelledby="vpn-modal-title">
      <div class="modal-header">
        <h2 id="vpn-modal-title">VPN / GitLab SSO Login</h2>
        <button
          type="button"
          class="btn btn-ghost btn-icon"
          aria-label="Close"
          onclick={closeVpnLoginModal}
        >
          <Icon name="x" size={16} />
        </button>
      </div>

      <p class="small secondary" style="margin: 0">
        Request a single-use NetBird SSO login link from the server's narrow auth helper socket.
      </p>

      {#if vpnError}
        <div class="alert alert-err">
          <span class="alert-body">
            <Icon name="alert" size={15} />
            <span>{vpnError}</span>
          </span>
        </div>
      {/if}

      {#if vpnStatus === 'already_connected'}
        <div class="alert alert-ok">
          <span class="alert-body">
            <Icon name="check" size={15} />
            <span>Already connected — session refreshed.</span>
          </span>
        </div>
      {:else if vpnStatus === 'url' && vpnAuthorizeUrl}
        <div class="field">
          <span class="field-label">Complete NetBird SSO in your browser</span>
          <div class="code-box">{vpnAuthorizeUrl}</div>
          <div class="row">
            {#if isSafeHttpUrl(vpnAuthorizeUrl)}
              <a
                class="btn btn-primary btn-sm"
                href={vpnAuthorizeUrl}
                target="_blank"
                rel="noopener noreferrer"
              >
                <span>Open NetBird SSO</span>
                <Icon name="external" size={13} />
              </a>
            {/if}
            <button
              type="button"
              class="btn btn-sm"
              onclick={() => vpnAuthorizeUrl && copyText(vpnAuthorizeUrl, 'NetBird SSO URL')}
            >
              <Icon name="copy" size={13} />
              <span>Copy URL</span>
            </button>
          </div>
          <span class="xs muted">
            After approving in your SSO provider, click Re-check Health to confirm GitLab
            reachability.
          </span>
        </div>
      {/if}

      {#if vpnGuide}
        <details class="guide-fallback">
          <summary class="small secondary">SSH / Manual Fallback Instructions</summary>
          <div class="stack-sm" style="margin-top: 0.65rem">
            {#if vpnGuide.summary}
              <p class="xs muted" style="margin: 0">{vpnGuide.summary}</p>
            {/if}
            {#each vpnGuide.steps as step, idx (idx)}
              <div class="guide-step">
                <div class="guide-step-head">
                  <span class="badge badge-muted mono tabular">{idx + 1}</span>
                  <strong class="small">{step.title}</strong>
                </div>
                {#if step.detail}
                  <p class="xs secondary" style="margin: 0">{step.detail}</p>
                {/if}
                {#if step.command}
                  <div class="cmd-row">
                    <div class="code-box" style="flex: 1">{step.command}</div>
                    <button
                      type="button"
                      class="btn btn-sm"
                      onclick={() => step.command && copyText(step.command, 'command')}
                    >
                      <Icon name="copy" size={13} />
                      <span>Copy</span>
                    </button>
                  </div>
                {/if}
                {#if isSafeHttpUrl(step.url)}
                  <div>
                    <a
                      class="btn btn-sm"
                      href={step.url}
                      target="_blank"
                      rel="noopener noreferrer"
                    >
                      <span>Open Link</span>
                      <Icon name="external" size={13} />
                    </a>
                  </div>
                {/if}
              </div>
            {/each}
          </div>
        </details>
      {/if}

      <div class="modal-footer">
        <button
          type="button"
          class="btn btn-ghost btn-sm"
          disabled={refreshing}
          onclick={() => loadHealth(true, true)}
        >
          <Icon name="refresh" size={13} />
          <span>Re-check Health</span>
        </button>
        <button type="button" class="btn" disabled={vpnBusy} onclick={closeVpnLoginModal}>
          Close
        </button>
        <button
          type="button"
          class="btn btn-primary"
          disabled={vpnBusy}
          onclick={triggerVpnLoginStart}
        >
          {#if vpnBusy}
            <span class="spinner" aria-hidden="true"></span>
            <span>Contacting Helper…</span>
          {:else}
            <span>Start NetBird SSO Login</span>
          {/if}
        </button>
      </div>
    </div>
  </div>
{/if}

<!-- Guided Instructions Modal (Obsidian, Slack/MCP, and per-card Guides) -->
{#if guideModalOpen && guideModalData}
  <div class="modal-backdrop" role="presentation">
    <div class="modal stack" role="dialog" aria-modal="true" aria-labelledby="guide-modal-title">
      <div class="modal-header">
        <div>
          <h2 id="guide-modal-title">{guideModalData.title}</h2>
          {#if guideModalName}
            <span class="xs muted">{guideModalName}</span>
          {/if}
        </div>
        <button
          type="button"
          class="btn btn-ghost btn-icon"
          aria-label="Close"
          onclick={closeGuideModal}
        >
          <Icon name="x" size={16} />
        </button>
      </div>

      {#if guideModalData.summary}
        <p class="small secondary" style="margin: 0">{guideModalData.summary}</p>
      {/if}

      {#if guideModalData.steps.length > 0}
        <div class="stack-sm">
          {#each guideModalData.steps as step, idx (idx)}
            <div class="guide-step">
              <div class="guide-step-head">
                <span class="badge badge-muted mono tabular">{idx + 1}</span>
                <strong class="small">{step.title}</strong>
              </div>
              {#if step.detail}
                <p class="xs secondary" style="margin: 0">{step.detail}</p>
              {/if}
              {#if step.command}
                <div class="cmd-row">
                  <div class="code-box" style="flex: 1">{step.command}</div>
                  <button
                    type="button"
                    class="btn btn-sm"
                    onclick={() => step.command && copyText(step.command, 'command')}
                  >
                    <Icon name="copy" size={13} />
                    <span>Copy</span>
                  </button>
                </div>
              {/if}
              {#if isSafeHttpUrl(step.url)}
                <div>
                  <a
                    class="btn btn-sm"
                    href={step.url}
                    target="_blank"
                    rel="noopener noreferrer"
                  >
                    <span>Open Link</span>
                    <Icon name="external" size={13} />
                  </a>
                </div>
              {/if}
            </div>
          {/each}
        </div>
      {/if}

      <div class="modal-footer">
        <button
          type="button"
          class="btn btn-sm"
          disabled={refreshing}
          onclick={() => loadHealth(true, true)}
        >
          <Icon name="refresh" size={13} />
          <span>{refreshing ? 'Checking…' : 'Re-check Health'}</span>
        </button>
        <button type="button" class="btn btn-primary btn-sm" onclick={closeGuideModal}>
          Done
        </button>
      </div>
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

  .cmd-row {
    display: flex;
    align-items: center;
    gap: 0.45rem;
  }

  .guide-step {
    display: flex;
    flex-direction: column;
    gap: 0.45rem;
    padding: 0.7rem 0.85rem;
    border-radius: var(--radius-sm);
    background: var(--bg-elevated);
    border: 1px solid var(--border-subtle);
  }

  .guide-step-head {
    display: flex;
    align-items: center;
    gap: 0.5rem;
  }

  .guide-fallback {
    padding: 0.65rem 0.85rem;
    border-radius: var(--radius-sm);
    background: var(--bg-elevated);
    border: 1px solid var(--border-subtle);
  }

  .guide-fallback summary {
    cursor: pointer;
    font-weight: 600;
  }
</style>
