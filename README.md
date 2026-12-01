# Iota
The Iota stores your messages, files and it hosts communities.
It lets you keep your data on a server you choose or run yourself.

## Open the web UI

Run `iota` and open `http://127.0.0.1:1985`. On the first visit, choose Password,
Token, or None, then set the IP filter. First-run setup is available on the
server's loopback address without a token. If you choose None, anyone on an
allowed address can open the web UI without signing in.

In token mode, the daemon logs an eight-character token after setup and
logs a fresh one each time it starts. On a systemd installation, read the log
with `journalctl -u iota-daemon.service`.
Remembered browsers stay signed in across daemon restarts for 30 days by
default. Set the duration during setup, or choose zero for a browser session
cookie. Disconnect revokes the browser's session.

The admin listener binds to IPv4 loopback by default. You can forward port
`1985` over SSH for setup on a remote installation. `IOTA_UI_PORT` changes
the listen port. For direct VPN access, set `IOTA_UI_BIND` to the server's
VPN interface address before starting Iota, then enter the permitted source
IPs or CIDR ranges during setup, for example `100.64.0.0/24`. An empty list
allows only loopback. Include `127.0.0.1` if you also want local access with a
nonempty list. Use direct HTTP access only over an encrypted VPN or other
encrypted network transport.

On Linux, run the container with `--network host` so the browser can reach the
same loopback address. Mount a volume at `/var/lib/iota` to persist data. For
a container named `iota`, read the server token with `docker logs iota`.

Overview shows live metrics and component health. Settings shows the active
node configuration. Terminal color, Unicode and theme preferences are retired.

## Build from source

`nix build` builds the Vite frontend and embeds its HTML, JavaScript, CSS,
and fonts in the `iota` and `iota-daemon` executables. For a Cargo build,
initialize the MTP type maps submodule and build the frontend first.

```sh
git submodule update --init
nix develop -c pnpm --dir web-ui install --frozen-lockfile
nix develop -c pnpm --dir web-ui run build
nix develop -c cargo build --locked -p iota
```

For systemd installs that still use `iota-daemon.socket`, follow the bundle
migration instructions in [Release builds](scripts/releases.md).
