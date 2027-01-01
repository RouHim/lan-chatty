# Product

<!-- impeccable:product-schema 1 -->

## Platform

web

## Users

Primary user: every guest at a LAN party, on the same network as the host machine, joining from any modern browser (including a phone browser). There are no accounts — the display name lives in the browser's local storage. Secondary audience: the host, the one person who runs the single Docker container on their machine. Success means anyone on the LAN can read and send messages and vote in polls within seconds of opening the host's address, with zero setup, and the chat is allowed to disappear when the container goes away.

## Product Purpose

lan-chatty is a shared chat room for a LAN party: one self-contained server binary serves a chat page and a small HTTP API over plain HTTP, and every connected browser receives new messages, polls, and presence changes live. It exists for evenings where everyone sits on the same network and nobody wants to set up accounts, TLS certificates, or a server admin. Success is the whole party chatting from plain browsers with zero setup, and nothing having to survive the container.

## Positioning

The only chat that needs zero setup on a trusted LAN: one container, plain HTTP, no accounts, no TLS, no admin. A Discord server, a messenger group, or a self-hosted IRC/Matrix server could not truthfully copy that, because they all demand accounts and/or setup. lan-chatty is deliberately ephemeral by default and never meant for the public internet.

## Operating Context

Run as a single Docker container on one machine at the party (release image from GHCR, or a local build per DEVELOPMENT.md); everyone else opens `http://<host-ip>:<port>` (default port 47811) in a browser. Optional bind mounts: `/data` for the database file (otherwise history is container-lived and joining shows only the last 100 messages) and a host directory via `LAN_CHATTY_FILES_DIR` for the optional shared-folder view. Configuration is via environment variables only: `PORT`, `LAN_CHATTY_DB_PATH`, `LAN_CHATTY_LOG`, `LAN_CHATTY_FILES_DIR`.

## Capabilities and Constraints

Confirmed functionality:

- One shared chat room with live updates for everyone on the LAN; joins and leaves appear as system messages only on real presence changes (reconnects stay silent); joining shows the last 100 messages.
- Freely chosen, unverified display names and a live online list of who is connected.
- Polls with 2 to 10 options and one changeable vote per name; multi-vote polls toggle votes per click and let anyone append free-text options while the poll is open (up to 30 total); live results with voter names; poll creators can close or delete their own polls.
- Chat images: one png, jpeg, gif, or webp image (up to 10 MiB) per chat message with an optional caption; images render inline in the feed, open full size in a new tab, and persist with chat history in the database. Available without the shared folder.
- Optional host-folder sharing when `LAN_CHATTY_FILES_DIR` is set: uploads always to the root folder with progress, folder navigation, live refresh, resumable downloads; dotfiles, dot-directories, and symlinks are skipped.
- Dark UI that also works in a phone browser; UI and docs in English.

Binding constraints:

- Plain HTTP over IPv4 only, no TLS — run on a trusted LAN, never on the open internet.
- No accounts: anyone who can reach the server can pick any name, upload arbitrary files, and download every shared non-hidden file.
- Single self-contained binary with the frontend embedded at compile time; no runtime webfonts, CDN, or image assets, because the binary must run from a scratch image offline.
- The container runs as numeric UID/GID 1000:1000; host bind mounts must be writable by that identity.
- Shared-folder uploads have no per-file byte limit; chat images are capped at 10 MiB. The server tries to keep 1 GiB of disk free and rejects uploads (shared files and chat images) that would cross that reserve.

Undecided facts: none recorded.

## Brand Commitments

Name: lan-chatty. Docs and UI in English. The current visual world is the FPS HUD system recorded in DESIGN.md (adopted by explicit user pick); beyond it, only the name, English, and the offline/no-webfont constraint are binding.

Logo direction: **Mono Link (N1)**, selected by the user from the round-2 prototypes. It replaces the previous crosshair. Identity assets: `assets/icon.svg` (docs-only 256x256 Mono Link), `.github/readme/banner.svg` (README banner), and the inline SVG Mono Link favicon and app brand marks in `web/index.html` (data URL and inline SVG).

## Evidence on Hand

- `assets/screenshot.png` — current main view capture (1440x1100) with synthetic users, messages, and polls.
- `assets/icon.svg` — docs-only 256x256 Mono Link icon.
- `.github/readme/banner.svg` — README banner.
- `README.md` — feature list, configuration table, limitations.

No testimonials, benchmarks, pricing, case studies, or deployment claims exist — do not fabricate any.

## Product Principles

1. Zero setup — no accounts, no TLS, no admin; one container serves the whole party.
2. Trusted LAN only — plain HTTP, never exposed to the public internet.
3. Ephemeral by default — chat and polls may disappear with the container; persistence only when the operator mounts a volume.
4. One self-contained binary that runs offline from a scratch image — no webfonts, CDN, or image assets.
5. Works in any modern browser, including phone browsers.

## Accessibility & Inclusion

Established in the shipped UI: keyboard-operable controls and dialogs with a visible focus outline, `aria-live` announcements for messages, presence, and errors, `role="dialog"` overlays that make the rest of the page inert while open, `prefers-reduced-motion` and `prefers-reduced-transparency` honored, and a layout that works in a phone browser.
