# Centralized Architecture Blueprint

> ## Changes since this blueprint (2026-12-21)
>
> The blueprint below is kept as the original design record. These parts of it no longer describe the code; the body below has been corrected to match:
>
> - **Web Push is removed.** There is no VAPID key, no `[server.web_push]` config section (unknown keys are rejected) and no push endpoints. Enrolled Android clients (`android/`, see [android/README.md](../android/README.md)) instead receive Live Updates and schedule/backgrounded completion pushes over their mTLS `/v1/ws` connection when advertising `phone_notify` (backed by a bounded TTL reconnect replay buffer), and optionally expose non-root `phone_*` RPCs.
> - **The browser terminal is removed.** Terminal access to managed sandbox coding sessions exists only on the mTLS route (`GET /v1/coding/{id}/pty`), used by `hey-computer coding attach <id>`.
> - **The dashboard is a connections hub without RPC or WebSocket.** It has two pages (Connections, Devices) plus passkey login and polls REST endpoints. The dashboard routes `/api/v1/rpc`, `/api/v1/rpc/ndjson`, `/api/v1/ws`, `/api/v1/coding/{id}/pty` and `/api/v1/push/*` are removed. There is no service worker and no PWA installation.
> - **The browser-session trust level is removed.** A browser session cannot send requests to the agent. The remaining trust levels are the local Unix socket, an mTLS device (with a role) and the sandbox caller (fail-closed allowlist).
> - **History schema is v13** (the blueprint says v11). The v13 migration drops the `web_push_subscriptions` table.
> - **The API contract is `docs/openapi.json`** (OpenAPI 3.1, generated from the Rust wire types; regenerate with `hey-computer debug openapi > docs/openapi.json`), with `docs/API_SPEC.md` as its prose companion.
>
> For the current state of the system see [README.md](../README.md).

This document records the locked architecture decisions, acceptance criteria, adversarial security checklist, and milestone plan for moving `hey-computer` from per-workstation daemons onto a dedicated remote server (`<server-host>`) with thin cross-platform Host Nodes and a Passkey-gated web dashboard.

> **Repository hygiene:** This repository is public. Placeholders (`<server-host>`, `<existing-server>`, `<api-domain>`, `<dashboard-domain>`, `<work-host>`, `<home-host>`, `<macos-host>`, `<vpn-git-host>`) are used throughout instead of real host names, domains, accounts, or IP addresses.

## Overview

```mermaid
flowchart TB
  subgraph Clients["Clients & Host Nodes (Outbound E2EE TLS 1.3)"]
    W["<work-host> (Linux Host Node + Local Socket + VPN Observability)"]
    D["<home-host> (Linux Host Node + Local Socket + Home LAN)"]
    M["<macos-host> (macOS Host Node + Local Coding)"]
    A["Browser (Passkeys; connections hub only)"]
  end

  subgraph Cloud["Dedicated Server VM (<server-host>)"]
    Edge["Nginx TLS 1.3 Edge: <api-domain> (mTLS) & <dashboard-domain> (Passkeys)"]
    Daemon["hey-computer Server (Rust axum + Conductor + SQLite WAL/FTS5 v13 + static dashboard)"]
    AgyH["agy acp (Human OAuth via headless Secret Service)"]
    AgyA["agy acp (Automated via key-injecting loopback proxy)"]
    Bridge["hey-computer-bridge (Read-Only WhatsApp + Signal)"]
    Ob["obsidian-headless (continuous vault sync)"]
    NB["vpn-git-only container (privateNetwork=true, ip_forward=0, strict allowlist proxy)"]
    SB["Coding Sandboxes (bwrap/nspawn + unprivileged UID + cgroups v2 + worktrees)"]

    Edge --> Daemon
    Daemon --> AgyH
    Daemon --> AgyA
    Daemon --> Bridge
    Daemon --> Ob
    Daemon --> SB
    AgyH --> NB
    SB --> NB
  end

  W -->|"mTLS WSS + HTTPS"| Edge
  D -->|"mTLS WSS + HTTPS"| Edge
  M -->|"mTLS WSS + HTTPS"| Edge
  A -->|"TLS 1.3 + Passkeys"| Edge
```

## Locked Decisions (Tracks A–G)

| Track | Decision |
| :--- | :--- |
| **G. Compute & Ops** | **Dedicated VM (`C1-Direct`):** Keep `<existing-server>` unchanged for public sites/DNS/DB; provision a dedicated `<server-host>` (`e2-standard-2`, 2 vCPU / 8 GiB RAM + zram / 80 GiB `pd-balanced`, own external IPv4). Manage via GitOps (`comin`), boot counting + software watchdog, active-turn-guarded nightly reboots, off-host cloud logging alerts, nightly `age`-encrypted object-storage backups, and **IAP-only SSH** (zero public TCP 22). Long-term cost target `< €60/mo` with committed use discounts. |
| **A. Security & Transport** | **Direct E2EE TLS 1.3 (`A1-Direct`):** Dual-surface Nginx edge with zero shared auth surface: `<api-domain>` enforces **mandatory mTLS** against a private CA (dropping unauthenticated traffic at handshake); `<dashboard-domain>` enforces **WebAuthn/Passkeys** + short-lived sessions + CSRF + rate limiting + step-up verification for sensitive actions. **HTTPS REST + outbound multiplexed WSS** (JSON frames) so Host Nodes need zero inbound ports and work across NAT/VPNs. Enrollment uses single-use 10-minute bootstrap tokens + client-generated CSRs (auto-renewal over active mTLS, 1-click revocation). Work VPN access is isolated in a `systemd-nspawn` container (`privateNetwork = true`, `ip_forward = 0`) exposing strictly an SNI-allowlisted HTTPS `443` and Git SSH forwarder for `<vpn-git-host>` only; internal observability stays delegated to `<work-host>`. |
| **B. Central State & Context** | **Fresh SQLite WAL + FTS5 (schema v13):** No legacy history migration. Adds `origin_*` provenance fields on `turns`, `target_host`/`sandbox_id` on `coding_sessions`, plus `devices`, `enrollment_tokens`, `audit_log`, `webauthn_credentials`, and `web_sessions` tables. **Active-Host Smart Routing (`B2-1`):** Fast/voice answers return to origin; long-horizon completions, `ask_user`, proactive briefs, and drafts route to the active unlocked desktop with cross-device dismissal sync. Per-turn origin provenance + live `<connected_hosts>` roster + on-demand host context probes. Vault sync uses official `obsidian-headless` (`ob sync --continuous`). All direct-disk CLI/viewer operations are promoted to authenticated REST/WSS APIs, with Host Nodes exposing a local compatibility socket (`$XDG_RUNTIME_DIR/hey-computer.sock`). |
| **C. Host Node & Exec** | **Cross-platform `hey-computer node`** (Linux & macOS; client-only on mobile). **`C2-3` execution policy:** Unrestricted non-root shell on target host for `Human` turns, bounded by **hard `Automated`/`Restricted` lane blocking** (double-enforced on server and node), `NoNewPrivileges=yes`, existing command deny list, typed RPCs for structured capabilities, and dual-sided audit logging (server `audit_log` + local host journal, never logging secrets or message bodies). |
| **D. Messaging** | **Server-side strictly read-only `hey-computer-bridge`** (`baileys-reader` + `signal-cli`) running exclusively on `<server-host>` with a fresh DB. Local workstation bridges and allowlist secrets are retired; desktop notification hold-and-enrich (`hc-hold-enabled`) is disabled. Enriched alerts/drafts and verified phone self-chat answers delivered to the active desktop (zero outbound WhatsApp/Signal echo). |
| **E. Dual-Mode Coding** | **Local + Sandbox (`E1-1`):** Orchestrates both local host sessions (`direnv`, local worktrees, native `tmux` takeover) and `<server-host>` sandboxes (`bwrap`/`systemd-nspawn` with unprivileged UID, read-only `/nix/store`, cgroups v2 `MemoryHigh`/`MemoryMax`/`CPUQuota`/`TasksMax`, persistent worktree cache, scoped GitHub + VPN-GitLab credentials, and `Caller`-lane callback tokens — no nested KVM required on E2). `auto` target defaults to local when invoked from an online dev host with the repo, sandbox from mobile/web/offline or when requested. Takeover works over local Ghostty and, for sandboxes, a WSS-PTY terminal (`hey-computer coding attach`). |
| **F. Auth & Dashboard** | **Headless CLI Auth (`F1`):** `agy acp` (Human OAuth) uses a dedicated user D-Bus session + boot-unlocked `gnome-keyring-daemon` (`LoadCredential`) + `agy login --no-browser`; automated lane uses the key-injecting loopback proxy (strict Google ToS separation); `claude-agent-acp` uses `CLAUDE_CODE_OAUTH_TOKEN` (`claude setup-token`) + `hasCompletedOnboarding`. **Embedded Static Dashboard (`F2-1`):** Svelte/Vite static build served directly by the Rust `axum` server (zero extra runtime daemon) with Connections & Health Hub (1-click OAuth callbacks, `agy` 2-step code modal, WhatsApp/Signal QR pairing modals, tablet pairing code, VPN login link, Obsidian/Slack/Git/Claude health), and Devices & Audit Log. |

## Acceptance Criteria

- **AC-1 (Workstation Feature Parity):** Voice dictation/wakeword + local TTS, Rofi menus, Waybar indicator, native GTK viewer (streaming, drawers, widgets, export, tablet link), editor plugin, browser integration, screenshot-ask, `desktop-context`, compositor controls, home lighting (delegated to online home host), tablet Cloud + local screen stream, music control, RSS, weather/transit/sports, and proactive jobs all function end-to-end against `<server-host>`.
- **AC-2 (Host-Specific Execution & Context):** Prompts see the invoking host's ambient context and act on that host; cross-host directives route accurately (home lighting → online home host, VPN observability → `<work-host>`) and fail loudly if the target host is offline.
- **AC-3 (Multi-Host Continuity & Long-Horizon Tasks):** Threads started on one host (including `WAIT_CODING` and `ask_user`) keep origin provenance, can be continued/answered from another host, deliver completion to the active unlocked host, and dismiss stale prompts across all other connected devices.
- **AC-4 (E2EE & Multi-Platform Readiness):** All client/node traffic uses TLS 1.3 with mandatory mTLS on `<api-domain>`; `<macos-host>` runs as a `launchd` Host Node; the REST+WSS contract is documented for future native clients in `docs/openapi.json` (OpenAPI 3.1) and `docs/API_SPEC.md`.
- **AC-5 (Server-Side Messaging Only):** Workstations run zero WhatsApp/Signal bridge processes and store zero messenger allowlist secrets; `<server-host>` handles read-only ingest, 2-stage triage/enrichment on the API-key proxy, draft & self-chat delivery to the active desktop, and auto-dismiss on phone reply.
- **AC-6 (Dual-Mode Coding Orchestration):** Orchestrates both local host sessions (with `direnv` and `tmux` takeover/handback) and `<server-host>` sandboxes (GitHub + VPN-GitLab proxy) with unified listing and WSS-PTY takeover via `hey-computer coding attach`.
- **AC-7 (Headless Auth & Dashboard UX):** Every CLI/MCP/bridge/cloud integration reports live health in `<dashboard-domain>` and supports browser-driven re-authentication or pairing without manual config edits or SSH tunnels.
- **AC-8 (Obsidian Vault Sync):** Server writes (`morning-digest`, `evening-wrapup`, coffee notes, projects, TODOs) sync bidirectionally via `obsidian-headless` across all devices without corruption or conflict storms.
- **AC-9 (Resource & Budget Discipline):** Concurrent threads + messaging bridge + 1 active coding sandbox stay within 8 GiB RAM (+ zram) without OOMs, `<existing-server>` remains unaffected, and committed steady-state cloud spend stays `< €60/mo`.
- **AC-10 (Resilience & Backups):** GitOps deploys cleanly, nightly auto-reboots defer during active turns/coding sessions, off-host alerts fire on service failure, and encrypted object-storage backups restore cleanly in a drill.

## Adversarial Security Checklist

- **SEC-1 (Zero Unauthenticated API Surface):** Requests to `<api-domain>` without a valid CA-signed client cert — or with a revoked/expired cert — fail at TLS handshake / middleware.
- **SEC-2 (Dashboard Auth & Step-Up):** Unauthenticated access to API/OAuth routes on `<dashboard-domain>` is rejected (the dashboard has no WS or terminal routes); OAuth callbacks enforce active Passkey session + CSRF `state` + PKCE + 5-min TTL; device enroll/revoke require fresh Passkey step-up.
- **SEC-3 (Minimal Open Ports):** Only TCP `443` (and `80` solely for HTTP-01 ACME if used) is exposed publicly; SSH (`22`) is closed to `0.0.0.0/0` and restricted to IAP.
- **SEC-4 (Lane Isolation Against Prompt Injection → Host Exec):** `Automated` and `Restricted` turns attempting Host Node `exec`, desktop mutations, or local coding start are hard-rejected by both server and Host Node.
- **SEC-5 (Host-Side Privilege Ceiling & Audit):** `hey-computer node` runs under `NoNewPrivileges=yes`, enforces the deny list (`sudo`, `su`, `doas`, `pkexec`, `run0`, `nixos-rebuild`, `rebuild`), validates identity, and records metadata-only audit events on both server and host.
- **SEC-6 (VPN Git-Only Containment):** From both `<server-host>` and inside a coding sandbox, `<vpn-git-host>` succeeds while observability, OIDC, peer IPs, and arbitrary RFC1918 VPN addresses fail closed; host routing table shows zero VPN routes.
- **SEC-7 (Coding Sandbox Containment):** Inside a sandbox, `/var/lib/hey-computer`, secret mounts, user homes, and sibling sandboxes are inaccessible; cgroup RAM/PID caps hold; `Caller` tokens cannot call Host Node `exec` or admin APIs.
- **SEC-8 (OAuth vs API-Key Separation):** The automated `agy acp` process has no D-Bus keyring access, and neither agent nor sandbox can read the raw Gemini API key.
- **SEC-9 (Read-Only Messenger Guarantee):** `hey-computer-bridge` enforces read-only invariants even during remote dashboard pairing.
- **SEC-10 (No Secrets in Store or Logs):** Audit `/nix/store` and logs to confirm zero tokens, API keys, prompt/answer bodies, memory contents, or base64 payloads leak.

## Milestones

- **M0 — Architecture Docs, VM Provisioning & 4 De-Risking PoCs:** Provision `<server-host>`, package `obsidian-headless`, build the isolated `nb-gitlab` container module, install NixOS via `nixos-anywhere` over IAP, apply alerts, and validate (a) headless `agy` OAuth keyring + API-key split, (b) `claude-agent-acp` with `CLAUDE_CODE_OAUTH_TOKEN` inside `bwrap`, (c) `obsidian-headless` sync, and (d) **SEC-6** Git-only VPN containment.
- **M1 — Server Mode, Schema v13, mTLS/Passkeys & Full Remote API:** Promote all direct-disk CLI/viewer operations to HTTPS REST + WSS; implement private CA, CSR enrollment, WebAuthn/Passkeys, and unified client `Transport`.
- **M2 — Host Node (`hey-computer node`) & Multi-Host Context/Routing:** Outbound mTLS WSS node, local compatibility socket, typed capability RPCs, `C2-3` `Human`-only `exec` + dual audit, `B2-1` routing, `<connected_hosts>` roster, cross-device dismissals.
- **M3 — Server-Side Messaging, Proactive Jobs & Workstation Cutover:** Deploy full stack + bridge + `obsidian-headless` + MCPs + refactored proactive collectors on `<server-host>`; switch workstations to thin Host Nodes; retire local daemons/bridges/SwayNC hold/messenger secrets.
- **M4 — Dual-Mode Coding Orchestration:** `coding start --target auto|local:<host>|sandbox`, Host Node ACP + `tmux` takeover, sandboxed `bwrap`/`nspawn` worktrees + WSS PTY takeover, unified `coding list`.
- **M5 — Web Dashboard & OAuth Hub:** Embedded Svelte/Vite dashboard, Connections & Health Hub (all 11 integrations), Devices/Audit Manager.
- **M6 — Security Audit, Resilience Drills, macOS Onboarding & Cost Lock-In:** Full `SEC-1..SEC-10` verification, backup restore drill, reboot deferral drill, `<macos-host>` onboarding, `docs/API_SPEC.md` (now alongside the generated `docs/openapi.json`), and GCP CUD lock-in.
