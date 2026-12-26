# assets

- `copy.json`: single source of truth for shared cross-host user-facing copy across Rust
  (`src/copy.rs`), Linux (`viewer.js`), macOS (`SharedCopy.swift`, `turn.js`, `canvas.js`), and
  Android (`SharedCopy.kt`). Update it here rather than duplicating strings per host.
- `turn.json`: shared thinking-wave physics parameters consumed across hosts.
- `viewer.css` and `macos-canvas.css`: a change to how Markdown looks must also go into the
  Obsidian theme, `github.com/m4r1vs/obsidian-hey-computer`.
