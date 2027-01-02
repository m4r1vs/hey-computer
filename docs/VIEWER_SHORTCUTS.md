# Hey Computer Keyboard Shortcuts

Canonical reference for keyboard shortcuts across both the **macOS app** (`Hey Computer.app`) and the **Linux desktop app** (`hey-computer-viewer`).

> **Normal Mode vs. Input Mode:** Single-letter Vim shortcuts (`j`, `k`, `i`, `h`, `y`, `?`, `q`, …) are active only in **Normal Mode**—when no composer, search input or field of a card has focus. Press `Esc` once to leave any text input and return to Normal Mode.

---

## Escape Precedence (Exact 5-Step Chain)

Pressing `Esc` peels back one layer at a time in strict order:

1. **Blur active input** — unfocus the bottom composer, the search field (a search is cleared first, and the next `Esc` closes the switcher), or a card (on Linux: a field of it, or a day of a calendar card). A calendar card that shows another day goes back to its own first. In the find field, `Esc` closes the Find bar at once.
2. **Close active modal overlay or sheet** — dismiss Shortcuts (`?`), Export, or Code Snippet confirmation dialogs.
3. **Close the switcher** — what was typed into it goes first.
4. **Close the Find bar** — dismiss in-page search and clear active match highlights.
5. **Dismiss the window** — hides the resident window on macOS (for instant reopen) or closes the window on Linux. From **All conversations** Linux first goes back to the conversation that was open.

> `Esc` **never** cancels an actively streaming turn. Use the explicit **Cancel** control on the turn card or composer to stop a running request.

---

## Navigation & Scrolling (Normal Mode)

| macOS | Linux | Action |
| :--- | :--- | :--- |
| `j` / `k` | `j` / `k` | Scroll down / up smoothly |
| `Ctrl+d` / `Ctrl+u` | `Ctrl+d` / `Ctrl+u` | Scroll half-page down / up |
| `Ctrl+y` | `Ctrl+y` | Scroll one line up |
| `gg` / `G` | `gg` / `G` | Jump to top / bottom of the document |
| `↓` / `↑`, `Page Down` / `Page Up`, `Space` / `Shift+Space`, `Home` / `End` | — | Scroll the conversation by a line, by a page, or to its ends |
| `Ctrl+o` / `Ctrl+i` | `Ctrl+o` / `Ctrl+i` | Jump back / forward in scroll and view history |

---

## Search & Find

| macOS | Linux | Action |
| :--- | :--- | :--- |
| `/` or `⌘F` or `Ctrl+f` | `/` or `Ctrl+f` | Open Find in page, or search the conversations while their list is open |
| `n` / `N` | `n` / `N` | Jump to next / previous find match |
| `h` or `⌘K` | `h` or `Ctrl+k` | Search the conversations |

---

## Composer & Actions (Normal Mode)

| macOS | Linux | Action |
| :--- | :--- | :--- |
| `i`, `c`, or `⌘L` | `i` or `c` | Focus the "Ask Computer…" composer |
| `y` | `y` | Copy the selection, or else the latest answer (macOS) / the whole conversation (Linux) as Markdown |
| `⌘⇧C` | — | Copy the latest answer as Markdown |
| `Y` | — | Copy the selection, or else the latest answer, as plain text |
| — | `Y` | Copy the whole conversation as Markdown |
| `#` | `#` | Copy active thread / turn reference (`#<id>`) |
| `v` | `v` | Save the latest answer (macOS) / the whole conversation (Linux) to the configured Obsidian vault |
| `⌘E` or `Ctrl+e` | `Ctrl+e` | Open Export sheet (`.md`, `.txt`, `.html`) |
| — | `s` | Read aloud, or stop reading |
| `I` | `I` | Toggle per-turn metadata info strip |
| `D` | `D` | Toggle editorial drop caps |
| `?` | `?` | Toggle this Keyboard Shortcuts cheat-sheet |
| `q`, `Ctrl+q`, `Ctrl+w`, `⌘W` | `q`, `Ctrl+q`, `Ctrl+w` | Hide window (macOS) / close window (Linux) |
| — | `Ctrl+g` | Open prompt in external `$EDITOR` (composer focused, Linux) |

---

## Conversations

| macOS | Linux | Action |
| :--- | :--- | :--- |
| `h` or `⌘K` | `h` or `Ctrl+k` | Open or close the switcher |
| `⌘[` | `H` | All conversations |
| `↓` / `↑`, `Ctrl+n` / `Ctrl+p`, `j` / `k` outside of the search field | the same | Move down / up in the list |
| `←` / `→` | `←` / `→` | Choose an answer to the question of the selected conversation, with nothing typed |
| `Enter` | `Enter` | Open the conversation, or send the chosen answer |

---

## Composer (Input Mode)

| macOS | Linux | Action |
| :--- | :--- | :--- |
| `Enter` | `Enter` | Send prompt (or queue a follow-up while a turn is streaming) |
| `1`, `2`, … (`⌥1`, `⌥2`, … while typing) | — | Answer the open question with that choice |
| `Shift+Enter` | `Shift+Enter` or `Ctrl+Enter` | Insert a newline in the composer |
| `⌥Enter` | `Ctrl+Shift+Enter` | Nudge: interrupt and redirect the running answer at once. While a question is open it sends the answer, as `Enter` does (Linux) |
| — | `1` / `2`, `Alt+1` / `Alt+2` while you write | Answer a yes/no question |
| `⌘A` or `Ctrl+a` | `Ctrl+a` | Select all text in the input |
| `Ctrl+w` | `Ctrl+w` | Delete word backward inside text inputs |
| `⌘V` | `Ctrl+v` | Paste text, local files, or clipboard screenshots into the composer |

---

## Platform Notes

- **Appearance:** Hey Computer on macOS automatically follows macOS System Appearance (Light / Dark) using the Flexoki warm-paper / dark-ink palette. The theme color is the first color of `~/.theme/palette.json`. On Linux the app takes the colors of the desktop from `~/.theme/theme.json`, or makes them from that palette if the file is missing.
- **Floating prompt:** On macOS, `hey-computer-viewer --ask` shows the composer over whatever is open, without making Hey Computer the active app. The answer takes its place and pushes it down: a sheet of glass for each answer, with its cards, and a bubble above it for what was asked. A long answer stays in the middle of the screen: what scrolls out fades at the top and goes below the composer, and the bubble stays in sight until the next one pushes it out. The wave behind the composer says that Computer works, without a line for it. Called again it starts a new conversation. Other programs can open it for something: `--attach` adds files, which the app copies first, `--reply-to` goes on with the conversation of a turn (`--steer` interrupts it), `--placeholder` says what it is about, and `--default` is what `Return` sends while nothing is typed, announced by `--hint`. `Esc`, or anything else that takes the keyboard, closes it: a running conversation goes on without it, and text that was not sent is there again the next time. `⌘O` opens the conversation in the window. Ctrl works there like `⌘` for `A`, `C`, `O`, `V`, `X` and `Z`, whatever app is below. `Ctrl+W` deletes a word, `Ctrl+K` to the end of the line, and `Ctrl+D`, `E`, `H` and `Y` stay as macOS has them; the other letters do nothing.
- **Speaking:** On macOS, hold left `⌘A` in any app and speak: the words answer the question on the screen, or go on with the conversation in the window if that has the keyboard, or start a new one. While the key is down, a drop of glass with the face and the words hangs below the menu bar, and it does not take the keyboard. Clicks beside it go to what is below. It becomes the floating prompt that the answer appears in, or leaves if the words went to the window. A short tap opens the floating prompt, and another one closes it. In its empty field, hold `Space` to go on with the conversation that is there. `Esc` throws the words away until they are sent, and later it stops what is read aloud. macOS has to allow the key once, in System Settings under Privacy & Security (Accessibility, called Device Control and Data Access on macOS 27); everything else works without that.
- **Menu bar:** On macOS, the face in the menu bar thinks while Computer works, and raises its brows beside a violet dot if Computer needs your input. A click opens the window, and a right click asks something.
- **Switcher:** On macOS, `hey-computer-viewer --switcher` shows the list of conversations alone, over whatever is open. `Enter` opens one in the window, a question can be answered right there, and `Esc`, the same command again or a click beside it closes it. In the window it opens from the title. New conversations start in the floating prompt only.
- **Window lifecycle:** On macOS, `⌘W`, `q`, `Ctrl+q`, `Ctrl+w`, and step 5 of `Esc` hide the window while keeping Hey Computer resident for instant reopen (`hey-computer-viewer --toggle` or `⌘Q` to quit completely).
