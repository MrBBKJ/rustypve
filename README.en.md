<p align="center">
  <img src="docs/img/icon.svg" alt="RustyPVE logo" width="88" height="88">
</p>

<h1 align="center">RustyPVE</h1>

<p align="center"><strong>Proxmox in a native window.</strong><br>A lightweight desktop app for Proxmox VE servers on Linux, Windows and macOS.</p>

<p align="center">
  <a href="https://github.com/MrBBKJ/rustypve/releases/latest"><strong>Download</strong></a> ·
  <a href="#first-connection">First connection</a> ·
  <a href="#api-token">API token</a> ·
  <a href="CHANGELOG.md">Changelog (Polish)</a> ·
  <a href="README.md">Polski</a>
</p>

<p align="center">
  <a href="Cargo.toml"><img src="https://img.shields.io/badge/Built_with-Rust-ef8535" alt="Built with Rust"></a>
  <a href="#installation"><img src="https://img.shields.io/badge/Linux_%C2%B7_macOS_%C2%B7_Windows-24292f" alt="Linux, macOS and Windows"></a>
  <a href="LICENSE"><img src="https://img.shields.io/badge/License-GPL--3.0-ef8535" alt="GPL-3.0 license"></a>
</p>

RustyPVE shows machines from many independent Proxmox VE servers and clusters in one window. It is written in Rust ([Tauri 2](https://tauri.app)) and [Svelte 5](https://svelte.dev). It talks to your servers directly over the API, with no server of its own and nothing to install on Proxmox. The interface is in English and Polish; switch it on the About page.

**You need an API token** from your Proxmox VE server. The app never asks for your Proxmox password.

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/img/ekrany-jasny.png">
  <img src="docs/img/ekrany-ciemny.png" alt="Machines from three servers with screen previews">
</picture>

[Features](#your-servers-on-your-desktop) · [Installation](#installation) · [First connection](#first-connection) · [Console](#console-and-terminal) · [Cluster](#cluster) · [Security](#security) · [Help](#help)

> **Version 0.1.0 is the first release.** The automated tests run against a mock Proxmox server. Clusters, Windows and macOS have not been tried live. Try changes on a test machine before you use them on one that matters.

## Your servers on your desktop

| Feature | What you can do |
|---|---|
| **Machines** | Browse a list or screen previews, filter, search (Ctrl K), select many at once and follow CPU and memory for the last hour. |
| **Power** | Start, shut down, reboot, force stop, pause and resume. |
| **Console and SSH** | Open a virtual machine's screen, a container terminal, SSH to machines and nodes, and remote desktop. |
| **Snapshots and backups** | Create, restore and delete, set a backup schedule. |
| **Hardware and options** | Change CPU, memory, network, CD drive, TPM, autostart and delete protection, grow disks. |
| **New machines** | Create from an ISO or an LXC template, clone and convert to a template. |
| **Images** | Upload from your computer, or have the server download from a URL or the template catalogue. |
| **Cluster** | See machines grouped by node, migrate them and connect through another node when the main address does not answer. |
| **Server** | Look at storage, network bridges, tasks and the system journal, update over SSH. |

<picture>
  <source media="(prefers-color-scheme: light)" srcset="docs/img/lista-jasny.png">
  <img src="docs/img/lista-ciemny.png" alt="Machine list with server charts">
</picture>

## Installation

Get a package from the [releases page](https://github.com/MrBBKJ/rustypve/releases/latest). `SHA256SUMS` lists the checksums.

| System | File |
|---|---|
| Debian, Ubuntu | `rustypve_*_amd64.deb` |
| Fedora, openSUSE | `rustypve-*.x86_64.rpm` |
| Other Linux | `rustypve_*_amd64.AppImage` |
| Arch Linux | `PKGBUILD`, then `makepkg -si` |
| Windows 10 and 11 | `RustyPVE_*_x64-setup.exe` |
| macOS, Apple Silicon | `RustyPVE_*_aarch64.dmg` |

The Linux packages are built on Ubuntu 24.04 and may not start on older systems. The packages are not signed:

- **Windows:** in SmartScreen choose *More info*, then *Run anyway*.
- **macOS:** try to open the app once, then choose *Open Anyway* in System Settings, Privacy & Security.

## First connection

1. Start RustyPVE and choose **Dodaj serwer** (Add server).
2. Create a token in the node's shell (*Shell* in the Proxmox panel). The window shows [ready commands](#api-token).
3. Enter the server address and the token.
4. Check the certificate fingerprint and accept it.

Add more servers the same way.

<p align="center">
  <img src="docs/img/dodaj-ciemny.png" alt="Add server window" width="640">
</p>

## Console and terminal

A virtual machine's screen (VNC) and a container terminal go through Proxmox, with Ctrl+Alt+Del, paste as text and screenshots. SSH has a built-in terminal. Remote desktop opens a program from your system: built in on Windows, Windows App on macOS, FreeRDP 3 or Remmina on Linux. SSH and RDP connect straight to the machine's address, so your computer needs a route to it.

![Container terminal and its status](docs/img/terminal-ciemny.png)

## Cluster

Each node has its own group and charts. Machines can be migrated between nodes, and when the main address does not answer the app connects through another node.

![Cluster nodes in groups](docs/img/klaster-ciemny.png)

## API token

**View only**, no console and no changes:

```sh
pveum user add rustypve@pve
pveum acl modify / --users rustypve@pve --roles PVEAuditor
pveum user token add rustypve@pve app
pveum acl modify / --tokens 'rustypve@pve!app' --roles PVEAuditor
```

**Full**, PVE 9:

```sh
pveum user add rustypve@pve
pveum role add RustyPVE --privs "VM.Audit VM.Console VM.PowerMgmt VM.Snapshot VM.Snapshot.Rollback VM.Backup VM.Clone VM.Allocate VM.Migrate VM.Config.CPU VM.Config.Memory VM.Config.Disk VM.Config.CDROM VM.Config.Network VM.Config.Options VM.Config.HWType VM.GuestAgent.Audit Sys.Audit Sys.Syslog Sys.Modify Sys.AccessNetwork Datastore.Audit Datastore.AllocateSpace Datastore.AllocateTemplate Datastore.Allocate SDN.Audit SDN.Use"
pveum acl modify / --users rustypve@pve --roles RustyPVE
pveum user token add rustypve@pve app
pveum acl modify / --tokens 'rustypve@pve!app' --roles RustyPVE
```

Enter the token as `rustypve@pve!app=secret`. Both the user and the token need the role. The "Dodaj serwer" window shows the commands for PVE 8.

Only the view privileges are required: `VM.Audit`, `Sys.Audit`, `Datastore.Audit`, `SDN.Audit` and `VM.GuestAgent.Audit` (`VM.Monitor` on PVE 8). Actions the token has no privilege for are greyed out. `Datastore.Allocate` and `Sys.Modify` are powerful: they also allow deleting data from a storage and changing the server's network. The [Polish README](README.md#token-api) lists what each one is for.

## Security

- The token and SSH credentials are kept in the system keychain: Secret Service on Linux, Credential Manager on Windows, Keychain on macOS. Without a working keychain the token stays in memory only, until you close the app.
- The server certificate is pinned. The token is sent only after you accept the fingerprint, and a different certificate stops the connection until you decide. SSH host keys are pinned the same way.
- Shutdown, reboot, restore, delete and migration need confirmation.
- No telemetry. Apart from your servers the app contacts only GitHub, and only when you click "Sprawdź aktualizacje" (Check for updates).

Reporting a vulnerability: [SECURITY.md](SECURITY.md).

## Help

| You want to… | Read |
|---|---|
| Add your first server | [First connection](#first-connection) |
| Set up permissions | [API token](#api-token) |
| See what changed | [CHANGELOG.md](CHANGELOG.md) |
| Report a bug or an idea | [Issues](https://github.com/MrBBKJ/rustypve/issues) |
| Report a vulnerability | [SECURITY.md](SECURITY.md) |

## Building

You need current stable Rust, Node.js 24 and the [Tauri 2 prerequisites](https://v2.tauri.app/start/prerequisites/) for your system.

```sh
git clone https://github.com/MrBBKJ/rustypve
cd rustypve
npm ci
npm run tauri -- build --bundles deb    # rpm, appimage, nsis, dmg
```

The result is in `target/release/bundle/`. The update check works when `ZYGZAK_REPO=owner/repository` is set at build time. `npm run dev` runs the interface alone in a browser on mock data; the screenshots here come from it.

## Acknowledgements

RustyPVE uses [Tauri](https://tauri.app), [Svelte](https://svelte.dev), [uPlot](https://github.com/leeoniya/uPlot), [xterm.js](https://xtermjs.org), [russh](https://github.com/Eugeny/russh), [vnc-rs](https://github.com/HsuJv/vnc-rs) and the Work Sans and Bricolage Grotesque fonts.

RustyPVE is an independent project, not affiliated with Proxmox Server Solutions GmbH. Proxmox is a trademark of that company.

License: [GPL-3.0](LICENSE). Parts under their own licences: `vendor/vnc-rs`, `crates/pve` and `crates/console` (MIT or Apache 2.0), the fonts (SIL OFL 1.1).
