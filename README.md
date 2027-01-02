# Hop

Hop is a small desktop app that shows your SSH hosts as cards and connects to any of them in one
click. It runs on Windows and Kubuntu (KDE Plasma), has no server, and keeps your normal
`~/.ssh/config` as the single source of truth: plain `ssh <host>` keeps working exactly as before.

## Features

- Every host in `~/.ssh/config` (and its `Include` files) as a card with its description, tags,
  address and last-used time.
- **Connect** opens `ssh <host>` in Windows Terminal (falling back to a PowerShell window) or
  Konsole. Kitty and XTerm can be chosen in settings.
- Add, edit and delete hosts with a form. Hop backs up the config first
  (`config.hop-backup-<timestamp>`, last 10 kept), writes to a temporary file and swaps it in,
  and only ever rewrites the block you changed.
- Online checks, plus stale and missing-key flags, gathered in a **Needs attention** list.
- **Why won't it connect?** checks a host step by step (settings, key file, name, port, then a
  test sign-in) and says what to try.
- A details panel showing what OpenSSH really uses (`ssh -G`) and a 30-day connection chart.
- Port forward shortcuts saved per host.
- Saved commands per host, such as "Disk space" or "Logs". A click runs the command in your
  terminal and then leaves you in a shell on that host. The host needs a Unix-like shell with
  `base64`.
- A tray menu with favourites and recent hosts, and a quick-launch shortcut.
- SSH keys in settings: list your public keys with their fingerprints, make a new key with
  `ssh-keygen`, and add another computer's public key to the `authorized_keys` of chosen hosts.
  Each computer keeps its own key; Hop never reads or moves a private key.
- Export hosts to a JSON file and import them on another computer. The file holds notes and,
  unless you leave them out, addresses, users, ports, jump hosts and key file *paths*. Importing
  updates hosts you already have and can add the ones you don't. Keys are never copied, so the
  import flags any host whose key file isn't on this computer yet.
- Light and dark themes.

## How Hop stores its notes

Descriptions, tags, favourites, forwards and saved commands live as comments inside each host block, so they
travel with your config and stay readable by hand:

```
Host nas
	# desc: Synology NAS for backups and media
	# tags: home, storage
	# fav: true
	# forward: 5001:localhost:5001 Admin UI
	# cmd: Disk space | df -h
	# added: 2025-03-14
	HostName 192.0.2.20
	User alex
```

`Host` blocks with a single plain alias are editable. Wildcard blocks (`Host *`), `Match`
blocks and multi-alias hosts are shown read-only and never rewritten.

Connection history (host name and time only) is kept in a small SQLite file in Hop's data folder
(`%APPDATA%\dev.eames.hop` or `~/.local/share/dev.eames.hop`) and can be cleared in settings.

## Privacy

Hop has no server, no accounts, no telemetry and no analytics, and sends nothing anywhere. Its
only network activity is a plain TCP connect to hosts in your own config for online checks (which
can be turned off in settings), plus `ssh` itself when you connect, start a tunnel, add a key to
a host or ask why one won't connect. That last one signs in, runs `exit` and leaves; it never
asks for a password, changes your config or saves a host key. A jump host is reached with your
own settings for it, so those still apply.

What Hop keeps on your computer:

- **Connection history:** host name and start time only, in `history.sqlite3` in Hop's data
  folder. Hop can't see when a session ends, so no duration is recorded. Clear it, or set how
  long it's kept, in settings.
- **Settings:** `settings.json` in the same data folder.
- **Config backups:** before each save, Hop copies your SSH config to `config.hop-backup-*`
  beside it, keeping the last 10.

Hop lists your public keys but never reads, copies or moves a private key.

An exported notes file can contain hostnames, addresses, usernames, ports, jump hosts and key
file paths, unless you leave the connection details out when exporting. It always includes your
saved commands, so keep passwords and tokens out of them. An import only adds the commands you
tick. Treat the file as personal data: don't share it or commit it anywhere public.

Uninstalling Hop doesn't remove its data folder (`%APPDATA%\dev.eames.hop` or
`~/.local/share/dev.eames.hop`) or the backups next to your SSH config (usually
`~/.ssh/config.hop-backup-*`), so delete those by hand if you want them gone.

## Quick launch

- **Windows:** press Ctrl+Shift+H.
- **KDE Plasma:** global shortcuts are unreliable under Wayland, so add a custom shortcut in
  System Settings → Shortcuts that runs `hop --quick`.

Quick launch opens Hop with the search box focused; type part of a name and press Enter to
connect to the first match. Closing the window keeps Hop in the tray; use **Quit Hop** in the
tray menu to exit.

## Installing

Download the installer from the [releases page](https://github.com/eames1127/hop/releases):

- **Windows:** the `.exe` (NSIS) installer. It is unsigned, so SmartScreen warns the first time.
- **Kubuntu:** the `.deb` (`sudo apt install ./Hop_*.deb`), or the AppImage as a spare.

## Development

You need Node.js 22+, pnpm 10, stable Rust, and nightly Rust's `rustfmt` for formatting. On Linux,
install Tauri's packages:

```bash
sudo apt install libwebkit2gtk-4.1-dev libayatana-appindicator3-dev librsvg2-dev patchelf
```

```bash
pnpm install
pnpm tauri dev
```

Set `HOP_SSH_DIR` to point Hop at a copy of a config folder instead of your real `~/.ssh`.

| Check | Command |
| --- | --- |
| Parser and app tests | `cargo test --workspace` |
| Interface tests | `pnpm test` |
| Lint TypeScript and Vue | `pnpm lint` |
| Check CSS formatting | `pnpm format:check` |
| Format Rust | `cargo +nightly fmt --all` |
| Lint Rust | `cargo clippy --workspace --all-targets -- -D warnings` |
| End-to-end smoke test (Windows) | `pnpm test:e2e` |

The code style (tabs, Stroustrup braces, braces on every `if`, 100-column lines) is enforced by
ESLint, Prettier (CSS only) and rustfmt, and checked in CI. Vue components keep their styles in
`src/styles/` rather than `<style>` blocks, so Prettier never has to format TypeScript.

### Developing on Windows

1. Install the prerequisites:
   - Rust through [rustup](https://rustup.rs/) (stable, plus `rustup toolchain install nightly
     --component rustfmt` for formatting).
   - The Microsoft C++ Build Tools with the "Desktop development with C++" workload.
   - The WebView2 runtime (already present on Windows 11).
   - Node.js 22 or later.
   - pnpm 10.34.9: `npm install -g pnpm@10.34.9`. Avoid `corepack enable`, which often fails
     with `EPERM` because it writes into the Node install folder.
2. Close and reopen your terminals (and editor) after installing Rust, so `cargo` is on `PATH`.
3. From the repository folder:

   ```bash
   pnpm install
   pnpm tauri dev
   ```

   `pnpm tauri build --debug` builds a debug app (and installers) without starting the dev server.

To try Hop against a test config rather than your own, point `HOP_SSH_DIR` at a folder holding a
`config` file before starting it, for example in PowerShell:

```powershell
$env:HOP_SSH_DIR = "$PWD\e2e\fixtures\ssh"
pnpm tauri dev
```

### End-to-end smoke test

`pnpm test:e2e` launches the debug build (`target\debug\hop.exe`) against a copy of
`e2e/fixtures/ssh`, with WebView2 remote debugging on port 9333, and checks that the cards render,
search filters them and an invalid host name is refused. It uses Node's built-in `fetch` and
`WebSocket`, so it needs no extra packages. Build first and quit any running Hop, since a second
instance just hands over to the first:

```bash
pnpm tauri build --debug --no-bundle
pnpm test:e2e
```

The script asks the app for the port through `HOP_E2E_DEBUG_PORT`, which only debug builds read;
release builds have no way to open a debugging port. `HOP_E2E_BINARY` and `HOP_E2E_PORT`
override the app path and port. CI runs it on Windows.

Releases are built by GitHub Actions when a `v*` tag is pushed, as a draft release.

See [docs/plan.md](docs/plan.md) for the full project plan.
