<div align="center">
  <img src="images/app_icon.png" alt="CitizenLink Logo" width="120" height="120" />

  <h1>CitizenLink</h1>

  <p>
    A lightweight Windows system tray application written in Rust that reads Star Citizen's
    <code>Game.log</code> and official local telemetry to update your Discord Rich Presence in real time.
  </p>

  <p>
    <a href="https://github.com/syntafin/CitizenLink/releases/latest">
      <img src="https://img.shields.io/github/v/release/syntafin/CitizenLink?style=flat-square&label=Release&color=4fc3f7" alt="Latest Release" />
    </a>
    <a href="https://github.com/syntafin/CitizenLink/releases">
      <img src="https://img.shields.io/github/downloads/syntafin/CitizenLink/total?style=flat-square&label=Downloads&color=22a559" alt="Total Downloads" />
    </a>
    <img src="https://img.shields.io/badge/Platform-Windows%20x64-5c6bc0?style=flat-square" alt="Platform: Windows x64" />
    <img src="https://img.shields.io/badge/Star%20Citizen%20SDK-5.0.4-38bdf8?style=flat-square" alt="Star Citizen SDK 5.0.4" />
    <a href="LICENSE">
      <img src="https://img.shields.io/github/license/syntafin/CitizenLink?style=flat-square&color=181a20" alt="License: GPLv3" />
    </a>
  </p>

  <p>
    <a href="#installation">Installation</a> &middot;
    <a href="#features">Features</a> &middot;
    <a href="#live-telemetry-setup">Live Telemetry</a> &middot;
    <a href="#downed-alerts-sos">Downed Alerts (SOS)</a> &middot;
    <a href="#configuration">Configuration</a> &middot;
    <a href="#development">Development</a>
  </p>
</div>

---

## Overview

CitizenLink runs quietly in your Windows system tray and keeps your Discord status synced with what you are doing in the verse. It works out of the box by tailing `Game.log`, and can optionally connect to CIG's official local `GameTelemetryService` (`127.0.0.1:2942`) for live flight, contract, combat, and medical data. Whenever telemetry is turned off or unavailable, the app automatically falls back to `Game.log`.

### Data Sources at a Glance

| Capability | `Game.log` (Default) | Official CIG Live Telemetry |
| :--- | :---: | :---: |
| Game mode (Startup, Main Menu, Loading, PU, Arena Commander) | Yes | Yes |
| Player name, system, region, shard, and environment (`LIVE` / `PTU` / `EPTU` / `TECH-PREVIEW`) | Yes | Yes |
| Current ship and manufacturer icon (16 ship manufacturers included) | Yes | Yes |
| Location, jurisdiction, armistice, hangar, and Quantum Travel status | Yes | Yes (full hierarchy + QT destination & ETA) |
| Operator Mode (Mining, Salvage, Scanning, Turret, Refuel) & Flight Mode | No | Yes |
| Crew role, tracked contract & objective progress, CrimeStat | No | Yes |
| Vitals, environment, combat status, optional aUEC balance & server FPS/ping | No | Yes |
| Automatic Downed Alerts (SOS) on `Incapacitated` | No | Yes |
| Blueprint Receive Detection & Optional External API | Yes | Enriches location / shard |

## Features

### Customizable Discord Presence & Fluent UI
Built with [Slint](https://slint.dev) (`fluent-dark`), the settings window lets you pick from four built-in layout presets (*Standard*, *Compact*, *Detailed Pilot*, *Streamer / Privacy*) or compose your own Line 1 (`details`) and Line 2 (`state`) from modular data blocks. You can choose separators, icons, hover texts, and timer modes, preview changes on an interactive Discord card (using either sample scenarios or live in-game data), and switch the UI and Discord output between German (`de`), English (`en`), and French (`fr`).

### Automatic Downed Alerts (SOS)
When live telemetry reports that your character is `Incapacitated`, the app opens an always-on-top distress popup pre-filled with your location hierarchy, shard, CrimeStat, environment, and active contract. From there you can dispatch a rescue request to:
- **Discord Webhooks** with structured embeds
- **Custom HTTP / Org APIs** using the documented JSON schema in [docs/ALERT_API.md](docs/ALERT_API.md)
- **Web Portals** (such as Medrunners), copying a formatted summary to your clipboard and opening the portal

Active alerts can auto-resolve when you are revived or respawn.

### Blueprint Detection & Optional External API
CitizenLink detects newly received blueprints from `Game.log`, keeps a persistent local history in `%APPDATA%\CitizenLink\blueprints.json` (accessible via the **Blueprints** tab in Settings or directly from the tray menu), and can optionally forward live drops to **Discord Webhooks** or **Custom HTTP APIs** (opt-in, DPAPI-encrypted credentials). See [docs/BLUEPRINT_API.md](docs/BLUEPRINT_API.md) for JSON payload examples and field documentation.

### System Tray, Multi-Environment & Auto-Updater
- Automatically detects `LIVE`, `PTU`, `EPTU`, and `TECH-PREVIEW` folders across configured base directories, or locks to one environment via `preferred_env`.
- Clears Discord Rich Presence automatically when `StarCitizen.exe` is not running (toggleable via `require_running_process`).
- Scans drives during the First-Run Onboarding wizard, lets you pick folders via the native Windows dialog, guides you through telemetry setup, and manages Windows autostart (`HKCU\...\Run`).
- Checks GitHub Releases 5 seconds after startup and every 6 hours after that, updating the binary in place when a new release is available.

### Local Privacy & Security
All granular privacy toggles (location, region/shard, CrimeStat, contracts, vitals, aUEC balance, debug performance) are configurable in the Settings UI. Sensitive credentials, including your Star Citizen Telemetry Passphrase and Downed Alert webhook URLs or authorization headers, are encrypted locally using Windows DPAPI and are never written in plain text to `config.toml`.

## Installation

Download the latest release from [GitHub Releases](https://github.com/syntafin/CitizenLink/releases):

| Package | Description |
| :--- | :--- |
| **`CitizenLink-Setup.exe`** | Multi-language Windows installer (EN / DE / FR). Installs to `%LOCALAPPDATA%\Programs\CitizenLink` with an optional Windows autostart entry. |
| **`citizenlink.exe`** | Standalone portable executable. Place a `config.toml` next to it if you want custom settings. |

On first launch, the onboarding wizard scans your drives for Star Citizen installations, helps you enable live telemetry if desired, and lets you select your starting presence layout.

## Live Telemetry Setup

Enabling CIG's local gRPC telemetry stream is optional and takes about a minute:

1. In Star Citizen, open **Options > Comms, FOIP, VR & Head Tracking** and scroll to the bottom.
2. Set **Game Telemetry** to **Yes** (alternatively, add `server.game.telemetry.enabled = 1` to `user.cfg`, or click **Configure Automatically** in the Settings UI).
3. Click **Game Telemetry Passphrase** to copy your passphrase.
4. Open **CitizenLink > Settings > Telemetry & Flight**, paste the passphrase, and click **Test Connection**.

> [!NOTE]
> The telemetry stream only listens locally on `127.0.0.1:2942`. Your passphrase is stored encrypted via Windows DPAPI and is never written to `config.toml`.

## Downed Alerts (SOS)

Open **CitizenLink > Settings > Alerts (SOS)** to enable the distress popup and add one or more endpoints (Discord Webhook, Custom HTTP API, or Web Portal).

> [!TIP]
> For reliable always-on-top popup visibility while playing, run Star Citizen in **Borderless Windowed** mode.

Developers integrating an Org bot or dispatch dashboard can find the `downed_alert` and `downed_resolved` JSON payload reference in [docs/ALERT_API.md](docs/ALERT_API.md).

## Configuration

Settings are loaded from `config.toml` next to the executable (falling back to `%APPDATA%\CitizenLink\config.toml` if the executable directory is not writable, or the current working directory). The `[layout]` and `[downed_alerts]` sections are managed automatically when you save changes in the Settings UI.

<details>
<summary>View default <code>config.toml</code></summary>

```toml
discord_app_id = "1573256731809554483"

# Base folders searched for LIVE / PTU / EPTU / TECH-PREVIEW
sc_base_dirs = [
    "D:\\Roberts Space Industries\\StarCitizen",
    "C:\\Program Files\\Roberts Space Industries\\StarCitizen",
]

# Optional: force a specific environment (e.g. "PTU" or "LIVE").
# Leave empty to auto-detect from the newest Game.log.
preferred_env = ""

# Poll interval for new log lines in milliseconds
poll_interval_ms = 1000

# Clear presence automatically when StarCitizen.exe is not running
require_running_process = true

# Set to true after the First-Run Wizard finishes
setup_completed = false

# App & Discord language ("auto", "de", "en", "fr")
language = "auto"

# Use live gRPC telemetry when available (falls back to Game.log)
use_telemetry = true
telemetry_port = 2942

# Privacy & telemetry detail toggles
show_location = true
show_region_or_shard = true
show_eva_and_on_foot = true
show_crew_role = true
show_operator_mode = true
show_flight_details = true
show_downed_status = true
show_contract = false
show_combat_status = false
show_ship_health = false
show_crime_stat = false
show_environment = false
show_vitals_warning = false
show_balance_auec = false
show_debug_perf = false
```

</details>

### Command-Line Arguments

| Flag | Description |
| :--- | :--- |
| `--settings` | Opens the Settings window directly. |
| `--onboarding` / `--setup` | Launches the First-Run Onboarding wizard. |
| `--dry-run` | Parses `Game.log` and prints presence state without connecting to Discord. |
| `--test-downed-alert` | Opens the Downed Alert (SOS) popup with sample data. |
| `--install-autostart` | Registers the executable in Windows autostart (`HKCU\...\Run`). |
| `--uninstall-autostart` | Removes the Windows autostart registry entry. |

## Development

### Prerequisites

- **Rust toolchain** (stable, Rust 2021 edition, `x86_64-pc-windows-msvc` target)
- **Protocol Buffers compiler (`protoc`)** (required to compile `sc-telemetry-proto` from the Star Citizen SDK)
- **Inno Setup 6** (optional, only needed to build `CitizenLink-Setup.exe` locally)

### Running and Testing

Run in debug mode:

```powershell
cargo run
```

Run the test suite:

```powershell
cargo test --locked
```

### Project Structure

<details>
<summary>View repository layout</summary>

| Path | Purpose |
| :--- | :--- |
| `src/main.rs` | Entry point, Windows tray icon, event loop, and worker thread |
| `src/config.rs` | `config.toml` loading, saving, and defaults |
| `src/layout.rs` | Modular presence layout presets, blocks, icons, and timer configuration |
| `src/log_watcher.rs` | `Game.log` discovery, tailing, and `StarCitizen.exe` process check |
| `src/parser.rs` | Regex-based parsing of `Game.log` lines into state updates |
| `src/state.rs` | Presence state machine and Discord Rich Presence formatting |
| `src/discord.rs` | Discord IPC client wrapper |
| `src/i18n.rs` | Multi-language strings (`de`, `en`, `fr`) and Windows locale detection |
| `src/settings_ui.rs` | `Slint` (`fluent-dark`) settings & onboarding window with live preview |
| `src/alerts.rs` | Downed alert trigger, Discord Webhook / Custom HTTP / Web Portal dispatch, and auto-resolve |
| `src/downed_ui.rs` | Always-on-top `Slint` popup window for confirming and sending distress alerts |
| `src/telemetry.rs` | Local HTTP/2 gRPC + Protobuf client for Star Citizen telemetry |
| `src/telemetry_setup.rs` | Inspects and configures `user.cfg` for Star Citizen telemetry |
| `src/secret_store.rs` | Windows DPAPI encrypted local storage for telemetry passphrase and alert secrets |
| `src/autostart.rs` | Windows registry (`HKCU\...\Run`) autostart management |
| `src/updater.rs` | GitHub Releases self-updater |
| `src/wizard.rs` | Native Windows folder picker dialog and legacy setup helpers |
| `ui/` | `Slint` UI definitions (`app.slint`, `common.slint`, `downed_alert.slint`) |
| `docs/ALERT_API.md` | JSON webhook payload documentation for Custom HTTP / Org API endpoints |
| `images/` | App icon, tray icon, and 16 ship manufacturer assets |
| `installer.iss` | Multi-language Inno Setup script (EN / DE / FR) for `CitizenLink-Setup.exe` |
| `.github/workflows/release.yml` | CI workflow triggered on published GitHub releases |

</details>

### Building

#### Release Binary

```powershell
cargo build --release --locked --target x86_64-pc-windows-msvc
```

The compiled binary is written to `target\x86_64-pc-windows-msvc\release\citizenlink.exe`.

#### Windows Installer

`installer.iss` expects the binary at `target\release\citizenlink.exe`:

```powershell
New-Item -ItemType Directory -Force -Path target\release | Out-Null
Copy-Item target\x86_64-pc-windows-msvc\release\citizenlink.exe target\release\citizenlink.exe -Force
& "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" "/DAppVersion=0.3.0" installer.iss
```

The installer is output to `dist\CitizenLink-Setup.exe`.

#### Automated Releases

Publishing a GitHub release triggers `.github/workflows/release.yml`, which runs `cargo test --locked`, builds the release binary and Inno Setup installer, generates release notes from commit subjects since the previous tag, and attaches the executables and `config.toml` to the release.

## Commits & Pull Requests

### Commits

- Keep each commit focused on a single logical change.
- Write clear, imperative English commit messages (for example: `Add PTU log path fallback`, `Fix hangar state reset on menu return`).
- Release notes are generated directly from commit subjects (`git log --pretty=format:"- %s (%h)" --no-merges`), so avoid vague messages like `wip` or `fix`.

### Pull Requests

1. Create a branch from `main` for your change.
2. Run `cargo test --locked` and verify your changes locally before opening the PR.
3. Keep the PR scoped to the task and describe what changed, why, and how it was tested.
4. Target `main` and ensure there are no unresolved merge conflicts.

## License & Notices

This project is licensed under the **GNU General Public License v3.0 (GPLv3)** (see [LICENSE](LICENSE)) and uses [Slint](https://slint.dev) for its native Fluent UI. It integrates the official [Star Citizen SDK](https://github.com/cig-oss/starcitizen-sdk), which is licensed under the Star Citizen Developer Terms and Licence for free, non-commercial Star Citizen projects. This is an **unofficial and independent** community project. See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for details.
