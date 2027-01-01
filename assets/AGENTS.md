# assets

- `copy.json`: single source of truth for shared cross-host user-facing copy across Rust
  (`src/copy.rs`, including the native GTK4 Linux viewer in `src/viewer/`), macOS
  (`SharedCopy.swift`) and Android (`SharedCopy.kt`). Update it here rather than duplicating
  strings per host.
- `turn.json`: the motion of the wave, and `needsYou`, the violet of everything that waits for the
  user. Apps that still draw the wave as a line read only its `wave`; those keys go when no app
  reads them any more.
- `face.json`: Computer's face: moods, outlines, springs, and the way into the wave and out of it.
  Numbers only, each host has its own colors. Linux reads both files in `src/look/`.
- `face-check.json`: what the prototype does at chosen moments. A test on each platform compares
  with it. Never edit it: `scripts/look/make.mjs check SITE` writes it, from the folder of the
  prototypes, which is not in this repository.
- `sounds/`: when the microphone runs and when the words are sent. `scripts/look/sounds.mjs` makes
  them.
- `code.json`: how code looks on every host, by the token of `markdown-reformed`'s `highlight` module.
  macOS (`CodeColors.swift`) and Android (`CodeToken.kt`) read it; its block in `viewer.css` is
  what `cargo test --lib code_colors` prints when it differs.
  - The colors are those of Marius's Neovim: cyberdream.nvim with the palette in its options.
    Nothing compares the two, nor the Obsidian theme, so a change there is copied by hand. In
    Neovim `:hi` shows the color of a group: `fg` is `@variable`, `kw` `@keyword`, `decl`
    `@keyword.type`, `num` `@number`, `op` `@operator`, `prim` `@type.builtin`, `str` `@string`,
    `fn` `@function`, `const` `@constant`, `meta` `@boolean`, `del` `Removed`, `title`
    `@markup.heading.1.markdown`, `strong` and `em` `@markup.strong` and `@markup.italic`; the
    others have the name of their group. Do it in light and in dark.
  - The grammars are not those of tree-sitter, so some code differs. In Nix, Bash inside of
    `''…''` is one string, and a function whose argument stands on the next line is a plain
    name. All headings of Markdown have the color of the first level. In the header of a diff
    only the signs and the names of the files are told apart.
- `viewer.css` and `markdown.css` (macOS): a change to how Markdown looks must also go into the
  Obsidian theme, `github.com/m4r1vs/obsidian-hey-computer`.
