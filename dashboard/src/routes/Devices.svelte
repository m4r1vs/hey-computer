<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
  import Icon from '../components/Icon.svelte';
  import QrCode from '../components/QrCode.svelte';
  import {
    ApiError,
    createEnrollToken,
    listAudit,
    listDevices,
    revokeDevice,
    rpc,
  } from '../lib/api';
  import {
    formatDurationSeconds,
    formatExpiryCountdown,
    formatRelativeTime,
    formatTimestamp,
    shortFingerprint,
  } from '../lib/format';
  import type {
    AuditEvent,
    AuditOutcome,
    DeviceRecord,
    DeviceRole,
    EnrollTokenResponse,
    HostSummary,
    NodeCapabilities,
  } from '../lib/types';
  import { dashboardWs } from '../lib/ws';

  const ALL_CAPABILITIES = [
    'gather_context',
    'present',
    'dismiss',
    'clipboard_copy',
    'open_url',
    'open_viewer',
    'exec',
    'tts',
    'coding',
  ] as const;

  let devices = $state<DeviceRecord[]>([]);
  let hosts = $state<HostSummary[]>([]);
  let auditEvents = $state<AuditEvent[]>([]);
  let loading = $state(true);
  let error = $state<string | null>(null);
  let notice = $state<string | null>(null);
  let revokingId = $state<string | null>(null);

  // Audit filters
  let auditOutcomeFilter = $state<'all' | AuditOutcome>('all');
  let auditQuery = $state('');

  // Enroll Token modal
  let enrollModalOpen = $state(false);
  let enrollName = $state('');
  let enrollRole = $state<DeviceRole>('host_node');
  let enrollCaps = $state<string[]>(['gather_context', 'present', 'dismiss', 'coding']);
  let enrollTtlSecs = $state(600);
  let enrollBusy = $state(false);
  let enrollError = $state<string | null>(null);
  let enrollResult = $state<EnrollTokenResponse | null>(null);

  let unsubWs: (() => void) | null = null;

  let filteredAudit = $derived.by(() => {
    const q = auditQuery.trim().toLowerCase();
    return auditEvents.filter((ev) => {
      if (auditOutcomeFilter !== 'all' && ev.outcome !== auditOutcomeFilter) {
        return false;
      }
      if (!q) return true;
      return (
        ev.event_type.toLowerCase().includes(q) ||
        ev.summary.toLowerCase().includes(q) ||
        ev.actor.toLowerCase().includes(q) ||
        (ev.device_id?.toLowerCase().includes(q) ?? false)
      );
    });
  });

  let enrollCliCommand = $derived.by(() => {
    if (!enrollResult) return '';
    const origin = typeof window !== 'undefined' ? window.location.origin : 'https://assistant.example.com';
    return `hey-computer enroll --server ${origin} --token ${enrollResult.token} --ca-fingerprint ${enrollResult.ca_fingerprint}`;
  });

  let enrollQrPayload = $derived.by(() => {
    if (!enrollResult) return '';
    const origin = typeof window !== 'undefined' ? window.location.origin : 'https://assistant.example.com';
    return JSON.stringify({
      server: origin,
      token: enrollResult.token,
      ca_fingerprint: enrollResult.ca_fingerprint,
      role: enrollResult.role,
    });
  });

  function capabilityNames(caps: NodeCapabilities): string[] {
    const names: string[] = [];
    if (caps.gather_context) names.push('context');
    if (caps.present) names.push('present');
    if (caps.dismiss) names.push('dismiss');
    if (caps.clipboard_copy) names.push('clipboard');
    if (caps.open_url) names.push('open_url');
    if (caps.open_viewer) names.push('viewer');
    if (caps.exec) names.push('exec');
    if (caps.tts) names.push('tts');
    if (caps.coding) names.push('coding');
    return names;
  }

  async function loadAll() {
    error = null;
    try {
      const [devs, hostRes, audit] = await Promise.all([
        listDevices(),
        rpc<{ type: 'host_list'; hosts: HostSummary[] }>({ type: 'host_list' }).catch(() => ({
          type: 'host_list' as const,
          hosts: [],
        })),
        listAudit(200),
      ]);
      devices = devs;
      hosts = hostRes.hosts;
      auditEvents = audit;
    } catch (err) {
      error =
        err instanceof ApiError || err instanceof Error
          ? err.message
          : 'Failed to load devices and audit log.';
    } finally {
      loading = false;
    }
  }

  function toggleCap(cap: string) {
    if (enrollCaps.includes(cap)) {
      enrollCaps = enrollCaps.filter((c) => c !== cap);
    } else {
      enrollCaps = [...enrollCaps, cap];
    }
  }

  async function handleCreateEnrollToken(event: SubmitEvent) {
    event.preventDefault();
    if (!enrollName.trim()) return;
    enrollBusy = true;
    enrollError = null;
    try {
      enrollResult = await createEnrollToken({
        name: enrollName.trim(),
        role: enrollRole,
        capabilities: enrollRole === 'host_node' ? enrollCaps : [],
        ttl_secs: enrollTtlSecs,
      });
      await loadAll();
    } catch (err) {
      enrollError =
        err instanceof ApiError || err instanceof Error
          ? err.message
          : 'Failed to create enrollment token.';
    } finally {
      enrollBusy = false;
    }
  }

  function closeEnrollModal() {
    enrollModalOpen = false;
    enrollResult = null;
    enrollError = null;
    enrollName = '';
  }

  async function handleRevoke(dev: DeviceRecord) {
    if (
      !window.confirm(
        `Revoke "${dev.name}" (${dev.id})? Its active WebSocket and mTLS client certificate will be invalidated immediately.`
      )
    ) {
      return;
    }
    revokingId = dev.id;
    error = null;
    notice = null;
    try {
      const res = await revokeDevice(dev.id);
      notice = res.revoked
        ? `Revoked device "${dev.name}".`
        : `Device "${dev.name}" was already revoked or not found.`;
      await loadAll();
    } catch (err) {
      error =
        err instanceof ApiError || err instanceof Error
          ? err.message
          : 'Failed to revoke device.';
    } finally {
      revokingId = null;
    }
  }

  async function copyText(text: string, label: string) {
    try {
      await navigator.clipboard.writeText(text);
      notice = `Copied ${label} to clipboard.`;
    } catch {
      error = `Unable to copy ${label}.`;
    }
  }

  function outcomeBadge(outcome: AuditOutcome): string {
    switch (outcome) {
      case 'ok':
        return 'badge-ok';
      case 'denied':
        return 'badge-auth';
      case 'error':
        return 'badge-err';
    }
  }

  onMount(() => {
    void loadAll();
    unsubWs = dashboardWs.onDashboardEvent((ev) => {
      if (ev === 'devices_changed' || ev === 'audit_appended') {
        void loadAll();
      }
    });
  });

  onDestroy(() => {
    unsubWs?.();
  });
</script>

<div class="stack-lg">
  <div class="page-header" style="margin-bottom: 0">
    <div>
      <h1 class="page-title">Devices &amp; Audit</h1>
      <p class="page-subtitle">
        Live host-node presence, mTLS device enrollment and revocation, and metadata-only security audit log.
      </p>
    </div>
    <div class="row">
      <button
        type="button"
        class="btn btn-primary btn-sm"
        onclick={() => {
          enrollResult = null;
          enrollError = null;
          enrollModalOpen = true;
        }}
      >
        <Icon name="plus" size={14} />
        <span>Enroll Device</span>
      </button>
      <button type="button" class="btn btn-sm" onclick={loadAll}>
        <Icon name="refresh" size={14} />
        <span>Refresh</span>
      </button>
    </div>
  </div>

  {#if notice}
    <div class="alert alert-ok">
      <span class="alert-body">
        <Icon name="check" size={15} />
        <span>{notice}</span>
      </span>
      <button type="button" class="btn btn-ghost btn-sm" onclick={() => (notice = null)}>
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
      <p class="empty-card-title">Loading devices and audit log…</p>
    </div>
  {:else}
    <!-- Live Host Presence -->
    <section class="stack">
      <div class="section-heading">
        <h2 class="section-kicker">Live Host Nodes</h2>
        <span class="xs muted mono tabular">{hosts.length}</span>
      </div>

      {#if hosts.length === 0}
        <div class="empty-card">
          <span class="empty-card-icon"><Icon name="devices" size={18} /></span>
          <p class="empty-card-title">No host nodes online</p>
          <p class="empty-card-desc">Connected desktop and laptop host nodes will report live status here.</p>
        </div>
      {:else}
        <div class="card-grid">
          {#each hosts as host (host.device_id)}
            <article class="card stack-sm host-card">
              <div class="row-between">
                <div class="row">
                  <strong class="host-name">{host.name}</strong>
                  {#if host.location_tag}
                    <span class="chip">{host.location_tag}</span>
                  {/if}
                </div>
                <span class="badge {host.online ? (host.locked ? 'badge-warn' : 'badge-ok') : 'badge-muted'}">
                  <span class="dot {host.online && !host.locked ? 'dot-pulse' : ''}"></span>
                  {host.online ? (host.locked ? 'Locked' : 'Online') : 'Offline'}
                </span>
              </div>

              <div class="row-between xs secondary tabular">
                <span class="mono">{host.platform || 'linux'} · idle {formatDurationSeconds(host.idle_secs)}</span>
                <span class="muted">seen {formatRelativeTime(host.last_seen_at_ms)}</span>
              </div>

              {#if host.active_window_hint}
                <div class="xs muted host-window">Window: {host.active_window_hint}</div>
              {/if}

              <div class="caps-line xs mono muted">
                {capabilityNames(host.capabilities).join(' · ') || 'no capabilities'}
              </div>
            </article>
          {/each}
        </div>
      {/if}
    </section>

    <!-- Enrolled Devices Table -->
    <section class="stack">
      <div class="section-heading">
        <h2 class="section-kicker">Enrolled Devices</h2>
        <span class="xs muted mono tabular">{devices.length}</span>
      </div>

      {#if devices.length === 0}
        <div class="empty-card">
          <span class="empty-card-icon"><Icon name="shield" size={18} /></span>
          <p class="empty-card-title">No devices enrolled yet</p>
          <p class="empty-card-desc">Generate an enrollment token to issue an mTLS client certificate.</p>
        </div>
      {:else}
        <div class="table-wrap">
          <table>
            <thead>
              <tr>
                <th>Device</th>
                <th>Role</th>
                <th>Status</th>
                <th>Cert Fingerprint</th>
                <th>Last Seen</th>
                <th>Action</th>
              </tr>
            </thead>
            <tbody>
              {#each devices as dev (dev.id)}
                <tr>
                  <td>
                    <div class="dev-name">{dev.name}</div>
                    <div class="xs muted mono">{dev.id}</div>
                  </td>
                  <td>
                    <span class="chip mono">{dev.role}</span>
                    {#if dev.platform}
                      <div class="xs muted" style="margin-top: 0.18rem">{dev.platform}</div>
                    {/if}
                  </td>
                  <td>
                    {#if dev.revoked_at}
                      <span class="badge badge-err">Revoked</span>
                    {:else if dev.online}
                      <span class="badge badge-ok"><span class="dot dot-pulse"></span>Online</span>
                    {:else}
                      <span class="badge badge-muted">Enrolled</span>
                    {/if}
                  </td>
                  <td class="mono xs secondary tabular">{shortFingerprint(dev.cert_fingerprint)}</td>
                  <td class="xs secondary tabular">
                    {formatRelativeTime(dev.last_seen_at ?? dev.created_at)}
                  </td>
                  <td>
                    {#if !dev.revoked_at}
                      <button
                        type="button"
                        class="btn btn-danger btn-sm"
                        disabled={revokingId === dev.id}
                        onclick={() => handleRevoke(dev)}
                      >
                        {revokingId === dev.id ? 'Revoking…' : 'Revoke'}
                      </button>
                    {:else}
                      <span class="xs muted tabular">{formatTimestamp(dev.revoked_at)}</span>
                    {/if}
                  </td>
                </tr>
              {/each}
            </tbody>
          </table>
        </div>
      {/if}
    </section>

    <!-- Metadata-Only Audit Log -->
    <section class="stack">
      <div class="audit-toolbar">
        <div class="row">
          <h2 class="section-kicker">Security Audit Log</h2>
          <span class="xs muted mono tabular">({filteredAudit.length})</span>
        </div>

        <div class="audit-controls">
          <div class="segmented" role="group" aria-label="Filter audit outcome">
            <button
              type="button"
              class="segmented-btn {auditOutcomeFilter === 'all' ? 'active' : ''}"
              onclick={() => (auditOutcomeFilter = 'all')}
            >
              All
            </button>
            <button
              type="button"
              class="segmented-btn {auditOutcomeFilter === 'ok' ? 'active' : ''}"
              onclick={() => (auditOutcomeFilter = 'ok')}
            >
              ok
            </button>
            <button
              type="button"
              class="segmented-btn {auditOutcomeFilter === 'denied' ? 'active' : ''}"
              onclick={() => (auditOutcomeFilter = 'denied')}
            >
              denied
            </button>
            <button
              type="button"
              class="segmented-btn {auditOutcomeFilter === 'error' ? 'active' : ''}"
              onclick={() => (auditOutcomeFilter = 'error')}
            >
              error
            </button>
          </div>

          <div class="search-wrap audit-search">
            <span class="search-icon"><Icon name="search" size={14} /></span>
            <input
              class="input"
              type="search"
              placeholder="Search event, actor, device…"
              bind:value={auditQuery}
            />
          </div>
        </div>
      </div>

      <div class="table-wrap audit-table-scroll">
        <table>
          <thead>
            <tr>
              <th>Time</th>
              <th>Outcome</th>
              <th>Actor</th>
              <th>Event</th>
              <th>Summary</th>
            </tr>
          </thead>
          <tbody>
            {#if filteredAudit.length === 0}
              <tr>
                <td colspan="5" class="muted small" style="text-align: center; padding: 1.5rem">
                  No matching audit entries.
                </td>
              </tr>
            {:else}
              {#each filteredAudit as ev (ev.id)}
                <tr>
                  <td class="xs muted mono tabular" style="white-space: nowrap">
                    {formatTimestamp(ev.created_at)}
                  </td>
                  <td>
                    <span class="badge {outcomeBadge(ev.outcome)}">{ev.outcome}</span>
                  </td>
                  <td class="mono xs">
                    <div>{ev.actor}</div>
                    {#if ev.device_id}
                      <div class="muted">{ev.device_id}</div>
                    {/if}
                  </td>
                  <td class="mono xs secondary">{ev.event_type}</td>
                  <td class="small">{ev.summary}</td>
                </tr>
              {/each}
            {/if}
          </tbody>
        </table>
      </div>
    </section>
  {/if}
</div>

<!-- Enroll Token Modal -->
{#if enrollModalOpen}
  <div class="modal-backdrop" role="presentation">
    <div class="modal stack" role="dialog" aria-modal="true" aria-labelledby="enroll-title">
      <div class="modal-header">
        <h2 id="enroll-title">Enroll New Device</h2>
        <button
          type="button"
          class="btn btn-ghost btn-icon"
          aria-label="Close"
          onclick={closeEnrollModal}
        >
          <Icon name="x" size={16} />
        </button>
      </div>

      {#if enrollError}
        <div class="alert alert-err">
          <span class="alert-body">
            <Icon name="alert" size={15} />
            <span>{enrollError}</span>
          </span>
        </div>
      {/if}

      {#if !enrollResult}
        <form class="stack" onsubmit={handleCreateEnrollToken}>
          <div class="field">
            <label for="enroll-name">Device Name</label>
            <input
              id="enroll-name"
              class="input"
              type="text"
              maxlength="64"
              placeholder="e.g. workstation-a or tablet-1"
              bind:value={enrollName}
              disabled={enrollBusy}
              required
            />
          </div>

          <div class="enroll-row">
            <div class="field">
              <label for="enroll-role">Role</label>
              <select id="enroll-role" class="select" bind:value={enrollRole} disabled={enrollBusy}>
                <option value="host_node">host_node</option>
                <option value="mobile">mobile</option>
                <option value="cli">cli</option>
              </select>
            </div>
            <div class="field">
              <label for="enroll-ttl">TTL (seconds)</label>
              <input
                id="enroll-ttl"
                class="input mono tabular"
                type="number"
                min="60"
                max="3600"
                bind:value={enrollTtlSecs}
                disabled={enrollBusy}
              />
            </div>
          </div>

          {#if enrollRole === 'host_node'}
            <div class="field">
              <span class="field-label">Host Node Capabilities</span>
              <div class="row" style="gap: 0.4rem">
                {#each ALL_CAPABILITIES as cap (cap)}
                  <label class="cap-chip {enrollCaps.includes(cap) ? 'selected' : ''}">
                    <input
                      type="checkbox"
                      checked={enrollCaps.includes(cap)}
                      onchange={() => toggleCap(cap)}
                    />
                    <span class="mono xs">{cap}</span>
                  </label>
                {/each}
              </div>
            </div>
          {/if}

          <div class="modal-footer">
            <button type="button" class="btn" disabled={enrollBusy} onclick={closeEnrollModal}>
              Cancel
            </button>
            <button type="submit" class="btn btn-primary" disabled={enrollBusy || !enrollName.trim()}>
              {enrollBusy ? 'Generating…' : 'Generate Enroll Token'}
            </button>
          </div>
        </form>
      {:else}
        <div class="stack">
          <div class="row-between">
            <span class="badge badge-ok">Single-Use Token Ready</span>
            <span class="xs muted mono tabular">{formatExpiryCountdown(enrollResult.expires_at_ms)}</span>
          </div>

          <div class="qr-center">
            <QrCode value={enrollQrPayload} label="Device enrollment QR code" sizePx={200} />
          </div>

          <div class="field">
            <span class="field-label">Token</span>
            <div class="code-box">{enrollResult.token}</div>
          </div>

          <div class="field">
            <span class="field-label">Private CA SHA-256 Fingerprint</span>
            <div class="code-box">{enrollResult.ca_fingerprint}</div>
          </div>

          <div class="field">
            <span class="field-label">CLI Enroll Command</span>
            <div class="code-box">{enrollCliCommand}</div>
          </div>

          <div class="modal-footer">
            <button
              type="button"
              class="btn btn-sm"
              onclick={() => copyText(enrollCliCommand, 'enroll command')}
            >
              <Icon name="copy" size={13} />
              <span>Copy Command</span>
            </button>
            <button type="button" class="btn btn-primary btn-sm" onclick={closeEnrollModal}>
              Done
            </button>
          </div>
        </div>
      {/if}
    </div>
  </div>
{/if}

<style>
  .host-name,
  .dev-name {
    font-weight: 650;
    color: var(--text-primary);
  }

  .host-window {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .caps-line {
    padding-top: 0.55rem;
    border-top: 1px solid var(--border-subtle);
    line-height: 1.5;
  }

  .audit-toolbar {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    justify-content: space-between;
    gap: 0.75rem;
  }

  .audit-controls {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 0.55rem;
  }

  .audit-search {
    min-width: 220px;
  }

  .audit-search :global(.input) {
    padding-top: 0.36rem;
    padding-bottom: 0.36rem;
    font-size: 0.82rem;
  }

  .audit-table-scroll {
    max-height: 540px;
    overflow-y: auto;
  }

  .audit-table-scroll thead th {
    position: sticky;
    top: 0;
    z-index: 2;
  }

  .enroll-row {
    display: grid;
    grid-template-columns: 1fr 140px;
    gap: 0.75rem;
  }

  .cap-chip {
    display: inline-flex;
    align-items: center;
    gap: 0.35rem;
    padding: 0.28rem 0.56rem;
    border-radius: var(--radius-xs);
    border: 1px solid var(--border);
    background: var(--bg-input);
    color: var(--text-secondary);
    cursor: pointer;
    transition: border-color 120ms var(--ease), background 120ms var(--ease), color 120ms var(--ease);
  }

  .cap-chip.selected {
    border-color: var(--accent-border);
    background: var(--accent-bg);
    color: var(--accent-text);
  }

  .qr-center {
    display: flex;
    justify-content: center;
    padding: 0.25rem 0;
  }
</style>
