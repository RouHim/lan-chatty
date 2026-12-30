# Development

Source layout: flat files in `src/` (declared once in `src/main.rs`), frontend in
`web/` embedded into the binary at compile time. The Dockerfile builds a static
musl binary in a `rust:alpine` stage and copies it into a `FROM scratch` image.

## Checks

```sh
cargo test          # unit + integration tests (BDD-style names)
cargo clippy --all-targets
cargo fmt --check
```

## Run locally without Docker

```sh
LAN_CHATTY_DB_PATH=/tmp/chat.db PORT=47811 cargo run
```

## E2E tests (real browser)

```sh
cd e2e && npm install && node run.mjs
```

Starts the release binary on a free port with a temp database and drives a real
chromium (`CHROMIUM_BIN`, default `/usr/bin/chromium`; server binary via
`LAN_CHATTY_BIN`, default `target/release/lan-chatty`) through the usual
workflows: join, send/receive live messages, online list, join/leave system
messages, poll modal create/vote/close, multi-vote toggle + append option,
XSS escaping, validation toasts, history across restart.
14 tests, plain `node:test`, no framework.

## Rebuild and redeploy the image

```sh
cargo build --release
docker build -t lan-chatty .
docker rm -f lan-chatty
docker run -d --name lan-chatty --restart unless-stopped -p 192.168.0.10:47811:47811 lan-chatty
```
