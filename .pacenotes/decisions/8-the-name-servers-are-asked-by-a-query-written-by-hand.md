---
issue: 8
date: 2026-12-28
paths: ["src/https/settling.rs"]
---
# The name servers are asked by a query written by hand

**Why**: homebeat needs a single question, one `TXT` record, asked to name servers it knows. Written by hand over UDP it is a short file with its tests, on the `tokio` already there.

**Ruled out**: - `hickory-resolver`: some forty more crates, for a resolver that is not needed. - The resolver of the network: it may keep the former answer for as long as the record says.
