---
issue: 1
date: 2026-12-27
paths: ["tools/arm-cc", "src/store.rs", ".cargo/config.toml"]
---
# SQLite through rusqlite, compiled for the Pi by zig

**Why**: SQLite was asked for, and the usual crate, `rusqlite`, compiles it from C, which the Pi build had no compiler for. `zig cc` is a whole ARM C toolchain in one Python package: `uvx` fetches it at a pinned version, so nothing is installed on the system, and the CI uses the same.

**Ruled out**: - Turso, the rewrite of SQLite in Rust: it still compiles C (`zstd-sys`), and brings 315 crates. - An ARM GCC toolchain: to install on each machine, and its version would vary. - A plain file: SQLite was chosen for what is to come beside the devices.
