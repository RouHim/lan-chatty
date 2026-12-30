# lan-chatty

LAN party chat with polls. One Rust binary, one Docker image, plain HTTP — no TLS, no accounts.

## Run

```sh
docker build -t lan-chatty .
docker run --rm -p 47811:47811 lan-chatty
```

Then open `http://<host-ip>:47811` on every machine at the party. Pick a name, chat, start polls.

## Data lifetime

The SQLite database lives at `/data/chat.db` **inside the container's writable layer** — no volume is mounted. `docker rm` (or `docker run --rm` exiting) wipes the whole chat. That is intentional.

## Configuration (environment variables)

| Variable | Default | Purpose |
|---|---|---|
| `PORT` | `47811` | TCP port the HTTP server binds (`0.0.0.0`) |
| `LAN_CHATTY_DB_PATH` | `/data/chat.db` | SQLite file location |
| `LAN_CHATTY_LOG` | `info` | Log level: `trace`, `debug`, `info`, `warn`, `error` |

## Features

- One global chat room, last 100 messages shown on join, all history kept until the container dies.
- Freely chosen usernames (stored in the browser's `localStorage`), shown in the online list.
- Generic polls: anyone creates a poll (title + 2–10 options), one changeable vote per username, live results with voter names, creator can close/delete.
- Live updates via Server-Sent Events; no WebSocket, no external frontend dependencies.

## API

| Method & path | Body / query | Description |
|---|---|---|
| `GET /` | — | single-page UI |
| `GET /api/state` | — | `{messages, polls, users}` bootstrap |
| `GET /api/events?session=&name=` | — | SSE stream, events: `message`, `poll`, `poll_deleted`, `users` |
| `POST /api/messages` | `{author, text}` | post a message (name ≤ 32 chars, text ≤ 2000 chars) |
| `POST /api/polls` | `{author, title, options[]}` | create a poll (title ≤ 200 chars, 2–10 options ≤ 100 chars) |
| `POST /api/polls/{id}/vote` | `{author, option_index}` | vote / change vote |
| `POST /api/polls/{id}/close` | `{author}` | close poll (creator only) |
| `DELETE /api/polls/{id}?author=` | — | delete poll (creator only) |

Errors come back as `{ "error": "..." }` with status 400/403/404/405.

## Development

```sh
cargo test          # unit + integration tests (BDD-style names)
cargo fmt
cargo clippy
LAN_CHATTY_DB_PATH=/tmp/chat.db PORT=47811 cargo run   # run locally without docker
```

## E2E tests (real browser)

```sh
cd e2e && npm install && node run.mjs
```

Starts the release binary on a free port with a temp database and drives a real
chromium (`CHROMIUM_BIN`, default `/usr/bin/chromium`) through the usual
workflows: join, send/receive live messages, online list, poll modal
create/vote/close, XSS escaping, validation toasts, history across restart.
12 tests, plain `node:test`, no framework.
