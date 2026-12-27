# homebeat

A tiny home automation service, written for one home and light enough for a Raspberry
Pi 2. Everything stays on the local network: no cloud, no account.

It serves a web page and does not control any device yet. What it is meant for:

- **Shelly plugs** (Plug M Gen3): switch them, read their consumption;
- **Philips Hue**: drive the lights through the bridge's local API;
- **NAS**: wake it over the network, shut it down once no Kodi plays anything;
- **Kodi**: know what is playing, and react to it.

## Run it

```sh
cp homebeat.example.toml homebeat.toml   # optional, git ignores the copy
cargo run                                # http://localhost:8080
```

Another configuration file can be given: `homebeat /etc/homebeat.toml`.

The page has no password: keep it on the local network.

## Build it for the Pi 2

Compiled on a PC, never on the Pi. Rust brings all it takes:

```sh
cargo pi
scp target/armv7-unknown-linux-musleabihf/release/homebeat pi@PI_ADDRESS:
```

The result is one static file for 32-bit ARM Linux (`uname -m` says `armv7l`).

## Check a change

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
```
