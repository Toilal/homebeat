# homebeat

A tiny home automation service, written for one home and light enough for a Raspberry
Pi 2. Everything stays on the local network: no cloud, no account. Only the optional
[`https` address](#open-it-over-https) talks to the internet, to keep its certificate.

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

## Open it over HTTPS

Phones install a web application only from an `https` address. homebeat gets one on the local
network, with a certificate from [Let's Encrypt](https://letsencrypt.org) that it renews by
itself. It takes a name, held by one of two free services, and its token in the `[https]`
table of `homebeat.toml`, which `homebeat.example.toml` describes:

- **[deSEC](https://desec.io)**, with a domain of your own. To leave the domain where it is,
  create only a subdomain at deSEC, such as `home.example.org`, and add two `NS` records for
  `home` at your current provider: `ns1.desec.io.` and `ns2.desec.org.`. Then set `name` to a
  name in it, such as `homebeat.home.example.org`, and `zone` to `home.example.org`.
  [Limit the token](https://desec.readthedocs.io/en/latest/auth/tokens.html) to what homebeat
  writes: after the default policy, which allows nothing, one for `A` on `homebeat` and one for
  `TXT` on `_acme-challenge.homebeat`.
- **[DuckDNS](https://www.duckdns.org)**, with a free name such as `NAME.duckdns.org`. Its token
  opens the whole account.

homebeat makes the name lead to its address on the local network, asks for the certificate, then
listens on port 8443. The settings page gives the address to open, or tells what failed. Opened
with `http://`, that port leads to the `https` address. The `http` port, 8080, stays as it is, for
when the internet or the certificate is missing.

To know:

- Let's Encrypt gives 5 certificates a week for a name: try the settings with `staging = true`
  first. Using it accepts [its terms](https://letsencrypt.org/repository/).
- Certificates are listed publicly: choose a name that says nothing of the home. It leads to a
  local address, of no use from outside.
- Some boxes refuse names that lead to a local address (DNS rebinding protection): allow the
  name there if it does not open.
- The Pi needs the `ca-certificates` package, which Raspberry Pi OS has.
- The certificate and its key are in `homebeat.db-https`, beside the database.

## Install it on a phone

Open its `https` address on the phone: the settings page, « Paramètres », shows a QR code of it to
scan. Installed from there, homebeat has its icon among the applications, and opens in a window
of its own:

- **Android**, in Chrome: the menu, then « Installer l'application ».
- **iPhone**, in Safari: the share button, then « Sur l'écran d'accueil ».

Away from home, it opens and says that the service does not answer.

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
[uv](https://docs.astral.sh/uv/), which fetches `zig` to compile SQLite and `ring` for ARM:

```sh
cargo x build
scp target/armv7-unknown-linux-musleabihf/release/homebeat pi@PI_ADDRESS:
```

The result is one static file, UI included, for 32-bit ARM Linux (`uname -m` says `armv7l`).
