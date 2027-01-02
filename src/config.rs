use crate::alerts::DownedAlertConfig;
use crate::blueprints::BlueprintConfig;
use crate::layout::{PresenceBlock, PresenceLayout};
use crate::telemetry::{DEFAULT_TELEMETRY_HOST, DEFAULT_TELEMETRY_PORT};
use serde::{Deserialize, Serialize};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

const ENV_DIRS: &[&str] = &["LIVE", "PTU", "EPTU", "TECH-PREVIEW"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UnknownVehicleMode {
    #[default]
    Fallback,
    Hide,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WidgetId {
    Vitals,
    Ship,
    Combat,
    Quantum,
    Contract,
    Performance,
    Environment,
    Session,
}

impl WidgetId {
    pub const ALL: [WidgetId; 8] = [
        WidgetId::Vitals,
        WidgetId::Ship,
        WidgetId::Combat,
        WidgetId::Quantum,
        WidgetId::Contract,
        WidgetId::Performance,
        WidgetId::Environment,
        WidgetId::Session,
    ];

    pub fn to_id(self) -> i32 {
        match self {
            WidgetId::Vitals => 0,
            WidgetId::Ship => 1,
            WidgetId::Combat => 2,
            WidgetId::Quantum => 3,
            WidgetId::Contract => 4,
            WidgetId::Performance => 5,
            WidgetId::Environment => 6,
            WidgetId::Session => 7,
        }
    }

    pub fn from_id(id: i32) -> Option<Self> {
        match id {
            0 => Some(WidgetId::Vitals),
            1 => Some(WidgetId::Ship),
            2 => Some(WidgetId::Combat),
            3 => Some(WidgetId::Quantum),
            4 => Some(WidgetId::Contract),
            5 => Some(WidgetId::Performance),
            6 => Some(WidgetId::Environment),
            7 => Some(WidgetId::Session),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct WidgetsConfig {
    #[serde(default = "default_enabled_widgets")]
    pub enabled: Vec<WidgetId>,
    #[serde(default = "default_true")]
    pub show_session_auec_delta: bool,
}

fn default_enabled_widgets() -> Vec<WidgetId> {
    WidgetId::ALL.to_vec()
}

impl Default for WidgetsConfig {
    fn default() -> Self {
        Self {
            enabled: default_enabled_widgets(),
            show_session_auec_delta: true,
        }
    }
}

impl WidgetsConfig {
    #[cfg(test)]
    pub fn is_enabled(&self, id: WidgetId) -> bool {
        self.enabled.contains(&id)
    }

    pub fn set_enabled(&mut self, id: WidgetId, on: bool) {
        if on {
            if !self.enabled.contains(&id) {
                self.enabled.push(id);
            }
        } else {
            self.enabled.retain(|w| *w != id);
        }
    }

    pub fn move_up(&mut self, id: WidgetId) {
        if let Some(pos) = self.enabled.iter().position(|w| *w == id) {
            if pos > 0 {
                self.enabled.swap(pos, pos - 1);
            }
        }
    }

    pub fn move_down(&mut self, id: WidgetId) {
        if let Some(pos) = self.enabled.iter().position(|w| *w == id) {
            if pos + 1 < self.enabled.len() {
                self.enabled.swap(pos, pos + 1);
            }
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Config {
    #[serde(default = "default_discord_app_id")]
    pub discord_app_id: String,
    // Discord Rich Presence (Standard: aus für Neuinstallationen; bestehende Installationen migrieren auf aktiv + Hinweis)
    #[serde(default)]
    pub rich_presence_enabled: bool,
    #[serde(default)]
    pub rich_presence_opt_out_notice_pending: bool,
    #[serde(default = "default_sc_base_dirs")]
    pub sc_base_dirs: Vec<String>,
    #[serde(default)]
    pub preferred_env: String,
    #[serde(default = "default_poll_interval")]
    pub poll_interval_ms: u64,
    #[serde(default = "default_require_running_process")]
    pub require_running_process: bool,
    #[serde(default)]
    pub setup_completed: bool,
    #[serde(default = "default_language")]
    pub language: String,

    // Telemetrie-Verbindung (Passphrase wird niemals hier gespeichert, sondern DPAPI-verschlüsselt)
    #[serde(default = "default_true")]
    pub use_telemetry: bool,
    #[serde(default = "default_telemetry_host")]
    pub telemetry_host: String,
    #[serde(default = "default_telemetry_port")]
    pub telemetry_port: u16,

    // Telemetrie- & Privatsphäre-Optionen
    #[serde(default = "default_true")]
    pub show_location: bool,
    #[serde(default = "default_true")]
    pub show_region_or_shard: bool,
    #[serde(default = "default_true")]
    pub show_eva_and_on_foot: bool,
    #[serde(default)]
    pub unknown_vehicle_mode: UnknownVehicleMode,
    #[serde(default = "default_true")]
    pub show_crew_role: bool,
    #[serde(default = "default_true")]
    pub show_operator_mode: bool,
    #[serde(default = "default_true")]
    pub show_flight_details: bool,
    #[serde(default = "default_true")]
    pub show_downed_status: bool,
    #[serde(default)]
    pub show_contract: bool,
    #[serde(default)]
    pub show_combat_status: bool,
    #[serde(default)]
    pub show_ship_health: bool,
    #[serde(default)]
    pub show_crime_stat: bool,
    #[serde(default)]
    pub show_environment: bool,
    #[serde(default)]
    pub show_vitals_warning: bool,
    #[serde(default)]
    pub show_balance_auec: bool,
    #[serde(default)]
    pub show_debug_perf: bool,

    // Modulares Presence-Layout
    #[serde(default)]
    pub layout: PresenceLayout,

    // Automatische Downed-Notrufe
    #[serde(default)]
    pub downed_alerts: DownedAlertConfig,

    // Blueprint-Erkennung & optionale externe API
    #[serde(default)]
    pub blueprints: BlueprintConfig,

    // Dashboard-Widgets
    #[serde(default)]
    pub widgets: WidgetsConfig,

    // CitizenLink Echtzeit-Synchronisation (Client-Token wird DPAPI-verschlüsselt gespeichert)
    #[serde(default)]
    pub sync: CitizenLinkSyncConfig,

    // EAC-sicheres 2-Modi In-Game-Overlay
    #[serde(default)]
    pub overlay: OverlayConfig,

    // Globale Hotkeys für Fenster & Aktionen
    #[serde(default)]
    pub hotkeys: HotkeysConfig,

    // RSI Lookup & KoS Watchlist
    #[serde(default)]
    pub lookup: LookupConfig,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct LookupConfig {
    /// Opt-in clipboard auto-check while Star Citizen is running (default: false).
    #[serde(default)]
    pub clipboard_auto_check: bool,
    #[serde(default = "default_true")]
    pub log_trigger_enabled: bool,
    #[serde(default = "default_true")]
    pub kos_sound_alert: bool,
    #[serde(default = "default_true")]
    pub overlay_show_kos_banner: bool,
    #[serde(default = "default_hotkey_quick_lookup")]
    pub hotkey_quick_lookup: String,
}

fn default_hotkey_quick_lookup() -> String {
    "Ctrl+Alt+L".to_string()
}

impl Default for LookupConfig {
    fn default() -> Self {
        Self {
            clipboard_auto_check: false,
            log_trigger_enabled: true,
            kos_sound_alert: true,
            overlay_show_kos_banner: true,
            hotkey_quick_lookup: default_hotkey_quick_lookup(),
        }
    }
}

#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct HotkeysConfig {
    #[serde(default)]
    pub open_dashboard: String,
    #[serde(default)]
    pub open_blueprints: String,
    #[serde(default)]
    pub open_ledger: String,
    #[serde(default)]
    pub open_groups: String,
    #[serde(default)]
    pub open_lookup: String,
    #[serde(default)]
    pub open_settings: String,
    #[serde(default)]
    pub toggle_presence_pause: String,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct CitizenLinkSyncConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_webapp_url")]
    pub webapp_url: String,
    #[serde(default)]
    pub ws_url: String,
    #[serde(default)]
    pub active_group_ulid: Option<String>,
    #[serde(default = "default_manual_status")]
    pub manual_status: String,
    #[serde(default = "default_auto_away_minutes")]
    pub auto_away_minutes: u32,
    #[serde(default = "default_true")]
    pub overlay_sound_alerts: bool,
    #[serde(default = "default_alert_sound_preset")]
    pub alert_sound_preset: String,
    #[serde(default = "default_alert_sound_volume")]
    pub alert_sound_volume: f32,
    #[serde(default)]
    pub alert_sound_custom_path: String,
    #[serde(default = "default_true")]
    pub alert_sound_on_downed: bool,
    #[serde(default = "default_true")]
    pub alert_sound_on_injured: bool,

    // Granulare Privatsphäre-Toggles für aktive Sync-Gruppe
    #[serde(default = "default_true")]
    pub share_location: bool,
    #[serde(default = "default_true")]
    pub share_shard: bool,
    #[serde(default = "default_true")]
    pub share_ship: bool,
    #[serde(default = "default_true")]
    pub share_ship_vitals: bool,
    #[serde(default = "default_true")]
    pub share_quantum: bool,
    #[serde(default = "default_true")]
    pub share_contract: bool,
    #[serde(default = "default_true")]
    pub share_combat: bool,
    #[serde(default = "default_true")]
    pub share_downed_sos: bool,
    #[serde(default)]
    pub share_crimestat: bool,
}

fn default_webapp_url() -> String {
    "https://citizenlink.space".to_string()
}

fn default_manual_status() -> String {
    "auto".to_string()
}

fn default_auto_away_minutes() -> u32 {
    10
}

fn default_alert_sound_preset() -> String {
    "medical".to_string()
}

fn default_alert_sound_volume() -> f32 {
    0.75
}

impl Default for CitizenLinkSyncConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            webapp_url: default_webapp_url(),
            ws_url: String::new(),
            active_group_ulid: None,
            manual_status: default_manual_status(),
            auto_away_minutes: default_auto_away_minutes(),
            overlay_sound_alerts: true,
            alert_sound_preset: default_alert_sound_preset(),
            alert_sound_volume: default_alert_sound_volume(),
            alert_sound_custom_path: String::new(),
            alert_sound_on_downed: true,
            alert_sound_on_injured: true,
            share_location: true,
            share_shard: true,
            share_ship: true,
            share_ship_vitals: true,
            share_quantum: true,
            share_contract: true,
            share_combat: true,
            share_downed_sos: true,
            share_crimestat: false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Serialize)]
pub struct OverlayTilePos {
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct OverlayTilesConfig {
    #[serde(default = "default_tile_crew_pos")]
    pub crew: OverlayTilePos,
    #[serde(default = "default_tile_contracts_pos")]
    pub contracts: OverlayTilePos,
    #[serde(default = "default_tile_sos_pos")]
    pub sos: OverlayTilePos,
    #[serde(default = "default_tile_pings_pos")]
    pub pings: OverlayTilePos,
}

fn default_tile_crew_pos() -> OverlayTilePos {
    OverlayTilePos { x: 32, y: 120 }
}

fn default_tile_contracts_pos() -> OverlayTilePos {
    OverlayTilePos { x: 452, y: 32 }
}

fn default_tile_sos_pos() -> OverlayTilePos {
    OverlayTilePos { x: 452, y: 240 }
}

fn default_tile_pings_pos() -> OverlayTilePos {
    OverlayTilePos { x: 452, y: 380 }
}

impl Default for OverlayTilesConfig {
    fn default() -> Self {
        Self {
            crew: default_tile_crew_pos(),
            contracts: default_tile_contracts_pos(),
            sos: default_tile_sos_pos(),
            pings: default_tile_pings_pos(),
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct OverlayConfig {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub auto_show_in_game: bool,
    #[serde(default = "default_overlay_pos")]
    pub pos_x: i32,
    #[serde(default = "default_overlay_pos")]
    pub pos_y: i32,
    #[serde(default = "default_overlay_width")]
    pub width: u32,
    #[serde(default = "default_overlay_opacity")]
    pub opacity: f32,
    #[serde(default)]
    pub compact_mode: bool,
    #[serde(default = "default_hotkey_visible")]
    pub hotkey_toggle_visible: String,
    #[serde(default = "default_hotkey_interactive")]
    pub hotkey_toggle_interactive: String,
    #[serde(default = "default_true")]
    pub show_ships: bool,
    #[serde(default = "default_true")]
    pub show_members: bool,
    #[serde(default = "default_true")]
    pub show_contracts: bool,
    #[serde(default = "default_true")]
    pub show_pings: bool,
    #[serde(default = "default_true")]
    pub show_sos: bool,
    #[serde(default = "default_true")]
    pub show_shard_warning: bool,
    #[serde(default)]
    pub detached_tiles: bool,
    #[serde(default)]
    pub tiles: OverlayTilesConfig,
}

fn default_overlay_pos() -> i32 {
    32
}

fn default_overlay_width() -> u32 {
    400
}

fn default_overlay_opacity() -> f32 {
    0.88
}

fn default_hotkey_visible() -> String {
    "Alt+Shift+H".to_string()
}

fn default_hotkey_interactive() -> String {
    "Alt+Shift+O".to_string()
}

impl Default for OverlayConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            auto_show_in_game: false,
            pos_x: default_overlay_pos(),
            pos_y: default_overlay_pos(),
            width: default_overlay_width(),
            opacity: default_overlay_opacity(),
            compact_mode: false,
            hotkey_toggle_visible: default_hotkey_visible(),
            hotkey_toggle_interactive: default_hotkey_interactive(),
            show_ships: true,
            show_members: true,
            show_contracts: true,
            show_pings: true,
            show_sos: true,
            show_shard_warning: true,
            detached_tiles: false,
            tiles: OverlayTilesConfig::default(),
        }
    }
}

fn default_discord_app_id() -> String {
    "1573256731809554483".to_string()
}

fn default_sc_base_dirs() -> Vec<String> {
    Vec::new()
}

fn default_poll_interval() -> u64 {
    1000
}

fn default_require_running_process() -> bool {
    true
}

fn default_language() -> String {
    "auto".to_string()
}

fn default_true() -> bool {
    true
}

fn default_telemetry_host() -> String {
    DEFAULT_TELEMETRY_HOST.to_string()
}

fn default_telemetry_port() -> u16 {
    DEFAULT_TELEMETRY_PORT
}

impl Default for Config {
    fn default() -> Self {
        Self {
            discord_app_id: default_discord_app_id(),
            rich_presence_enabled: false,
            rich_presence_opt_out_notice_pending: false,
            sc_base_dirs: default_sc_base_dirs(),
            preferred_env: String::new(),
            poll_interval_ms: default_poll_interval(),
            require_running_process: default_require_running_process(),
            setup_completed: false,
            language: default_language(),
            use_telemetry: true,
            telemetry_host: default_telemetry_host(),
            telemetry_port: default_telemetry_port(),
            show_location: true,
            show_region_or_shard: true,
            show_eva_and_on_foot: true,
            unknown_vehicle_mode: UnknownVehicleMode::Fallback,
            show_crew_role: true,
            show_operator_mode: true,
            show_flight_details: true,
            show_downed_status: true,
            show_contract: false,
            show_combat_status: false,
            show_ship_health: false,
            show_crime_stat: false,
            show_environment: false,
            show_vitals_warning: false,
            show_balance_auec: false,
            show_debug_perf: false,
            layout: PresenceLayout::default(),
            downed_alerts: DownedAlertConfig::default(),
            blueprints: BlueprintConfig::default(),
            widgets: WidgetsConfig::default(),
            sync: CitizenLinkSyncConfig::default(),
            overlay: OverlayConfig::default(),
            hotkeys: HotkeysConfig::default(),
            lookup: LookupConfig::default(),
        }
    }
}

impl Config {
    pub fn is_remote_telemetry(&self) -> bool {
        self.use_telemetry && !crate::telemetry::is_loopback_host(&self.telemetry_host)
    }

    pub fn enable_gate_for_block(&mut self, block: PresenceBlock) {
        match block {
            PresenceBlock::Location => self.show_location = true,
            PresenceBlock::RegionOrShard => self.show_region_or_shard = true,
            PresenceBlock::DownedStatus => self.show_downed_status = true,
            PresenceBlock::OperatorMode => self.show_operator_mode = true,
            PresenceBlock::FlightAndQuantum => self.show_flight_details = true,
            PresenceBlock::ActiveContract => self.show_contract = true,
            PresenceBlock::CombatStatus => self.show_combat_status = true,
            PresenceBlock::ShipHealth => self.show_ship_health = true,
            PresenceBlock::CrimeStat => self.show_crime_stat = true,
            PresenceBlock::EnvironmentAndVitals => {
                self.show_vitals_warning = true;
                self.show_environment = true;
            }
            PresenceBlock::BalanceAuec => self.show_balance_auec = true,
            PresenceBlock::DebugPerf => self.show_debug_perf = true,
            PresenceBlock::ModeAndSystem | PresenceBlock::ShipAndRole => {}
        }
    }

    pub fn is_gate_enabled_for_block(&self, block: PresenceBlock) -> bool {
        match block {
            PresenceBlock::ModeAndSystem | PresenceBlock::ShipAndRole => true,
            PresenceBlock::Location => self.show_location,
            PresenceBlock::RegionOrShard => self.show_region_or_shard,
            PresenceBlock::DownedStatus => self.show_downed_status,
            PresenceBlock::OperatorMode => self.show_operator_mode,
            PresenceBlock::FlightAndQuantum => self.show_flight_details,
            PresenceBlock::ActiveContract => self.show_contract,
            PresenceBlock::CombatStatus => self.show_combat_status,
            PresenceBlock::ShipHealth => self.show_ship_health,
            PresenceBlock::CrimeStat => self.show_crime_stat,
            PresenceBlock::EnvironmentAndVitals => self.show_vitals_warning || self.show_environment,
            PresenceBlock::BalanceAuec => self.show_balance_auec,
            PresenceBlock::DebugPerf => self.show_debug_perf,
        }
    }

    pub fn load(path: &Path) -> Self {
        if let Ok(content) = fs::read_to_string(path) {
            let has_rp_key = toml::from_str::<toml::Value>(&content)
                .ok()
                .and_then(|v| v.as_table().map(|t| t.contains_key("rich_presence_enabled")))
                .unwrap_or(false);
            match toml::from_str::<Config>(&content) {
                Ok(mut cfg) => {
                    if !has_rp_key && cfg.setup_completed {
                        cfg.rich_presence_enabled = true;
                        cfg.rich_presence_opt_out_notice_pending = true;
                    }
                    return cfg;
                }
                Err(err) => {
                    eprintln!(
                        "Warnung: Konnte {} nicht parsen ({err}), nutze Defaults.",
                        path.display()
                    );
                }
            }
        }
        Self::default()
    }

    pub fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| {
                    format!("Ordner {} konnte nicht erstellt werden: {e}", parent.display())
                })?;
            }
        }
        let serialized = toml::to_string_pretty(self)
            .map_err(|e| format!("Konfiguration konnte nicht serialisiert werden: {e}"))?;
        fs::write(path, serialized)
            .map_err(|e| format!("Konnte {} nicht speichern: {e}", path.display()))
    }
}

pub const APPDATA_DIR_NAME: &str = "CitizenLink";
pub const LEGACY_APPDATA_DIR_NAME: &str = "StarCitizenPresence";

pub fn appdata_dir() -> Option<PathBuf> {
    env::var_os("APPDATA")
        .filter(|dir| !dir.is_empty())
        .map(|dir| PathBuf::from(dir).join(APPDATA_DIR_NAME))
}

pub fn cache_dir() -> PathBuf {
    appdata_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("cache")
}

pub fn presence_paused_flag_path() -> PathBuf {
    appdata_dir()
        .map(|dir| dir.join("presence_paused"))
        .unwrap_or_else(|| PathBuf::from("presence_paused"))
}

pub fn is_presence_paused() -> bool {
    presence_paused_flag_path().exists()
}

pub fn set_presence_paused(paused: bool) {
    let path = presence_paused_flag_path();
    if paused {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = fs::create_dir_all(parent);
            }
        }
        let _ = fs::write(path, b"1");
    } else if path.exists() {
        let _ = fs::remove_file(path);
    }
}

fn appdata_flag_path(name: &str) -> PathBuf {
    appdata_dir()
        .map(|dir| dir.join(name))
        .unwrap_or_else(|| PathBuf::from(name))
}

fn write_flag_file(name: &str) {
    let path = appdata_flag_path(name);
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = fs::create_dir_all(parent);
        }
    }
    let _ = fs::write(path, b"1");
}

fn take_flag_file(name: &str) -> bool {
    let path = appdata_flag_path(name);
    if path.exists() {
        let _ = fs::remove_file(path);
        true
    } else {
        false
    }
}

pub fn request_overlay_close() {
    write_flag_file("overlay_close.req");
}

pub fn take_overlay_close_request() -> bool {
    take_flag_file("overlay_close.req")
}

pub fn request_overlay_toggle() {
    write_flag_file("overlay_toggle.req");
}

pub fn take_overlay_toggle_request() -> bool {
    take_flag_file("overlay_toggle.req")
}

pub fn request_overlay_toggle_interactive() {
    write_flag_file("overlay_interactive.req");
}

pub fn take_overlay_toggle_interactive_request() -> bool {
    take_flag_file("overlay_interactive.req")
}

pub fn request_overlay_quick_lookup() {
    write_flag_file("overlay_quick_lookup.req");
}

pub fn take_overlay_quick_lookup_request() -> bool {
    take_flag_file("overlay_quick_lookup.req")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MainWindowTabRequest {
    pub tab: i32,
    pub toggle_if_foreground: bool,
}

pub fn request_main_window_tab(tab: i32) {
    request_main_window_tab_mode(tab, true);
}

pub fn request_main_window_focus_tab(tab: i32) {
    request_main_window_tab_mode(tab, false);
}

fn request_main_window_tab_mode(tab: i32, toggle_if_foreground: bool) {
    let path = appdata_flag_path("open_main_tab.req");
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = fs::create_dir_all(parent);
        }
    }
    let mode = if toggle_if_foreground { "toggle" } else { "focus" };
    let _ = fs::write(path, format!("{tab}:{mode}"));
}

pub fn take_main_window_tab_request() -> Option<MainWindowTabRequest> {
    let path = appdata_flag_path("open_main_tab.req");
    let raw = fs::read_to_string(&path).ok()?;
    let _ = fs::remove_file(&path);
    let trimmed = raw.trim();
    if let Some((tab_s, mode)) = trimmed.split_once(':') {
        let tab = tab_s.parse::<i32>().ok()?;
        Some(MainWindowTabRequest {
            tab,
            toggle_if_foreground: mode == "toggle",
        })
    } else {
        let tab = trimmed.parse::<i32>().ok()?;
        Some(MainWindowTabRequest {
            tab,
            toggle_if_foreground: true,
        })
    }
}

pub fn request_tray_open_main_window(tab: i32) {
    let path = appdata_flag_path("tray_open_main.req");
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = fs::create_dir_all(parent);
        }
    }
    let _ = fs::write(path, tab.to_string());
}

pub fn take_tray_open_main_window_request() -> Option<i32> {
    let path = appdata_flag_path("tray_open_main.req");
    let raw = fs::read_to_string(&path).ok()?;
    let _ = fs::remove_file(&path);
    raw.trim().parse::<i32>().ok()
}

pub fn request_settings_focus() {
    write_flag_file("focus_settings.req");
}

pub fn request_settings_focus_tab(tab: i32) {
    let path = appdata_flag_path("focus_settings.req");
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = fs::create_dir_all(parent);
        }
    }
    let _ = fs::write(path, format!("tab:{tab}"));
}

/// Returns `Some(None)` to focus current tab, or `Some(Some(tab))` to switch tab and focus.
pub fn take_settings_focus_request() -> Option<Option<i32>> {
    let path = appdata_flag_path("focus_settings.req");
    let raw = fs::read_to_string(&path).ok()?;
    let _ = fs::remove_file(&path);
    let trimmed = raw.trim();
    if let Some(tab_s) = trimmed.strip_prefix("tab:") {
        Some(tab_s.parse::<i32>().ok())
    } else {
        Some(None)
    }
}

pub fn request_onboarding_focus() {
    write_flag_file("focus_onboarding.req");
}

pub fn take_onboarding_focus_request() -> bool {
    take_flag_file("focus_onboarding.req")
}

pub fn request_downed_focus() {
    write_flag_file("focus_downed.req");
}

pub fn take_downed_focus_request() -> bool {
    take_flag_file("focus_downed.req")
}

pub fn set_hotkey_recording_active(active: bool) {
    if active {
        write_flag_file("hotkey_recording.flag");
    } else {
        let _ = take_flag_file("hotkey_recording.flag");
    }
}

pub fn is_hotkey_recording_active() -> bool {
    appdata_flag_path("hotkey_recording.flag").exists()
}

pub fn clear_main_window_close_request() {
    let _ = take_flag_file("close_main_window");
}

pub fn request_main_window_close() {
    write_flag_file("close_main_window");
}

pub fn take_main_window_close_request() -> bool {
    take_flag_file("close_main_window")
}

pub fn request_config_reload() {
    write_flag_file("reload_config");
}

pub fn take_config_reload_request() -> bool {
    take_flag_file("reload_config")
}

pub fn current_unix_ms() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

pub fn write_shutdown_all_signal() {
    let path = appdata_flag_path("shutdown_all");
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = fs::create_dir_all(parent);
        }
    }
    let _ = fs::write(path, current_unix_ms().to_string());
}

pub fn clear_shutdown_all_signal() {
    let _ = take_flag_file("shutdown_all");
}

pub fn is_shutdown_all_requested_since(process_started_ms: u128) -> bool {
    let path = appdata_flag_path("shutdown_all");
    let Ok(raw) = fs::read_to_string(path) else {
        return false;
    };
    let Ok(signal_ms) = raw.trim().parse::<u128>() else {
        return false;
    };
    signal_ms >= process_started_ms
}

pub fn request_app_restart() {
    write_flag_file("restart_app");
}

pub fn take_app_restart_request() -> bool {
    take_flag_file("restart_app")
}

pub fn is_app_restart_pending() -> bool {
    appdata_flag_path("restart_app").exists()
}

pub fn clear_app_restart_request() {
    let _ = take_flag_file("restart_app");
}

pub fn legacy_appdata_dir() -> Option<PathBuf> {
    env::var_os("APPDATA")
        .filter(|dir| !dir.is_empty())
        .map(|dir| PathBuf::from(dir).join(LEGACY_APPDATA_DIR_NAME))
}

/// Copies existing files from `%APPDATA%\StarCitizenPresence` into `%APPDATA%\CitizenLink`
/// without overwriting any newer CitizenLink files or deleting the legacy backup.
pub fn migrate_legacy_appdata() {
    let (Some(legacy), Some(current)) = (legacy_appdata_dir(), appdata_dir()) else {
        return;
    };
    migrate_legacy_appdata_between(&legacy, &current);
}

fn migrate_legacy_appdata_between(legacy_dir: &Path, current_dir: &Path) {
    if !legacy_dir.is_dir() {
        return;
    }
    const FILES_TO_MIGRATE: &[&str] = &[
        "config.toml",
        "telemetry.cred",
        "alert_secrets.cred",
        "active_alert.json",
    ];
    let mut dir_ready = current_dir.is_dir();
    for file_name in FILES_TO_MIGRATE {
        let src = legacy_dir.join(file_name);
        let dst = current_dir.join(file_name);
        if src.is_file() && !dst.exists() {
            if !dir_ready {
                if fs::create_dir_all(current_dir).is_err() {
                    return;
                }
                dir_ready = true;
            }
            let _ = fs::copy(&src, &dst);
        }
    }
}

fn appdata_config_path() -> Option<PathBuf> {
    appdata_dir().map(|dir| dir.join("config.toml"))
}

fn legacy_appdata_config_path() -> Option<PathBuf> {
    legacy_appdata_dir().map(|dir| dir.join("config.toml"))
}

fn exe_config_path() -> Option<PathBuf> {
    env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("config.toml")))
}

fn is_dir_writable(dir: &Path) -> bool {
    let probe = dir.join(".citizenlink_write_test");
    if fs::write(&probe, b"").is_ok() {
        let _ = fs::remove_file(&probe);
        true
    } else {
        false
    }
}

pub fn resolve_config_path() -> PathBuf {
    if let Some(beside_exe) = exe_config_path() {
        if beside_exe.exists() {
            return beside_exe;
        }
    }
    if let Some(appdata) = appdata_config_path() {
        if appdata.exists() {
            return appdata;
        }
    }
    if let Some(legacy_appdata) = legacy_appdata_config_path() {
        if legacy_appdata.exists() {
            return legacy_appdata;
        }
    }
    PathBuf::from("config.toml")
}

pub fn resolve_writable_config_path() -> PathBuf {
    if let Some(beside_exe) = exe_config_path() {
        if let Some(dir) = beside_exe.parent() {
            if is_dir_writable(dir) {
                return beside_exe;
            }
        }
    }
    if let Some(appdata) = appdata_config_path() {
        return appdata;
    }
    PathBuf::from("config.toml")
}

pub fn discover_sc_base_dirs() -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let suffixes = [
        r"Program Files\Roberts Space Industries\StarCitizen",
        r"Roberts Space Industries\StarCitizen",
        r"Program Files (x86)\Roberts Space Industries\StarCitizen",
        r"Games\Roberts Space Industries\StarCitizen",
        r"Games\StarCitizen",
        r"Spiele\Roberts Space Industries\StarCitizen",
        r"Spiele\StarCitizen",
        r"StarCitizen",
    ];

    for drive in b'C'..=b'Z' {
        let root = format!("{}:\\", drive as char);
        let root_path = Path::new(&root);
        if !root_path.exists() {
            continue;
        }
        for suffix in suffixes {
            let candidate = root_path.join(suffix);
            if has_any_sc_env(&candidate) {
                let s = candidate.to_string_lossy().to_string();
                if !found.iter().any(|existing| existing.eq_ignore_ascii_case(&s)) {
                    found.push(s);
                }
            }
        }
    }

    found
}

pub fn detect_sc_envs(base_dir: &Path) -> Vec<&'static str> {
    if !base_dir.is_dir() {
        return Vec::new();
    }
    ENV_DIRS
        .iter()
        .copied()
        .filter(|env| base_dir.join(env).is_dir())
        .collect()
}

pub fn has_any_sc_env(base_dir: &Path) -> bool {
    !detect_sc_envs(base_dir).is_empty()
}

pub fn sanitize_initial_sc_dirs_with(
    existing: &[String],
    setup_completed: bool,
    discovered: Vec<String>,
) -> Vec<String> {
    if setup_completed {
        return existing.to_vec();
    }

    let mut result: Vec<String> = Vec::new();
    for dir in discovered {
        if !result.iter().any(|e| e.eq_ignore_ascii_case(&dir)) {
            result.push(dir);
        }
    }
    for dir in existing {
        if Path::new(dir).is_dir() && !result.iter().any(|e| e.eq_ignore_ascii_case(dir)) {
            result.push(dir.clone());
        }
    }
    result
}

pub fn sanitize_initial_sc_dirs(existing: &[String], setup_completed: bool) -> Vec<String> {
    if setup_completed {
        return existing.to_vec();
    }
    sanitize_initial_sc_dirs_with(existing, false, discover_sc_base_dirs())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::LayoutPreset;

    #[test]
    fn config_roundtrip_preserves_fields() {
        let tmp = env::temp_dir().join("scp_config_roundtrip_test.toml");
        let mut cfg = Config {
            discord_app_id: "12345".to_string(),
            rich_presence_enabled: true,
            rich_presence_opt_out_notice_pending: false,
            sc_base_dirs: vec![r"E:\Games\StarCitizen".to_string()],
            preferred_env: "PTU".to_string(),
            poll_interval_ms: 1500,
            require_running_process: false,
            setup_completed: true,
            language: "fr".to_string(),
            use_telemetry: false,
            telemetry_host: "192.168.1.50".to_string(),
            telemetry_port: 3942,
            show_location: false,
            show_region_or_shard: false,
            show_eva_and_on_foot: false,
            unknown_vehicle_mode: UnknownVehicleMode::Hide,
            show_crew_role: false,
            show_operator_mode: false,
            show_flight_details: false,
            show_downed_status: false,
            show_contract: true,
            show_combat_status: true,
            show_ship_health: true,
            show_crime_stat: true,
            show_environment: true,
            show_vitals_warning: true,
            show_balance_auec: true,
            show_debug_perf: true,
            layout: PresenceLayout::from_preset(LayoutPreset::DetailedPilot),
            downed_alerts: DownedAlertConfig::default(),
            blueprints: BlueprintConfig::default(),
            widgets: WidgetsConfig::default(),
            sync: CitizenLinkSyncConfig::default(),
            overlay: OverlayConfig::default(),
            hotkeys: HotkeysConfig::default(),
            lookup: LookupConfig::default(),
        };
        cfg.layout.mark_custom();

        cfg.save(&tmp).expect("save should succeed");
        let loaded = Config::load(&tmp);
        let _ = fs::remove_file(&tmp);

        assert_eq!(loaded.discord_app_id, "12345");
        assert!(loaded.rich_presence_enabled);
        assert!(!loaded.rich_presence_opt_out_notice_pending);
        assert_eq!(loaded.sc_base_dirs, vec![r"E:\Games\StarCitizen"]);
        assert_eq!(loaded.preferred_env, "PTU");
        assert_eq!(loaded.telemetry_host, "192.168.1.50");
        assert_eq!(loaded.telemetry_port, 3942);
        assert!(!loaded.use_telemetry);
        assert!(loaded.show_contract);
        assert!(loaded.show_crime_stat);
        assert!(loaded.show_debug_perf);
        assert_eq!(loaded.layout.preset, LayoutPreset::Custom);
        assert_eq!(loaded.unknown_vehicle_mode, UnknownVehicleMode::Hide);
        assert_eq!(loaded.sync.alert_sound_preset, "medical");
        assert!((loaded.sync.alert_sound_volume - 0.75).abs() < 0.001);
        assert!(loaded.sync.alert_sound_on_downed);
        assert!(loaded.sync.alert_sound_on_injured);
        assert!(!loaded.overlay.detached_tiles);
        assert_eq!(loaded.overlay.tiles, OverlayTilesConfig::default());
    }

    #[test]
    fn loads_legacy_config_with_new_defaults() {
        let tmp = env::temp_dir().join("scp_config_legacy_test.toml");
        fs::write(
            &tmp,
            "discord_app_id = \"999\"\npreferred_env = \"LIVE\"\nsetup_completed = true\n",
        )
        .expect("write legacy config");

        let loaded = Config::load(&tmp);
        let _ = fs::remove_file(&tmp);

        assert_eq!(loaded.discord_app_id, "999");
        assert!(loaded.rich_presence_enabled);
        assert!(loaded.rich_presence_opt_out_notice_pending);
        assert_eq!(loaded.preferred_env, "LIVE");
        assert_eq!(loaded.language, "auto");
        assert!(loaded.use_telemetry);
        assert_eq!(loaded.telemetry_host, DEFAULT_TELEMETRY_HOST);
        assert_eq!(loaded.telemetry_port, DEFAULT_TELEMETRY_PORT);
        assert!(loaded.show_location);
        assert!(loaded.show_operator_mode);
        assert!(!loaded.show_contract);
        assert!(!loaded.show_crime_stat);
        assert_eq!(loaded.layout.preset, LayoutPreset::Standard);
        assert_eq!(loaded.unknown_vehicle_mode, UnknownVehicleMode::Fallback);
    }

    #[test]
    fn migrates_legacy_appdata_without_overwriting_existing_files() {
        let base = env::temp_dir().join("citizenlink_migration_test");
        let legacy = base.join("StarCitizenPresence");
        let current = base.join("CitizenLink");
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&legacy).unwrap();
        fs::create_dir_all(&current).unwrap();

        fs::write(legacy.join("config.toml"), "preferred_env = \"PTU\"\n").unwrap();
        fs::write(legacy.join("telemetry.cred"), b"legacy-cred").unwrap();
        fs::write(current.join("config.toml"), "preferred_env = \"LIVE\"\n").unwrap();

        migrate_legacy_appdata_between(&legacy, &current);

        assert_eq!(
            fs::read_to_string(current.join("config.toml")).unwrap(),
            "preferred_env = \"LIVE\"\n"
        );
        assert_eq!(
            fs::read(current.join("telemetry.cred")).unwrap(),
            b"legacy-cred"
        );
        assert!(legacy.join("telemetry.cred").exists());

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn widgets_config_toggle_and_reorder_roundtrip() {
        let mut wcfg = WidgetsConfig::default();
        assert_eq!(wcfg.enabled.len(), 8);
        assert!(wcfg.is_enabled(WidgetId::Vitals));
        assert!(wcfg.show_session_auec_delta);

        wcfg.set_enabled(WidgetId::Environment, false);
        assert!(!wcfg.is_enabled(WidgetId::Environment));
        assert_eq!(wcfg.enabled.len(), 7);

        wcfg.move_up(WidgetId::Ship);
        assert_eq!(wcfg.enabled[0], WidgetId::Ship);
        assert_eq!(wcfg.enabled[1], WidgetId::Vitals);

        wcfg.move_down(WidgetId::Ship);
        assert_eq!(wcfg.enabled[0], WidgetId::Vitals);
        assert_eq!(wcfg.enabled[1], WidgetId::Ship);
    }

    #[test]
    fn default_lookup_config_is_opt_in_for_clipboard() {
        let cfg = LookupConfig::default();
        assert!(!cfg.clipboard_auto_check);
        assert!(cfg.log_trigger_enabled);
        assert!(cfg.kos_sound_alert);
        assert!(cfg.overlay_show_kos_banner);
        assert_eq!(cfg.hotkey_quick_lookup, "Ctrl+Alt+L");
    }

    #[test]
    fn default_sc_base_dirs_is_empty() {
        assert!(Config::default().sc_base_dirs.is_empty());
    }

    #[test]
    fn detect_sc_envs_reports_present_channels() {
        let base = env::temp_dir().join(format!("citizenlink_detect_envs_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(base.join("LIVE")).unwrap();
        fs::create_dir_all(base.join("PTU")).unwrap();

        let envs = detect_sc_envs(&base);
        assert_eq!(envs, vec!["LIVE", "PTU"]);
        assert!(has_any_sc_env(&base));

        let missing = base.join("does_not_exist");
        assert!(detect_sc_envs(&missing).is_empty());
        assert!(!has_any_sc_env(&missing));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn sanitize_initial_sc_dirs_drops_missing_defaults_on_first_run() {
        let existing_temp = env::temp_dir().join(format!("citizenlink_existing_sc_{}", std::process::id()));
        let _ = fs::remove_dir_all(&existing_temp);
        fs::create_dir_all(&existing_temp).unwrap();

        let legacy_missing = r"D:\NonExistent\Roberts Space Industries\StarCitizen".to_string();
        let existing_str = existing_temp.to_string_lossy().to_string();
        let discovered_str = r"E:\Games\StarCitizen".to_string();

        // First run (setup_completed == false): drop missing defaults, keep discovered + real existing dirs
        let first_run = sanitize_initial_sc_dirs_with(
            &[legacy_missing.clone(), existing_str.clone()],
            false,
            vec![discovered_str.clone()],
        );
        assert_eq!(first_run, vec![discovered_str.clone(), existing_str.clone()]);

        // First run with nothing discovered and only missing legacy defaults -> empty list
        let first_run_empty = sanitize_initial_sc_dirs_with(&[legacy_missing.clone()], false, vec![]);
        assert!(first_run_empty.is_empty());

        // Subsequent run (setup_completed == true): preserve existing config unchanged
        let rerun = sanitize_initial_sc_dirs_with(
            &[legacy_missing.clone()],
            true,
            vec![discovered_str],
        );
        assert_eq!(rerun, vec![legacy_missing]);

        let _ = fs::remove_dir_all(&existing_temp);
    }

    #[test]
    fn fresh_config_defaults_rich_presence_disabled() {
        let def = Config::default();
        assert!(!def.rich_presence_enabled);
        assert!(!def.rich_presence_opt_out_notice_pending);

        let tmp_fresh = env::temp_dir().join("scp_config_fresh_rp_test.toml");
        fs::write(&tmp_fresh, "setup_completed = false\n").expect("write fresh config");
        let fresh = Config::load(&tmp_fresh);
        let _ = fs::remove_file(&tmp_fresh);
        assert!(!fresh.rich_presence_enabled);
        assert!(!fresh.rich_presence_opt_out_notice_pending);

        let tmp_explicit = env::temp_dir().join("scp_config_explicit_rp_off_test.toml");
        fs::write(
            &tmp_explicit,
            "setup_completed = true\nrich_presence_enabled = false\n",
        )
        .expect("write explicit off config");
        let explicit = Config::load(&tmp_explicit);
        let _ = fs::remove_file(&tmp_explicit);
        assert!(!explicit.rich_presence_enabled);
        assert!(!explicit.rich_presence_opt_out_notice_pending);
    }

    #[test]
    fn is_remote_telemetry_detects_non_loopback_hosts() {
        let mut cfg = Config::default();
        assert!(!cfg.is_remote_telemetry());

        cfg.telemetry_host = "localhost".to_string();
        assert!(!cfg.is_remote_telemetry());

        cfg.telemetry_host = "::1".to_string();
        assert!(!cfg.is_remote_telemetry());

        cfg.telemetry_host = "192.168.1.50".to_string();
        assert!(cfg.is_remote_telemetry());

        cfg.telemetry_host = "gaming-pc.local".to_string();
        assert!(cfg.is_remote_telemetry());

        cfg.use_telemetry = false;
        assert!(!cfg.is_remote_telemetry());
    }
}
