use crate::alerts::DownedAlertConfig;
use crate::layout::{PresenceBlock, PresenceLayout};
use crate::telemetry::DEFAULT_TELEMETRY_PORT;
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

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct Config {
    #[serde(default = "default_discord_app_id")]
    pub discord_app_id: String,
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
}

fn default_discord_app_id() -> String {
    "1573256731809554483".to_string()
}

fn default_sc_base_dirs() -> Vec<String> {
    vec![
        r"D:\Roberts Space Industries\StarCitizen".to_string(),
        r"C:\Program Files\Roberts Space Industries\StarCitizen".to_string(),
    ]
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

fn default_telemetry_port() -> u16 {
    DEFAULT_TELEMETRY_PORT
}

impl Default for Config {
    fn default() -> Self {
        Self {
            discord_app_id: default_discord_app_id(),
            sc_base_dirs: default_sc_base_dirs(),
            preferred_env: String::new(),
            poll_interval_ms: default_poll_interval(),
            require_running_process: default_require_running_process(),
            setup_completed: false,
            language: default_language(),
            use_telemetry: true,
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
        }
    }
}

impl Config {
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
            match toml::from_str::<Config>(&content) {
                Ok(cfg) => return cfg,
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

fn appdata_config_path() -> Option<PathBuf> {
    env::var_os("APPDATA")
        .map(|dir| PathBuf::from(dir).join("StarCitizenPresence").join("config.toml"))
}

fn exe_config_path() -> Option<PathBuf> {
    env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join("config.toml")))
}

fn is_dir_writable(dir: &Path) -> bool {
    let probe = dir.join(".scp_write_test");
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
    let mut found = Vec::new();
    let suffixes = [
        r"Roberts Space Industries\StarCitizen",
        r"Program Files\Roberts Space Industries\StarCitizen",
        r"Program Files (x86)\Roberts Space Industries\StarCitizen",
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
                if !found.contains(&s) {
                    found.push(s);
                }
            }
        }
    }

    found
}

pub fn has_any_sc_env(base_dir: &Path) -> bool {
    if !base_dir.is_dir() {
        return false;
    }
    ENV_DIRS.iter().any(|env| base_dir.join(env).is_dir())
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
            sc_base_dirs: vec![r"E:\Games\StarCitizen".to_string()],
            preferred_env: "PTU".to_string(),
            poll_interval_ms: 1500,
            require_running_process: false,
            setup_completed: true,
            language: "fr".to_string(),
            use_telemetry: false,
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
        };
        cfg.layout.mark_custom();

        cfg.save(&tmp).expect("save should succeed");
        let loaded = Config::load(&tmp);
        let _ = fs::remove_file(&tmp);

        assert_eq!(loaded.discord_app_id, "12345");
        assert_eq!(loaded.sc_base_dirs, vec![r"E:\Games\StarCitizen"]);
        assert_eq!(loaded.preferred_env, "PTU");
        assert_eq!(loaded.telemetry_port, 3942);
        assert!(!loaded.use_telemetry);
        assert!(loaded.show_contract);
        assert!(loaded.show_crime_stat);
        assert!(loaded.show_debug_perf);
        assert_eq!(loaded.layout.preset, LayoutPreset::Custom);
        assert_eq!(loaded.unknown_vehicle_mode, UnknownVehicleMode::Hide);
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
        assert_eq!(loaded.preferred_env, "LIVE");
        assert_eq!(loaded.language, "auto");
        assert!(loaded.use_telemetry);
        assert_eq!(loaded.telemetry_port, DEFAULT_TELEMETRY_PORT);
        assert!(loaded.show_location);
        assert!(loaded.show_operator_mode);
        assert!(!loaded.show_contract);
        assert!(!loaded.show_crime_stat);
        assert_eq!(loaded.layout.preset, LayoutPreset::Standard);
        assert_eq!(loaded.unknown_vehicle_mode, UnknownVehicleMode::Fallback);
    }
}
