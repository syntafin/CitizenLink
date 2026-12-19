# Star Citizen Presence

A Windows system tray application written in Rust that reads Star Citizen's `Game.log` and updates your Discord Rich Presence in real time.

## Features

- **Log-based state tracking:** Parses `Game.log` for game mode (Startup, Main Menu, Loading, Persistent Universe, Arena Commander), player name, system, shard, region, location, jurisdiction, armistice/hangar/quantum status, and current ship with manufacturer icons.
- **Official CIG Star Citizen SDK Telemetry (`sc-telemetry-client` / `sc-telemetry-proto`):** Connects to Star Citizen's official local `GameTelemetryService` (`127.0.0.1:2942`) using your in-game **Game Telemetry Passphrase** (stored encrypted via Windows DPAPI). Enriches Discord Rich Presence with live location hierarchy, Quantum Travel destination & ETA, Operator Mode (Mining, Salvage, Scanning, Turret, Refuel), tracked contract & progress, CrimeStat, crew role, flight mode, downed/combat alerts, vitals, environment, optional aUEC balance, and optional server FPS/ping — falling back seamlessly to `Game.log` whenever telemetry is disabled or unavailable.
- **Customizable Presence Layout & Live Preview (`Slint` Fluent UI):** Choose from built-in presets (*Standard*, *Compact*, *Detailed Pilot*, *Streamer / Privacy*) or freely arrange which data blocks appear on Line 1 (`details`) and Line 2 (`state`), pick separators (`•`, `|`, `—`, `/`), icons, hover texts, and timer mode — with an interactive Discord card live preview (supporting both preset scenarios and live in-game data) and multi-language support (DE / EN / FR).
- **Automatic Downed Alerts (SOS):** Detects via live telemetry when your character becomes incapacitated (`Incapacitated`) and opens an always-on-top distress popup with pre-filled location, server/shard, CrimeStat, environment, and contract info. Send alerts to **Discord Webhooks**, **Custom HTTP / Org APIs** (JSON webhook schema documented in [docs/ALERT_API.md](docs/ALERT_API.md)), or **Web Portals** (e.g. Medrunners, copying a formatted summary to your clipboard and opening the portal). Optionally auto-resolves active alerts when you die or get revived. Webhook URLs and auth tokens are stored encrypted via Windows DPAPI.
- **Multi-environment support:** Searches configured base directories for `LIVE`, `PTU`, `EPTU`, and `TECH-PREVIEW`, or locks to a specific environment via `preferred_env`.
- **Process check:** Automatically clears Discord Rich Presence when `StarCitizen.exe` is not running (configurable via `require_running_process`).
- **System tray integration:** Runs in the Windows tray with live telemetry status and controls to pause/resume, open the Settings UI, pick the Star Citizen folder, switch the preferred environment (`Auto`, `LIVE`, `PTU`, `EPTU`, `TECH-PREVIEW`), toggle the running-process check and Windows autostart, open `config.toml`, re-run the onboarding wizard, check for updates, and quit.
- **First-Run Onboarding:** Automatically scans drives for Star Citizen installations on first launch (or with `--setup` / `--onboarding`), lets you pick folders via the native Windows dialog, guides you through live telemetry setup, and lets you choose your initial presence layout.
- **Built-in auto-updater:** Checks GitHub Releases 5 seconds after startup and every 6 hours thereafter, replacing the executable in place when a newer release is available.

## Installation

Download the latest release from [GitHub Releases](https://github.com/syntafin/StarCitizen-RPC/releases):

- **`StarCitizenPresence-Setup.exe`**: Windows installer (installs to `%LOCALAPPDATA%\Programs\StarCitizenPresence` with an optional Windows autostart task).
- **`star-citizen-presence.exe`**: Standalone portable binary. Place `config.toml` in the same folder if you want custom settings.

## Configuration

Settings are read from `config.toml` next to the executable (falling back to `%APPDATA%\StarCitizenPresence\config.toml` if the executable directory is not writable, or the current working directory):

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

Additional `[layout]` and `[downed_alerts]` sections are managed automatically when you save changes in the **Settings** UI. Sensitive secrets (the Star Citizen Telemetry Passphrase as well as Downed Alert webhook URLs and authorization headers) are **never** written in plain text to `config.toml`; they are stored locally encrypted using Windows DPAPI.

### Enabling Star Citizen Live Telemetry (Optional)

To allow Star Citizen to expose its official local gRPC telemetry stream:
1. In Star Citizen, open **Options > Comms, FOIP, VR & Head Tracking** and scroll to the bottom.
2. Set **Game Telemetry** to **Yes** (or add `server.game.telemetry.enabled = 1` to `user.cfg`, or click **Configure Automatically** in the Settings UI).
3. Click **Game Telemetry Passphrase** to copy your passphrase.
4. Open **Star Citizen Presence → Settings → Telemetry & Flight**, paste the passphrase (stored locally encrypted via Windows DPAPI), and click **Test Connection**.

### Configuring Downed Alerts / SOS (Optional)

Open **Star Citizen Presence → Settings → Alerts (SOS)** to enable the incapacitated distress popup and configure one or more endpoints (Discord Webhook, Custom HTTP API, or Web Portal such as Medrunners). For best popup visibility, play Star Citizen in **Borderless Windowed** mode. See [docs/ALERT_API.md](docs/ALERT_API.md) for the Custom HTTP JSON payload specification (`downed_alert` and `downed_resolved` events).

## Development

### Prerequisites

- **Rust toolchain** (stable, Rust 2021 edition, `x86_64-pc-windows-msvc` target)
- **Protocol Buffers compiler (`protoc`)** (required to compile `sc-telemetry-proto` from the Star Citizen SDK)
- **Inno Setup 6** (optional, only needed to build `StarCitizenPresence-Setup.exe` locally)

### Running and Testing

Run the application in debug mode:

```powershell
cargo run
```

Run the test suite:

```powershell
cargo test --locked
```

### Project Structure

| Path | Purpose |
| --- | --- |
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
| `images/` | App icon, tray icon, and ship manufacturer assets |
| `installer.iss` | Multi-language Inno Setup script (EN / DE / FR) for `StarCitizenPresence-Setup.exe` |
| `.github/workflows/release.yml` | CI workflow triggered on published GitHub releases |

## Building

### Release Binary

```powershell
cargo build --release --locked --target x86_64-pc-windows-msvc
```

The compiled binary is written to `target\x86_64-pc-windows-msvc\release\star-citizen-presence.exe`.

### Windows Installer

`installer.iss` expects the binary at `target\release\star-citizen-presence.exe`:

```powershell
New-Item -ItemType Directory -Force -Path target\release | Out-Null
Copy-Item target\x86_64-pc-windows-msvc\release\star-citizen-presence.exe target\release\star-citizen-presence.exe -Force
& "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" "/DAppVersion=0.3.0" installer.iss
```

The installer is output to `dist\StarCitizenPresence-Setup.exe`.

### Automated Releases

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
