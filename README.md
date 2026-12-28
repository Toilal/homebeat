# homebeat

A tiny home automation service, written for one home and light enough for a Raspberry
Pi 2. Devices are reached over the local network: no cloud, no account. Only the optional
[`https` address](#open-it-over-https) talks to the internet, to keep its certificate, and
[from anywhere](#open-it-from-the-internet) if you choose so.

It finds the devices that announce themselves on the network (mDNS), and keeps those you
add to your home: plugs, lights and others. It does not control them yet. What it is meant
for:

- **Shelly plugs** (Plug M Gen3): switch them, read their consumption;
- **Philips Hue**: drive the lights through the bridge's local API;
- **NAS**: wake it over the network, shut it down once no Kodi plays anything;
- **Kodi**: know what is playing, and react to it.

## Run it

```sh
cargo x build ui   # needs Node 24 or later
cargo run          # http://localhost:8080
```

Everything is set in its settings page, « Paramètres », and applies at once. The devices added and
the settings are kept in `homebeat.db`, an SQLite database that only the user running homebeat can
read, in the current folder or the one given: `homebeat /var/lib/homebeat`.

When another program has the port of the page, `homebeat --port 8081` uses another one for this
run, whatever the settings say.

The `http` page has no password: anyone on the local network can change the settings. Never open
its port on the box; homebeat refuses there those who come from a public address.

## Open it over HTTPS

Phones install a web application only from an `https` address. homebeat gets one on the local
network, with a certificate from [Let's Encrypt](https://letsencrypt.org) that it renews by
itself. The settings page asks for a name, held by one of two free services, and its token. Given
the token of deSEC, it finds the domain and proposes a name:

- **[deSEC](https://desec.io)**, with a domain of your own. To leave the domain where it is,
  create only a subdomain at deSEC, such as `home.example.org`, and add two `NS` records for
  `home` at your current provider: `ns1.desec.io.` and `ns2.desec.org.`. Then give a name in
  it, such as `homebeat.home.example.org`, and that domain, `home.example.org`.
  [Limit the token](https://desec.readthedocs.io/en/latest/auth/tokens.html) to what homebeat
  writes: after the default policy, which allows nothing, one for `A` on `homebeat` and one for
  `TXT` on `_acme-challenge.homebeat`.
- **[DuckDNS](https://www.duckdns.org)**, with a free name such as `NAME.duckdns.org`, of which
  only `NAME` is asked. Its token opens the whole account.

homebeat makes the name lead to its address on the local network, asks for the certificate, then
listens on port 8443, or the one chosen. The settings page gives the address to open, or tells
what failed. Opened with `http://`, that port leads to the `https` address. The `http` port, 8080,
stays as it is, for when the internet or the certificate is missing.

To know:

- homebeat asks for the certificate about half a minute after the name servers of the service all
  have its proof: it asks them itself, on port 53. Where the network does not allow that, it waits
  5 minutes with deSEC, 1 with DuckDNS.
- Let's Encrypt gives 5 certificates a week for a name: try the settings with the test
  certificates first. Using it accepts [its terms](https://letsencrypt.org/repository/).
- Certificates are listed publicly: choose a name that says nothing of the home. At home only, it
  leads to a local address, of no use from outside.
- Some boxes refuse names that lead to a local address (DNS rebinding protection): allow the
  name there if it does not open.
- The Pi needs the `ca-certificates` package, which Raspberry Pi OS has.
- The certificate and its key are in `homebeat.db-https`, beside the database.
- The first token crosses the local network in clear, as there is no `https` address yet. Once it
  works, a token is only taken there.

## Open it from the internet

By default the `https` address works at home only. The settings page can open it to the internet:

1. Choose a password for the home, of 12 characters at least. It is then asked on the `https`
   address, at home too. A device stays signed in for 90 days after its last use.
2. homebeat asks the box to lead a public port to it, by UPnP or NAT-PMP, and keeps that rule as
   long as the internet is chosen. The settings page tells how it went. When the box does not let
   it, reserve the local address of the machine there, then add the rule by hand, over TCP: the
   page gives the ports and the address. Some providers share one address between homes, and open
   certain ports only: the public port can be another one.

The name then leads to the public address of the box, which homebeat follows when it changes.
deSEC, or DuckDNS, tells it that address.

To know:

- A password forgotten is replaced from the `http` address, at home. A new one signs every device
  out.
- After 5 wrong passwords in a row, the next ones wait, up to an hour. Devices signed in go on.
- A device that knows the name can take an hour to follow a change of address.
- Some boxes do not let their own network come back through their public address: at home, use the
  `http` address then.
- homebeat changes no rule but its own, named after it and its address. It removes that one when
  going back to home only; one set by hand is to remove by hand. Until then, homebeat refuses those
  who come from a public address.

## Open it by an address of your own

When a proxy of yours, or another service, already leads an `https` address to homebeat, give it
as « Adresse externe » in « Paramètres », such as `https://homebeat.example.org`. The QR code then
leads there, and the password of the home is asked to those who come from there.

The proxy must give homebeat the name that was asked, or say who it speaks for: Caddy and Traefik
do; nginx needs `proxy_set_header Host $host;`. Otherwise homebeat takes those who come through
it for people of the home, and **asks them no password**.

## Install it on a phone

Open its `https` address on the phone: the settings page, « Paramètres », shows a QR code of it to
scan. Installed from there, homebeat has its icon among the applications, and opens in a window
of its own:

- **Android**, in Chrome: the menu, then « Installer l'application ».
- **iPhone**, in Safari: the share button, then « Sur l'écran d'accueil ».

Away from home, it opens and says that the service does not answer, unless the address is open to
the internet.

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
