# AGENTS.md

`homebeat` is a home automation service for a single home, running on a Raspberry Pi 2
(ARMv7, 1 GB of RAM). See `README.md`.

- **Local only**: devices are reached over the local network, never through a cloud.
- **Light**: few dependencies, each justified. Prefer pure Rust crates: one that builds C
  code breaks `cargo pi`, which has no ARM C compiler.
- **Secrets** live in `homebeat.toml`, ignored by git. `homebeat.example.toml` documents
  every key, with no real value.
- **Never cut the power of a running machine**: the NAS shuts itself down first.
- Before committing: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`,
  `cargo test`, `cargo pi`.
- Commit messages follow Conventional Commits.

Decisions taken on this repository's issues are in `.pacenotes/decisions/`, one file each: read those about what you change, and ask before going against one. <!-- pacenotes:decisions -->
