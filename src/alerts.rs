use crate::i18n::Language;
use crate::state::{prettify_vehicle_class, GameMode, PresenceState};
use crate::telemetry::{ActorVitalState, LocomotionState, TelemetrySnapshot, VehicleTelemetry};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

static ID_COUNTER: AtomicU64 = AtomicU64::new(1);

pub fn generate_id(prefix: &str) -> String {
    let millis = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let seq = ID_COUNTER.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}_{millis:x}_{seq}")
}

// --- Konfiguration & Endpunkt-Typen ---

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum EndpointKind {
    #[default]
    DiscordWebhook,
    CustomHttp,
    WebPortal,
}

impl EndpointKind {
    pub fn as_index(self) -> i32 {
        match self {
            Self::DiscordWebhook => 0,
            Self::CustomHttp => 1,
            Self::WebPortal => 2,
        }
    }

    pub fn from_index(idx: i32) -> Self {
        match idx {
            1 => Self::CustomHttp,
            2 => Self::WebPortal,
            _ => Self::DiscordWebhook,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct AlertEndpoint {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub kind: EndpointKind,
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub selected_by_default: bool,
    /// Optionaler Mention-Text für Discord (z. B. `<@&ROLE_ID>`).
    #[serde(default)]
    pub mention: String,
    /// Öffentliche Portal-URL für `EndpointKind::WebPortal` (z. B. `https://portal.medrunner.space`).
    #[serde(default)]
    pub portal_url: String,
}

impl AlertEndpoint {
    pub fn new_discord(name: impl Into<String>) -> Self {
        Self {
            id: generate_id("ep"),
            name: name.into(),
            kind: EndpointKind::DiscordWebhook,
            enabled: true,
            selected_by_default: true,
            mention: String::new(),
            portal_url: String::new(),
        }
    }

    pub fn new_web_portal(name: impl Into<String>, portal_url: impl Into<String>) -> Self {
        Self {
            id: generate_id("ep"),
            name: name.into(),
            kind: EndpointKind::WebPortal,
            enabled: true,
            selected_by_default: false,
            mention: String::new(),
            portal_url: portal_url.into(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize, Serialize)]
pub struct EndpointSecret {
    #[serde(default)]
    pub webhook_url: String,
    #[serde(default)]
    pub auth_header: String,
}

impl EndpointSecret {
    pub fn is_empty(&self) -> bool {
        self.webhook_url.trim().is_empty() && self.auth_header.trim().is_empty()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct DownedAlertConfig {
    #[serde(default)]
    pub enabled: bool,
    #[serde(default = "default_true")]
    pub only_in_pu: bool,
    #[serde(default = "default_cooldown")]
    pub cooldown_seconds: u64,
    #[serde(default = "default_auto_close")]
    pub auto_close_seconds: u64,
    #[serde(default = "default_true")]
    pub steal_focus: bool,
    #[serde(default = "default_true")]
    pub resolve_on_dead: bool,
    #[serde(default = "default_true")]
    pub include_shard: bool,
    #[serde(default = "default_true")]
    pub include_crimestat: bool,
    #[serde(default = "default_true")]
    pub include_environment: bool,
    #[serde(default = "default_true")]
    pub include_contract: bool,
    #[serde(default)]
    pub endpoints: Vec<AlertEndpoint>,
}

fn default_true() -> bool {
    true
}

fn default_cooldown() -> u64 {
    60
}

fn default_auto_close() -> u64 {
    60
}

impl Default for DownedAlertConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            only_in_pu: true,
            cooldown_seconds: default_cooldown(),
            auto_close_seconds: default_auto_close(),
            steal_focus: true,
            resolve_on_dead: true,
            include_shard: true,
            include_crimestat: true,
            include_environment: true,
            include_contract: true,
            endpoints: Vec::new(),
        }
    }
}

// --- Notruf-Kontext & API-Payload ---

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DownedContractInfo {
    pub title: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub giver_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub current_objective: Option<String>,
    pub objectives_completed: u32,
    pub objectives_total: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DownedEnvironmentInfo {
    pub breathable_atmosphere: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub external_temperature_c: Option<f32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ambient_radiation: Option<f32>,
    pub low_oxygen: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ThreatTag {
    Safe,
    NpcHostiles,
    PvpHostiles,
    NoOxygen,
}

impl ThreatTag {
    pub fn label(self, lang: Language) -> &'static str {
        match (self, lang) {
            (Self::Safe, Language::De) => "Sicher",
            (Self::Safe, Language::Fr) => "Sûr",
            (Self::Safe, Language::En) => "Safe",
            (Self::NpcHostiles, Language::De) => "NPC-Feinde",
            (Self::NpcHostiles, Language::Fr) => "Ennemis PNJ",
            (Self::NpcHostiles, Language::En) => "NPC Hostiles",
            (Self::PvpHostiles, Language::De) => "PvP-Gefahr",
            (Self::PvpHostiles, Language::Fr) => "Menace PvP",
            (Self::PvpHostiles, Language::En) => "PvP Threat",
            (Self::NoOxygen, Language::De) => "Kein O2",
            (Self::NoOxygen, Language::Fr) => "Pas d'O2",
            (Self::NoOxygen, Language::En) => "No O2",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AlertResolution {
    Dead,
    Revived,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DownedContext {
    pub alert_id: String,
    pub timestamp_utc: String,
    pub is_test: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub player_name: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shard: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
    pub location_hierarchy: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub location_display: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub jurisdiction: Option<String>,
    pub armistice_zone: bool,
    pub locomotion: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub vehicle: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub crime_stat: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub environment: Option<DownedEnvironmentInfo>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub contract: Option<DownedContractInfo>,
}

impl DownedContext {
    pub fn from_state(
        presence: &PresenceState,
        tel: &TelemetrySnapshot,
        cfg: &DownedAlertConfig,
    ) -> Self {
        let player_name = tel
            .player_name
            .clone()
            .or_else(|| presence.player_name.clone());

        let (log_system, log_region, log_shard, log_loc, log_jur, log_armistice, log_ship) =
            match &presence.mode {
                GameMode::PersistentUniverse {
                    system,
                    shard,
                    region,
                    location,
                    jurisdiction,
                    armistice,
                    ship,
                    ..
                } => (
                    system.clone(),
                    region.clone().or_else(|| presence.pending_pu_region.clone()),
                    shard.clone().or_else(|| presence.pending_pu_shard.clone()),
                    location.clone(),
                    jurisdiction.clone(),
                    *armistice,
                    ship.clone(),
                ),
                _ => (
                    None,
                    presence.pending_pu_region.clone(),
                    presence.pending_pu_shard.clone(),
                    None,
                    None,
                    false,
                    None,
                ),
            };

        let location_hierarchy = tel
            .location
            .as_ref()
            .map(|l| l.hierarchy.clone())
            .unwrap_or_default();

        let system = tel
            .location
            .as_ref()
            .and_then(|l| l.system().map(ToString::to_string))
            .or(log_system);

        let location_display = tel
            .location
            .as_ref()
            .filter(|l| !l.hierarchy.is_empty())
            .map(|l| l.full_path())
            .or(log_loc)
            .or_else(|| system.clone());

        let jurisdiction = tel
            .location
            .as_ref()
            .and_then(|l| l.jurisdiction.clone())
            .or(log_jur);

        let armistice_zone = tel
            .location
            .as_ref()
            .map(|l| l.armistice_zone)
            .unwrap_or(log_armistice);

        let shard = if cfg.include_shard {
            tel.debug
                .as_ref()
                .and_then(|d| d.shard_name.clone().or_else(|| d.shard_id.clone()))
                .or(log_shard)
        } else {
            None
        };

        let region = if cfg.include_shard { log_region } else { None };

        let locomotion = match tel.locomotion {
            LocomotionState::OnFoot => "on_foot",
            LocomotionState::Eva => "eva",
            LocomotionState::Seated => "seated",
            LocomotionState::Unknown => "unknown",
        }
        .to_string();

        let vehicle = tel
            .vehicle
            .as_ref()
            .and_then(format_telemetry_vehicle_name)
            .or_else(|| {
                tel.last_vehicle
                    .as_ref()
                    .and_then(format_telemetry_vehicle_name)
            })
            .or(log_ship);

        let crime_stat = if cfg.include_crimestat {
            Some(tel.crime_stat)
        } else {
            None
        };

        let environment = if cfg.include_environment {
            Some(DownedEnvironmentInfo {
                breathable_atmosphere: tel.breathable_atmosphere,
                external_temperature_c: tel.external_temperature,
                ambient_radiation: tel.ambient_radiation,
                low_oxygen: tel.low_oxygen,
            })
        } else {
            None
        };

        let contract = if cfg.include_contract {
            tel.contract.as_ref().map(|c| DownedContractInfo {
                title: c.title.clone(),
                giver_name: c.giver_name.clone(),
                current_objective: c.current_objective.clone(),
                objectives_completed: c.objectives_completed,
                objectives_total: c.objectives_total,
            })
        } else {
            None
        };

        Self {
            alert_id: generate_id("sos"),
            timestamp_utc: chrono::Utc::now().to_rfc3339(),
            is_test: false,
            player_name,
            env: presence.env.clone(),
            region,
            shard,
            system,
            location_hierarchy,
            location_display,
            jurisdiction,
            armistice_zone,
            locomotion,
            vehicle,
            crime_stat,
            environment,
            contract,
        }
    }

    pub fn sample_test_context() -> Self {
        Self {
            alert_id: generate_id("sos_test"),
            timestamp_utc: chrono::Utc::now().to_rfc3339(),
            is_test: true,
            player_name: Some("CmdrNova".to_string()),
            env: Some("LIVE".to_string()),
            region: Some("EU".to_string()),
            shard: Some("pub_euw1b_042".to_string()),
            system: Some("Stanton".to_string()),
            location_hierarchy: vec![
                "Stanton".to_string(),
                "Crusader".to_string(),
                "Yela".to_string(),
                "Jumptown".to_string(),
            ],
            location_display: Some("Stanton • Crusader • Yela • Jumptown".to_string()),
            jurisdiction: Some("Crusader".to_string()),
            armistice_zone: false,
            locomotion: "on_foot".to_string(),
            vehicle: Some("Anvil Carrack".to_string()),
            crime_stat: Some(2),
            environment: Some(DownedEnvironmentInfo {
                breathable_atmosphere: false,
                external_temperature_c: Some(-62.0),
                ambient_radiation: Some(0.1),
                low_oxygen: true,
            }),
            contract: Some(DownedContractInfo {
                title: "Clear Criminal Nest".to_string(),
                giver_name: Some("Crusader Security".to_string()),
                current_objective: Some("Neutralize remaining hostiles (4/10)".to_string()),
                objectives_completed: 4,
                objectives_total: 10,
            }),
        }
    }
}

// --- Flankenerkennung & Cooldown (DownedTrigger) ---

#[derive(Debug, Clone, PartialEq)]
pub enum DownedTriggerEvent {
    BecameIncapacitated(DownedContext),
    Resolved(AlertResolution),
}

pub struct DownedTrigger {
    last_vital_state: ActorVitalState,
    last_triggered_at: Option<Instant>,
    currently_tracking_downed: bool,
}

impl Default for DownedTrigger {
    fn default() -> Self {
        Self {
            last_vital_state: ActorVitalState::Alive,
            last_triggered_at: None,
            currently_tracking_downed: false,
        }
    }
}

impl DownedTrigger {
    pub fn reset(&mut self) {
        self.last_vital_state = ActorVitalState::Alive;
        self.currently_tracking_downed = false;
    }

    pub fn update(
        &mut self,
        presence: &PresenceState,
        tel: &TelemetrySnapshot,
        cfg: &DownedAlertConfig,
    ) -> Option<DownedTriggerEvent> {
        let prev = self.last_vital_state;
        let curr = tel.vital_state;
        self.last_vital_state = curr;

        if !cfg.enabled {
            self.currently_tracking_downed = false;
            return None;
        }

        // Übergang Incapacitated -> Dead oder Alive (auch wenn Cooldown aktiv war)
        if prev == ActorVitalState::Incapacitated && curr != ActorVitalState::Incapacitated {
            let was_tracking = self.currently_tracking_downed;
            self.currently_tracking_downed = false;
            if was_tracking {
                let resolution = match curr {
                    ActorVitalState::Dead => AlertResolution::Dead,
                    _ => AlertResolution::Revived,
                };
                return Some(DownedTriggerEvent::Resolved(resolution));
            }
            return None;
        }

        // Übergang Alive -> Incapacitated
        if prev != ActorVitalState::Incapacitated && curr == ActorVitalState::Incapacitated {
            if cfg.only_in_pu && is_arena_commander(presence, tel) {
                return None;
            }
            if let Some(last) = self.last_triggered_at {
                if last.elapsed() < Duration::from_secs(cfg.cooldown_seconds) {
                    return None;
                }
            }
            self.last_triggered_at = Some(Instant::now());
            self.currently_tracking_downed = true;
            let ctx = DownedContext::from_state(presence, tel, cfg);
            return Some(DownedTriggerEvent::BecameIncapacitated(ctx));
        }

        None
    }
}

fn format_telemetry_vehicle_name(v: &VehicleTelemetry) -> Option<String> {
    let disp = v.display_name.trim();
    if !disp.is_empty() && !disp.contains('_') {
        Some(disp.to_string())
    } else if !v.class_name.trim().is_empty() {
        Some(prettify_vehicle_class(v.class_name.trim()))
    } else if !disp.is_empty() {
        Some(disp.to_string())
    } else {
        None
    }
}

fn is_arena_commander(presence: &PresenceState, tel: &TelemetrySnapshot) -> bool {
    if matches!(presence.mode, GameMode::ArenaCommander { .. }) {
        return true;
    }
    tel.game_mode
        .as_deref()
        .is_some_and(|m| m.starts_with("EA_"))
}

// --- Persistenz für aktive Notrufe & IPC-Kontextdateien ---

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DispatchedTarget {
    pub endpoint_id: String,
    pub kind: EndpointKind,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub discord_message_id: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ActiveAlertRecord {
    pub alert_id: String,
    pub player_name: Option<String>,
    pub location_display: Option<String>,
    pub targets: Vec<DispatchedTarget>,
}

fn appdata_dir() -> PathBuf {
    crate::config::appdata_dir().unwrap_or_else(|| env::temp_dir().join("CitizenLink"))
}

pub fn active_alert_path() -> PathBuf {
    appdata_dir().join("active_alert.json")
}

pub fn alert_dismiss_signal_path() -> PathBuf {
    appdata_dir().join("alert_dismiss.signal")
}

pub fn write_context_temp_file(ctx: &DownedContext) -> Result<PathBuf, String> {
    let dir = appdata_dir();
    fs::create_dir_all(&dir).map_err(|e| format!("Konnte Datenordner nicht erstellen: {e}"))?;
    let path = dir.join(format!("downed_ctx_{}.json", ctx.alert_id));
    let json = serde_json::to_string_pretty(ctx)
        .map_err(|e| format!("Kontext konnte nicht serialisiert werden: {e}"))?;
    fs::write(&path, json).map_err(|e| format!("Kontext-Datei konnte nicht geschrieben werden: {e}"))?;
    Ok(path)
}

pub fn read_context_file(path: &PathBuf) -> Result<DownedContext, String> {
    let content =
        fs::read_to_string(path).map_err(|e| format!("Kontext-Datei nicht lesbar: {e}"))?;
    serde_json::from_str(&content).map_err(|e| format!("Kontext-JSON ungültig: {e}"))
}

pub fn save_active_alert(record: &ActiveAlertRecord) {
    let path = active_alert_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    if let Ok(json) = serde_json::to_string_pretty(record) {
        let _ = fs::write(path, json);
    }
}

pub fn take_active_alert() -> Option<ActiveAlertRecord> {
    let path = active_alert_path();
    let content = fs::read_to_string(&path).ok()?;
    let _ = fs::remove_file(&path);
    serde_json::from_str(&content).ok()
}

pub fn clear_dismiss_signal() {
    let _ = fs::remove_file(alert_dismiss_signal_path());
}

pub fn write_dismiss_signal(resolution: AlertResolution) {
    let path = alert_dismiss_signal_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let text = match resolution {
        AlertResolution::Dead => "dead",
        AlertResolution::Revived => "revived",
    };
    let _ = fs::write(path, text);
}

pub fn check_dismiss_signal() -> Option<AlertResolution> {
    let path = alert_dismiss_signal_path();
    let content = fs::read_to_string(&path).ok()?;
    match content.trim() {
        "dead" => Some(AlertResolution::Dead),
        "revived" => Some(AlertResolution::Revived),
        _ => None,
    }
}

// --- API-Payloads & Versand ---

#[derive(Debug, Clone, Serialize)]
pub struct CustomAlertPayload<'a> {
    pub schema_version: u32,
    pub event: &'static str,
    pub alert_id: &'a str,
    pub timestamp_utc: &'a str,
    pub is_test: bool,
    pub player_name: Option<&'a str>,
    pub env: Option<&'a str>,
    pub region: Option<&'a str>,
    pub shard: Option<&'a str>,
    pub system: Option<&'a str>,
    pub location_hierarchy: &'a [String],
    pub location_display: Option<&'a str>,
    pub jurisdiction: Option<&'a str>,
    pub armistice_zone: bool,
    pub locomotion: &'a str,
    pub vehicle: Option<&'a str>,
    pub crime_stat: Option<u32>,
    pub environment: Option<&'a DownedEnvironmentInfo>,
    pub contract: Option<&'a DownedContractInfo>,
    pub threat_tags: &'a [ThreatTag],
    pub note: Option<&'a str>,
}

#[derive(Debug, Clone, Serialize)]
pub struct CustomResolvedPayload<'a> {
    pub schema_version: u32,
    pub event: &'static str,
    pub alert_id: &'a str,
    pub timestamp_utc: String,
    pub resolution: AlertResolution,
    pub action: &'static str,
    pub player_name: Option<&'a str>,
    pub location_display: Option<&'a str>,
}

pub fn build_custom_alert_payload<'a>(
    ctx: &'a DownedContext,
    tags: &'a [ThreatTag],
    note: &'a str,
) -> CustomAlertPayload<'a> {
    let trimmed_note = note.trim();
    CustomAlertPayload {
        schema_version: 1,
        event: "downed_alert",
        alert_id: &ctx.alert_id,
        timestamp_utc: &ctx.timestamp_utc,
        is_test: ctx.is_test,
        player_name: ctx.player_name.as_deref(),
        env: ctx.env.as_deref(),
        region: ctx.region.as_deref(),
        shard: ctx.shard.as_deref(),
        system: ctx.system.as_deref(),
        location_hierarchy: &ctx.location_hierarchy,
        location_display: ctx.location_display.as_deref(),
        jurisdiction: ctx.jurisdiction.as_deref(),
        armistice_zone: ctx.armistice_zone,
        locomotion: &ctx.locomotion,
        vehicle: ctx.vehicle.as_deref(),
        crime_stat: ctx.crime_stat,
        environment: ctx.environment.as_ref(),
        contract: ctx.contract.as_ref(),
        threat_tags: tags,
        note: if trimmed_note.is_empty() {
            None
        } else {
            Some(trimmed_note)
        },
    }
}

pub fn build_discord_embed_payload(
    ctx: &DownedContext,
    tags: &[ThreatTag],
    note: &str,
    mention: &str,
    lang: Language,
) -> serde_json::Value {
    let test_prefix = if ctx.is_test { "[TEST] " } else { "" };
    let title = match lang {
        Language::De => format!("{test_prefix}🚨 Medizinischer Notruf (Bewusstlos)"),
        Language::Fr => format!("{test_prefix}🚨 Appel de détresse médical (Inconscient)"),
        Language::En => format!("{test_prefix}🚨 Medical Distress Beacon (Incapacitated)"),
    };

    let mut fields = Vec::new();

    if let Some(player) = &ctx.player_name {
        let lbl = match lang {
            Language::De => "Pilot",
            Language::Fr => "Pilote",
            Language::En => "Pilot",
        };
        fields.push(serde_json::json!({ "name": lbl, "value": player, "inline": true }));
    }

    if let Some(loc) = &ctx.location_display {
        let lbl = match lang {
            Language::De => "Position",
            Language::Fr => "Position",
            Language::En => "Location",
        };
        fields.push(serde_json::json!({ "name": lbl, "value": loc, "inline": false }));
    }

    let server_val = match (&ctx.env, &ctx.region, &ctx.shard) {
        (Some(e), Some(r), Some(s)) => Some(format!("{e} • {r} ({s})")),
        (Some(e), Some(r), None) => Some(format!("{e} • {r}")),
        (None, Some(r), Some(s)) => Some(format!("{r} ({s})")),
        (Some(e), None, Some(s)) => Some(format!("{e} ({s})")),
        (_, Some(r), None) => Some(r.clone()),
        (_, None, Some(s)) => Some(s.clone()),
        (Some(e), None, None) => Some(e.clone()),
        _ => None,
    };
    if let Some(sv) = server_val {
        let lbl = match lang {
            Language::De => "Server / Shard",
            Language::Fr => "Serveur / Shard",
            Language::En => "Server / Shard",
        };
        fields.push(serde_json::json!({ "name": lbl, "value": sv, "inline": true }));
    }

    if let Some(cs) = ctx.crime_stat {
        fields.push(serde_json::json!({
            "name": "CrimeStat",
            "value": if cs == 0 { "CS 0".to_string() } else { format!("⚠️ CS {cs}") },
            "inline": true,
        }));
    }

    if let Some(v) = &ctx.vehicle {
        let is_out_of_vehicle = matches!(ctx.locomotion.as_str(), "on_foot" | "eva");
        let lbl = match (is_out_of_vehicle, lang) {
            (true, Language::De) => "Letztes Schiff / Fahrzeug",
            (true, Language::Fr) => "Dernier vaisseau / véhicule",
            (true, Language::En) => "Last Ship / Vehicle",
            (false, Language::De) => "Schiff / Fahrzeug",
            (false, Language::Fr) => "Vaisseau / Véhicule",
            (false, Language::En) => "Ship / Vehicle",
        };
        fields.push(serde_json::json!({ "name": lbl, "value": v, "inline": true }));
    }

    if let Some(c) = &ctx.contract {
        let lbl = match lang {
            Language::De => "Aktive Mission",
            Language::Fr => "Mission active",
            Language::En => "Active Contract",
        };
        let mut val = c.title.clone();
        match crate::telemetry::evaluate_contract_progress(
            c.current_objective.as_deref(),
            c.objectives_completed,
            c.objectives_total,
        ) {
            crate::telemetry::ContractProgressDisplay::Exact { done, total } => {
                val.push_str(&format!(" ({done}/{total})"));
            }
            crate::telemetry::ContractProgressDisplay::Completed => {
                val.push_str(" (✓)");
            }
            crate::telemetry::ContractProgressDisplay::Sequential { .. }
            | crate::telemetry::ContractProgressDisplay::None => {}
        }
        if let Some(obj) = &c.current_objective {
            val.push_str(&format!("\n{obj}"));
        }
        fields.push(serde_json::json!({ "name": lbl, "value": val, "inline": false }));
    }

    if let Some(env) = &ctx.environment {
        let mut env_parts = Vec::new();
        if !env.breathable_atmosphere {
            env_parts.push(match lang {
                Language::De => "Keine atembare Atmosphäre",
                Language::Fr => "Atmosphère non respirable",
                Language::En => "Unbreathable atmosphere",
            }
            .to_string());
        }
        if env.low_oxygen {
            env_parts.push(match lang {
                Language::De => "Wenig O2",
                Language::Fr => "O2 faible",
                Language::En => "Low O2",
            }
            .to_string());
        }
        if let Some(temp) = env.external_temperature_c {
            env_parts.push(format!("{temp:.0} °C"));
        }
        if let Some(rad) = env.ambient_radiation {
            if rad >= 1.0 {
                env_parts.push(format!("☢️ {rad:.1}"));
            }
        }
        if !env_parts.is_empty() {
            let lbl = match lang {
                Language::De => "Umgebung",
                Language::Fr => "Environnement",
                Language::En => "Environment",
            };
            fields.push(serde_json::json!({
                "name": lbl,
                "value": env_parts.join(" • "),
                "inline": false,
            }));
        }
    }

    if !tags.is_empty() {
        let lbl = match lang {
            Language::De => "Lage / Gefahr",
            Language::Fr => "Situation / Menace",
            Language::En => "Situation / Threat",
        };
        let joined: Vec<&str> = tags.iter().map(|t| t.label(lang)).collect();
        fields.push(serde_json::json!({
            "name": lbl,
            "value": joined.join(" • "),
            "inline": false,
        }));
    }

    let trimmed_note = note.trim();
    if !trimmed_note.is_empty() {
        let lbl = match lang {
            Language::De => "Hinweis",
            Language::Fr => "Note",
            Language::En => "Note",
        };
        fields.push(serde_json::json!({
            "name": lbl,
            "value": trimmed_note,
            "inline": false,
        }));
    }

    const DISCORD_WEBHOOK_AVATAR_URL: &str =
        "https://raw.githubusercontent.com/syntafin/CitizenLink/main/images/app_icon.png";

    let mut body = serde_json::json!({
        "username": "CitizenLink",
        "avatar_url": DISCORD_WEBHOOK_AVATAR_URL,
        "embeds": [{
            "title": title,
            "color": 0xE74C3C,
            "fields": fields,
            "timestamp": ctx.timestamp_utc,
            "footer": {
                "text": format!("Alert ID: {}", ctx.alert_id)
            }
        }]
    });

    let trimmed_mention = mention.trim();
    if !trimmed_mention.is_empty() {
        body["content"] = serde_json::Value::String(trimmed_mention.to_string());
    }

    body
}

pub fn build_clipboard_summary(
    ctx: &DownedContext,
    tags: &[ThreatTag],
    note: &str,
    lang: Language,
) -> String {
    let mut lines = Vec::new();
    let header = match lang {
        Language::De => "🚨 NOTRUF (Star Citizen)",
        Language::Fr => "🚨 APPEL DE DÉTRESSE (Star Citizen)",
        Language::En => "🚨 MEDICAL DISTRESS (Star Citizen)",
    };
    lines.push(header.to_string());

    if let Some(p) = &ctx.player_name {
        lines.push(format!("Handle: {p}"));
    }
    if let Some(loc) = &ctx.location_display {
        lines.push(format!("Location: {loc}"));
    }
    let server = match (&ctx.env, &ctx.region, &ctx.shard) {
        (Some(e), Some(r), Some(s)) => Some(format!("{e} / {r} / {s}")),
        (Some(e), Some(r), None) => Some(format!("{e} / {r}")),
        (None, Some(r), Some(s)) => Some(format!("{r} / {s}")),
        (_, Some(r), None) => Some(r.clone()),
        (_, None, Some(s)) => Some(s.clone()),
        _ => None,
    };
    if let Some(sv) = server {
        lines.push(format!("Server: {sv}"));
    }
    if let Some(cs) = ctx.crime_stat {
        lines.push(format!("CrimeStat: {cs}"));
    }
    if let Some(c) = &ctx.contract {
        lines.push(format!("Contract: {}", c.title));
    }
    if !tags.is_empty() {
        let joined: Vec<&str> = tags.iter().map(|t| t.label(lang)).collect();
        lines.push(format!("Threat: {}", joined.join(", ")));
    }
    let trimmed_note = note.trim();
    if !trimmed_note.is_empty() {
        lines.push(format!("Note: {trimmed_note}"));
    }
    lines.join("\n")
}

#[derive(Debug, Clone)]
pub struct DispatchResult {
    #[allow(dead_code)]
    pub endpoint_id: String,
    pub endpoint_name: String,
    pub ok: bool,
    pub message: String,
    pub dispatched_target: Option<DispatchedTarget>,
}

pub fn dispatch_to_endpoint(
    endpoint: &AlertEndpoint,
    secret: Option<&EndpointSecret>,
    ctx: &DownedContext,
    tags: &[ThreatTag],
    note: &str,
    lang: Language,
) -> DispatchResult {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(8))
        .build();

    match endpoint.kind {
        EndpointKind::DiscordWebhook => {
            let url = secret.map(|s| s.webhook_url.trim()).unwrap_or("");
            if url.is_empty() {
                return DispatchResult {
                    endpoint_id: endpoint.id.clone(),
                    endpoint_name: endpoint.name.clone(),
                    ok: false,
                    message: "Webhook-URL fehlt.".to_string(),
                    dispatched_target: None,
                };
            }
            let wait_url = if url.contains('?') {
                format!("{url}&wait=true")
            } else {
                format!("{url}?wait=true")
            };
            let payload = build_discord_embed_payload(ctx, tags, note, &endpoint.mention, lang);
            match agent.post(&wait_url).send_json(payload) {
                Ok(resp) => {
                    let message_id = resp
                        .into_json::<serde_json::Value>()
                        .ok()
                        .and_then(|v| v.get("id").and_then(|id| id.as_str()).map(ToString::to_string));
                    DispatchResult {
                        endpoint_id: endpoint.id.clone(),
                        endpoint_name: endpoint.name.clone(),
                        ok: true,
                        message: "Gesendet".to_string(),
                        dispatched_target: Some(DispatchedTarget {
                            endpoint_id: endpoint.id.clone(),
                            kind: EndpointKind::DiscordWebhook,
                            discord_message_id: message_id,
                        }),
                    }
                }
                Err(err) => DispatchResult {
                    endpoint_id: endpoint.id.clone(),
                    endpoint_name: endpoint.name.clone(),
                    ok: false,
                    message: format!("HTTP-Fehler: {err}"),
                    dispatched_target: None,
                },
            }
        }
        EndpointKind::CustomHttp => {
            let url = secret.map(|s| s.webhook_url.trim()).unwrap_or("");
            if url.is_empty() {
                return DispatchResult {
                    endpoint_id: endpoint.id.clone(),
                    endpoint_name: endpoint.name.clone(),
                    ok: false,
                    message: "Endpunkt-URL fehlt.".to_string(),
                    dispatched_target: None,
                };
            }
            let payload = build_custom_alert_payload(ctx, tags, note);
            let mut req = agent.post(url);
            if let Some(auth) = secret.map(|s| s.auth_header.trim()).filter(|a| !a.is_empty()) {
                req = req.set("Authorization", auth);
            }
            match req.send_json(payload) {
                Ok(_) => DispatchResult {
                    endpoint_id: endpoint.id.clone(),
                    endpoint_name: endpoint.name.clone(),
                    ok: true,
                    message: "Gesendet".to_string(),
                    dispatched_target: Some(DispatchedTarget {
                        endpoint_id: endpoint.id.clone(),
                        kind: EndpointKind::CustomHttp,
                        discord_message_id: None,
                    }),
                },
                Err(err) => DispatchResult {
                    endpoint_id: endpoint.id.clone(),
                    endpoint_name: endpoint.name.clone(),
                    ok: false,
                    message: format!("HTTP-Fehler: {err}"),
                    dispatched_target: None,
                },
            }
        }
        EndpointKind::WebPortal => {
            let summary = build_clipboard_summary(ctx, tags, note, lang);
            let copied = copy_to_clipboard(&summary);
            let portal = endpoint.portal_url.trim();
            if !portal.is_empty() {
                open_url_in_browser(portal);
            }
            let msg = if copied && !portal.is_empty() {
                "Text kopiert & Portal geöffnet".to_string()
            } else if copied {
                "Text in Zwischenablage kopiert".to_string()
            } else if !portal.is_empty() {
                "Portal geöffnet".to_string()
            } else {
                "Keine Portal-URL konfiguriert".to_string()
            };
            DispatchResult {
                endpoint_id: endpoint.id.clone(),
                endpoint_name: endpoint.name.clone(),
                ok: copied || !portal.is_empty(),
                message: msg,
                dispatched_target: None,
            }
        }
    }
}

/// Aktualisiert bzw. entfernt einen zuvor gesendeten Notruf, wenn der Spieler stirbt oder wiederbelebt wird.
pub fn resolve_active_alert(
    record: &ActiveAlertRecord,
    secrets: &HashMap<String, EndpointSecret>,
    resolution: AlertResolution,
    lang: Language,
) {
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(8))
        .build();

    let pilot = record.player_name.as_deref().unwrap_or("Pilot");
    let notice = match (resolution, lang) {
        (AlertResolution::Dead, Language::De) => {
            format!("🗑️ Notruf von **{pilot}** wurde entfernt — Spieler ist gestorben / hat respawnt.")
        }
        (AlertResolution::Dead, Language::Fr) => {
            format!("🗑️ Appel de détresse de **{pilot}** supprimé — le joueur est mort / a réapparu.")
        }
        (AlertResolution::Dead, Language::En) => {
            format!("🗑️ Distress alert for **{pilot}** removed — player died / respawned.")
        }
        (AlertResolution::Revived, Language::De) => {
            format!("✅ Notruf von **{pilot}** erledigt — Spieler wurde wiederbelebt.")
        }
        (AlertResolution::Revived, Language::Fr) => {
            format!("✅ Appel de détresse de **{pilot}** résolu — le joueur a été réanimé.")
        }
        (AlertResolution::Revived, Language::En) => {
            format!("✅ Distress alert for **{pilot}** resolved — player was revived.")
        }
    };

    for target in &record.targets {
        let Some(secret) = secrets.get(&target.endpoint_id) else {
            continue;
        };
        let url = secret.webhook_url.trim();
        if url.is_empty() {
            continue;
        }

        match target.kind {
            EndpointKind::DiscordWebhook => {
                if let Some(msg_id) = &target.discord_message_id {
                    let base = url.split('?').next().unwrap_or(url).trim_end_matches('/');
                    let patch_url = format!("{base}/messages/{msg_id}");
                    let body = serde_json::json!({
                        "content": notice,
                        "embeds": [],
                        "allowed_mentions": { "parse": [] }
                    });
                    let _ = agent.request("PATCH", &patch_url).send_json(body);
                }
            }
            EndpointKind::CustomHttp => {
                let payload = CustomResolvedPayload {
                    schema_version: 1,
                    event: "downed_resolved",
                    alert_id: &record.alert_id,
                    timestamp_utc: chrono::Utc::now().to_rfc3339(),
                    resolution,
                    action: "delete_with_notice",
                    player_name: record.player_name.as_deref(),
                    location_display: record.location_display.as_deref(),
                };
                let mut req = agent.post(url);
                let auth = secret.auth_header.trim();
                if !auth.is_empty() {
                    req = req.set("Authorization", auth);
                }
                let _ = req.send_json(payload);
            }
            EndpointKind::WebPortal => {}
        }
    }
}

#[cfg(target_os = "windows")]
pub fn copy_to_clipboard(text: &str) -> bool {
    use std::ptr;
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
    };
    use windows_sys::Win32::System::Memory::{GlobalAlloc, GlobalLock, GlobalUnlock, GMEM_MOVEABLE};

    const CF_UNICODETEXT: u32 = 13;

    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes_len = wide.len() * std::mem::size_of::<u16>();

    unsafe {
        if OpenClipboard(ptr::null_mut()) == 0 {
            return false;
        }
        let _ = EmptyClipboard();
        let hmem = GlobalAlloc(GMEM_MOVEABLE, bytes_len);
        if hmem.is_null() {
            let _ = CloseClipboard();
            return false;
        }
        let ptr_mem = GlobalLock(hmem) as *mut u16;
        if ptr_mem.is_null() {
            let _ = CloseClipboard();
            return false;
        }
        ptr::copy_nonoverlapping(wide.as_ptr(), ptr_mem, wide.len());
        let _ = GlobalUnlock(hmem);
        let ok = !SetClipboardData(CF_UNICODETEXT, hmem as _).is_null();
        let _ = CloseClipboard();
        ok
    }
}

#[cfg(not(target_os = "windows"))]
pub fn copy_to_clipboard(_text: &str) -> bool {
    false
}

pub fn open_url_in_browser(url: &str) {
    let trimmed = url.trim();
    if !(trimmed.starts_with("https://") || trimmed.starts_with("http://")) {
        return;
    }
    #[cfg(target_os = "windows")]
    {
        use std::ffi::OsStr;
        use std::os::windows::ffi::OsStrExt;
        use std::ptr;
        use windows_sys::Win32::UI::Shell::ShellExecuteW;
        use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

        let op_w: Vec<u16> = OsStr::new("open").encode_wide().chain(Some(0)).collect();
        let url_w: Vec<u16> = OsStr::new(trimmed).encode_wide().chain(Some(0)).collect();
        unsafe {
            ShellExecuteW(
                ptr::null_mut(),
                op_w.as_ptr(),
                url_w.as_ptr(),
                ptr::null(),
                ptr::null(),
                SW_SHOWNORMAL,
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::telemetry::{ContractTelemetry, LocationTelemetry};

    fn make_pu_state() -> PresenceState {
        PresenceState {
            env: Some("LIVE".to_string()),
            player_name: Some("CmdrNova".to_string()),
            mode: GameMode::PersistentUniverse {
                system: Some("Stanton".to_string()),
                shard: Some("pub_euw1b_042".to_string()),
                region: Some("EU".to_string()),
                location: Some("Yela".to_string()),
                jurisdiction: Some("Crusader".to_string()),
                armistice: false,
                hangar_state: None,
                quantum_status: None,
                ship: Some("Anvil Carrack".to_string()),
                ship_owner: None,
                manufacturer_key: None,
            },
            ..Default::default()
        }
    }

    #[test]
    fn trigger_fires_only_on_incapacitated_edge_and_resolves_on_dead() {
        let mut trigger = DownedTrigger::default();
        let cfg = DownedAlertConfig {
            enabled: true,
            cooldown_seconds: 60,
            ..Default::default()
        };
        let state = make_pu_state();
        let mut snap = TelemetrySnapshot::default();
        snap.vital_state = ActorVitalState::Alive;

        assert!(trigger.update(&state, &snap, &cfg).is_none());

        // Instant death (Alive -> Dead) must NOT trigger medical alert
        snap.vital_state = ActorVitalState::Dead;
        assert!(trigger.update(&state, &snap, &cfg).is_none());

        // Respawn -> Alive -> Incapacitated triggers alert
        snap.vital_state = ActorVitalState::Alive;
        assert!(trigger.update(&state, &snap, &cfg).is_none());

        snap.vital_state = ActorVitalState::Incapacitated;
        let ev = trigger.update(&state, &snap, &cfg);
        assert!(matches!(ev, Some(DownedTriggerEvent::BecameIncapacitated(_))));

        // Staying incapacitated does not re-trigger
        assert!(trigger.update(&state, &snap, &cfg).is_none());

        // Incapacitated -> Dead emits Resolved(Dead)
        snap.vital_state = ActorVitalState::Dead;
        let resolved = trigger.update(&state, &snap, &cfg);
        assert_eq!(resolved, Some(DownedTriggerEvent::Resolved(AlertResolution::Dead)));
    }

    #[test]
    fn trigger_ignores_arena_commander_when_only_in_pu() {
        let mut trigger = DownedTrigger::default();
        let cfg = DownedAlertConfig {
            enabled: true,
            only_in_pu: true,
            ..Default::default()
        };
        let state = PresenceState {
            mode: GameMode::ArenaCommander {
                map: "Broken Moon".to_string(),
                mode: "Squadron Battle".to_string(),
                ship: None,
                manufacturer_key: None,
            },
            ..Default::default()
        };
        let mut snap = TelemetrySnapshot::default();
        snap.vital_state = ActorVitalState::Incapacitated;
        assert!(trigger.update(&state, &snap, &cfg).is_none());
    }

    #[test]
    fn context_and_payloads_include_contract_and_tags() {
        let state = make_pu_state();
        let mut snap = TelemetrySnapshot::default();
        snap.vital_state = ActorVitalState::Incapacitated;
        snap.crime_stat = 3;
        snap.location = Some(LocationTelemetry {
            hierarchy: vec!["Stanton".into(), "Crusader".into(), "Yela".into()],
            jurisdiction: Some("Crusader".into()),
            armistice_zone: false,
        });
        snap.contract = Some(ContractTelemetry {
            title: "Bounty Assessment".into(),
            giver_name: Some("Crusader Security".into()),
            current_objective: Some("Neutralize target".into()),
            objectives_completed: 1,
            objectives_total: 2,
            ..Default::default()
        });

        let cfg = DownedAlertConfig::default();
        let ctx = DownedContext::from_state(&state, &snap, &cfg);
        assert_eq!(ctx.crime_stat, Some(3));
        assert_eq!(
            ctx.contract.as_ref().map(|c| c.title.as_str()),
            Some("Bounty Assessment")
        );

        let tags = vec![ThreatTag::PvpHostiles, ThreatTag::NoOxygen];
        let custom = build_custom_alert_payload(&ctx, &tags, "2 hostiles near wreck");
        let json = serde_json::to_value(&custom).expect("serialize custom payload");
        assert_eq!(json["event"], "downed_alert");
        assert_eq!(json["schema_version"], 1);
        assert_eq!(json["contract"]["title"], "Bounty Assessment");
        assert_eq!(json["note"], "2 hostiles near wreck");

        let embed = build_discord_embed_payload(&ctx, &tags, "2 hostiles", "<@&123>", Language::De);
        assert_eq!(embed["content"], "<@&123>");
        assert!(embed["avatar_url"]
            .as_str()
            .is_some_and(|u| u.ends_with("/images/app_icon.png")));
        assert!(embed["embeds"][0]["fields"].as_array().unwrap().len() >= 5);
    }

    #[test]
    fn on_foot_and_eva_prefer_last_telemetry_vehicle_over_stale_log_ship() {
        let mut state = make_pu_state();
        if let GameMode::PersistentUniverse { ship, .. } = &mut state.mode {
            *ship = Some("Drake Ironclad".to_string());
        }

        let mut snap = TelemetrySnapshot::default();
        snap.locomotion = LocomotionState::OnFoot;
        snap.vehicle = None;
        snap.last_vehicle = Some(VehicleTelemetry {
            display_name: "ANVL_C8X_Pisces_Expedition".to_string(),
            class_name: "ANVL_C8X_Pisces_Expedition".to_string(),
            manufacturer: "Anvil Aerospace".to_string(),
            kind: crate::telemetry::VehicleKind::Spaceship,
            is_landed: true,
            master_mode: crate::telemetry::MasterMode::Scm,
            quantum_spooled: false,
            quantum: None,
            health: Some(1.0),
            shields_level: Some(1.0),
            under_fire: false,
            missile_warning: false,
            ..Default::default()
        });

        let cfg = DownedAlertConfig::default();
        let ctx = DownedContext::from_state(&state, &snap, &cfg);
        assert_eq!(ctx.locomotion, "on_foot");
        assert_eq!(ctx.vehicle.as_deref(), Some("Anvil C8X Pisces Expedition"));

        let embed = build_discord_embed_payload(&ctx, &[], "", "", Language::De);
        let fields = embed["embeds"][0]["fields"].as_array().unwrap();
        let vehicle_field = fields
            .iter()
            .find(|f| f["name"] == "Letztes Schiff / Fahrzeug")
            .expect("expected last vehicle field for on_foot");
        assert_eq!(vehicle_field["value"], "Anvil C8X Pisces Expedition");
    }
}
