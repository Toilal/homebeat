---
issue: 6
date: 2026-12-27
paths: ["src/https", "tools/arm-cc", "Cargo.toml"]
---
# HTTPS served by homebeat itself, with rustls and ring

**Why**: A phone installs homebeat only from an `https` address. This way it renews its certificate by itself and stays one file to install. `ring` is C and assembly, which `zig` compiles for the Pi as it does SQLite. `rustls` deprecates it for want of post-quantum algorithms, of little weight on a local network.

**Ruled out**: - A proxy such as Caddy: a second service to install and update on the Pi, built with plugins. - `aws-lc`, the default of `rustls`: far more C to compile. - A certificate authority of the home: to trust on each phone.
