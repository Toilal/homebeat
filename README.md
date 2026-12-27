# homebeat

A tiny home automation service, written for one home and light enough for a Raspberry
Pi 2. Everything stays on the local network: no cloud, no account.

It finds the devices that announce themselves on the network (mDNS), and keeps those you
add to your home: plugs, lights and others. It does not control them yet. What it is meant
for:

- **Shelly plugs** (Plug M Gen3): switch them, read their consumption;
- **Philips Hue**: drive the lights through the bridge's local API;
- **NAS**: wake it over the network, shut it down once no Kodi plays anything;
- **Kodi**: know what is playing, and react to it.

## Run it

```sh
cp homebeat.example.toml homebeat.toml   # optional, git ignores the copy
cargo x build ui                         # needs Node 24 or later
cargo run                                # http://localhost:8080
```

The devices added are kept in `homebeat.db`, an SQLite database beside the configuration
file, or where its `database` key says.

Another configuration file can be given: `homebeat /etc/homebeat.toml`.

The page has no password: keep it on the local network.

## Develop

`cargo x` gathers the development tools, and installs the packages of the UI when needed:

```sh
cargo x dev                              # the API and the UI, http://localhost:5173
cargo x dev api                          # or one of them: api, ui
cargo x check                            # every check, or one side: rust, ui
cargo x generate                         # after a change to the API, without `cargo x dev`
cargo x                                  # lists the commands
```

`cargo x dev` follows changes: the page reloads by itself, the API is rebuilt and restarted,
and the UI's client is generated again when the API changes.

The UI is a Vue 3 application in `ui/`, with Vuetify, Pinia and vue-router. The API is under
`/api`: its schema, `ui/openapi.json`, is generated from the Rust code, and the client of
the UI from the schema, by orval.

## Build it for the Pi 2

Compiled on a PC, never on the Pi. Beside Node for the UI, it takes
[uv](https://docs.astral.sh/uv/), which fetches `zig` to compile SQLite for ARM:

```sh
cargo x build
scp target/armv7-unknown-linux-musleabihf/release/homebeat pi@PI_ADDRESS:
```

The result is one static file, UI included, for 32-bit ARM Linux (`uname -m` says `armv7l`).
