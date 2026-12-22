---
title: "The control API"
description: "The sharing service's HTTP API on 127.0.0.1, which the apps and the command line use: shares, direct transfers, contacts, pairing and a stream of events, behind a bearer token."
order: 9
---

# The control API

The sharing service writes `control.json` (mode 600) with its port and access key into its folder:

- `~/Library/Application Support/quicfiles` on macOS;
- `%APPDATA%\quicfiles` on Windows;
- `$XDG_DATA_HOME/quicfiles` (or `~/.local/share/quicfiles`) on Linux.

Every request needs `Authorization: Bearer <token>`; requests carrying an `Origin` header (web pages) are refused.
The JSON types are in
[`crates/quicfiles-core/src/api.rs`](../../crates/quicfiles-core/src/api.rs).

| Request | Answer |
|---|---|
| `GET /v1/health` | `{version, pid}` |
| `GET /v1/shares` | `[ShareInfo]` |
| `POST /v1/shares` with `CreateShare` | `201 ShareInfo`, once the link works; `pending` when Cloudflare has yet to publish its name (the event `link_ready` tells when it has); with `network`, its `curl` and `curl_windows` hold the commands |
| `GET /v1/shares/{id}` | `ShareInfo` |
| `PATCH /v1/shares/{id}` with `ChangeShare` (`add_downloads`, `extend_secs`) | `ShareInfo`; `400` for a change past the limits, `409` once the share has ended |
| `DELETE /v1/shares/{id}` | `204`; stops the share at once |
| `GET /v1/transfers` | `[TransferInfo]`, the direct transfers under way |
| `POST /v1/transfers/send` with `SendDirect` (`path`, `include`, `to`) | `201 TransferInfo` with the `transfer_key`, once checksummed; with `to` (a contact's id) it is pushed to the contact, and the transfer key shown only if the contact cannot be reached (`show_transfer_key`) |
| `POST /v1/transfers/receive` with `ReceiveDirect` (`transfer_key`, `dest`) | `201 TransferInfo`; it connects in the background |
| `POST /v1/transfers/{id}/answer` with `{accept}` | `204`; the code matches (sending), or take the files (receiving); `404` for an unknown transfer, `409` when nothing is asked |
| `DELETE /v1/transfers/{id}` | `204`; cancels it |
| `GET /v1/me`, `PUT /v1/me` with `MeInfo` (`name`, `port`, `public`, `receive_dir`) | this machine as its contacts know it |
| `GET /v1/contacts` | `[ContactInfo]` |
| `PATCH /v1/contacts/{id}` with `{name}`, `DELETE /v1/contacts/{id}` | rename, remove; `404` for an unknown contact |
| `GET /v1/pairings` | `[PairingInfo]`, the pairings under way |
| `POST /v1/pairings/invite` | `201 PairingInfo` with the `invite` to give the other side |
| `POST /v1/pairings/join` with `{invite}` | `201 PairingInfo`; it connects in the background |
| `POST /v1/pairings/{id}/answer` with `{accept}`, `DELETE /v1/pairings/{id}` | the code matches; cancel; `404` for an unknown pairing, `409` when nothing is asked |
| `GET /v1/events` | Server-Sent Events, each `data:` one JSON `Event` tagged by `type` |
| `POST /v1/shutdown` | `202`; stops every share and the service |

Errors come as `{"error": "…"}`. `QUICFILES_HOME` moves the service's folder and `QUICFILES_PORT` fixes its port.
