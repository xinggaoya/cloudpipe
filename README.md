# cfp

> 🦀 Serverless localhost tunnels via Cloudflare Edge — single static binary, bring your own Cloudflare API token, no backend service.

## What it is

`cfp` exposes a local port to the public internet by creating a Cloudflare Tunnel and a DNS record on your own zone. Everything runs on your machine — there is **no shared service, no proxy server, no account on someone else's platform**. You authenticate with your own Cloudflare API token, the CLI talks to `api.cloudflare.com` directly, and `cloudflared` handles the QUIC connection to the Cloudflare edge.

- 🪶 **Single static binary** — Rust, `rustls` TLS (no system OpenSSL), with a pinned `cloudflared` embedded; ~25 MB on Windows. No runtime download.
- 🪪 **Bring your own token** — your Cloudflare account, your zone, your rate-limit quota
- 🔒 **Local-only credentials** — token kept in the OS credential store (Windows Credential Manager, macOS Keychain, Linux Secret Service), falling back to `~/.cfp/config.json` (`0600`)
- 🌐 **Custom subdomains** — pick `-s myapp` or get a random one
- 🛣️ **Five protocols** — `http`, `https`, `tcp`, `udp`, `ssh` (Cloudflare edge always serves HTTPS publicly)
- 🔐 **Self-signed HTTPS works** — `--insecure` skips origin certificate validation for local dev servers
- 🧹 **Clean exit** — Ctrl+C stops `cloudflared` *first*, then deletes the tunnel and DNS record
- ♻️ **Auto-restart** — `cloudflared` crashes are recovered on the same URL with jittered backoff
- 🧯 **Self-healing** — every Cloudflare resource created during startup is rolled back if a later step fails
- 🪂 **Standalone** — works offline, air-gapped, behind NAT

## Install

### Install script (recommended)

The installer detects the platform, downloads the latest release asset,
verifies it against `SHA256SUMS`, installs it, and adds the install directory
to `PATH`.

Linux / macOS:

```bash
curl -fsSL https://raw.githubusercontent.com/xinggaoya/cloudpipe/main/scripts/install.sh | bash
```

Windows (PowerShell):

```powershell
irm https://raw.githubusercontent.com/xinggaoya/cloudpipe/main/scripts/install.ps1 | iex
```

| Platform | Default install path | PATH update |
|---|---|---|
| Linux / macOS | `~/.local/bin/cfp` | Appends to `~/.bashrc`, `~/.zshrc`, fish's `conf.d/cfp.fish`, or `~/.profile` |
| Windows | `%LOCALAPPDATA%\Programs\cfp\cfp.exe` | Adds to the user `PATH` |

Pin a release or use a mirror:

```bash
curl -fsSL https://raw.githubusercontent.com/xinggaoya/cloudpipe/main/scripts/install.sh | bash -s -- --version v0.3.3

curl -fsSL https://gh-proxy.org/https://raw.githubusercontent.com/xinggaoya/cloudpipe/main/scripts/install.sh | CFP_GITHUB_PROXY=https://gh-proxy.org/ bash
```

Use `--dir <path>` (or `CFP_INSTALL_DIR`) to change the install directory and
`--no-modify-path` to leave shell startup files untouched. The Windows
installer accepts the same options (`-Version`, `-InstallDir`, `-Mirror`,
`-NoPathUpdate`). Checksums are always fetched from GitHub, never a mirror.

### Manual download

Grab the latest release for your platform from the GitHub Releases page:

| Platform | File |
|---|---|
| Linux x86_64 (musl, glibc-free) | `cfp-linux-amd64` |
| Linux aarch64 (gnu) | `cfp-linux-arm64` |
| macOS Intel | `cfp-darwin-amd64` |
| macOS Apple Silicon | `cfp-darwin-arm64` |
| Windows x86_64 | `cfp-windows-amd64.exe` |

Linux / macOS one-liner (auto-detects your platform):

```bash
arch=$(uname -m)
case "$arch" in x86_64|amd64) arch=amd64 ;; aarch64|arm64) arch=arm64 ;; esac
os=$(uname -s | tr A-Z a-z)
curl -L -o cfp "https://github.com/xinggaoya/cloudpipe/releases/latest/download/cfp-$arch-$os"
chmod +x cfp
sudo mv cfp /usr/local/bin/
```

Or pick a specific asset manually:

```bash
# Linux x86_64 example
curl -L -o cfp https://github.com/xinggaoya/cloudpipe/releases/latest/download/cfp-linux-amd64
chmod +x cfp
sudo mv cfp /usr/local/bin/
```

### Windows (PowerShell)

```powershell
$base = "https://github.com/xinggaoya/cloudpipe/releases/latest/download"
Invoke-WebRequest "$base/cfp-windows-amd64.exe" -OutFile cfp.exe

# Optional: compare against the release checksum
Invoke-WebRequest "$base/SHA256SUMS" -OutFile SHA256SUMS
Select-String -Path SHA256SUMS -Pattern "cfp-windows-amd64.exe"
Get-FileHash .\cfp.exe -Algorithm SHA256
```

Run `cfp.exe` from the current directory, or move it to a directory on `PATH`.

### Verify the download

Every release publishes `SHA256SUMS`. Check the asset you downloaded before
running it:

```bash
asset=cfp-linux-amd64
base=https://github.com/xinggaoya/cloudpipe/releases/latest/download
curl -L -o "$asset" "$base/$asset"
curl -L -o SHA256SUMS "$base/SHA256SUMS"
grep " $asset$" SHA256SUMS | sha256sum -c -
# macOS: grep " $asset$" SHA256SUMS | shasum -a 256 -c -
mv "$asset" cfp
```

### Install from a mirror (mainland China / GFW)

If `github.com` is slow or unreachable, prepend the mirror to the release URL.
`https://gh-proxy.org/` is a reliable default; other public proxies such as
`https://ghfast.top/` and `https://mirror.ghproxy.com/` use the same prefix
pattern. Only the prebuilt binary is needed:

```bash
arch=$(uname -m)
case "$arch" in x86_64|amd64) arch=amd64 ;; aarch64|arm64) arch=arm64 ;; esac
os=$(uname -s | tr A-Z a-z)
asset="cfp-$arch-$os"
curl -L -o cfp "https://gh-proxy.org/https://github.com/xinggaoya/cloudpipe/releases/latest/download/$asset"
chmod +x cfp
sudo mv cfp /usr/local/bin/
```

`cfp update` uses the same release assets. Its payload download honours
`CFP_GITHUB_PROXY`; the checksum file is always fetched from GitHub so a
mirror cannot supply both the binary and its checksum. Set
`CFP_GITHUB_PROXY=https://ghfast.top/` to change the mirror, or an empty value
to disable it.

### Development builds (other platforms or source changes)

Release artifacts cover Linux x86_64/arm64, macOS Intel/Apple Silicon and
Windows x86_64. For another target, or when working on the source:

```bash
# From git; the build fetches and embeds the pinned cloudflared.
cargo install --git https://github.com/xinggaoya/cloudpipe --bin cfp
cargo install --git https://github.com/xinggaoya/cloudpipe --tag v0.3.3 --bin cfp

# Local build
git clone https://github.com/xinggaoya/cloudpipe
cd cloudpipe
cargo build --release
./target/release/cfp --version
```

The build-time fetch uses `CFP_GITHUB_PROXY` automatically; if the build host
is offline, run `scripts/fetch-cloudflared.sh` once and the cached asset under
`vendor/cloudflared/` is used instead of the network.

### How `cloudflared` is embedded

`cfp` release binaries contain the **pinned** `cloudflared` for their target
platform. The build script verifies the asset's SHA-256 against a digest in
the SDK before compressing and embedding it, so an unverified executable is
never shipped. At startup `cfp` looks for `cloudflared` on your `PATH` first;
otherwise it decompresses the embedded payload once to
`~/.cfp/bin/cloudflared-<digest>` and reuses it on later runs. The
content-addressed name means an upgrade never overwrites a binary that a
previous tunnel still has running. The extraction is
staged and renamed atomically, so two concurrent `cfp` runs cannot end up
with a half-written executable.

The tunnel token is handed to `cloudflared` through the environment
(`TUNNEL_TOKEN`) rather than the command line — argv is readable by every
local user through `/proc/<pid>/cmdline` and `ps`.

### Update notices

Every command (except `cfp update`) checks the latest GitHub release at
startup, with a 2-second timeout. If a newer version exists it prints one
line and leaves the binary untouched. Install it explicitly with:

```bash
cfp update --check   # print latest and current version
cfp update           # download, verify SHA256SUMS, replace this binary
```

`cfp update` uses the same `cfp-*` and `SHA256SUMS` assets as a fresh
install. The replacement takes effect on the next launch; `cfp` never restarts
a live tunnel or replaces itself without the `cfp update` command. Set
`CFP_NO_UPDATE=1` to skip the startup check entirely.

## One-time setup: Cloudflare API token

1. Open <https://dash.cloudflare.com/profile/api-tokens>
2. **Create Token** → **Custom Token**, with these permissions:
   - **Account → Cloudflare Tunnel → Edit**
   - **Zone → DNS → Edit**
   - **Zone → Zone → Read**
3. Under **Zone Resources**, pick the domain you want to expose tunnels under.
4. Copy the token (you won't see it again).

## Quick start

```bash
# Save the token. cfp verifies it with Cloudflare and auto-discovers
# the account and the first accessible zone. Reading it from stdin keeps
# it out of your shell history and out of `ps` output.
cfp key -            # then paste the token and press Enter

# Expose localhost:8080 with a random subdomain (defaults to http)
cfp 8080
#   => https://user-a7k2m9x.example.com

# Use a specific subdomain
cfp 8080 -s myapp
#   => https://myapp.example.com

# Declare the local protocol explicitly (ngrok-style)
cfp https 8443
#   => https://user-a7k2m9x.example.com   (local: https://localhost:8443)

# Expose an HTTPS dev server whose certificate is self-signed
cfp https 8443 -s myapp --insecure
#   => skips origin certificate validation, which would otherwise fail

# Move a live tunnel to a different local port (public URL unchanged).
# Available in the SDK (TunnelHandle::update_port) and in Node
# (listener.update); the CLI does not expose it yet.

# Expose a TCP service (e.g. SSH, Postgres, Redis — anything L4)
cfp tcp 22 -s ssh-tunnel
#   Reach it at ssh-tunnel.example.com (TCP)

# Expose a UDP service (e.g. DNS, WireGuard)
cfp udp 51820 -s wg
#   Reach it at wg.example.com (UDP)

# View current configuration
cfp key

# Switch the base domain (picks a different zone)
cfp domain another.example.com

# List all zones the token can access
cfp domains

# Preview what cleanup would remove, then do it
cfp cleanup --dry-run
cfp cleanup --json        # machine-readable report
cfp cleanup
```

### Where the token is kept

Your API token is **not** written to the config file. `cfp key <token>` puts
it in the OS credential store — Windows Credential Manager, macOS Keychain,
Linux Secret Service — where the OS encrypts it at rest and binds it to
your login. Another local user cannot read it, and it is not sitting in a
plaintext file.

If the machine has no credential store (a headless server, a container),
`cfp` falls back to `~/.cfp/config.json`, created `0600` on Unix. A token
left in the file by an older version is migrated into the credential store
automatically the next time `cfp` runs — but only after the store has been
read back and verified, so a store that refuses the secret never costs you
your token.

The config file itself holds only the non-secret settings (account, zone,
domain) and is written atomically, so an interrupted save cannot corrupt
it. You can also pass the token via env var for one-off use (overrides
everything else):

```bash
CLOUDFLARE_API_TOKEN=... cfp 8080
```

### Environment variables

| Variable | Effect |
|---|---|
| `CLOUDFLARE_API_TOKEN` | Overrides the stored token (env → credential store → config file). |
| `CFP_CONFIG_DIR` | Relocates the config directory (default `~/.cfp`). |
| `CFP_GITHUB_PROXY` | Mirror prefix for build-time and `cfp update` downloads. Empty disables it. |
| `CFP_NO_UPDATE` | Skip the startup release check when set. |
| `CFP_LOG` | `trace`/`debug`/`info`/`warn`/`error`/`off`. Unset or `off` is silent. |
| `CFP_ASCII` | Force ASCII output for terminals without Unicode box drawing. |
| `NO_COLOR` | Disable colour (also auto-disabled when stdout is not a TTY). |

### Connecting to non-HTTP tunnels

For `http` / `https` (L7), just open the URL in your browser or `curl` it.

For `tcp` / `udp` / `ssh` (L4), the hostname works as the public endpoint. For example, after `cfp tcp 22 -s mybox`, you can:

```bash
# Generic TCP — connect directly to the hostname
ncat mybox.example.com 22
ssh user@mybox.example.com      # SSH transparently falls back to direct TCP connect

# Or via local-forward with socat
socat TCP-LISTEN:2222,fork TCP:mybox.example.com:22
```

For `ssh`, Cloudflare exposes a native `cloudflared access ssh` flow that gives a browser-based auth prompt on first connect — useful when you don't want to expose the port directly. Run `cloudflared access ssh --hostname mybox.example.com` on any host with `cloudflared` installed.

For `udp`, reach the service by pointing your client at `myhost.example.com:51820` (WireGuard, etc.); most work fine since Cloudflare passes the UDP datagram through.

## Commands

| Command | Description |
|---|---|
| `cfp [http\|https\|tcp\|udp\|ssh] <port> [-s <subdomain>]` | Start a tunnel. Protocol selects the local scheme (`http` is the default). |
| `cfp ... --insecure` | Skip origin TLS verification (self-signed HTTPS origins). |
| `cfp ... --origin-host-header <host>` | Send a specific `Host` header to the origin. |
| `cfp ... --no-restart` | Exit the first time `cloudflared` dies instead of restarting it. |
| `cfp ... -v / --verbose` | Print the SDK's internal trace to stderr. |
| `cfp key [TOKEN\|-] [--token-file <path>] [--clear]` | Save, show or clear the Cloudflare token. `-` reads it from stdin. Saving auto-discovers account/zone. |
| `cfp domain <example.com>` | Switch the base domain to a different accessible zone. |
| `cfp domains` | List zones accessible with the saved token. |
| `cfp cleanup [--dry-run] [--json]` | Remove dead tunnels, their DNS records and orphaned CNAMEs. |
| `cfp update [--check]` | Download, verify and install a newer release. `--check` only prints versions. |
| `cfp -V / --version` | Show version. |

## As a Rust library

The same functionality is available as an async Rust SDK so you can embed
tunneling into your own program.

```toml
[dependencies]
cloudpipe-sdk = "0.3"
tokio = { version = "1", features = ["macros", "rt-multi-thread"] }
```

```rust
use cloudpipe_sdk::{Protocol, TunnelBuilder};

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let mut handle = TunnelBuilder::new()
        .token(std::env::var("CLOUDFLARE_API_TOKEN")?)
        .domain("example.com")            // account + zone are auto-discovered
        .protocol(Protocol::Http)
        .port(8080)
        .subdomain("myapp")
        .auto_restart(true)               // keep the tunnel alive across cloudflared crashes
        .on_event(|event| println!("{event:?}"))
        .start()
        .await?;

    println!("live at {}", handle.url());
    // `wait` blocks until the user signals shutdown. With auto-restart
    // enabled, cloudflared crashes are absorbed by the SDK and don't
    // return from `wait`; Ctrl+C triggers a clean stop.
    tokio::select! {
        _ = tokio::signal::ctrl_c() => handle.stop().await?,
        _ = handle.wait() => {}
    }
    Ok(())
}
```

See the SDK README in [`crates/cloudpipe-sdk/`](./crates/cloudpipe-sdk/) and the
[`quickstart`](./crates/cloudpipe-sdk/examples/quickstart.rs) /
[`with_events`](./crates/cloudpipe-sdk/examples/with_events.rs) examples.

## As a Node.js library

The same functionality is available as an npm-installable package for
Node.js — same `connect()` shape as `@ngrok/ngrok`, same `Listener`
handle, same lifecycle events.

```bash
npm install @xinggao/cloudpipe
```

```js
import { connect } from '@xinggao/cloudpipe';

const listener = await connect({
  token: process.env.CLOUDFLARE_API_TOKEN,
  domain: 'example.com',
  protocol: 'http',
  port: 8080,
  subdomain: 'myapp',
  autoRestart: true,             // keep the tunnel alive across cloudflared crashes
});

listener.on('dnsCreated', (json) => {
  const { fullName } = JSON.parse(json);
  console.log(`DNS created for ${fullName}`);
});

console.log(`live at ${listener.url}`);

// Move to another local port; the public URL is unchanged.
await listener.update(9090);

process.on('SIGINT', async () => {
  await listener.close();
  process.exit(0);
});
```

Events that fire before a handler is registered are delivered as soon as
one is — the startup events (`dnsCreated`, `cloudflaredStarted`, the first
`edgeConnected`) happen while the tunnel is being created, before
`connect()` even resolves, so without this they would be unreachable.

Prebuilt binaries are shipped for macOS (arm64 + x64), Linux (x64-gnu) and
Windows (x64-msvc). No separate `cloudflared` install required — the SDK
downloads a pinned, checksum-verified build on first use, with a GitHub
mirror default for users behind the GFW. (The `cfp` CLI embeds it instead.)

See [`crates/cloudpipe-node/README.md`](./crates/cloudpipe-node/) and the
[`quickstart`](./crates/cloudpipe-node/examples/quickstart.js) /
[`with-events`](./crates/cloudpipe-node/examples/with-events.js)
examples for the full API. An end-to-end **consumer demo** that runs
against the *published* npm tarball (not the local source) lives in
[`crates/cloudpipe-node/examples/consumer/`](./crates/cloudpipe-node/examples/consumer/)
and exits non-zero if anything regresses in the next publish.

## Repository layout

```
crates/
├── cloudpipe-sdk/           # pure async Rust SDK (no CLI / UI deps)
├── cloudpipe/               # `cfp` CLI binary — uses the SDK
├── cloudpipe-node-core/     # napi-free logic: event mapping, error codes
└── cloudpipe-node/          # napi-rs Node.js bindings — thin `#[napi]` shell
```

`cloudpipe-node` is a `cdylib`, so a `cargo test` harness for it cannot be
assumed to link — the `napi_*` symbols only resolve inside a Node.js
process. Everything worth testing therefore lives in
`cloudpipe-node-core`; the addon crate holds only the annotated shell, and
its runtime surface is exercised by `npm test` (`test/smoke.js`).

## How it works

```
cfp tcp 22 -s mybox
  ├─ Resolve the token                     (env → OS credential store → config file)
  ├─ Load ~/.cfp/config.json              (account/zone/domain)
  ├─ Ensure cloudflared                   (PATH → extract embedded to ~/.cfp/bin/)
  ├─ Reclaim stale tunnels / orphaned DNS with the same name
  ├─ POST /accounts/{id}/tunnels          create named tunnel
  ├─ PUT  /accounts/{id}/cfd_tunnel/{id}/configurations
  │        ingress: [{hostname: mybox.example.com, service: tcp://localhost:22},
  │                  {service: http_status:404}]
  ├─ POST /zones/{id}/dns_records         CNAME mybox.example.com → {tunnelId}.cfargotunnel.com
  ├─ spawn cloudflared tunnel run         (token in the environment, not in argv)
  └─ wait for Ctrl+C (or child crash if --no-restart)
        └─ child crash (default): report why it died → kill cloudflared
           → delete DNS → cleanup connections → delete tunnel → bootstrap
           a fresh tunnel on the same subdomain
        └─ Ctrl+C: kill cloudflared → delete DNS → cleanup connections
           → delete tunnel
```

All five protocols (`http`/`https`/`tcp`/`udp`/`ssh`) are configured the same way — only the `service` field in ingress changes. Routing happens entirely on Cloudflare's edge using the remote ingress configuration; `cloudflared` does not need a local config file.

Conflict handling:
- **Same-name tunnel exists and is healthy** → refuse, suggest a different name.
- **A generated name collides** → transparently redraw it (an explicitly requested `-s name` is never silently renamed).
- **Same-name tunnel exists but is down/inactive/degraded** → reclaim it (delete DNS, kill connections, delete tunnel, then create fresh).
- **Orphaned DNS record** → remove before creating.
- **Cloudflare API errors** → matched on the real error variant and rendered with an actionable next step (10429 rate limit, 81053 DNS exists, 10001 auth, invalid subdomain, …).

Other guarantees worth knowing about:
- A DNS-creation or `cloudflared`-spawn failure **unwinds** the tunnel that was just created, instead of leaving it orphaned.
- When `cloudflared` dies, the CLI prints **why**: its exit code and the last lines it wrote to stderr. A failure that can never succeed on a retry (an invalid token, unreadable credentials) is not retried forever — after 5 consecutive failed starts the session ends and says so.
- `drop(handle)` detaches a best-effort Cloudflare purge; `cloudpipe_sdk::cleanup` reclaims anything a hard kill leaves.
- Generated subdomains draw from 32^7 values (the previous 10,000 made `SubdomainInUse` routine).

## Limitations

- You need a domain managed by Cloudflare (any plan, including free).
- Cloudflare's API rate limits apply per token. The SDK retries transient failures automatically; sustained heavy use may still need `cfp cleanup`.
- The `cfp` binary is larger because `cloudflared` is embedded: expect roughly 20–30 MB per release asset (the compressed payload is ~18 MB on Windows) and a one-time extraction to `~/.cfp/bin/cloudflared-<digest>` on first run. Upgrading `cfp` refreshes `cloudflared` with it.
- The built-in SHA-256 table covers every platform the release embeds: Linux x86_64/arm64, macOS x86_64/arm64, and Windows x86_64. Building for another platform either uses `cloudflared` from `PATH` or falls back to the SDK's runtime installer (Node/SDK path); an unverified executable is never installed. CI re-derives the table from the release on every build, so a stale or wrong digest fails the build rather than your first run.
- Auto-restart uses a bounded retry budget (5 attempts, 500 ms doubling to an 8 s cap). Beyond that the session ends and reports why, rather than reconnecting forever. The budget counts a start that died within 10 s; a tunnel that ran for hours before crashing is treated as a fresh incident, not as part of a crash loop.

## License

MIT