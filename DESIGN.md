# lan-chatty design system

Single-page chat UI, English, dark "carbon + electric lime" on liquid glass, code-first — no images, no webfonts (the binary must run from a scratch image offline). `color-scheme: dark` themes UA controls (placeholder, caret, scrollbars, focus rings); text selection is lime.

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
| `--glass-bg` | `rgba(18,22,27,0.62)` | translucent fill of glass surfaces |
| `--glass-border` | `rgba(255,255,255,0.09)` | hairline on glass surfaces |
| `--glass-sheen` | `rgba(255,255,255,0.06)` | top specular highlight gradient |
| `--ease-out` | `cubic-bezier(0.16,1,0.3,1)` | entrance easing for all motion |

Author names get a deterministic hue (`hsl(h 65% 70%)`, h = string hash) so regulars are recognizable.

## Type

- `--sans`: system stack (`-apple-system, Segoe UI, Roboto, …`) for body text.
- `--mono`: `ui-monospace, SF Mono, Cascadia Mono, Menlo, Consolas, monospace` for the brand, usernames, timestamps, buttons, poll meta, filenames, sizes, and upload progress — the "terminal at a LAN party" voice.

## Layout

- Topbar: brand left (static block caret), view switch (`chat` / `files`, the latter only when `files_enabled`) next to it, "playing as \<name\>" right — click to rename. Chrome on the x=12px page grid. Below 860px the view switch wraps onto its own full-width row in the topbar.
- Two views. Chat view: chat (flexible) + 340px sidebar (online users, polls). Files view: one full-width files panel replacing chat and sidebar. Below 860px the active view fills the first viewport (chat messages and the file list scroll inside their panels, chat composer pinned to its bottom) and the rest stacks under it.
- Chat: scrollable message list, composer pinned to the bottom. Own messages right-aligned with lime border and a faint lime tint. System messages (join/leave) are centered muted mono lines without a bubble, same voice as the empty hints. Empty chat shows a muted mono hint ("no messages yet — say hi").
- Files, only when `files_enabled` is true: its own view opened from the topbar switch. Header holds `refresh` and the always-visible `upload to /` action; breadcrumbs navigate host-managed subfolders; entries render as a responsive auto-filling grid of file links with sizes and folder buttons (folders first), scrolling inside the view. Uploads run sequentially with native progress rows (waiting, uploading, done, error; errors hide the bar) and always target root, independently of the folder being browsed. Loading, empty, and error copy stays centered inline; no modal, drag-and-drop, delete, rename, or folder creation.
- Polls: cards with percentage bars (lime gradient fill animated via `scaleX`), counts + voter names per option, close/delete for the creator only. "+ new poll" opens a modal (backdrop click / Escape closes) with a "multi-vote" checkbox; empty poll list shows a muted mono hint. Creating a poll happens in a modal dialog opened via "+ new poll" in the polls panel header — never as an always-visible form in the sidebar. On multi polls clicking an option toggles it (voted = lime border), the meta line carries a "multi" tag, and an open poll shows an "add an option…" row so anyone can append free-text options (ordering use case).

## Surfaces & motion

- Panels/topbar/toasts are liquid glass: translucent fill (`--glass-bg`) + `backdrop-filter: blur(16px) saturate(1.5)` + top sheen + hairline (`--glass-border`) + offset drop shadow, over a slow pure-CSS aurora background (`body::before/::after`, no assets). On Chromium the topbar additionally gets SVG `feDisplacementMap` refraction (`@supports (backdrop-filter: url(#lg-refract))`, inline `#lg-refract` in index.html); Safari/Firefox fall back to blur-only. `prefers-reduced-transparency: reduce` gets solid panels.
- The name gate / poll modal are the focal moment: blurred dimmed backdrop, card rises in with `gate-in` (320ms), and `.leaving` fades the overlay out on close.
- Motion: one entrance language (`rise-in` for messages/poll cards, `pop-in` with capped stagger for user pills, `gate-in` for dialogs, `toast-in`/`toast-out` for toasts, `fade-out` on poll delete, vote fill animated via `transform: scaleX(--fill)`), exponential ease-out (`--ease-out`), press feedback is `scale(0.96)` on `:active`. Under `prefers-reduced-motion: reduce` everything becomes a ≤150ms opacity fade and the aurora stops drifting. Files add no decorative motion; native progress indicates upload state only.

## Interaction

- First visit shows a name gate (no accounts — name lives in `localStorage`); name gate and poll modal are `role="dialog"` overlays that fade in/out and set the rest of the page `inert` while open. Escape or a backdrop click closes the poll modal and the rename gate once a name is set; the first-visit gate is mandatory.
- Live updates via `EventSource`; toasts (bottom center) surface API errors with a fade-out; `aria-live` on messages, file status, upload progress, and toasts. Keyboard focus gets a 2px lime outline; text inputs show a lime border + ring instead.
- All user content, including filenames, is rendered via `textContent` — no `innerHTML` with user data (the only SVG is the static remove-option icon). File URLs are built with `encodeURIComponent`.
