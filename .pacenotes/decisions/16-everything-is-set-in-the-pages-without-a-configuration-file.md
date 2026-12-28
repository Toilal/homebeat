---
issue: 16
date: 2026-12-28
paths: ["src/settings.rs", "src/control.rs", "src/main.rs"]
---
# Everything is set in the pages, without a configuration file

**Why**: homebeat is set up from a phone or a computer, without a terminal nor a restart. The database already holds the devices. The command only gives what no page can: where the data is, and a way out when the port is taken.

**Ruled out**: - A file beside the pages: two places for one setting, and one that wins. - Importing an existing `homebeat.toml`: code to keep for a few values typed once. - Pages that write the file: its comments would be lost.
