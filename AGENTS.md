# AGENTS.md

`homebeat` is a home automation service for a single home, running on a Raspberry Pi 2
(ARMv7, 1 GB of RAM). See `README.md`.

- **Local only**: devices are reached over the local network, never through a cloud. Only the
  optional secure access (`src/https/`) talks to the internet: Let's Encrypt and the DNS service.
- **From the internet**, when it is chosen, nothing is given nor done before the password: every
  route under `/api` goes behind `session::guard`. The `http` port is for the home only.
  The box is asked to lead its port to the `https` one (`src/gateway/`): only the gateway of the
  network is asked, and the rules homebeat did not set are never changed.
- **Light**: few dependencies, each justified. Prefer pure Rust crates: C is compiled for
  the Pi by `zig`, through `tools/arm-cc`, for SQLite and `ring` (TLS) only.
- **Settings** are changed in the settings page and kept in SQLite (`src/settings.rs`), never in
  a file to edit. They apply at once (`src/control.rs`), without a restart.
- **Secrets** are settings too: the API takes them and never gives them back, nothing logs them,
  and the database is for its owner only. `homebeat.db*` is ignored by git.
- **Never cut the power of a running machine**: the NAS shuts itself down first.
- **UI**: Vue 3, Vuetify, Pinia and vue-router in `ui/`, embedded in the binary: Node never
  runs on the Pi. Its texts are in French. It loads nothing from the internet: icons are
  imported one by one from `@mdi/js`, the font is the system's. Check it in light and dark,
  and 360 px wide.
- **API**: under `/api`, declared with `utoipa`. After a change to it, run
  `cargo x generate`, which rewrites `ui/openapi.json`; never edit it by hand.
  The UI calls the API through the client orval generates from it, never `fetch`:
  `ui/src/api/request.ts` throws on any status but 2xx.
- **Devices** are found over mDNS (`src/discovery.rs`), never by a fixed address, and those
  added are kept in SQLite (`src/store.rs`): write rarely, the Pi runs on an SD card.
- **Development tools**: `cargo x`, in `xtask/`, which has no dependency.
- Before committing: `cargo x check`, then `cargo x build`.
- Commit messages follow Conventional Commits.

Decisions taken on this repository's issues are in `.pacenotes/decisions/`, one file each: read those about what you change, and ask before going against one. <!-- pacenotes:decisions -->
