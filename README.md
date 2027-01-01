<p align="center">
  <img src=".github/readme/banner.svg" alt="lan-chatty" width="600">
</p>

<p align="center">
  <a href="https://github.com/RouHim/lan-chatty/actions/workflows/ci.yml"><img src="https://github.com/RouHim/lan-chatty/actions/workflows/ci.yml/badge.svg?branch=main" alt="CI status"></a>
</p>

<p align="center">
  A chat room with polls for your LAN party: one Docker image, plain HTTP, no accounts.
</p>

<p align="center">
  <img src="assets/screenshot.png" alt="lan-chatty chat view with messages, online users, and two polls" width="1400">
</p>

## Motivation

Built for LAN parties where nobody wants to create accounts, configure TLS, or administer a server. One machine hosts the room, and the chat can disappear when the container is removed.

## How it works

lan-chatty runs one server on the host machine. Other devices open its LAN address in a browser, and new messages, polls, and presence changes arrive over a persistent HTTP stream. Messages and polls are stored in a database file.

Display names live in each browser's local storage. There are no accounts, and reconnects do not create new join notices. When file sharing is enabled, the server also exposes a selected host folder.

## Features

- One shared chat room with live messages and join/leave notices.
- Freely chosen display names and a live online list.
- Polls with 2 to 10 options and one changeable vote per name.
- Optional multi-vote polls let each name toggle several options.
- Anyone can append free-text options to an open poll, up to 30 total.
- Live results with voter names; poll creators can close or delete their own polls.
- Chat images: attach one png, jpeg, gif, or webp image (up to 10 MiB) per message with an optional caption; images render inline in the feed and open full size in a new tab.
- Optional host-folder sharing with root uploads, upload progress, folder navigation, live refresh, and resumable downloads.
- A dark interface that works in desktop and phone browsers.

## Run the container

### Prerequisites

Docker on the machine that will host the chat.

The published image is available from [GitHub Container Registry](https://github.com/RouHim/lan-chatty/pkgs/container/lan-chatty). Start it with:

```sh
docker run --rm -p 47811:47811 \
  ghcr.io/rouhim/lan-chatty:latest
```

Open `http://<host-ip>:47811` in a browser on each machine at the party.

Use `ghcr.io/rouhim/lan-chatty:v2.0.0` instead of `:latest` to pin a fixed release. Published version tags include the `v` prefix.

For a persistent container, add `-d --name lan-chatty --restart unless-stopped`. To bind the port to one LAN address, use a mapping such as `192.168.0.10:47811:47811`.

### Run from a checkout with Docker Compose

```sh
docker compose up -d          # pulls ghcr.io/rouhim/lan-chatty:latest
docker compose up -d --build  # builds from the Containerfile instead
```

Then open `http://<host-ip>:47811`; stop with `docker compose down`. The chat database lives in the `lan-chatty-data` volume. To share a host folder, make `./lan-chatty-files` writable by UID/GID 1000 and uncomment the `environment` lines in `compose.yaml`.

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
| `LAN_CHATTY_FILES_DIR` | Existing readable and writable directory to share; file routes and files view are disabled when unset | `_(unset)_` | `/files` |

Pass variables with `docker run -e PORT=8080 ...`.

## Limitations

- Plain HTTP only: run it on a trusted LAN, never on the open internet.
- No accounts: anyone can pick any name, and names are not verified. When file sharing is enabled, anyone who can reach the server can upload arbitrary files and download every shared non-hidden file.
- By default, chat data lives inside the container. `docker rm` wipes messages, polls, and chat images, and joining shows only the last 100 messages. Mount `/data` to persist them; chat images live in the same database, so the file grows with every uploaded image. Shared files persist only when their host directory is mounted.
- Downloaded files and chat images are untrusted. Attachment downloads prevent direct browser rendering; chat images are limited to png, jpeg, gif, and webp and served with `nosniff`. Users can still choose to execute a downloaded program or script.
- Shared-folder uploads have no per-file byte limit and chat images are capped at 10 MiB; transfers have no concurrency limit. The server tries to keep 1 GiB free and rejects uploads that would cross that reserve. Concurrent writers can race the check, and unlimited transfers can exhaust threads, connections, or disk I/O.

## Upgrading from a root-based image

The container runs as numeric UID/GID `1000:1000`. The image includes a writable `/data` directory for the default volume-less setup. Existing host bind mounts for the database or files must be writable by that identity before upgrading, typically with `sudo chown -R 1000:1000 <host-directory>`. Startup fails instead of silently running with the wrong permissions.
