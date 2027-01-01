<p align="center">
  <img src=".github/readme/banner.svg" alt="lan-chatty" width="600">
</p>

<p align="center">
  A chat room with polls for your LAN party: one Docker image, plain HTTP, no accounts.
</p>

<p align="center">
  <img src="assets/screenshot.png" alt="lan-chatty main view with chat messages, the online list, and two polls" width="1400">
</p>

## Motivation

Built for evenings where everyone sits on the same network and nobody wants to set up accounts, TLS certificates, or a server admin. One container on one machine serves the whole party, and the chat is allowed to disappear when the container goes away.

## How it works

lan-chatty is a single self-contained binary that serves a chat page and a small HTTP API over plain HTTP. You start it in a Docker container on one machine at the party, and everyone else opens that machine's address in a browser. Messages and polls are stored in a database file, and every connected browser receives new content live over a persistent HTTP stream.

There are no accounts. Your display name lives in your browser's local storage, and the online list shows who is connected right now. An optional host-folder integration adds file uploads and downloads without changing the chat.

## Features

- One shared chat room with live updates for everyone on the LAN; joins and leaves appear as system messages in the chat (only on a real online change, so reconnects stay silent)
- Freely chosen display names and an online list of who is connected
- Polls with 2 to 10 options, one changeable vote per name — or a multi-vote poll where clicking an option toggles it and anyone can append free-text options while the poll is open (up to 30 total, e.g. for a pizza order)
- Live results with voter names; poll creators can close or delete their own polls
- Optional host-folder sharing with root uploads, upload progress, folder navigation, live refresh, and resumable downloads
- Dark interface that also works in a phone browser

## Run the container

### Prerequisites

Docker on the machine that will host the chat.

A release image is published on GitHub Container Registry, no local build needed:

```sh
docker run --rm -p 47811:47811 ghcr.io/rouhim/lan-chatty:latest
```

Pin a version tag like `ghcr.io/rouhim/lan-chatty:1.0.0` instead of `:latest` if you want a fixed release.

Then open `http://<host-ip>:47811` in a browser on every machine at the party.

To keep the container running across host reboots and bind it to one LAN address only:

```sh
docker run -d --name lan-chatty --restart unless-stopped -p 192.168.0.10:47811:47811 ghcr.io/rouhim/lan-chatty:latest
```

### Run from a checkout with Docker Compose

`compose.yaml` pulls the release image from ghcr.io (or builds it from the `Containerfile` with `--build`) and keeps the chat database in a named volume:

```sh
cp .env.example .env  # optional, the defaults work as-is
docker compose up -d          # pulls ghcr.io/rouhim/lan-chatty:latest
docker compose up -d --build  # builds from the Containerfile instead
```

Then open `http://<host-ip>:47811`. Stop with `docker compose down` (add `-v` to delete the database volume). To share a host folder via compose, set `LAN_CHATTY_FILES_DIR=/files` in `.env` and make the directory mounted at `/files` (host path `LAN_CHATTY_FILES_HOST_DIR`, default `./lan-chatty-files`) writable by UID/GID 1000.

### Share a host folder

Use a dedicated directory and make it writable by the container user:

```sh
mkdir -p ./lan-chatty-data ./lan-chatty-files
sudo chown -R 1000:1000 ./lan-chatty-data ./lan-chatty-files

docker run -d --name lan-chatty --restart unless-stopped \
  -p 47811:47811 \
  -v "$PWD/lan-chatty-data:/data" \
  -v "$PWD/lan-chatty-files:/files" \
  -e LAN_CHATTY_FILES_DIR=/files \
  ghcr.io/rouhim/lan-chatty:latest
```

Existing regular files and subfolders are available for download. Dotfiles, dot-directories, and symlinks are skipped. Browser uploads always go to the top-level `/` directory, even while browsing a subfolder. Uploaded files stay on the host when the container is removed.

## Configuration

| Name | Description | Default value | Example |
| --- | --- | --- | --- |
| `PORT` | TCP port the server listens on, bound to `0.0.0.0` | `47811` | `8080` |
| `LAN_CHATTY_DB_PATH` | Path of the database file inside the container | `/data/chat.db` | `/data/party.db` |
| `LAN_CHATTY_LOG` | Log level: `trace`, `debug`, `info`, `warn`, `error` | `info` | `debug` |
| `LAN_CHATTY_FILES_DIR` | Existing readable and writable directory to share; file routes and files view are disabled when unset | `(unset)` | `/files` |

Pass variables with `docker run -e PORT=8080 ...`, or set them in `.env` when using Docker Compose.

## Upgrading from a root-based image

The container now runs as numeric UID/GID `1000:1000`. The image includes a writable `/data` directory for the default volume-less setup. Existing host bind mounts for the database or files must be writable by that identity before upgrading, typically with `sudo chown -R 1000:1000 <host-directory>`. Startup fails instead of silently running with the wrong permissions.

## Limitations

- Plain HTTP only: run it on a trusted LAN, never on the open internet.
- No accounts: anyone can pick any name, and names are not verified. Anyone who can reach the server can upload arbitrary files and download every shared non-hidden file.
- By default the chat lives inside the container: `docker rm` wipes all messages and polls, and joining shows only the last 100 messages. Mount `/data` to persist them. Shared files persist only when their host directory is mounted.
- Downloaded files are untrusted. Attachment downloads prevent direct browser rendering, not a user choosing to execute a downloaded program or script.
- Uploads have no per-file byte limit and transfers have no concurrency limit. The server tries to keep 1 GiB free and rejects uploads below that reserve, but concurrent writers can race the check and unlimited transfers can exhaust threads, connections, or disk I/O.

## Development & design

- [DEVELOPMENT.md](DEVELOPMENT.md) — local build, checks, e2e tests, image rebuild
- [DESIGN.md](DESIGN.md) — UI design tokens and decisions
