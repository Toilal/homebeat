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
(cd ui && npm ci && npm run build)       # needs Node 24 or later
cargo run                                # http://localhost:8080
```

Another configuration file can be given: `homebeat /etc/homebeat.toml`.

The page has no password: keep it on the local network.

## Work on the UI

The UI is a Vue 3 application in `ui/`, with Pinia and vue-router. Beside `cargo run`:

```sh
cd ui
npm run dev                              # http://localhost:5173, reloads on change
```

The API is under `/api`. Its schema, `ui/openapi.json`, is generated from the Rust code,
and the client of the UI from the schema, by orval. After a change to the API:

```sh
UPDATE_OPENAPI=1 cargo test
```

## Build it for the Pi 2

Compiled on a PC, never on the Pi. Beside Node for the UI, Rust brings all it takes:

```sh
(cd ui && npm ci && npm run build)
cargo pi
scp target/armv7-unknown-linux-musleabihf/release/homebeat pi@PI_ADDRESS:
```

The result is one static file, UI included, for 32-bit ARM Linux (`uname -m` says `armv7l`).

## Check a change

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test
(cd ui && npm run build && npm test)
```
