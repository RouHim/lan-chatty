---
name: lan-chatty
description: FPS HUD design system — near-black ground, hairline cyan/amber lines, kill-feed chat, segmented gauges; system fonts only, no runtime assets.
colors:
  hud-bg: "#05080a"
  panel: "#081014"
  panel-raised: "#0b171d"
  panel-sunken: "#060d10"
  gauge-track: "#0e1e26"
  line: "#12303a"
  line-bright: "#1d4a5a"
  text: "#e6f1f5"
  muted: "#708f9a"
  accent-cyan: "#22d3ee"
  accent-cyan-dim: "#0e7490"
  accent-cyan-bright: "#67e8f9"
  accent-amber: "#fbbf24"
  accent-amber-dim: "#7c5e10"
  danger: "#ff5d73"
  danger-dim: "#7f2a38"
  on-accent: "#04121a"
typography:
  brand:
    fontFamily: "-apple-system, Segoe UI, Roboto, Helvetica Neue, Arial, sans-serif"
    fontSize: "16px"
    fontWeight: 800
    letterSpacing: "-0.04em"
  label:
    fontFamily: "ui-monospace, SF Mono, Cascadia Mono, Menlo, Consolas, monospace"
    fontSize: "11px"
    fontWeight: 700
    letterSpacing: "0.22em"
  body:
    fontFamily: "-apple-system, Segoe UI, Roboto, Helvetica Neue, Arial, sans-serif"
    fontSize: "14.5px"
    lineHeight: 1.5
  data:
    fontFamily: "ui-monospace, SF Mono, Cascadia Mono, Menlo, Consolas, monospace"
    fontSize: "11px"
  ui-sm:
    fontFamily: "ui-monospace, SF Mono, Cascadia Mono, Menlo, Consolas, monospace"
    fontSize: "12px"
  ui:
    fontFamily: "ui-monospace, SF Mono, Cascadia Mono, Menlo, Consolas, monospace"
    fontSize: "13px"
rounded:
  sm: "3px"
  md: "4px"
spacing:
  sm: "8px"
  md: "14px"
  lg: "20px"
components:
  button-primary:
    backgroundColor: "{colors.accent-cyan}"
    textColor: "{colors.on-accent}"
    rounded: "{rounded.sm}"
    padding: "9px 16px"
  button-primary-hover:
    backgroundColor: "#67e8f9"
  button-ghost:
    backgroundColor: "transparent"
    textColor: "{colors.muted}"
    rounded: "{rounded.sm}"
  input-text:
    backgroundColor: "{colors.panel-sunken}"
    textColor: "{colors.text}"
    rounded: "{rounded.sm}"
    padding: "9px 12px"
  tab-active:
    backgroundColor: "{colors.accent-cyan}"
    textColor: "{colors.on-accent}"
    rounded: "{rounded.sm}"
  panel:
    backgroundColor: "{colors.panel}"
    rounded: "{rounded.md}"
  poll-card:
    backgroundColor: "{colors.panel-raised}"
    rounded: "{rounded.sm}"
  toast:
    backgroundColor: "{colors.panel}"
    textColor: "{colors.text}"
    rounded: "{rounded.sm}"
---

# Design System: lan-chatty

## Overview

The north star is **the Party HUD**: the chat screen reads like a game overlay dropped over the party — a kill-feed message log, an objective poll with segmented gauges, an ammo-counter composer — while every control stays a standard web control. Built for a dark room at night, on laptops and phones, read half-distracted at 1am. System fonts only, zero runtime image or font assets: the binary must run offline from a scratch image. The previous carbon-and-lime liquid-glass world was explicitly replaced; nothing of it (blur, aurora, sheen, refraction) may return.

## Colors

- **Ground:** `hud-bg` #05080a near-black blue-charcoal; panels `panel` #081014, raised rows `panel-raised` #0b171d, sunken inputs `panel-sunken` #060d10, gauge track `gauge-track` #0e1e26.
- **Lines:** `line` #12303a hairlines carry all structure; `line-bright` #1d4a5a on hover.
- **Text:** `text` #e6f1f5 primary, `muted` #708f9a secondary (never darker — contrast floor on these grounds).
- **Accents:** `accent-cyan` #22d3ee (dim #0e7490, hover bright #67e8f9) for actions, selection, focus, own content; `accent-amber` #fbbf24 (dim #7c5e10) for identity and data — names, counts, timestamps, presence, the ammo counter. `danger` #ff5d73 (dim #7f2a38) for errors and delete. `on-accent` #04121a is the text color on filled cyan.

**The Two-Accent Rule.** Cyan means *you can act or it is yours*; amber means *this is identity or data*. Never swap them, never introduce a third accent; author name hues (deterministic hsl from app.js) are content, not accent.

**The Hairline Rule.** Structure is drawn with 1px lines, never with fills, shadows or gaps. Panels are flat `panel` with a `line` border and a faint inset top highlight `inset 0 1px 0 rgba(34,211,238,.05)`.

## Typography

- **Brand:** system sans 16px/800, `-0.04em` tracking, lowercase, with the inline SVG Mono Link mark and a cyan `-chatty` suffix.
- **Labels:** mono 11px/700, `0.14–0.22em` tracking, uppercase — section headers, tabs, buttons, modal titles, empty hints. Chrome labels only.
- **Body:** system sans 14.5px/1.5 for message text and all user content.
- **Data:** mono 11px, tabular numerals — timestamps, vote counts, percentages, file sizes, meta lines, the ammo counter.
- **Ramp:** 11px (labels, data) · 12px mono (name button, author names, pills, toasts, button labels) · 13px (inputs, online list mono; sans for option labels and the gate hint) · 14.5px sans body · 16px brand. No other sizes.

**The Mono-Data Rule.** Monospace is for labels, meta, numerals and inputs only. Message bodies, poll titles, option labels, voter names, file names and user names stay sans and are never uppercased — uppercase is applied by CSS to chrome labels only, so DOM copy and e2e selectors stay lowercase.

**The Size Floor.** Functional text never goes below 11px; `muted` never goes below #708f9a on these grounds (WCAG AA 4.5:1).

## Layout

- Topbar: Mono Link mark + lowercase wordmark left, chat/files tabs, amber "playing as <name>" right; hairline bottom border. Below 860px the tabs wrap onto their own full-width row.
- Main grid: `1fr 340px` — kill-feed chat left, sidebar (online list, polls) right; 14px gaps and padding. Below 860px the active view fills the first viewport and the rest stacks beneath it, composer pinned.
- Chat is a feed: full-width rows separated by hairlines, author square + name + right-aligned timestamp, body beneath. Own rows carry a full inset cyan ring plus a faint cyan tint. System join/leave lines are centered amber caps between dashed hairlines.
- Composer pinned at the bottom: attach-image ghost button, input, live amber `n / 2000` ammo counter (hidden from AT, decorative), filled cyan SEND. A pending attachment shows as a hairline preview row above the input (44px thumbnail, cyan progress bar while uploading, remove button).

**The Feed-Row Rule.** Messages are rows in one continuous feed, not bubbles; alignment, color and rings carry state, never floating cards.

## Elevation & Depth

Flat by default. Dialogs float with `0 20px 60px rgba(0,0,0,.6)` over a flat `rgba(3,6,8,.82)` dim — no backdrop blur anywhere. Toasts use `0 10px 30px rgba(0,0,0,.5)`. The own-message highlight is a full inset ring (`inset 0 0 0 1px accent-cyan-dim`) plus tint — never a one-sided bar.

## Shapes

Radii are sharp: 3px on controls and rows, 4px on panels and dialogs. Markers are CSS-drawn squares (author color chips, online dots, file/folder glyphs: outlined square = file, filled cyan square = folder), the inline SVG Mono Link monogram for the brand, a clip-path triangle as the name-button marker, and cyan corner brackets (top-left + bottom-right, 14px, 2px) on dialog panels. The Mono Link construction (cyan L, amber cap, dim-cyan foot) is shared by the inline brand SVGs and data-URL favicon in `web/index.html`, the docs-only `assets/icon.svg`, and `.github/readme/banner.svg`; the app loads no icon asset files.

## Components

- **Buttons:** filled cyan primary (dark `on-accent` text, hover #67e8f9), hairline ghost (muted, brightens on hover), danger (red text/border). Mono caps, 3px radius, `scale(.96)` press feedback. Small variant 11px.
- **Tabs:** hairline-bordered mono caps; active tab is filled cyan with dark text.
- **Inputs:** sunken #060d10, 1px line border, mono 13px, cyan caret; focus = cyan border + `0 0 0 3px rgba(34,211,238,.12)` ring.
- **Poll gauge:** option button with a static segmented track (9px cells, 3px gaps, `gauge-track` on `hud-bg`); the cyan fill is a separate layer scaled by `transform: scaleX(var(--fill))` bound to the real vote share, brightest at its leading edge; exact count and percent printed in amber mono. Voted = full cyan border + soft cyan glow. Closed polls dim option rows to 60% opacity so results stay legible while voting is disabled.
- **Online list:** plain vertical rows (no radar, per product decision), square cyan dot + mono name; own row highlighted by a full cyan-dim border.
- **File rows:** hairline-separated grid rows; outlined square = file, filled square = folder; sizes in amber tabular mono; current breadcrumb is a cyan chip.
- **Chat images:** caption above, then the image constrained to the feed width and max 240px height with 1px line border and 3px radius; opens the original in a new tab. Own-row cyan ring and tint carry through the row. Composer attach/remove buttons use authored inline SVG strokes, never glyphs or emoji.
- **Dialogs:** flat panel, hairline border, cyan corner brackets, mono caps title; overlay dims flat, no blur; Escape and backdrop click close (first-visit name gate is mandatory).
- **Toasts:** bottom-center, full 1px danger-dim border with a red-tinted solid panel, mono text; auto-dismiss with fade-out.

## Do's and Don'ts

- Do keep system font stacks only — no webfonts, CDN links or image assets (offline scratch image).
- Do keep all DOM copy lowercase and unchanged; apply uppercase via CSS to chrome labels only.
- Do keep the e2e DOM contract (IDs, classes, aria) intact when restyling.
- Do honor `prefers-reduced-motion` (≤150ms fades) and `prefers-reduced-transparency` (solid dim).
- Don't reintroduce glass, backdrop blur, aurora gradients, sheen or SVG refraction — the replaced world stays replaced.
- Don't add a presence radar or map; the online list stays a normal list.
- Don't use one-sided accent bars, glyph/emoji icons, gradient text or hard offset shadows.
- Don't drop functional text below 11px or muted below #708f9a.
- Don't uppercase or restyle user content (names, messages, poll text, file names).
