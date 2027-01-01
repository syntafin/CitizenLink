<div align="center">
  <img src="images/app_icon.png" alt="CitizenLink Logo" width="120" height="120" />

  <h1>CitizenLink</h1>

  <p>
    <strong>Your lightweight Star Citizen companion app for Windows.</strong><br />
    Share what you're doing in the verse on Discord, monitor live ship &amp; pilot widgets on a second screen,
    send one-click SOS rescue calls when downed, and keep track of every blueprint you receive.
  </p>

  <p>
    <a href="https://github.com/syntafin/CitizenLink/releases/latest">
      <img src="https://img.shields.io/github/v/release/syntafin/CitizenLink?style=flat-square&label=Release&color=4fc3f7" alt="Latest Release" />
    </a>
    <a href="https://github.com/syntafin/CitizenLink/releases">
      <img src="https://img.shields.io/github/downloads/syntafin/CitizenLink/total?style=flat-square&label=Downloads&color=22a559" alt="Total Downloads" />
    </a>
    <img src="https://img.shields.io/badge/Platform-Windows%20x64-5c6bc0?style=flat-square" alt="Platform: Windows x64" />
    <img src="https://img.shields.io/badge/Star%20Citizen%20SDK-5.0.5-38bdf8?style=flat-square" alt="Star Citizen SDK 5.0.5" />
    <a href="LICENSE">
      <img src="https://img.shields.io/github/license/syntafin/CitizenLink?style=flat-square&color=181a20" alt="License: GPLv3" />
    </a>
  </p>

  <p>
    <a href="#what-is-citizenlink">What is CitizenLink?</a> &middot;
    <a href="#features">Features</a> &middot;
    <a href="#getting-started">Getting Started</a> &middot;
    <a href="#live-telemetry-setup">Live Telemetry</a> &middot;
    <a href="#downed-alerts-sos">Downed Alerts (SOS)</a> &middot;
    <a href="#configuration">Configuration</a> &middot;
    <a href="#development">Development</a>
  </p>
</div>

---

## What is CitizenLink?

**CitizenLink** is a small helper app that runs quietly in the background while you play Star Citizen (next to your Windows clock in the taskbar). You do not need any technical knowledge or manual file editing to use it — a built-in setup wizard gets everything ready in under a minute.

Here is what it does for you:

- **Automatic Discord status:** Your friends on Discord immediately see where you are (Stanton, Pyro, planet, moon), what ship you are flying (with manufacturer icon), and what you are doing (mining, combat, quantum jump, EVA, etc.).
- **Second-screen Live Dashboard:** Open the clean main window to see real-time telemetry widgets for your health, ship shields &amp; fuel, missile warnings, quantum ETA, active mission, server FPS, and session earnings.
- **One-click Rescue Calls (SOS):** If you get incapacitated in-game, a popup appears automatically with your location and server already filled in so you can alert your Org or a rescue group right away.
- **Automatic Blueprint Log:** Every blueprint drop you receive in Star Citizen is automatically recorded in a clean list so you never lose track of what you found.
- **Clean &amp; Uncluttered:** The tray icon menu stays minimal (**Show / Hide**, **Settings**, **Check for Updates**, **Quit**), and all configuration lives in a **separate Settings window** so the main app stays tidy.
- **Safe &amp; Private:** CitizenLink only reads local information Star Citizen already provides on your PC. It never modifies game files, does not inject into the game, and never sends data anywhere unless you explicitly enable Discord webhooks or external APIs.

---

## Features

### Live Dashboard &amp; 8 Customizable Widgets
Open CitizenLink from the system tray (left-click or **Show**) to get a clean companion window built for a second monitor. Choose which widgets appear — and in what order — under **Settings → Dashboard &amp; Widgets**:

| Widget | What it shows at a glance |
| :--- | :--- |
| **Vitals** | Health, oxygen, hunger, thirst bars, heart rate (BPM), body temperature, intoxication warning, and breathable air alerts. |
| **Ship Info** | Ship name &amp; manufacturer, Master Mode (`NAV` / `SCM` / `STEALTH`), hull &amp; shield integrity (including 2- and 4-quadrant shield faces), H₂ / Quantum / Boost fuel, speed, altitude, G-force, and system indicators (Gear, VTOL, Doors, Coupled/Decoupled, Cruise). |
| **Combat Info** | Highlighted warning banners for incoming missiles, gunfire hits, and proximity alerts, remaining countermeasures (Decoys &amp; Noise), active weapon preset &amp; weapon readiness, subsystem warning lamps, CrimeStat, and Armistice status. |
| **Quantum &amp; Navigation** | Quantum drive state, destination, spool &amp; calibration progress, live ETA countdown, remaining distance, and full location hierarchy &amp; jurisdiction. |
| **Active Contract** | Tracked mission title, contract giver, current objective, completion progress bar, and expiry countdown. |
| **Server &amp; Performance** | Client FPS, frame time, Server FPS, server hitches, ping, packet loss, VRAM usage, and shard name — instantly see whether a lag spike is your PC or the server. |
| **Environment &amp; Planet** | External temperature, breathable atmosphere / helmet check, radiation rate, local gravity (G), atmospheric pressure, and compass heading. |
| **Session &amp; Economy** | Current aUEC balance, optional **Session Delta** (net profit or loss since starting your session), CrimeStat, and your 3 most recently received blueprints. |

### Customizable Discord Rich Presence
Pick one of four ready-to-use presets (*Standard*, *Compact*, *Detailed Pilot*, or *Streamer / Privacy*) or build your own two-line Discord status from modular blocks in **Settings → Display &amp; Layout**. A live interactive Discord preview card shows your changes immediately, and you can switch the app and Discord text between **German**, **English**, and **French**.

### Automatic Downed Alerts (SOS)
When live telemetry detects that your character is **Incapacitated**, CitizenLink pops up a compact always-on-top window pre-filled with your location, server/shard, CrimeStat, environment hazards, and active contract. With one click you can notify:
- **Discord Webhooks** (formatted rescue embed)
- **Custom HTTP / Org APIs** (documented in [docs/ALERT_API.md](docs/ALERT_API.md))
- **Web Portals** (such as Medrunners — copies a ready-to-paste summary and opens the portal)

Active alerts can also auto-resolve once you are revived or respawn.

### Blueprint Tracker &amp; Optional API Forwarding
CitizenLink automatically detects blueprint drops from Star Citizen and keeps a local history with localized timestamps in the **Blueprints** tab of the main app. Clicking **Recipe &amp; Info** on an entry loads crafting materials, craft time, and dismantle returns on demand from the [Star Citizen Wiki API](https://api.star-citizen.wiki) (fetched only when opened and cached locally in `%APPDATA%\CitizenLink\blueprint_info_cache.json`), alongside quick links to **SC Wiki DB**, **Star Citizen Tools**, and **SCMDB** (auto-copying the blueprint name for SCMDB). If you want to share drops with your Org or an external tracker, you can optionally configure **Discord Webhooks** or **Custom HTTP APIs** under **Settings → Blueprints** (opt-in; see [docs/BLUEPRINT_API.md](docs/BLUEPRINT_API.md)).

### Works Out of the Box + Optional Official Live Telemetry
CitizenLink works immediately by reading Star Citizen's `Game.log`, and automatically upgrades to richer real-time data as soon as you enable CIG's official local telemetry stream. If telemetry is turned off or unavailable, it seamlessly falls back to `Game.log`.

| Capability | Basic Mode (`Game.log`) | With Official Live Telemetry |
| :--- | :---: | :---: |
| Game mode (Main Menu, Loading, PU, Arena Commander) | Yes | Yes |
| Player name, system, region, shard &amp; environment (`LIVE` / `PTU` / `EPTU` / `TECH-PREVIEW`) | Yes | Yes |
| Current ship &amp; manufacturer icon (16 ship manufacturers included) | Yes | Yes |
| Location, jurisdiction, armistice, hangar &amp; Quantum Travel | Yes | Yes (full hierarchy + QT destination &amp; ETA) |
| Live Dashboard Widgets (Vitals, Ship, Combat, Quantum, Contract, Perf, Env) | Basic | Full real-time data |
| Operator Mode (Mining, Salvage, Scanning, Turret, Refuel) &amp; Crew Role | No | Yes |
| Automatic Downed Alerts (SOS) on `Incapacitated` | No | Yes |
| Blueprint Detection &amp; Optional External API | Yes | Enriches location &amp; shard |

### Privacy, Security &amp; Automatic Updates
- **Granular privacy controls:** Decide exactly what appears on Discord (for example, hide your shard, location, CrimeStat, or aUEC balance when streaming).
- **Encrypted local secrets:** Your telemetry passphrase and any webhook URLs or API keys are encrypted locally via Windows DPAPI and never stored in plain text in `config.toml`.
- **Clean background operation:** Automatically detects `LIVE`, `PTU`, `EPTU`, and `TECH-PREVIEW`, clears your Discord status when Star Citizen closes, supports Windows autostart, and checks for updates automatically (or manually via the tray menu).

---

## Getting Started

Download the latest release from [GitHub Releases](https://github.com/syntafin/CitizenLink/releases):

| Download | Best for |
| :--- | :--- |
| **`CitizenLink-Setup.exe`** *(Recommended)* | Easy Windows installer (EN / DE / FR) with optional autostart and Start Menu shortcut. |
| **`citizenlink.exe`** | Portable version — run it from any folder without installing. |

1. Launch **CitizenLink**.
2. On first start, the **Setup Wizard** automatically finds your Star Citizen folder, lets you pick your language and Discord layout preset, and optionally walks you through enabling live telemetry.
3. Click the **CitizenLink icon** in your Windows system tray (near the clock) to show or hide the main dashboard, or right-click for **Show / Hide**, **Settings**, **Check for Updates**, and **Quit**.

---

## Live Telemetry Setup

Enabling Star Citizen's built-in local telemetry unlocks all live widgets, real-time ship/combat data, and automatic SOS popups. It takes about a minute:

1. In Star Citizen, open **Options → Comms, FOIP, VR &amp; Head Tracking** and scroll to the bottom.
2. Set **Game Telemetry** to **Yes** (or let CitizenLink enable it for you via **Settings → Telemetry &amp; Flight → Configure Automatically**).
3. Click **Game Telemetry Passphrase** in Star Citizen to copy your passphrase.
4. Open **CitizenLink → Settings → Telemetry &amp; Flight**, paste the passphrase, and click **Test Connection**.

> [!NOTE]
> Star Citizen's telemetry stream only listens locally on your own computer (`127.0.0.1:2942`). Your passphrase is stored encrypted with Windows DPAPI and never written to `config.toml`.

---

## Downed Alerts (SOS)

Open **CitizenLink → Settings → Alerts (SOS)** to turn on the distress popup and add one or more destinations (Discord Webhook, Custom HTTP API, or Web Portal).

> [!TIP]
> For reliable always-on-top popup visibility while playing, run Star Citizen in **Borderless Windowed** mode.

Developers integrating an Org bot or dispatch dashboard can find the `downed_alert` and `downed_resolved` JSON payload reference in [docs/ALERT_API.md](docs/ALERT_API.md).

---

## Configuration

All settings can be changed comfortably in the **Settings** window (no manual file editing required). Advanced users can also open `config.toml` directly via **Settings → General → Open config.toml**.

Settings are stored in `config.toml` next to the executable (or in `%APPDATA%\CitizenLink\config.toml` when installed).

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

[widgets]
enabled = ["vitals", "ship", "combat", "quantum", "contract", "performance", "environment", "session"]
show_session_auec_delta = true
```

</details>

### Command-Line Arguments

| Flag | Description |
| :--- | :--- |
| `--app` / `--dashboard` | Opens the Main App window on the Dashboard tab. |
| `--blueprints` | Opens the Main App window directly on the Blueprints tab. |
| `--settings` | Opens the separate Settings window. |
| `--settings-tab <N>` | Opens the Settings window on a specific tab index. |
| `--onboarding` / `--setup` | Launches the First-Run Onboarding wizard. |
| `--dry-run` | Parses `Game.log` and prints presence state without connecting to Discord. |
| `--test-downed-alert` | Opens the Downed Alert (SOS) popup with sample data. |
| `--install-autostart` | Registers the executable in Windows autostart (`HKCU\...\Run`). |
| `--uninstall-autostart` | Removes the Windows autostart registry entry. |

---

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
| `src/main.rs` | Entry point, minimal Windows tray icon, event loop, and background worker thread |
| `src/main_ui.rs` | Separate Main App window (Dashboard, 8 live telemetry widgets, Blueprints feed) |
| `src/settings_ui.rs` | Separate Settings &amp; Onboarding window (`Slint` `fluent-dark`) |
| `src/config.rs` | `config.toml` loading, saving, widget config, and defaults |
| `src/layout.rs` | Modular Discord presence layout presets, blocks, icons, and timer configuration |
| `src/log_watcher.rs` | `Game.log` discovery, tailing, and `StarCitizen.exe` process check |
| `src/parser.rs` | Regex-based parsing of `Game.log` lines into state updates |
| `src/state.rs` | Presence state machine and Discord Rich Presence formatting |
| `src/discord.rs` | Discord IPC client wrapper |
| `src/i18n.rs` | Multi-language strings (`de`, `en`, `fr`) and Windows locale detection |
| `src/alerts.rs` | Downed alert trigger, Discord Webhook / Custom HTTP / Web Portal dispatch, and auto-resolve |
| `src/blueprints.rs` | Blueprint log parser, local history store, on-demand Star Citizen Wiki API recipe lookup/cache, info-site links, and optional webhook/API dispatcher |
| `src/downed_ui.rs` | Always-on-top `Slint` popup window for confirming and sending distress alerts |
| `src/telemetry.rs` | Local HTTP/2 gRPC + Protobuf client for Star Citizen telemetry |
| `src/telemetry_setup.rs` | Inspects and configures `user.cfg` for Star Citizen telemetry |
| `src/secret_store.rs` | Windows DPAPI encrypted local storage for telemetry passphrase, alert, and blueprint secrets |
| `src/autostart.rs` | Windows registry (`HKCU\...\Run`) autostart management |
| `src/updater.rs` | GitHub Releases self-updater |
| `src/wizard.rs` | Native Windows folder picker dialog and legacy setup helpers |
| `ui/` | `Slint` UI definitions (`main_window.slint`, `widgets.slint`, `app.slint`, `common.slint`, `downed_alert.slint`) |
| `docs/ALERT_API.md` | JSON webhook payload documentation for Downed Alert HTTP / Org API endpoints |
| `docs/BLUEPRINT_API.md` | JSON webhook payload documentation for Blueprint HTTP / Org API endpoints |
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
& "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" "/DAppVersion=0.6.3" installer.iss
```

The installer is output to `dist\CitizenLink-Setup.exe`.

#### Automated Releases

Publishing a GitHub release triggers `.github/workflows/release.yml`, which runs `cargo test --locked`, builds the release binary and Inno Setup installer, generates release notes from commit subjects since the previous tag, and attaches the executables and `config.toml` to the release.

## Commits &amp; Pull Requests

### Commits

- Keep each commit focused on a single logical change.
- Write clear, imperative English commit messages (for example: `Add PTU log path fallback`, `Fix hangar state reset on menu return`).
- Release notes are generated directly from commit subjects (`git log --pretty=format:"- %s (%h)" --no-merges`), so avoid vague messages like `wip` or `fix`.

### Pull Requests

1. Create a branch from `main` for your change.
2. Run `cargo test --locked` and verify your changes locally before opening the PR.
3. Keep the PR scoped to the task and describe what changed, why, and how it was tested.
4. Target `main` and ensure there are no unresolved merge conflicts.

## License &amp; Notices

This project is licensed under the **GNU General Public License v3.0 (GPLv3)** (see [LICENSE](LICENSE)) and uses [Slint](https://slint.dev) for its native Fluent UI. It integrates the official [Star Citizen SDK](https://github.com/cig-oss/starcitizen-sdk), which is licensed under the Star Citizen Developer Terms and Licence for free, non-commercial Star Citizen projects. This is an **unofficial and independent** community project. See [THIRD_PARTY_NOTICES.md](THIRD_PARTY_NOTICES.md) for details.
