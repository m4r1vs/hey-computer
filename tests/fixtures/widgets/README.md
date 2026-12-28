# Card fixtures

What `src/widget` makes of a stored card, and what a host has to make of the result. The Rust
tests in `src/widget/tests.rs` hold the daemon to these files. The renderers (JavaScript, Kotlin,
Swift) are tested against the same files, so that all four agree on what a card is.

Every file is invented. Nothing here was recorded from a real account.

## `expand/` and `authored/`

One stored card and its tree. `authored/` has the cards whose tree Computer wrote (kind `card`),
`expand/` the built-in kinds and the two kinds that no longer exist.

| Key | For | What it is |
|---|---|---|
| `about` | people | What the fixture shows. |
| `input` | Rust | The stored card: `kind`, `title`, `data`, and optionally `state` (`active`, `done`) and `automated`. |
| `input_snake` | Rust | The same `data` with snake_case keys. It has to give the same tree. |
| `view` | every host | The tree: what a client receives and draws. |
| `host` | Rust | For each control with a `host` action, its `id`. The arguments never leave the daemon and are in no file. |
| `values` | every host | What the inputs hold before anything is touched. With an action, a client sends the values of all inputs of the card, also of those that nobody touched. |
| `vectors` | every host | For some values of the inputs, the text of every `count` of the card, in the order they stand in. The `values` of a vector only name the inputs that differ from the start, so a host test puts them over the `values` of the fixture. A vector with `refused` in the place of `counts` holds values that the daemon does not take, and the reason it gives: the inputs of a card that is done are read-only, and only what they already hold is taken. |

A `host` action in `view` has `"sends": true` if it starts a turn, and says nothing if it does not.
A host disables such a control, like a `prompt` and a `submit`, while the conversation is answering.

A host test decodes `view`, checks that its own inputs give `values`, applies each vector and
compares its `count` texts.

`view`, `host` and `values` are written by the code:
`HC_WIDGET_BLESS=1 cargo test widget::tests::fixtures_expand` after a change that is meant to
change them. Read the diff before committing it, because the hosts follow these files. `input`
and `vectors` are written by hand.

## `rejected/`

A tree that Computer could write and must not: `tree` (with the widget's `title`, if the fixture
is about that) and the `reason` it is given, to the letter. Only Rust reads these.

## `tolerant/`

A `view` as a daemon of another version might send it: a newer one, with elements, names and actions
that the host does not know, or an older one, with a `submit` that no card has any more. The host must still show the card:

- `texts`: every text it shows, in order. The card's title and subtitle come first. Then, for each
  element: an item's title, subtitle and meta; the text of a `text` or a `badge`; a label; an
  image's `alt`; an option's label. Code and counts are left out.
- `disabled`: the names of the controls that cannot be used, because their action is unknown.
- `state`: what the card's state reads as. Only the word `active` is active. Any other word,
  something that is no word, and no state at all read as `done`: the inputs of a card that the
  host does not understand are not to be used.
