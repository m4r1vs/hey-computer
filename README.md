# Hey Computer

A small daemon for **Computer** that keeps one AI agent warm and answers one-shot requests on the
desktop. Hand Computer a request ("what is on workspace 3", "write that into today's note",
"explain the quadratic formula"), it works on it with its tools, and the answer appears as a
desktop notification when it is short, or in the Hey Computer desktop window when it is long or
rich.

It was built as the back end of a voice command: the request is usually a speech transcript, in
German or English, possibly misheard. Anything that can run a program or open a Unix socket can be
a front end.

The agent is [Antigravity CLI](https://antigravity.google) (`agy acp`), spoken to over the
[Agent Client Protocol](https://agentclientprotocol.com). Any agent that speaks ACP on stdin and
stdout and behaves like it can be configured instead.

**Read [the permission model](#permission-model) before you enable it.** The agent runs commands
without asking, and on many machines it can become root.

## Deployment modes

One binary, `hey-computer`, with several roles. The daemon is the same in every mode; what changes
is where it runs and how clients reach it.

| Mode | What runs | State lives |
|---|---|---|
| Local daemon | `hey-computer daemon` as a systemd user service; every other subcommand talks to it over `$XDG_RUNTIME_DIR/hey-computer.sock` | on that machine |
| Central server + host nodes | the daemon with `[server].enabled` on an always-on machine, and `hey-computer node` on each workstation. A node connects outbound over mTLS and keeps the local socket, so `hey-computer ask` and the desktop app work unchanged | on the server |
| Remote client | any subcommand with `--remote` or `[client].api_url`, straight to the server's mTLS API | on the server |
| Android app | [`android/`](android/README.md): a voice overlay, on-device speech recognition, notifications and optional phone control, as an enrolled mTLS device | on the server |

## How it works

- **Conversations.** Every request runs as its own conversation on the one warm agent process.
  Several run at once (`[threads]`); a new request never cancels a running one.
- **Answers.** A short plain answer updates the conversation's notification, with Reply, Copy and
  Open actions. A long or rich one (headings, tables, code, math, cards) opens the Hey Computer
  window when it arrives quickly, and otherwise shows a notification that does not steal focus. With
  `[present.speak]`, answers to voice requests are also spoken.
- **Follow-ups.** `ask --reply-to ID` continues a conversation, on its still-warm session or on a
  fresh one seeded from history. Sent to a conversation that is still running, it is queued for that
  conversation; with `--interrupt` it nudges it at once. Computer can ask back in the middle of a
  turn (`ask_user`): the conversation waits for your input without holding a slot.
- **Automated work.** Scheduled jobs, notification and messenger triage, phone self-chat, `distill`
  and replies to any of them run on the same warm agent under automated or restricted lane policies
  (`SEC-4`), without access to `threads`, `hosts`, or local coding sessions.
- **The agent has a directory of its own.** agy is started with `--gemini-dir` inside the state
  directory, so its settings, skills and history are separate from an agy you use by hand, and
  nothing is written to `~/.gemini`. A vault you configure is named in the agent's instructions
  but never made a workspace directory: agy would take an `AGENTS.md` it finds there as
  instructions.
- **Also in the box:** a scheduler, projects backed by an Obsidian vault, full-text recall over
  past answers, durable memory, orchestration of Claude Code and Antigravity coding sessions,
  read-only access to browser tabs and to WhatsApp and Signal context, and opt-in desktop context.

## Command line

```text
hey-computer [--config FILE] [--socket PATH] [--remote] [-v|-vv] COMMAND
```

`hey-computer --help` and `hey-computer COMMAND --help` are the reference.

| Command | |
|---|---|
| `daemon`, `node` | run the daemon, or the workstation host node |
| `ask [--print\|--json] [--reply-to ID [-I]] [--new] [-p PROFILE] [--voice] [-f FILE] [-i IMAGE] [TEXT…]` | hand over a request: the arguments, or stdin |
| `cancel [ID]`, `status`, `speak on\|off\|toggle\|stop` | stop a thread (bare `cancel` stops speech only), show the state, switch spoken answers |
| `history`, `last`, `tasks`, `recall` | read past and running threads; these work with the daemon stopped |
| `view`, `schedule`, `draft`, `projects`, `memory`, `distill`, `coding`, `browser` | the desktop app and the features named above |
| `enroll`, `renew-cert`, `server …` | device certificates and server administration |

- `ask` exits 0 as soon as the request is accepted and the daemon presents the answer. `--print`
  waits and prints it (failure on stderr, exit 1); `--json` waits and prints a JSON object.
- When the daemon is not running, or refuses the request, `ask` without `--print` says so in a
  notification: a voice command has nobody watching stderr.
- `notify TITLE [BODY]` shows a notification of a script on this machine, without the daemon.
- The socket is `--socket`, else `$HEY_COMPUTER_SOCKET`, else `$XDG_RUNTIME_DIR/hey-computer.sock`;
  the state directory `state_dir`, else `$HEY_COMPUTER_STATE_DIR`, else `$XDG_STATE_HOME/hey-computer`.
- `hey-computer debug --help` lists hidden commands that check one part at a time.

The socket speaks one JSON object per line; the protocol is described at the top of
[`src/protocol.rs`](src/protocol.rs). The same requests travel over the server's API:
[`docs/openapi.json`](docs/openapi.json) is the contract and [`docs/API_SPEC.md`](docs/API_SPEC.md)
what a schema cannot say.

## Configuration

`~/.config/hey-computer/config.toml`. Every key is optional and a missing file means all defaults.
An unknown key is an error, so a typo cannot silently leave a setting at its default.

```toml
[agent]
model = "gemini-helium"
thought_level = "low"

[instructions]
vault = "/home/alice/Documents/Notes"
extra = "Prefer metric units."

[profiles.deep]                            # hey-computer ask -p deep
model = "gemini-4-neon"
thought_level = "high"
```

`hey-computer debug config` checks the file and prints it with every default filled in.
[`src/config.rs`](src/config.rs) defines the keys and says what the less obvious ones do.

## Home Manager module

```nix
{inputs, pkgs, ...}: {
  imports = [inputs.hey-computer.homeManagerModules.default];

  programs.hey-computer = {
    enable = true;                          # the agent defaults to pkgs.antigravity-cli (unfree)
    vault = "/home/alice/Documents/Notes";
    extraPackages = [pkgs.python3];         # more programs on the agent's PATH
    settings.instructions.extra = "Prefer metric units.";
  };
}
```

Add the flake as an input (`github:m4r1vs/hey-computer`, with `inputs.nixpkgs.follows` and
`inputs.home-manager.follows`). `settings` is the TOML above, checked with the package's own
binary at build time, so an unknown key fails the build. The options are described in
[`nix/home-manager.nix`](nix/home-manager.nix). The service is bound to
`graphical-session.target` and runs with `NoNewPrivileges`; `mode = "node"` runs the host node
instead (a systemd user service on Linux, a launchd agent on macOS).

With the module of [wayland-shell](https://github.com/m4r1vs/marius-wayland-shell) next to it, two
more parts are there:

- **The overlay** (`hey-computer-overlay`, a service, [`nix/overlay.nix`](nix/overlay.nix)): hold
  the key of `npu-dictate` and speak, or tap it and type. The answer appears in the same place.
  `hey-computer-overlay ask --help` lists what a script can give along, such as files.
- **The conversations** (`hey-computer-menus`, [`nix/menus.nix`](nix/menus.nix)) in that launcher:
  `wayland-shell menu history`.

## Central server and host nodes

The server is `hey-computer daemon` with `[server].enabled = true`. It keeps the agents, the
history, the scheduler, the messenger bridge and the coding sandboxes, and serves two listeners:

- **Device API** (`server.api_listen`): mTLS with client certificates from the server's private
  CA. Host nodes, the CLI and the Android app use it.
- **Dashboard** (`server.dashboard_listen`): a small web app behind passkeys for connecting
  integrations and managing devices. It cannot send requests to the agent, by design.

`nixosModules.server` (`services.hey-computer`, [`nix/nixos-server.nix`](nix/nixos-server.nix))
sets up the service under its own user, nginx in front of both listeners, the private CA and the
optional sandbox runner. With `android.enable` it also signs the Android app on the server and
offers it for download at `/pair`, the page behind the dashboard's QR code.

A device gets its certificate once, with a single-use token:

```sh
hey-computer server enroll-token --name desk --role host-node   # on the server; or mobile, cli
hey-computer enroll --token TOKEN                               # on the device
```

Tokens can only be minted on the server's own socket or in the dashboard after a passkey step-up.
`hey-computer server devices`, `revoke ID` and `audit` list devices, revoke one and show the
audit log, which holds metadata only. A node renews its certificate by itself.

A **host node** executes what the server routes to its machine: notifications, the desktop window,
the clipboard, opening URLs, speech, desktop context, commands, reading and writing files, coding
sessions, and the music and lights of cards. Each is a switch under `[node.capabilities]`. With
`[node.agent]` a node also keeps an agent of its own, on that user's login, which does whole tasks
for Computer on the server. Quick and spoken answers go back to the machine that asked; long ones,
questions and drafts go to the desktop you are active on. If no desktop can show a notification, it
waits on the server, for up to a day, until one is unlocked.

## The desktop app

Hey Computer ships a native desktop window (`hey-computer-viewer` on Linux with GTK4,
and `Hey Computer.app` on macOS with SwiftUI) for long and rich answers. It follows a running
conversation live, takes follow-ups (**Ask Computer…**), nudges and answers when Computer asks
back, and exports to Markdown, HTML or text. The title at the top left opens a switcher to the
other conversations; with nothing open the window shows all of them, first those that need you. A
new conversation starts in the menus and overlays, not in the window. Closing it never cancels a
conversation. Raw HTML and remote images in
an answer are disarmed before they are rendered. On macOS, `hey-computer-viewer --ask` opens a
floating prompt over whatever is on the screen, and `--switcher` the list of conversations. Keys:
[`docs/VIEWER_SHORTCUTS.md`](docs/VIEWER_SHORTCUTS.md).

An answer can contain **cards**: the weather, a recipe, a day plan, lights, tasks, an agenda,
departures, an album, open reviews, proposed changes to memory, or one that Computer lays out
itself, say a packing list to tick off. On such a card a button sends at once only what its label
says, and a link names its site; a form and any other text go into the composer first. The desktop
apps and the Android app each draw them in their own style, and the daemon carries out what you
press on one. Lights need `openhue` and albums `random-album-of-the-day`, on the server or on a
connected host node.

A floating rule for Hyprland's Lua configuration:

```lua
hl.window_rule({
    name   = "hey-computer-answer",
    match  = { class = "^(hey_computer\\.answer)$" },
    float  = true,
    size   = "1000 1100",
    center = true,
})
```

## Permission model

**The agent runs every non-privileged command without confirmation.** It can read and write your
files and the vault, run programs, drive your desktop and reach the web. Treat enabling it like
giving someone your unlocked session.

**Think of the agent as your user account without your password.** Whatever your account can do
without typing a password, the agent can do too, and that can include becoming root. There is no
sandbox, and there cannot be one while the agent is meant to drive your desktop: everything that
lets it start an application for you also lets it start a command outside the service.

- **`NoNewPrivileges=yes`** stops a setuid program the agent runs itself (`sudo`, `su`, `pkexec`),
  however the command is spelt. It binds only the service's own processes. A command the agent has
  another of your processes start runs without it: `systemd-run --user`, the compositor's `exec`,
  D-Bus activation, or a file it writes that your session runs later.
- **So the agent can become root without asking you** wherever your account has a `NOPASSWD` sudo
  or doas rule, sudo or polkit accepts a face or fingerprint, your user is in Nix's
  `trusted-users` or in the `docker` or `libvirt` group, or a polkit rule lets you act as root
  without a password. If any of this applies, do not enable it, or remove those grants.
- **The deny list is a courtesy.** Refusing `sudo` and friends by command word gives the model a
  clean refusal to report. String matching is not a boundary and is not meant as one.
- **Prompt injection is the real risk.** Notes, files, command output and web pages reach the
  model as text, and an agent that acts without confirmation can be steered by text it reads.
  There is no barrier between reading a note and posting it to the web. Do not point it at vaults,
  folders or pages you do not trust, and keep backups.
- **A real boundary** would be a separate user account or a filtered session bus. Both take away
  what Computer is for, so neither is done.

In server mode a request arrives with one of three trust levels. The **local socket** has full
access and is the only one that may mint tokens or revoke devices. An **mTLS device** can use
Computer in the role it was enrolled with; automated and restricted turns can never make a host
node run a command, read or write a file or do a task, which the server and the node both check. A
**sandbox caller** holds a token for one coding session and may ask and read its own status. A
browser session has no path to the agent. The coding sandbox is a prototype, and a host node runs
commands and opens files as the node's user.

## What is kept, and where

- **The log** (the journal) has ids, sizes, timings and tool kinds. Request and answer text and
  commands appear only with `-v`; memory contents, attachment payloads and secrets never.
- **History, threads, schedules and coding sessions**: `history.db` in the state directory
  (SQLite, mode 0600), pruned as `[history]` says. On a server that database is the only one.
- **Long answers**: files in `$XDG_RUNTIME_DIR/hey-computer/`, gone at logout.
- **agy keeps everything that was said**, as any agy session does: conversations, full transcripts
  and logs under `agy/` in the state directory, deleted after `agent.history_days`.
- **Keys**: the server's CA key in `server.pki_dir`, a device's certificate and key in
  `[client].cert_dir`.
- Requests and answers go to Google's model service, as with any agy use. With `[context]`
  enabled that includes window titles and the active browser tab's URL and title.

## Limitations

- When no desktop node is online and no phone reconnects in time, a finished answer is only in
  the history (`hey-computer history`, `tasks`). There is no browser push.
- Terminals of sandbox coding sessions exist only as `hey-computer coding attach`, over mTLS.
- On macOS, `view` and `tasks open` need the native `Hey Computer.app`.

## Development

`nix develop`, then `nix flake check` before every commit. [`AGENTS.md`](AGENTS.md) has the
commands and the rules, [`docs/OPERATIONS.md`](docs/OPERATIONS.md) the deployment.

Licence: MIT, except for the photos in `assets/scenes`, which are © Marius Niveri, all rights reserved
([`SOURCES.md`](assets/scenes/SOURCES.md) names them).

The Android app contains the typeface [Reforma](https://pampatype.com/reforma), © 2018 Universidad
Nacional de Córdoba, designed by Alejandro Lo Celso, PampaType, under
[CC BY-ND 4.0](https://creativecommons.org/licenses/by-nd/4.0/), unchanged
([notice](android/app/src/main/assets/fonts/Reforma-LICENSE.txt)). The Linux and macOS apps only use
it if it is installed.
