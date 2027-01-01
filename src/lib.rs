//! Hey Computer: a daemon for Computer that keeps one ACP agent warm and runs
//! requests as concurrent conversations, either as a local per-user daemon or
//! as a central server that workstation host nodes and enrolled devices reach
//! over mTLS.
//!
//! `cli` is the program itself, `copy` loads the shared user-facing wording
//! from `assets/copy.json`, `code_colors` how code looks from
//! `assets/code.json`, `daemon` owns the socket and dispatches every
//! request with its caller's trust level, `conductor` the agents and the
//! threads, `acp` the wire protocol to the agent, `environment` the agent's
//! private directory, `mcp` its MCP configuration and the internal stdio MCP
//! servers, `context` opt-in ambient time/desktop headers, `store` persistent
//! SQLite state (`history.db`), `present` TTS and opening Hey Computer,
//! `viewer` the Linux app (feature `viewer`), `overlay` where you ask on Linux
//! (feature `overlay`), `viewer_core` what it shares with
//! `viewer_bridge` (the macOS app's stdio sidecar) and needs no toolkit, `render` answer
//! exports (Markdown itself is read by `markdown-reformed`, which the
//! Android app shares), `policy` the deny list and lane policies,
//! `routing` per-turn profile routing, `protocol` and `ipc` the socket
//! protocol, `transport` a client's choice between the local socket and the
//! remote server, `liveness` how the two ends of a link notice that the other
//! has gone silent, `server` the central server's HTTPS/WSS listeners, private CA,
//! dashboard backend and the tasks it gives to host nodes, `node` the
//! workstation host node with its file access and its own agent, `coding` coding
//! sessions (discovery, orchestration, sandboxes, PTYs), `scheduler` scheduled
//! jobs, `projects` vault-backed projects, `memory` and `distill` durable
//! memory, `browser` the browser bridge client, `bridge` and `messenger` the
//! read-only messenger context, `notify` every notification that is shown,
//! `notify_filter` triage of other programs' notifications,
//! `menus` the menus that the desktop's launcher shows (feature `menus`, which
//! the server leaves out), `keyring` the Secret Service watcher, `icons` tool icons, `attachments`
//! `--file`/`--image` loading, `lines` bounded line reading, `look` Computer's
//! face and the wave it dives into (feature `viewer`), `debug` the hidden check
//! commands, `config` the TOML configuration, `widget` the tree of a
//! card that every host draws natively, `card_actions` what a control of a
//! card does, `card_tools` the music and the lights among that, `card_pictures`
//! the picture of a card that is in the vault, `mock` a scripted agent for the
//! tests.

pub mod acp;
pub mod attachments;
pub mod bridge;
pub mod browser;
mod card_actions;
mod card_pictures;
pub mod card_tools;
pub mod cli;
pub mod code_colors;
pub mod coding;
pub mod conductor;
pub mod config;
pub mod context;
pub mod copy;
pub mod daemon;
pub mod debug;
pub mod distill;
pub mod environment;
pub mod icons;
pub mod ipc;
pub mod keyring;
pub mod lines;
pub mod liveness;
#[cfg(feature = "viewer")]
pub mod look;
pub mod mcp;
pub mod memory;
#[cfg(feature = "menus")]
pub mod menus;
pub mod messenger;
pub mod mock;
pub mod node;
pub mod notify;
pub mod notify_filter;
#[cfg(feature = "overlay")]
pub mod overlay;
pub mod policy;
pub mod present;
pub mod projects;
pub mod protocol;
pub mod render;
pub mod routing;
pub mod scheduler;
pub mod server;
pub mod store;
pub mod transport;
#[cfg(feature = "viewer")]
pub mod viewer;
pub mod viewer_bridge;
pub mod viewer_core;
pub mod widget;

pub use markdown_reformed::highlight;
