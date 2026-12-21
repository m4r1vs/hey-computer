<script lang="ts">
  import { onDestroy, onMount } from 'svelte';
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

<div class="stack">
  <div class="page-header">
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
        + Enroll Device
      </button>
      <button type="button" class="btn btn-sm" onclick={loadAll}>Refresh</button>
    </div>
  </div>

  {#if notice}
    <div class="alert alert-ok">
      <span>{notice}</span>
      <button type="button" class="btn btn-ghost btn-sm" onclick={() => (notice = null)}>
        Dismiss
      </button>
    </div>
  {/if}

  {#if error}
    <div class="alert alert-err">
      <span>{error}</span>
      <button type="button" class="btn btn-ghost btn-sm" onclick={() => (error = null)}>
        Dismiss
      </button>
    </div>
  {/if}

  {#if loading}
    <div class="card muted">Loading devices and audit log…</div>
  {:else}
    <!-- Live Host Presence -->
    <section class="stack">
      <strong class="small">Live Host Nodes ({hosts.length})</strong>
      {#if hosts.length === 0}
        <div class="card muted small">No host nodes currently connected.</div>
      {:else}
        <div class="card-grid">
          {#each hosts as host (host.device_id)}
            <article class="card stack">
              <div class="row-between">
                <div class="row">
                  <strong>{host.name}</strong>
                  {#if host.location_tag}
                    <span class="badge badge-info">{host.location_tag}</span>
                  {/if}
                </div>
                <span class="badge {host.online ? 'badge-ok' : 'badge-muted'}">
                  <span class="dot"></span>
                  {host.online ? (host.locked ? 'Locked' : 'Online') : 'Offline'}
                </span>
              </div>

              <div class="row-between xs muted">
                <span>{host.platform || 'linux'} · idle {formatDurationSeconds(host.idle_secs)}</span>
                <span>seen {formatRelativeTime(host.last_seen_at_ms)}</span>
              </div>

              {#if host.active_window_hint}
                <div class="xs dim">Window: {host.active_window_hint}</div>
              {/if}

              <div class="row">
                {#each capabilityNames(host.capabilities) as cap (cap)}
                  <span class="badge badge-muted">{cap}</span>
                {/each}
              </div>
            </article>
          {/each}
        </div>
      {/if}
    </section>

    <!-- Enrolled Devices Table -->
    <section class="stack">
      <strong class="small">Enrolled Devices ({devices.length})</strong>
      {#if devices.length === 0}
        <div class="card muted small">No devices enrolled yet.</div>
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
                    <div><strong>{dev.name}</strong></div>
                    <div class="xs dim mono">{dev.id}</div>
                  </td>
                  <td>
                    <span class="badge badge-muted">{dev.role}</span>
                    {#if dev.platform}
                      <div class="xs dim">{dev.platform}</div>
                    {/if}
                  </td>
                  <td>
                    {#if dev.revoked_at}
                      <span class="badge badge-err">Revoked</span>
                    {:else if dev.online}
                      <span class="badge badge-ok"><span class="dot"></span>Online</span>
                    {:else}
                      <span class="badge badge-muted">Enrolled</span>
                    {/if}
                  </td>
                  <td class="mono xs">{shortFingerprint(dev.cert_fingerprint)}</td>
                  <td class="xs muted">{formatRelativeTime(dev.last_seen_at ?? dev.created_at)}</td>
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
                      <span class="xs dim">{formatTimestamp(dev.revoked_at)}</span>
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
      <div class="row-between">
        <strong class="small">Security Audit Log ({filteredAudit.length})</strong>
        <div class="row">
          <select class="select filter-select" bind:value={auditOutcomeFilter} aria-label="Filter outcome">
            <option value="all">All outcomes</option>
            <option value="ok">ok</option>
            <option value="denied">denied</option>
            <option value="error">error</option>
          </select>
          <input
            class="input filter-input"
            type="search"
            placeholder="Search event, actor, device…"
            bind:value={auditQuery}
          />
        </div>
      </div>

      <div class="table-wrap">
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
                <td colspan="5" class="muted small">No matching audit entries.</td>
              </tr>
            {:else}
              {#each filteredAudit as ev (ev.id)}
                <tr>
                  <td class="xs dim mono" style="white-space: nowrap">
                    {formatTimestamp(ev.created_at)}
                  </td>
                  <td>
                    <span class="badge {outcomeBadge(ev.outcome)}">{ev.outcome}</span>
                  </td>
                  <td class="mono xs">
                    {ev.actor}
                    {#if ev.device_id}
                      <div class="dim">{ev.device_id}</div>
                    {/if}
                  </td>
                  <td class="mono xs">{ev.event_type}</td>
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
        <button type="button" class="btn btn-ghost btn-sm" onclick={closeEnrollModal}>Close</button>
      </div>

      {#if enrollError}
        <div class="alert alert-err">{enrollError}</div>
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

          <div class="row">
            <div class="field" style="flex: 1">
              <label for="enroll-role">Role</label>
              <select id="enroll-role" class="select" bind:value={enrollRole} disabled={enrollBusy}>
                <option value="host_node">host_node</option>
                <option value="mobile">mobile</option>
                <option value="cli">cli</option>
              </select>
            </div>
            <div class="field" style="width: 130px">
              <label for="enroll-ttl">TTL (seconds)</label>
              <input
                id="enroll-ttl"
                class="input mono"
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
              <span class="xs muted">Host Node Capabilities</span>
              <div class="row">
                {#each ALL_CAPABILITIES as cap (cap)}
                  <label class="cap-chip">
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

          <div class="row" style="justify-content: flex-end">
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
            <span class="xs dim mono">{formatExpiryCountdown(enrollResult.expires_at_ms)}</span>
          </div>

          <div class="qr-center">
            <QrCode value={enrollQrPayload} label="Device enrollment QR code" sizePx={200} />
          </div>

          <div class="field">
            <span class="xs muted">Token</span>
            <div class="code-box">{enrollResult.token}</div>
          </div>

          <div class="field">
            <span class="xs muted">Private CA SHA-256 Fingerprint</span>
            <div class="code-box">{enrollResult.ca_fingerprint}</div>
          </div>

          <div class="field">
            <span class="xs muted">CLI Enroll Command</span>
            <div class="code-box">{enrollCliCommand}</div>
          </div>

          <div class="row" style="justify-content: flex-end">
            <button
              type="button"
              class="btn btn-sm"
              onclick={() => copyText(enrollCliCommand, 'enroll command')}
            >
              Copy Command
            </button>
            <button
              type="button"
              class="btn btn-primary btn-sm"
              onclick={closeEnrollModal}
            >
              Done
            </button>
          </div>
        </div>
      {/if}
    </div>
  </div>
{/if}

<style>
  .filter-select {
    width: auto;
    min-width: 120px;
    padding: 0.35rem 0.55rem;
    font-size: 0.8rem;
  }

  .filter-input {
    width: 210px;
    padding: 0.35rem 0.55rem;
    font-size: 0.8rem;
  }

  .cap-chip {
    display: inline-flex;
    align-items: center;
    gap: 0.3rem;
    padding: 0.2rem 0.5rem;
    border-radius: 6px;
    border: 1px solid var(--border-strong);
    background: var(--bg);
    cursor: pointer;
  }

  .qr-center {
    display: flex;
    justify-content: center;
  }
</style>
