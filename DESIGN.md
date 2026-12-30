# lan-chatty design system

Single-page chat UI, English, dark "carbon + electric lime", code-first — no images, no webfonts (the binary must run from a scratch image offline).

## Palette

| Token | Value | Use |
|---|---|---|
| `--bg` | `#0b0e11` | page background |
| `--panel` | `#12161b` | cards, topbar |
| `--panel-2` | `#171c22` | message bubbles, inputs, hover fills |
| `--border` | `#232a32` | 1px hairlines |
| `--text` | `#e6edf3` | primary text |
| `--muted` | `#8b949e` | meta, timestamps, labels |
| `--lime` | `#c8f31d` | accent: brand, primary buttons, online dots, vote fills |
| `--danger` | `#ff6b6b` | error toasts |

Author names get a deterministic hue (`hsl(h 65% 62%)`, h = string hash) so regulars are recognizable.

## Type

- `--sans`: system stack (`-apple-system, Segoe UI, Roboto, …`) for body text.
- `--mono`: `ui-monospace, SF Mono, Cascadia Mono, Menlo, Consolas, monospace` for the brand, usernames, timestamps, buttons, poll meta — the "terminal at a LAN party" voice.

## Layout

- Topbar: brand left (blinking block caret), "playing as \<name\>" right — click to rename.
- Grid below: chat (flexible) + 340px sidebar (online users, polls). Below 860px the sidebar stacks under the chat.
- Chat: scrollable message list, composer pinned to the bottom. Own messages right-aligned with lime border.
- Polls: cards with percentage bars (lime fill on dark track), counts + voter names per option, close/delete for the creator only.

## Interaction

- First visit shows a name gate (no accounts — name lives in `localStorage`).
- Live updates via `EventSource`; toasts (bottom center) surface API errors; `aria-live` on messages and toasts.
- All user content rendered via `textContent` — no `innerHTML` with user data.
