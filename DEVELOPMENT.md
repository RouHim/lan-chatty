# Development

Source layout: flat files in `src/` (declared once in `src/main.rs`), frontend in
`web/` embedded into the binary at compile time. `src/files.rs` owns shared-folder
path confinement, listings, atomic uploads, and range downloads. The Containerfile
builds a static musl binary in a `rust:alpine` stage and copies it into a
`FROM scratch` image running as UID/GID 1000:1000.

## Checks

```sh
cargo test --locked          # unit + integration tests (BDD-style names)
cargo clippy --all-targets --locked -- -D warnings
cargo fmt --check
```

## Run locally without Docker

```sh
LAN_CHATTY_DB_PATH=/tmp/chat.db PORT=47811 cargo run
```

To enable the files panel, set `LAN_CHATTY_FILES_DIR` to an existing readable and
writable directory. Startup fails for a missing, non-directory, symlinked, or
unwritable path.

## E2E tests (real browser)

```sh
cargo build --release
cd e2e && npm install && node run.mjs
```

Starts the release binary on a free port with a temp database and drives a real
chromium (`CHROMIUM_BIN`, default `/usr/bin/chromium`; server binary via
`LAN_CHATTY_BIN`, default `target/release/lan-chatty`) through the usual
workflows: join, send/receive live messages, online list, join/leave system
messages, poll modal create/vote/close, multi-vote toggle + append option,
XSS escaping, validation toasts, chat image upload/preview/SSE/history/serving,
composer attachment edge checks, history across restart (including images),
file-config startup, host-folder navigation, downloads, external refresh,
sequential root uploads with progress, SSE file updates, and the disabled-files
state.
22 tests, plain `node:test`, no framework.

## Rebuild and redeploy the image

```sh
docker compose up -d --build
```

`compose.yaml` pulls the release image from ghcr.io, or builds it from the
`Containerfile` with `--build`, and keeps the chat database in the named volume
`lan-chatty-data`; stop and remove the container with `docker compose down`
(`-v` also deletes the volume). To build the image without compose:
`docker build -f Containerfile -t lan-chatty .` — podman finds the
`Containerfile` on its own.

The image runs as UID/GID 1000:1000 and includes a writable `/data`. See
`README.md` for host bind-mount permissions and the optional files-volume example.
The CI docker job also smoke-tests the user, `/data`, and a files upload/download.
