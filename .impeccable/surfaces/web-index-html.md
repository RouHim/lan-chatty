---
version: 1
slug: "web-index-html"
primary_target: "web/index.html"
related_targets: []
---

# Surface brief — lan-chatty web UI (replacement visual world)

## Scope
Whole single-page web UI in `web/` (index.html, style.css, app.js): chat view, online list, polls sidebar, files view, name gate, poll modal, toasts. Function, copy, IDs, aria and the e2e DOM contract stay unchanged.

## Mode
Operate — visitors complete a task (chat, see who is online, vote) at a LAN party, at night, half-distracted. World lends type, palette, density, one signature move; layout, navigation and controls stay standard web.

## Audience & job
Every guest at the party, zero setup, phone or laptop browser. Job: read the chat, see who is online, vote in polls (pizza) in one glance at 1am.

## Proof
Real product: single Rust binary, embedded frontend, SSE live updates, SQLite history, optional host-folder files. No invented claims.

## Constraints (pinned)
Dark night scene; system fonts only, no webfonts/CDN/image assets (offline scratch image); English; name lan-chatty; plain HTTP; all features and copy preserved; e2e selectors in e2e/run.mjs must keep passing; success = fast party readability, wrong = sacrificing readability or familiar controls for looks.

## Direction
FPS HUD game-overlay world, picked by the user from three gaming prototypes (variant C), with the presence radar removed per user request — the online list stays a normal list.

## Direction contract
- THESIS: The party chat reads like a game HUD — kill-feed message rows, objective-style polls, an ammo-counter composer — refusing the incumbent dark-glass-plus-neon-accent chat default and the generic SaaS dashboard opposite.
- OWN-WORLD: Near-black blue-charcoal ground (#05080a), hairline HUD lines (#12303a), cyan #22d3ee as the action accent, amber #fbbf24 for identity/data, mono for labels/meta/numerals, sans for message bodies, sharp 3-4px radii, segmented gauge tracks. Recognizable with content removed: Mono Link brand monogram, corner-bracketed dialog panels, tabular numerals, hairline-framed rows.
- STORY: The visitor opens the host address, picks a name in a corner-bracketed briefing panel, reads the kill-feed chat, sees the normal online list and the objective poll with segmented gauges, sends from the ammo-counter composer, votes by clicking an objective row.
- FIRST VIEWPORT: Topbar = Mono Link + lowercase lan-chatty wordmark left, chat/files HUD tabs, amber "playing as <name>" right. Main = kill-feed message list (flexible) + 340px sidebar (online list, polls). Composer pinned bottom: input, live "n / 2000" ammo counter, cyan SEND. Below 860px the active view fills the first viewport and the rest stacks.
- FORM: Prototype variant C "FPS HUD" (`.impeccable/mocks/decision/gaming-C.html`), user-picked; user steer quoted: "geh mal richtung gaming"; modification quoted: "aber ohne dieses komische radar ding, normale liste ist fine". seed:48509e23be0b14fc (roll context; the direction itself was pinned by the user's steer and prototype pick, not by the roll's assignment).
- FINISH: "unreviewed and undocumented is unfinished; this build ends with the finish review, the verdict, DESIGN.md, and every shipping raster carrying its provenance"

## Open decisions
None. Logo decision recorded: Mono Link (N1), selected by the user from `.impeccable/mocks/logo/round2/logo-prototypes.html` and folded into the inline app marks, favicon, `assets/icon.svg`, and `.github/readme/banner.svg`. Prototype sets stay throwaway in `.impeccable/mocks/` (capture on a throwaway branch optional, user decides on commit).
