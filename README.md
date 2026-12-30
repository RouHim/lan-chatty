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

There are no accounts. Your display name lives in your browser's local storage, and the online list shows who is connected right now.

## Features

- One shared chat room with live updates for everyone on the LAN; joins and leaves appear as system messages in the chat (only on a real online change, so reconnects stay silent)
- Freely chosen display names and an online list of who is connected
- Polls with 2 to 10 options, one changeable vote per name — or a multi-vote poll where clicking an option toggles it and anyone can append free-text options while the poll is open (up to 30 total, e.g. for a pizza order)
- Live results with voter names; poll creators can close or delete their own polls
- Dark interface that also works in a phone browser

## Run the container

### Prerequisites

Docker on the machine that will host the chat.

```sh
docker build -t lan-chatty .
docker run --rm -p 47811:47811 lan-chatty
```

Then open `http://<host-ip>:47811` in a browser on every machine at the party.

To keep the container running across host reboots and bind it to one LAN address only:

```sh
docker run -d --name lan-chatty --restart unless-stopped -p 192.168.0.10:47811:47811 lan-chatty
```

## Configuration

| Name | Description | Default value | Example |
| --- | --- | --- | --- |
| `PORT` | TCP port the server listens on, bound to `0.0.0.0` | `47811` | `8080` |
| `LAN_CHATTY_DB_PATH` | Path of the database file inside the container | `/data/chat.db` | `/data/party.db` |
| `LAN_CHATTY_LOG` | Log level: `trace`, `debug`, `info`, `warn`, `error` | `info` | `debug` |

Pass variables with `docker run -e PORT=8080 ...`.

## Limitations

- Plain HTTP only: run it on a trusted LAN, never on the open internet.
- No accounts: anyone can pick any name, and names are not verified.
- The chat lives inside the container: `docker rm` wipes all messages and polls, and joining shows only the last 100 messages.

## HTTP API

| Method & path | Body / query | Description |
| --- | --- | --- |
| `GET /` | none | single-page UI |
| `GET /api/state` | none | `{messages, polls, users}` bootstrap |
| `GET /api/events?session=&name=` | none | live event stream, events: `message`, `poll`, `poll_deleted`, `users` |
| `POST /api/messages` | `{author, text}` | post a message (name up to 32 chars, text up to 2000 chars) |
| `POST /api/polls` | `{author, title, options[], multi?}` | create a poll (title up to 200 chars, 2 to 10 options up to 100 chars; `multi` defaults to false) |
| `POST /api/polls/{id}/vote` | `{author, option_index}` | vote; on multi polls toggles that option, otherwise changes the vote |
| `POST /api/polls/{id}/options` | `{option}` | append a free-text option to an open poll (up to 100 chars, up to 30 options total) |
| `POST /api/polls/{id}/close` | `{author}` | close poll (creator only) |
| `DELETE /api/polls/{id}?author=` | none | delete poll (creator only) |

Errors come back as `{ "error": "..." }` with status 400, 403, 404, 405, or 413.

## Development & design

- [DEVELOPMENT.md](DEVELOPMENT.md) — local build, checks, e2e tests, image rebuild
- [DESIGN.md](DESIGN.md) — UI design tokens and decisions
