#[cfg(not(test))]
use crate::config;
use crate::economy::BalanceSample;
#[cfg(not(test))]
use crate::log_watcher::find_star_citizen_process;
use crate::log_watcher::StarCitizenProcess;
use crate::state::prettify_vehicle_class;
use chrono::Utc;
use sc_telemetry_client::{
    connect, list_triggerable_actions, retry_delay, service_client, ClientError, ContractLatch,
    Passphrase, BACKOFF_MIN,
};
use sc_telemetry_proto::v1::{
    countermeasures::CountermeasureType, game_event::GameEventType,
    vehicle_door_state::{DoorLockState, DoorOpenState},
    ActorCrewRole, ActorLocomotionState, ActorOperatorMode, GameState, QuantumTravelState,
    TelemetryStreamRequest, TelemetryStreamResponse, VehicleComponentDeploymentState,
    VehicleMasterMode, VehicleType,
};
use serde::{Deserialize, Serialize};
use std::fs;
#[cfg(not(test))]
use std::path::PathBuf;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::path::Path;
use std::str::FromStr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tokio::sync::Notify;

pub const DEFAULT_TELEMETRY_HOST: &str = "127.0.0.1";
pub const DEFAULT_TELEMETRY_PORT: u16 = 2942;
const STALE_TIMEOUT: Duration = Duration::from_secs(5);
#[cfg(not(test))]
const SESSION_ECONOMY_FILE_NAME: &str = "session_economy.json";
const REMOTE_SESSION_BASELINE_GAP_SECS: i64 = 15 * 60;

// --- Host-Validierung & Adressierung ---

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TelemetryHostError {
    Empty,
    ContainsPort,
    InvalidSyntax,
}

pub fn validate_telemetry_host(raw: &str) -> Result<String, TelemetryHostError> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Ok(DEFAULT_TELEMETRY_HOST.to_string());
    }

    if trimmed.bytes().any(|b| {
        b.is_ascii_control()
            || b.is_ascii_whitespace()
            || matches!(b, b'/' | b'\\' | b'?' | b'#' | b'@')
    }) {
        return Err(TelemetryHostError::InvalidSyntax);
    }

    if let Ok(ip4) = Ipv4Addr::from_str(trimmed) {
        return Ok(ip4.to_string());
    }

    if let Some(inner) = trimmed.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
        return Ipv6Addr::from_str(inner)
            .map(|ip6| ip6.to_string())
            .map_err(|_| TelemetryHostError::InvalidSyntax);
    }

    if let Ok(ip6) = Ipv6Addr::from_str(trimmed) {
        return Ok(ip6.to_string());
    }

    if trimmed.contains(':') {
        return Err(TelemetryHostError::ContainsPort);
    }

    if trimmed.len() > 253
        || trimmed.starts_with('.')
        || trimmed.ends_with('.')
        || trimmed.starts_with('-')
        || trimmed.ends_with('-')
    {
        return Err(TelemetryHostError::InvalidSyntax);
    }

    for label in trimmed.split('.') {
        if label.is_empty()
            || label.len() > 63
            || label.starts_with('-')
            || label.ends_with('-')
            || !label
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(TelemetryHostError::InvalidSyntax);
        }
    }

    Ok(trimmed.to_string())
}

pub fn validate_remote_telemetry_host(raw: &str) -> Result<String, TelemetryHostError> {
    if raw.trim().is_empty() {
        return Err(TelemetryHostError::Empty);
    }
    validate_telemetry_host(raw)
}

pub fn is_loopback_host(raw: &str) -> bool {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return true;
    }
    let unbracketed = trimmed
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(trimmed);
    let lower = unbracketed.to_ascii_lowercase();
    if lower == "localhost" || lower.ends_with(".localhost") {
        return true;
    }
    IpAddr::from_str(unbracketed).is_ok_and(|ip| ip.is_loopback())
}

pub fn format_telemetry_addr(host: &str, port: u16) -> String {
    let clean_host =
        validate_telemetry_host(host).unwrap_or_else(|_| DEFAULT_TELEMETRY_HOST.to_string());
    let clean_port = normalize_port(port);
    if Ipv6Addr::from_str(&clean_host).is_ok() {
        format!("[{clean_host}]:{clean_port}")
    } else {
        format!("{clean_host}:{clean_port}")
    }
}

// --- Normalisierte Domänen-Typen ---

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TelemetryConnectionState {
    #[default]
    Disabled,
    MissingPassphrase,
    InvalidHost,
    Connecting,
    Connected,
    Unauthenticated,
    Disconnected,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GameSessionState {
    #[default]
    Unknown,
    FrontEnd,
    Loading,
    InGame,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LocomotionState {
    #[default]
    Unknown,
    OnFoot,
    Eva,
    Seated,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CrewRole {
    #[default]
    Unknown,
    Pilot,
    Gunner,
    Crew,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum OperatorMode {
    #[default]
    Unknown,
    Inactive,
    Flight,
    Combat,
    Turret,
    Missile,
    Scanning,
    Mining,
    QuantumNavigation,
    Refuel,
    Salvage,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum MasterMode {
    #[default]
    Unknown,
    Nav,
    Scm,
    Stealth,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum VehicleKind {
    #[default]
    Unknown,
    Spaceship,
    Ground,
    Gravlev,
    Boat,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ActorVitalState {
    #[default]
    Alive,
    Incapacitated,
    Dead,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum QuantumState {
    #[default]
    Unknown,
    Off,
    Idle,
    Aligning,
    Traveling,
    Cooldown,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct GaugeValue {
    pub current: f32,
    pub max: f32,
}

impl GaugeValue {
    pub fn ratio(&self) -> f32 {
        if self.max > 0.0 {
            (self.current / self.max).clamp(0.0, 1.0)
        } else {
            0.0
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct VitalsTelemetry {
    pub health: Option<GaugeValue>,
    pub oxygen: Option<GaugeValue>,
    pub hunger: Option<GaugeValue>,
    pub thirst: Option<GaugeValue>,
    pub body_temperature: Option<GaugeValue>,
    pub heart_rate: Option<f32>,
    pub gravity: Option<f32>,
    pub pressure: Option<f32>,
    pub intoxication_level: i32,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct FlightInstrumentsTelemetry {
    pub speed_ms: f32,
    pub hydrogen_fuel: f32,
    pub quantum_fuel: Option<f32>,
    pub g_force_current: Option<f32>,
    pub g_force_peak: Option<f32>,
    pub boost_engaged: bool,
    pub boost_reserves: f32,
    pub boost_critical: bool,
    pub altitude_m: Option<f32>,
    pub radar_altitude_m: f32,
    pub vertical_speed_ms: f32,
    pub atmospheric_density: f32,
    pub heading_deg: f32,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct FlightSystemsTelemetry {
    pub gear_deployed: Option<bool>,
    pub vtol_deployed: Option<bool>,
    pub doors_open: Option<bool>,
    pub doors_locked: Option<bool>,
    pub lights_enabled: bool,
    pub coupled: Option<bool>,
    pub cruise_mode: Option<bool>,
    pub speed_limiter: Option<bool>,
    pub g_safe: Option<bool>,
    pub power_engines: Option<bool>,
    pub power_weapons: Option<bool>,
    pub power_shields: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AnnunciatorSummary {
    pub pwr_warn: bool,
    pub wpn_warn: bool,
    pub thr_warn: bool,
    pub shld_warn: bool,
    pub cool_warn: bool,
    pub qdrv_warn: bool,
    pub radr_warn: bool,
    pub prox_warn: bool,
    pub hit_warn: bool,
    pub misl_warn: bool,
    pub pwr_state: u8,
    pub wpn_state: u8,
    pub thr_state: u8,
    pub shld_state: u8,
    pub cool_state: u8,
    pub qdrv_state: u8,
    pub radr_state: u8,
    pub prox_state: u8,
    pub hit_state: u8,
    pub misl_state: u8,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WeaponItemTelemetry {
    pub name: String,
    pub is_powered: bool,
    pub ready_to_fire: bool,
    pub in_preset: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WeaponsTelemetry {
    pub preset_name: String,
    pub weapons: Vec<WeaponItemTelemetry>,
    pub decoy_count: u32,
    pub noise_count: u32,
    pub gimbals_locked: bool,
    pub staggered_fire: bool,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct QuantumTelemetry {
    pub state: QuantumState,
    pub spool_ratio: f32,
    pub calibration_ratio: f32,
    pub destination: Option<String>,
    pub eta_seconds: Option<f32>,
    pub remaining_distance_m: Option<f64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LocationTelemetry {
    /// Outermost first: System, Planet, Moon, Local
    pub hierarchy: Vec<String>,
    pub jurisdiction: Option<String>,
    pub armistice_zone: bool,
}

impl LocationTelemetry {
    pub fn system(&self) -> Option<&str> {
        self.hierarchy.first().map(String::as_str)
    }

    pub fn leaf(&self) -> Option<&str> {
        self.hierarchy.last().map(String::as_str)
    }

    pub fn full_path(&self) -> String {
        self.hierarchy.join(" • ")
    }

    /// Planet/Mond + lokaler Ort (ohne System, da System meist schon im Header steht).
    pub fn sub_location(&self) -> Option<String> {
        match self.hierarchy.len() {
            0 | 1 => None,
            2 => Some(self.hierarchy[1].clone()),
            _ => Some(self.hierarchy[1..].join(" • ")),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct ContractTelemetry {
    pub title: String,
    pub giver_name: Option<String>,
    pub current_objective: Option<String>,
    pub objectives_completed: u32,
    pub objectives_total: u32,
    pub ends_at_unix_ms: Option<i64>,
}

/// Honest progress classification for Star Citizen's sequential HUD objectives.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContractProgressDisplay {
    Completed,
    Exact { done: u32, total: u32 },
    Sequential { completed: u32 },
    None,
}

/// Extracts an inline `done/total` counter from a localized objective text (e.g. `"Deliver 3/5 SCU"`),
/// rejecting dates such as `01/02/2027` and invalid ratios.
pub fn extract_inline_objective_progress(text: &str) -> Option<(u32, u32)> {
    use regex::Regex;
    use std::sync::OnceLock;

    static RE: OnceLock<Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        Regex::new(r"(?:^|[\s(\[])(\d{1,4})\s*/\s*(\d{1,4})(?:$|[\s)\]:.,])")
            .expect("valid contract progress regex")
    });

    for cap in re.captures_iter(text) {
        let m = cap.get(0)?;
        let before = &text[..m.start()];
        let after = &text[m.end()..];
        if before.ends_with('/') || after.starts_with('/') {
            continue;
        }
        let done: u32 = cap.get(1)?.as_str().parse().ok()?;
        let total: u32 = cap.get(2)?.as_str().parse().ok()?;
        if total > 1 && done <= total {
            return Some((done, total));
        }
    }
    None
}

/// Classifies contract objective progress so sequential HUD updates (`1/2` = 1 done + 1 active)
/// do not display a misleading 50% bar.
pub fn evaluate_contract_progress(
    objective: Option<&str>,
    completed: u32,
    total: u32,
) -> ContractProgressDisplay {
    if total > 0 && completed >= total {
        return ContractProgressDisplay::Completed;
    }
    if let Some((done, t)) = objective.and_then(extract_inline_objective_progress) {
        return ContractProgressDisplay::Exact { done, total: t };
    }
    if total > completed.saturating_add(1) {
        return ContractProgressDisplay::Exact {
            done: completed,
            total,
        };
    }
    if total > 0 || completed > 0 {
        return ContractProgressDisplay::Sequential { completed };
    }
    ContractProgressDisplay::None
}

/// Formats remaining time for a contract deadline (`ends_at_unix_ms`) as a compact label.
pub fn format_contract_countdown(ends_at_unix_ms: Option<i64>, now_unix_ms: i64) -> Option<String> {
    let end = ends_at_unix_ms?;
    let rem_secs = (end - now_unix_ms) / 1000;
    if rem_secs <= 0 {
        return None;
    }
    if rem_secs >= 3600 {
        let h = rem_secs / 3600;
        let m = (rem_secs % 3600) / 60;
        Some(format!("{h}h {m}m"))
    } else if rem_secs >= 60 {
        let m = rem_secs / 60;
        Some(format!("{m}m"))
    } else {
        Some(format!("{rem_secs}s"))
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct DebugTelemetry {
    pub client_fps: f32,
    pub frame_time_ms: f32,
    pub gpu_ms: Option<f32>,
    pub vram_used_mb: Option<u32>,
    pub vram_budget_mb: Option<u32>,
    pub server_fps: Option<f32>,
    pub server_hitch_count: Option<u32>,
    pub ping_ms: Option<f32>,
    pub packet_loss_percent: Option<f32>,
    pub universe_time_unix_ms: i64,
    pub shard_name: Option<String>,
    pub shard_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct VehicleTelemetry {
    pub display_name: String,
    pub class_name: String,
    pub manufacturer: String,
    pub kind: VehicleKind,
    pub is_landed: bool,
    pub master_mode: MasterMode,
    pub quantum_spooled: bool,
    pub quantum: Option<QuantumTelemetry>,
    pub health: Option<f32>,
    pub shields_level: Option<f32>,
    pub shield_faces: Vec<f32>,
    pub instruments: Option<FlightInstrumentsTelemetry>,
    pub systems: FlightSystemsTelemetry,
    pub annunciators: AnnunciatorSummary,
    pub under_fire: bool,
    pub missile_warning: bool,
}

#[derive(Debug, Clone)]
pub struct TelemetrySnapshot {
    pub updated_at: Instant,
    pub game_state: GameSessionState,
    pub menu_open: bool,
    pub game_mode: Option<String>,
    pub player_name: Option<String>,
    pub locomotion: LocomotionState,
    pub crew_role: CrewRole,
    pub operator_mode: OperatorMode,
    pub location: Option<LocationTelemetry>,
    pub contract: Option<ContractTelemetry>,
    pub crime_stat: u32,
    pub uec_balance: Option<i64>,
    pub initial_uec_balance: Option<i64>,
    pub is_downed: bool,
    pub vital_state: ActorVitalState,
    pub(crate) downed_since: Option<Instant>,
    pub(crate) downed_saw_low_hp: bool,
    pub low_health: bool,
    pub low_oxygen: bool,
    pub vitals: Option<VitalsTelemetry>,
    pub breathable_atmosphere: bool,
    pub external_temperature: Option<f32>,
    pub ambient_radiation: Option<f32>,
    pub vehicle: Option<VehicleTelemetry>,
    pub last_vehicle: Option<VehicleTelemetry>,
    pub weapons: Option<WeaponsTelemetry>,
    pub debug: Option<DebugTelemetry>,
}

impl Default for TelemetrySnapshot {
    fn default() -> Self {
        Self {
            updated_at: Instant::now(),
            game_state: GameSessionState::Unknown,
            menu_open: false,
            game_mode: None,
            player_name: None,
            locomotion: LocomotionState::Unknown,
            crew_role: CrewRole::Unknown,
            operator_mode: OperatorMode::Unknown,
            location: None,
            contract: None,
            crime_stat: 0,
            uec_balance: None,
            initial_uec_balance: None,
            is_downed: false,
            vital_state: ActorVitalState::Alive,
            downed_since: None,
            downed_saw_low_hp: false,
            low_health: false,
            low_oxygen: false,
            vitals: None,
            breathable_atmosphere: true,
            external_temperature: None,
            ambient_radiation: None,
            vehicle: None,
            last_vehicle: None,
            weapons: None,
            debug: None,
        }
    }
}

impl TelemetrySnapshot {
    pub fn is_fresh(&self) -> bool {
        self.updated_at.elapsed() <= STALE_TIMEOUT
    }

    pub fn apply_frame(
        &mut self,
        frame: &TelemetryStreamResponse,
        contract_latch: &mut ContractLatch,
    ) {
        self.updated_at = Instant::now();
        contract_latch.absorb(frame);

        if let Some(game) = &frame.game {
            self.game_state = match GameState::try_from(game.state).ok() {
                Some(GameState::FrontEnd) => GameSessionState::FrontEnd,
                Some(GameState::Loading) => GameSessionState::Loading,
                Some(GameState::InGame) => GameSessionState::InGame,
                _ => GameSessionState::Unknown,
            };
            if self.game_state == GameSessionState::FrontEnd {
                self.last_vehicle = None;
            }
            self.menu_open = game.menu_open;
            let trimmed_mode = game.game_mode.trim();
            self.game_mode = if trimmed_mode.is_empty() {
                None
            } else {
                Some(trimmed_mode.to_string())
            };

            self.debug = game.debug.as_ref().map(|d| DebugTelemetry {
                client_fps: d.fps,
                frame_time_ms: d.frame_time_ms,
                gpu_ms: d.gpu_ms,
                vram_used_mb: d.vram.as_ref().map(|v| v.used_mb),
                vram_budget_mb: d.vram.as_ref().map(|v| v.budget_mb),
                server_fps: d.server.as_ref().map(|s| s.fps),
                server_hitch_count: d.server.as_ref().map(|s| s.hitch_count),
                ping_ms: d.network.as_ref().map(|n| n.ping_ms),
                packet_loss_percent: d.network.as_ref().map(|n| n.packet_loss_percent),
                universe_time_unix_ms: d.universe_time_unix_ms,
                shard_name: d
                    .shard_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string),
                shard_id: d
                    .shard_id
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string),
            });
        }

        let mut saw_downed_or_dead_event = false;
        if let Some(events_frame) = &frame.events {
            for ev in &events_frame.events {
                match GameEventType::try_from(ev.r#type).ok() {
                    Some(GameEventType::ActorDowned) => {
                        self.is_downed = true;
                        self.vital_state = ActorVitalState::Incapacitated;
                        self.downed_since = Some(Instant::now());
                        self.downed_saw_low_hp = false;
                        saw_downed_or_dead_event = true;
                    }
                    Some(GameEventType::ActorDead) => {
                        self.is_downed = true;
                        self.vital_state = ActorVitalState::Dead;
                        self.downed_since = Some(Instant::now());
                        self.downed_saw_low_hp = false;
                        saw_downed_or_dead_event = true;
                    }
                    Some(GameEventType::ActorSpawn | GameEventType::ActorRespawn) => {
                        self.is_downed = false;
                        self.vital_state = ActorVitalState::Alive;
                        self.downed_since = None;
                        self.downed_saw_low_hp = false;
                        saw_downed_or_dead_event = false;
                    }
                    _ => {}
                }
            }
        }

        if let Some(actor) = &frame.actor {
            if let Some(state) = &actor.state {
                self.locomotion = match ActorLocomotionState::try_from(state.locomotion).ok() {
                    Some(ActorLocomotionState::OnFoot) => LocomotionState::OnFoot,
                    Some(ActorLocomotionState::Eva) => LocomotionState::Eva,
                    Some(ActorLocomotionState::Seated) => LocomotionState::Seated,
                    _ => LocomotionState::Unknown,
                };
                self.crew_role = match ActorCrewRole::try_from(state.crew_role).ok() {
                    Some(ActorCrewRole::Pilot) => CrewRole::Pilot,
                    Some(ActorCrewRole::Gunner) => CrewRole::Gunner,
                    Some(ActorCrewRole::Crew) => CrewRole::Crew,
                    _ => CrewRole::Unknown,
                };
                self.operator_mode = state
                    .operator_mode
                    .and_then(|m| ActorOperatorMode::try_from(m).ok())
                    .map(|m| match m {
                        ActorOperatorMode::Inactive => OperatorMode::Inactive,
                        ActorOperatorMode::Flight => OperatorMode::Flight,
                        ActorOperatorMode::Combat => OperatorMode::Combat,
                        ActorOperatorMode::Turret => OperatorMode::Turret,
                        ActorOperatorMode::Missile => OperatorMode::Missile,
                        ActorOperatorMode::Scanning => OperatorMode::Scanning,
                        ActorOperatorMode::Mining => OperatorMode::Mining,
                        ActorOperatorMode::QuantumNavigation => OperatorMode::QuantumNavigation,
                        ActorOperatorMode::Refuel => OperatorMode::Refuel,
                        ActorOperatorMode::Salvage => OperatorMode::Salvage,
                        ActorOperatorMode::Unspecified => OperatorMode::Unknown,
                    })
                    .unwrap_or(OperatorMode::Unknown);

                self.crime_stat = state.crime_stat;
                let trimmed_player = state.player_name.trim();
                if !trimmed_player.is_empty() {
                    self.player_name = Some(trimmed_player.to_string());
                }
                if state.uec_balance > 0 {
                    if self.initial_uec_balance.is_none() {
                        self.initial_uec_balance = Some(state.uec_balance);
                    }
                    self.uec_balance = Some(state.uec_balance);
                }

                self.location = state.location.as_ref().and_then(|loc| {
                    let hierarchy: Vec<String> = loc
                        .hierarchy
                        .iter()
                        .map(|n| {
                            let disp = n.display_name.trim();
                            if disp.is_empty() {
                                n.id.trim().to_string()
                            } else {
                                disp.to_string()
                            }
                        })
                        .filter(|s| !s.is_empty())
                        .collect();
                    let jurisdiction = loc
                        .jurisdiction
                        .as_ref()
                        .map(|j| {
                            let disp = j.display_name.trim();
                            if disp.is_empty() {
                                j.id.trim().to_string()
                            } else {
                                disp.to_string()
                            }
                        })
                        .filter(|s| !s.is_empty());

                    if hierarchy.is_empty() && jurisdiction.is_none() && !loc.armistice_zone {
                        None
                    } else {
                        Some(LocationTelemetry {
                            hierarchy,
                            jurisdiction,
                            armistice_zone: loc.armistice_zone,
                        })
                    }
                });
            }

            if let Some(vitals) = &actor.vitals {
                let to_gauge = |g: &Option<sc_telemetry_proto::v1::Gauge>| {
                    g.as_ref().map(|v| GaugeValue {
                        current: v.current,
                        max: v.max,
                    })
                };
                self.vitals = Some(VitalsTelemetry {
                    health: to_gauge(&vitals.health),
                    oxygen: to_gauge(&vitals.oxygen),
                    hunger: to_gauge(&vitals.hunger),
                    thirst: to_gauge(&vitals.thirst),
                    body_temperature: to_gauge(&vitals.body_temperature),
                    heart_rate: (vitals.heart_rate > 0.0).then_some(vitals.heart_rate),
                    gravity: (vitals.gravity >= 0.0).then_some(vitals.gravity),
                    pressure: (vitals.pressure >= 0.0).then_some(vitals.pressure),
                    intoxication_level: vitals.intoxication_level,
                });
                if let Some(hp) = &vitals.health {
                    if hp.max > 0.0 {
                        let ratio = hp.current / hp.max;
                        self.low_health = ratio <= 0.25;
                        if hp.current <= 0.0 {
                            if self.game_state == GameSessionState::InGame {
                                self.is_downed = true;
                                if self.vital_state == ActorVitalState::Alive {
                                    self.vital_state = ActorVitalState::Incapacitated;
                                    self.downed_since = Some(Instant::now());
                                }
                            }
                            if self.is_downed {
                                self.downed_saw_low_hp = true;
                            }
                        } else {
                            if self.is_downed && ratio <= 0.25 {
                                self.downed_saw_low_hp = true;
                            }
                            let revive_allowed = !saw_downed_or_dead_event
                                && (self.downed_saw_low_hp
                                    || self
                                        .downed_since
                                        .is_none_or(|t| t.elapsed() >= Duration::from_secs(3)));
                            if ratio > 0.5 && self.is_downed && revive_allowed {
                                self.is_downed = false;
                                self.vital_state = ActorVitalState::Alive;
                                self.downed_since = None;
                                self.downed_saw_low_hp = false;
                            }
                        }
                    }
                }
                if let Some(o2) = &vitals.oxygen {
                    if o2.max > 0.0 {
                        self.low_oxygen = (o2.current / o2.max) <= 0.20;
                    }
                }
            }

            if let Some(env) = &actor.environment {
                self.breathable_atmosphere = env.breathable_atmosphere;
                self.external_temperature = Some(env.external_temperature);
                self.ambient_radiation = Some(env.ambient_radiation_rate);
            }
        } else {
            self.locomotion = LocomotionState::Unknown;
            self.crew_role = CrewRole::Unknown;
            self.operator_mode = OperatorMode::Unknown;
            self.location = None;
            self.vitals = None;
            self.crime_stat = 0;
        }

        // Aktiven Vertrag aus dem ContractLatch übernehmen
        self.contract = contract_latch
            .current()
            .and_then(|tracked| tracked.details.as_deref())
            .and_then(|d| {
                let title = d.title.trim();
                if title.is_empty() {
                    return None;
                }
                let giver_name = {
                    let g = d.giver_name.trim();
                    if g.is_empty() {
                        None
                    } else {
                        Some(g.to_string())
                    }
                };
                let current_objective = d
                    .current_objective
                    .as_ref()
                    .map(|o| o.text.trim().to_string())
                    .filter(|s| !s.is_empty());
                Some(ContractTelemetry {
                    title: title.to_string(),
                    giver_name,
                    current_objective,
                    objectives_completed: d.objectives_completed,
                    objectives_total: d.objectives_total,
                    ends_at_unix_ms: d.ends_at_unix_ms,
                })
            });

        if self.locomotion == LocomotionState::Seated {
            if let Some(vs) = frame.vehicle.as_ref().and_then(|v| v.state.as_ref()) {
                let is_landed = vs
                    .flight
                    .as_ref()
                    .and_then(|f| f.state.as_ref())
                    .map(|s| s.is_landed)
                    .unwrap_or(false);

                let (master_mode, quantum_spooled) = vs
                    .master_mode
                    .as_ref()
                    .map(|mm| {
                        let mode = match VehicleMasterMode::try_from(mm.mode).ok() {
                            Some(VehicleMasterMode::Navigation) => MasterMode::Nav,
                            Some(VehicleMasterMode::Scm) => MasterMode::Scm,
                            Some(VehicleMasterMode::Stealth) => MasterMode::Stealth,
                            _ => MasterMode::Unknown,
                        };
                        (mode, mm.spooled)
                    })
                    .unwrap_or((MasterMode::Unknown, false));

                let clamp_state = |raw: i32| raw.clamp(0, 6) as u8;
                let annunciators = vs
                    .annunciators
                    .as_ref()
                    .map(|a| AnnunciatorSummary {
                        pwr_warn: a.pwr >= 3,
                        wpn_warn: a.wpn >= 3,
                        thr_warn: a.thr >= 3,
                        shld_warn: a.shld >= 3,
                        cool_warn: a.cool >= 3,
                        qdrv_warn: a.qdrv >= 3,
                        radr_warn: a.radr >= 3,
                        prox_warn: a.prox >= 3,
                        hit_warn: a.hit >= 3,
                        misl_warn: a.misl >= 3,
                        pwr_state: clamp_state(a.pwr),
                        wpn_state: clamp_state(a.wpn),
                        thr_state: clamp_state(a.thr),
                        shld_state: clamp_state(a.shld),
                        cool_state: clamp_state(a.cool),
                        qdrv_state: clamp_state(a.qdrv),
                        radr_state: clamp_state(a.radr),
                        prox_state: clamp_state(a.prox),
                        hit_state: clamp_state(a.hit),
                        misl_state: clamp_state(a.misl),
                    })
                    .unwrap_or_default();
                let (under_fire, missile_warning) =
                    (annunciators.hit_warn, annunciators.misl_warn);

                let instruments = vs
                    .flight
                    .as_ref()
                    .and_then(|f| f.instruments.as_ref())
                    .map(|inst| FlightInstrumentsTelemetry {
                        speed_ms: inst.speed,
                        hydrogen_fuel: inst.hydrogen_fuel.clamp(0.0, 1.0),
                        quantum_fuel: inst.quantum_fuel.map(|q| q.clamp(0.0, 1.0)),
                        g_force_current: inst.g_meter.as_ref().map(|g| g.current),
                        g_force_peak: inst.g_meter.as_ref().map(|g| g.max),
                        boost_engaged: inst.boost.as_ref().is_some_and(|b| b.engaged),
                        boost_reserves: inst
                            .boost
                            .as_ref()
                            .map(|b| b.reserves.clamp(0.0, 1.0))
                            .unwrap_or(1.0),
                        boost_critical: inst.boost.as_ref().is_some_and(|b| b.critical),
                        altitude_m: inst.altitude,
                        radar_altitude_m: inst.radar_altitude,
                        vertical_speed_ms: inst.vertical_speed_indicator,
                        atmospheric_density: inst.atmospheric_density,
                        heading_deg: inst.heading,
                    });

                let deploy_bool = |v: Option<i32>| -> Option<bool> {
                    v.and_then(|raw| VehicleComponentDeploymentState::try_from(raw).ok())
                        .and_then(|st| match st {
                            VehicleComponentDeploymentState::Deployed
                            | VehicleComponentDeploymentState::Deploying => Some(true),
                            VehicleComponentDeploymentState::Retracted
                            | VehicleComponentDeploymentState::Retracting => Some(false),
                            _ => None,
                        })
                };
                let flight_state = vs.flight.as_ref().and_then(|f| f.state.as_ref());
                let flight_settings = vs.flight.as_ref().and_then(|f| f.settings.as_ref());
                let systems = FlightSystemsTelemetry {
                    gear_deployed: deploy_bool(flight_state.and_then(|s| s.gear)),
                    vtol_deployed: deploy_bool(flight_state.and_then(|s| s.vtol)),
                    doors_open: vs.doors.as_ref().and_then(|d| {
                        match DoorOpenState::try_from(d.open_state).ok() {
                            Some(DoorOpenState::Opened) => Some(true),
                            Some(DoorOpenState::Closed) => Some(false),
                            _ => None,
                        }
                    }),
                    doors_locked: vs.doors.as_ref().and_then(|d| {
                        match DoorLockState::try_from(d.lock_state).ok() {
                            Some(DoorLockState::Locked) => Some(true),
                            Some(DoorLockState::Unlocked) => Some(false),
                            _ => None,
                        }
                    }),
                    lights_enabled: vs.lights_enabled,
                    coupled: flight_settings
                        .and_then(|s| s.ifcs_coupled.as_ref())
                        .map(|a| a.active),
                    cruise_mode: flight_settings
                        .and_then(|s| s.ifcs_cruise_mode.as_ref())
                        .map(|a| a.active),
                    speed_limiter: flight_settings
                        .and_then(|s| s.ifcs_speed_limiter.as_ref())
                        .map(|a| a.active),
                    g_safe: flight_settings
                        .and_then(|s| s.ifcs_g_safe.as_ref())
                        .map(|a| a.active),
                    power_engines: vs.power.as_ref().map(|p| p.engines),
                    power_weapons: vs.power.as_ref().map(|p| p.weapons),
                    power_shields: vs.power.as_ref().map(|p| p.shield_generators),
                };

                let kind = match VehicleType::try_from(vs.r#type).ok() {
                    Some(VehicleType::Spaceship) => VehicleKind::Spaceship,
                    Some(VehicleType::Ground) => VehicleKind::Ground,
                    Some(VehicleType::Gravlev) => VehicleKind::Gravlev,
                    Some(VehicleType::Boat) => VehicleKind::Boat,
                    _ => VehicleKind::Unknown,
                };

                let quantum = vs.quantum_travel.as_ref().map(|qt| {
                    let q_state = match QuantumTravelState::try_from(qt.state).ok() {
                        Some(QuantumTravelState::Off) => QuantumState::Off,
                        Some(QuantumTravelState::Idle) => QuantumState::Idle,
                        Some(QuantumTravelState::Aligning) => QuantumState::Aligning,
                        Some(QuantumTravelState::Traveling) => QuantumState::Traveling,
                        Some(QuantumTravelState::Cooldown) => QuantumState::Cooldown,
                        _ => QuantumState::Unknown,
                    };
                    let destination = qt
                        .destination
                        .as_ref()
                        .map(|d| {
                            let disp = d.display_name.trim();
                            if disp.is_empty() {
                                d.id.trim().to_string()
                            } else {
                                disp.to_string()
                            }
                        })
                        .filter(|s| !s.is_empty());
                    QuantumTelemetry {
                        state: q_state,
                        spool_ratio: qt.spool_ratio.clamp(0.0, 1.0),
                        calibration_ratio: qt.calibration_ratio.clamp(0.0, 1.0),
                        destination,
                        eta_seconds: qt.eta_seconds.filter(|s| *s >= 0.0),
                        remaining_distance_m: qt.remaining_distance_m.filter(|d| *d >= 0.0),
                    }
                });

                let vehicle = VehicleTelemetry {
                    display_name: vs.name.trim().to_string(),
                    class_name: vs.class_name.trim().to_string(),
                    manufacturer: vs.manufacturer.trim().to_string(),
                    kind,
                    is_landed,
                    master_mode,
                    quantum_spooled,
                    quantum,
                    health: vs.health,
                    shields_level: vs.shields.as_ref().map(|s| s.level),
                    shield_faces: vs
                        .shields
                        .as_ref()
                        .map(|s| s.faces.iter().map(|f| f.clamp(0.0, 1.0)).collect())
                        .unwrap_or_default(),
                    instruments,
                    systems,
                    annunciators,
                    under_fire,
                    missile_warning,
                };
                self.last_vehicle = Some(vehicle.clone());
                self.vehicle = Some(vehicle);
            } else {
                self.vehicle = None;
            }
        } else {
            self.vehicle = None;
        }

        self.weapons = frame.weapons.as_ref().map(|wf| {
            let mut decoy_count = 0u32;
            let mut noise_count = 0u32;
            for cm in &wf.countermeasures {
                match CountermeasureType::try_from(cm.r#type).ok() {
                    Some(CountermeasureType::Decoy) => decoy_count = decoy_count.saturating_add(cm.amount),
                    Some(CountermeasureType::Noise) => noise_count = noise_count.saturating_add(cm.amount),
                    _ => {}
                }
            }
            WeaponsTelemetry {
                preset_name: wf.preset_name.trim().to_string(),
                weapons: wf
                    .weapons
                    .iter()
                    .map(|w| WeaponItemTelemetry {
                        name: w.name.trim().to_string(),
                        is_powered: w.is_powered,
                        ready_to_fire: w.ready_to_fire,
                        in_preset: w.contained_in_preset,
                    })
                    .collect(),
                decoy_count,
                noise_count,
                gimbals_locked: wf.settings.as_ref().is_some_and(|s| s.gimbals_locked),
                staggered_fire: wf.settings.as_ref().is_some_and(|s| s.staggered_fire),
            }
        });
    }
}

// --- Hintergrund-Client (basiert auf offizieller sc-telemetry-client Crate) ---

#[derive(Clone, PartialEq, Eq)]
struct ClientConfig {
    enabled: bool,
    host: String,
    port: u16,
    passphrase: Option<String>,
}

pub struct TelemetryClient {
    config: Arc<Mutex<ClientConfig>>,
    config_dirty: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
    wake: Arc<Notify>,
    connection_state: Arc<Mutex<TelemetryConnectionState>>,
    snapshot: Arc<Mutex<Option<TelemetrySnapshot>>>,
    balance_events: Arc<Mutex<Vec<BalanceSample>>>,
    handle: Option<JoinHandle<()>>,
}

impl TelemetryClient {
    pub fn start(
        initially_enabled: bool,
        host: String,
        port: u16,
        passphrase: Option<String>,
    ) -> Self {
        Self::start_with_recording(initially_enabled, host, port, passphrase, false)
    }

    pub fn start_with_recording(
        initially_enabled: bool,
        host: String,
        port: u16,
        passphrase: Option<String>,
        record_balance_events: bool,
    ) -> Self {
        let initial_state = if !initially_enabled {
            TelemetryConnectionState::Disabled
        } else if validate_telemetry_host(&host).is_err() {
            TelemetryConnectionState::InvalidHost
        } else if passphrase.as_deref().unwrap_or("").trim().is_empty() {
            TelemetryConnectionState::MissingPassphrase
        } else {
            TelemetryConnectionState::Connecting
        };

        let config = Arc::new(Mutex::new(ClientConfig {
            enabled: initially_enabled,
            host,
            port: normalize_port(port),
            passphrase,
        }));
        let config_dirty = Arc::new(AtomicBool::new(true));
        let shutdown = Arc::new(AtomicBool::new(false));
        let wake = Arc::new(Notify::new());
        let connection_state = Arc::new(Mutex::new(initial_state));
        let snapshot = Arc::new(Mutex::new(None));
        let balance_events = Arc::new(Mutex::new(Vec::new()));

        let c_config = Arc::clone(&config);
        let c_dirty = Arc::clone(&config_dirty);
        let c_shutdown = Arc::clone(&shutdown);
        let c_wake = Arc::clone(&wake);
        let c_conn_state = Arc::clone(&connection_state);
        let c_snapshot = Arc::clone(&snapshot);
        let c_balance_events = Arc::clone(&balance_events);

        let handle = thread::spawn(move || {
            let Ok(rt) = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
            else {
                return;
            };
            rt.block_on(run_telemetry_supervisor(
                c_config,
                c_dirty,
                c_shutdown,
                c_wake,
                c_conn_state,
                c_snapshot,
                record_balance_events,
                c_balance_events,
            ));
        });

        Self {
            config,
            config_dirty,
            shutdown,
            wake,
            connection_state,
            snapshot,
            balance_events,
            handle: Some(handle),
        }
    }

    pub fn drain_balance_events(&self) -> Vec<BalanceSample> {
        let Ok(mut guard) = self.balance_events.lock() else {
            return Vec::new();
        };
        std::mem::take(&mut *guard)
    }

    pub fn reconfigure(
        &self,
        enabled: bool,
        host: String,
        port: u16,
        passphrase: Option<String>,
    ) {
        let next = ClientConfig {
            enabled,
            host,
            port: normalize_port(port),
            passphrase,
        };
        let mut changed = false;
        if let Ok(mut guard) = self.config.lock() {
            if *guard != next {
                *guard = next;
                self.config_dirty.store(true, Ordering::SeqCst);
                changed = true;
            }
        }
        if !enabled {
            if let Ok(mut guard) = self.snapshot.lock() {
                *guard = None;
            }
            set_conn_state(&self.connection_state, TelemetryConnectionState::Disabled);
        }
        if changed {
            self.wake.notify_one();
        }
    }

    pub fn connection_state(&self) -> TelemetryConnectionState {
        self.connection_state
            .lock()
            .map(|g| *g)
            .unwrap_or(TelemetryConnectionState::Disconnected)
    }

    pub fn latest(&self) -> Option<TelemetrySnapshot> {
        let guard = self.snapshot.lock().ok()?;
        guard.as_ref().filter(|s| s.is_fresh()).cloned()
    }
}

impl Drop for TelemetryClient {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        self.wake.notify_one();
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

fn normalize_port(port: u16) -> u16 {
    if port < 1024 {
        DEFAULT_TELEMETRY_PORT
    } else {
        port
    }
}

fn set_conn_state(slot: &Mutex<TelemetryConnectionState>, state: TelemetryConnectionState) {
    if let Ok(mut g) = slot.lock() {
        *g = state;
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct PersistedSessionEconomy {
    sc_pid: u32,
    sc_start_ts: Option<i64>,
    initial_uec_balance: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    remote_host: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_seen_ts: Option<i64>,
}

#[cfg(not(test))]
fn session_economy_path() -> Option<PathBuf> {
    config::appdata_dir().map(|dir| dir.join(SESSION_ECONOMY_FILE_NAME))
}

fn resolve_or_store_session_baseline_at(
    path: &Path,
    proc_info: StarCitizenProcess,
    current_balance: i64,
) -> i64 {
    let sc_start_ts = proc_info.start_timestamp();
    if let Ok(raw) = fs::read_to_string(path) {
        if let Ok(saved) = serde_json::from_str::<PersistedSessionEconomy>(&raw) {
            if saved.sc_pid == proc_info.pid
                && saved.sc_start_ts == sc_start_ts
                && saved.initial_uec_balance > 0
            {
                return saved.initial_uec_balance;
            }
        }
    }

    let record = PersistedSessionEconomy {
        sc_pid: proc_info.pid,
        sc_start_ts,
        initial_uec_balance: current_balance,
        remote_host: None,
        last_seen_ts: None,
    };
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = fs::create_dir_all(parent);
        }
    }
    if let Ok(serialized) = serde_json::to_string_pretty(&record) {
        let _ = fs::write(path, serialized);
    }
    current_balance
}

fn resolve_or_store_remote_session_baseline_at(
    path: &Path,
    remote_host: &str,
    now_unix: i64,
    current_balance: i64,
) -> i64 {
    let mut baseline = current_balance;
    if let Ok(raw) = fs::read_to_string(path) {
        if let Ok(saved) = serde_json::from_str::<PersistedSessionEconomy>(&raw) {
            let host_matches = saved
                .remote_host
                .as_deref()
                .is_some_and(|h| h.eq_ignore_ascii_case(remote_host));
            let within_gap = saved
                .last_seen_ts
                .is_some_and(|ts| (now_unix - ts).abs() <= REMOTE_SESSION_BASELINE_GAP_SECS);
            if saved.sc_pid == 0 && host_matches && within_gap && saved.initial_uec_balance > 0 {
                baseline = saved.initial_uec_balance;
            }
        }
    }

    let record = PersistedSessionEconomy {
        sc_pid: 0,
        sc_start_ts: None,
        initial_uec_balance: baseline,
        remote_host: Some(remote_host.to_string()),
        last_seen_ts: Some(now_unix),
    };
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            let _ = fs::create_dir_all(parent);
        }
    }
    if let Ok(serialized) = serde_json::to_string_pretty(&record) {
        let _ = fs::write(path, serialized);
    }
    baseline
}

fn resolve_session_uec_baseline(
    current_balance: i64,
    in_memory_baseline: &mut Option<i64>,
    remote_host: Option<&str>,
) -> i64 {
    #[cfg(not(test))]
    if let Some(host) = remote_host {
        if let Some(path) = session_economy_path() {
            let baseline = resolve_or_store_remote_session_baseline_at(
                &path,
                host,
                Utc::now().timestamp(),
                current_balance,
            );
            *in_memory_baseline = Some(baseline);
            return baseline;
        }
        return *in_memory_baseline.get_or_insert(current_balance);
    }

    #[cfg(not(test))]
    if let (Some(path), Some(proc_info)) = (session_economy_path(), find_star_citizen_process()) {
        let baseline = resolve_or_store_session_baseline_at(&path, proc_info, current_balance);
        *in_memory_baseline = Some(baseline);
        return baseline;
    }

    let _ = remote_host;
    *in_memory_baseline.get_or_insert(current_balance)
}

enum SessionOutcome {
    Interrupted,
    Unauthenticated,
    Ended,
}

fn activity_label(mode: OperatorMode) -> Option<String> {
    let s = match mode {
        OperatorMode::Mining => "Mining",
        OperatorMode::Salvage => "Salvage",
        OperatorMode::Scanning => "Scanning",
        OperatorMode::Turret => "Turret",
        OperatorMode::Missile => "Missile",
        OperatorMode::Refuel => "Refuel",
        OperatorMode::Combat => "Combat",
        OperatorMode::Flight
        | OperatorMode::QuantumNavigation
        | OperatorMode::Inactive
        | OperatorMode::Unknown => return None,
    };
    Some(s.to_string())
}

fn vehicle_context_label(snap: &TelemetrySnapshot) -> Option<String> {
    let v = snap.vehicle.as_ref().or(snap.last_vehicle.as_ref())?;
    if !v.display_name.trim().is_empty() && !v.display_name.contains('_') {
        Some(v.display_name.trim().to_string())
    } else if !v.class_name.trim().is_empty() {
        Some(prettify_vehicle_class(&v.class_name))
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_lossless_session(
    addr: &str,
    remote_host: Option<&str>,
    passphrase: &Passphrase,
    config_dirty: &AtomicBool,
    shutdown: &AtomicBool,
    wake: &Notify,
    connection_state: &Mutex<TelemetryConnectionState>,
    snapshot: &Mutex<Option<TelemetrySnapshot>>,
    session_initial_uec: &mut Option<i64>,
    record_balance_events: bool,
    balance_events: &Mutex<Vec<BalanceSample>>,
    connected_at: &mut Option<Instant>,
) -> SessionOutcome {
    let link = tokio::select! {
        biased;
        _ = wake.notified() => {
            if shutdown.load(Ordering::SeqCst) || config_dirty.load(Ordering::SeqCst) {
                return SessionOutcome::Interrupted;
            }
            match connect(addr, Some(passphrase)).await {
                Ok(l) => l,
                Err(ClientError::Unauthenticated) => return SessionOutcome::Unauthenticated,
                Err(_) => return SessionOutcome::Ended,
            }
        }
        res = connect(addr, Some(passphrase)) => match res {
            Ok(l) => l,
            Err(ClientError::Unauthenticated) => return SessionOutcome::Unauthenticated,
            Err(_) => return SessionOutcome::Ended,
        }
    };

    let probe = tokio::select! {
        biased;
        _ = wake.notified() => {
            if shutdown.load(Ordering::SeqCst) || config_dirty.load(Ordering::SeqCst) {
                return SessionOutcome::Interrupted;
            }
            list_triggerable_actions(&link).await
        }
        res = list_triggerable_actions(&link) => res,
    };

    match probe {
        Ok(_) => {}
        Err(ClientError::Unauthenticated) => return SessionOutcome::Unauthenticated,
        Err(_) => return SessionOutcome::Ended,
    }

    let mut client = service_client(&link);
    let stream_res = tokio::select! {
        biased;
        _ = wake.notified() => {
            if shutdown.load(Ordering::SeqCst) || config_dirty.load(Ordering::SeqCst) {
                return SessionOutcome::Interrupted;
            }
            client.telemetry_stream(TelemetryStreamRequest {}).await
        }
        res = client.telemetry_stream(TelemetryStreamRequest {}) => res,
    };

    let mut grpc_stream = match stream_res {
        Ok(resp) => resp.into_inner(),
        Err(status) => {
            return match ClientError::from(status) {
                ClientError::Unauthenticated => SessionOutcome::Unauthenticated,
                _ => SessionOutcome::Ended,
            };
        }
    };

    set_conn_state(connection_state, TelemetryConnectionState::Connected);
    *connected_at = Some(Instant::now());

    let mut local_state = TelemetrySnapshot::default();
    let mut contract_latch = ContractLatch::default();
    let mut last_sequence: Option<u64> = None;
    let mut baseline_resolved = false;
    let mut last_recorded_balance: Option<i64> = None;
    let mut last_heartbeat_at: Option<Instant> = None;
    let mut recent_contract: Option<(String, Instant)> = None;

    // Verlustfreie Verarbeitung jedes einzelnen gRPC-Frames (kein watch-Channel-Overwrite)
    loop {
        if shutdown.load(Ordering::SeqCst) || config_dirty.load(Ordering::SeqCst) {
            return SessionOutcome::Interrupted;
        }

        tokio::select! {
            biased;
            _ = wake.notified() => {
                if shutdown.load(Ordering::SeqCst) || config_dirty.load(Ordering::SeqCst) {
                    return SessionOutcome::Interrupted;
                }
            }
            msg = grpc_stream.message() => {
                match msg {
                    Ok(Some(frame)) => {
                        let seq = frame.header.as_ref().map(|h| h.sequence);
                        let is_new = match (seq, last_sequence) {
                            (Some(s), Some(prev)) => s != prev,
                            _ => true,
                        };
                        if is_new {
                            last_sequence = seq;
                            local_state.apply_frame(&frame, &mut contract_latch);
                            if let Some(ref c) = local_state.contract {
                                recent_contract = Some((c.title.clone(), Instant::now()));
                            }
                            if !baseline_resolved {
                                if let Some(cur_balance) = local_state.uec_balance {
                                    let baseline = resolve_session_uec_baseline(
                                        cur_balance,
                                        session_initial_uec,
                                        remote_host,
                                    );
                                    local_state.initial_uec_balance = Some(baseline);
                                    baseline_resolved = true;
                                }
                            }
                            let frame_uec_balance = frame
                                .actor
                                .as_ref()
                                .and_then(|a| a.state.as_ref())
                                .map(|s| s.uec_balance);
                            if record_balance_events
                                && local_state.game_state == GameSessionState::InGame
                                && local_state
                                    .game_mode
                                    .as_deref()
                                    .is_none_or(|m| !m.starts_with("EA_"))
                            {
                                if let Some(cur_balance) =
                                    frame_uec_balance.filter(|&b| b > 0)
                                {
                                    let balance_changed = last_recorded_balance != Some(cur_balance);
                                    let heartbeat_due = last_heartbeat_at
                                        .is_none_or(|t| t.elapsed() >= Duration::from_secs(30));
                                    if balance_changed || heartbeat_due {
                                        let contract = local_state
                                            .contract
                                            .as_ref()
                                            .map(|c| c.title.clone())
                                            .or_else(|| {
                                                recent_contract.as_ref().and_then(|(title, at)| {
                                                    (at.elapsed() <= Duration::from_secs(15))
                                                        .then(|| title.clone())
                                                })
                                            });
                                        let sample = BalanceSample {
                                            timestamp_unix: Utc::now().timestamp(),
                                            balance: cur_balance,
                                            player_name: local_state.player_name.clone(),
                                            location: local_state
                                                .location
                                                .as_ref()
                                                .map(|l| l.full_path()),
                                            ship: vehicle_context_label(&local_state),
                                            contract,
                                            activity: activity_label(local_state.operator_mode),
                                        };
                                        if let Ok(mut q) = balance_events.lock() {
                                            q.push(sample);
                                        }
                                        last_recorded_balance = Some(cur_balance);
                                        last_heartbeat_at = Some(Instant::now());
                                    }
                                }
                            }
                        } else {
                            local_state.updated_at = Instant::now();
                        }
                        if let Ok(mut g) = snapshot.lock() {
                            *g = Some(local_state.clone());
                        }
                    }
                    Ok(None) => return SessionOutcome::Ended,
                    Err(status) => {
                        return match ClientError::from(status) {
                            ClientError::Unauthenticated => SessionOutcome::Unauthenticated,
                            _ => SessionOutcome::Ended,
                        };
                    }
                }
            }
        }
    }
}

#[allow(clippy::too_many_arguments)]
async fn run_telemetry_supervisor(
    config: Arc<Mutex<ClientConfig>>,
    config_dirty: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
    wake: Arc<Notify>,
    connection_state: Arc<Mutex<TelemetryConnectionState>>,
    snapshot: Arc<Mutex<Option<TelemetrySnapshot>>>,
    record_balance_events: bool,
    balance_events: Arc<Mutex<Vec<BalanceSample>>>,
) {
    while !shutdown.load(Ordering::SeqCst) {
        config_dirty.store(false, Ordering::SeqCst);
        if let Ok(mut g) = snapshot.lock() {
            *g = None;
        }

        let cfg = config
            .lock()
            .map(|g| g.clone())
            .unwrap_or(ClientConfig {
                enabled: false,
                host: DEFAULT_TELEMETRY_HOST.to_string(),
                port: DEFAULT_TELEMETRY_PORT,
                passphrase: None,
            });

        if !cfg.enabled {
            set_conn_state(&connection_state, TelemetryConnectionState::Disabled);
            while !shutdown.load(Ordering::SeqCst) && !config_dirty.load(Ordering::SeqCst) {
                wake.notified().await;
            }
            continue;
        }

        let Ok(valid_host) = validate_telemetry_host(&cfg.host) else {
            set_conn_state(&connection_state, TelemetryConnectionState::InvalidHost);
            while !shutdown.load(Ordering::SeqCst) && !config_dirty.load(Ordering::SeqCst) {
                wake.notified().await;
            }
            continue;
        };

        let Some(parsed) = cfg
            .passphrase
            .as_deref()
            .and_then(|raw| Passphrase::parse(raw).ok().flatten())
        else {
            set_conn_state(
                &connection_state,
                TelemetryConnectionState::MissingPassphrase,
            );
            while !shutdown.load(Ordering::SeqCst) && !config_dirty.load(Ordering::SeqCst) {
                wake.notified().await;
            }
            continue;
        };

        let addr = format_telemetry_addr(&valid_host, cfg.port);
        let remote_host_key = (!is_loopback_host(&valid_host)).then_some(valid_host.as_str());
        let mut attempt: u32 = 0;
        let mut session_initial_uec: Option<i64> = None;

        while !shutdown.load(Ordering::SeqCst) && !config_dirty.load(Ordering::SeqCst) {
            set_conn_state(&connection_state, TelemetryConnectionState::Connecting);
            let mut connected_at: Option<Instant> = None;

            match run_lossless_session(
                &addr,
                remote_host_key,
                &parsed,
                &config_dirty,
                &shutdown,
                &wake,
                &connection_state,
                &snapshot,
                &mut session_initial_uec,
                record_balance_events,
                &balance_events,
                &mut connected_at,
            )
            .await
            {
                SessionOutcome::Interrupted => break,
                SessionOutcome::Unauthenticated => {
                    set_conn_state(&connection_state, TelemetryConnectionState::Unauthenticated);
                    // Bei abgelehnter Passphrase nicht weiter pollen, bis neu konfiguriert wird
                    while !shutdown.load(Ordering::SeqCst) && !config_dirty.load(Ordering::SeqCst) {
                        wake.notified().await;
                    }
                    break;
                }
                SessionOutcome::Ended => {
                    set_conn_state(&connection_state, TelemetryConnectionState::Disconnected);
                    if let Ok(mut g) = snapshot.lock() {
                        if g.as_ref().is_some_and(|s| !s.is_fresh()) {
                            *g = None;
                        }
                    }
                }
            }

            // Ein fehlgeschlagener Connect/Probe (z. B. unter Windows) darf den Backoff nicht zurücksetzen.
            if connected_at.is_some_and(|at| at.elapsed() >= BACKOFF_MIN) {
                attempt = 0;
            }
            let delay = retry_delay(attempt, tokio::time::Instant::now(), None);
            attempt = attempt.saturating_add(1);

            tokio::select! {
                biased;
                _ = wake.notified() => {}
                _ = tokio::time::sleep(delay) => {}
            }
        }
    }
}

// --- Einmaliger Verbindungstest für das Einstellungsfenster ---

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TelemetryTestOutcome {
    Connected { action_count: usize },
    InvalidHost,
    InvalidPassphraseFormat,
    MissingPassphrase,
    Unauthenticated,
    Unreachable,
    OtherError(String),
}

pub fn test_connection_blocking(
    host: &str,
    port: u16,
    raw_passphrase: &str,
) -> TelemetryTestOutcome {
    let valid_host = match validate_telemetry_host(host) {
        Ok(h) => h,
        Err(_) => return TelemetryTestOutcome::InvalidHost,
    };

    let parsed = match Passphrase::parse(raw_passphrase) {
        Ok(Some(p)) => p,
        Ok(None) => return TelemetryTestOutcome::MissingPassphrase,
        Err(_) => return TelemetryTestOutcome::InvalidPassphraseFormat,
    };

    let Ok(rt) = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    else {
        return TelemetryTestOutcome::OtherError("Tokio Runtime konnte nicht gestartet werden.".to_string());
    };

    let addr = format_telemetry_addr(&valid_host, port);
    rt.block_on(async move {
        let link = match connect(&addr, Some(&parsed)).await {
            Ok(l) => l,
            Err(ClientError::InvalidEndpoint { .. }) => {
                return TelemetryTestOutcome::InvalidHost;
            }
            Err(ClientError::Unauthenticated { .. }) => {
                return TelemetryTestOutcome::Unauthenticated;
            }
            Err(ClientError::Connect { .. }) => {
                return TelemetryTestOutcome::Unreachable;
            }
            Err(e) => {
                return TelemetryTestOutcome::OtherError(e.to_string());
            }
        };

        match list_triggerable_actions(&link).await {
            Ok(actions) => TelemetryTestOutcome::Connected {
                action_count: actions.len(),
            },
            Err(ClientError::InvalidEndpoint { .. }) => TelemetryTestOutcome::InvalidHost,
            Err(ClientError::Unauthenticated { .. }) => TelemetryTestOutcome::Unauthenticated,
            Err(ClientError::Connect { .. }) => TelemetryTestOutcome::Unreachable,
            Err(e) => TelemetryTestOutcome::OtherError(e.to_string()),
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use sc_telemetry_mock::MockServer;
    use sc_telemetry_proto::v1::{
        ActorContract, ActorFrame, ActorLocation, ActorState, ActorVitals, ContractDetails,
        ContractObjective, EventsFrame, FrameHeader, GameEvent, GameFrame, Gauge, LocationName,
        VehicleAnnunciator, VehicleFlight, VehicleFlightState, VehicleFrame,
        VehicleMasterModeState, VehicleQuantumTravel, VehicleShields, VehicleState,
    };

    fn rich_sample_frame(seq: u64) -> TelemetryStreamResponse {
        TelemetryStreamResponse {
            header: Some(FrameHeader {
                sequence: seq,
                game_time_unix_ms: 1_700_000_000_000,
            }),
            game: Some(GameFrame {
                state: GameState::InGame as i32,
                menu_open: false,
                game_mode: "SC_Default".to_string(),
                debug: None,
            }),
            vehicle: Some(VehicleFrame {
                state: Some(VehicleState {
                    name: "Aegis Gladius".to_string(),
                    class_name: "AEGS_Gladius".to_string(),
                    manufacturer: "Aegis Dynamics".to_string(),
                    r#type: VehicleType::Spaceship as i32,
                    lights_enabled: false,
                    doors: None,
                    annunciators: Some(VehicleAnnunciator {
                        hit: 4,
                        misl: 1,
                        ..Default::default()
                    }),
                    flight: Some(VehicleFlight {
                        state: Some(VehicleFlightState {
                            is_landed: false,
                            ..Default::default()
                        }),
                        ..Default::default()
                    }),
                    power: None,
                    shields: Some(VehicleShields {
                        level: 0.72,
                        faces: vec![],
                    }),
                    health: Some(0.95),
                    master_mode: Some(VehicleMasterModeState {
                        mode: VehicleMasterMode::Navigation as i32,
                        spooled: true,
                    }),
                    quantum_travel: Some(VehicleQuantumTravel {
                        state: QuantumTravelState::Traveling as i32,
                        spool_ratio: 1.0,
                        calibration_ratio: 1.0,
                        destination: Some(LocationName {
                            id: "Stanton4".to_string(),
                            display_name: "microTech".to_string(),
                        }),
                        eta_seconds: Some(92.0),
                        remaining_distance_m: Some(12_400_000_000.0),
                    }),
                }),
            }),
            events: None,
            actor: Some(ActorFrame {
                vitals: Some(ActorVitals {
                    health: Some(Gauge {
                        current: 100.0,
                        max: 100.0,
                    }),
                    oxygen: Some(Gauge {
                        current: 95.0,
                        max: 100.0,
                    }),
                    ..Default::default()
                }),
                state: Some(ActorState {
                    locomotion: ActorLocomotionState::Seated as i32,
                    crew_role: ActorCrewRole::Pilot as i32,
                    seat_name: "PilotSeat".to_string(),
                    uec_balance: 4_200_000,
                    operator_mode: Some(ActorOperatorMode::QuantumNavigation as i32),
                    location: Some(ActorLocation {
                        hierarchy: vec![
                            LocationName {
                                id: "Stanton".to_string(),
                                display_name: "Stanton".to_string(),
                            },
                            LocationName {
                                id: "Crusader".to_string(),
                                display_name: "Crusader".to_string(),
                            },
                            LocationName {
                                id: "Orison".to_string(),
                                display_name: "Orison".to_string(),
                            },
                        ],
                        jurisdiction: Some(LocationName {
                            id: "Crusader".to_string(),
                            display_name: "Crusader".to_string(),
                        }),
                        armistice_zone: true,
                    }),
                    tracked_contract: Some(ActorContract {
                        revision: 1,
                        details: Some(ContractDetails {
                            contract_id: "bounty_1".to_string(),
                            title: "VLRT Bounty Target".to_string(),
                            giver_name: "Bounty Hunters Guild".to_string(),
                            current_objective: Some(ContractObjective {
                                text: "Neutralize target near Yela".to_string(),
                            }),
                            objectives_completed: 1,
                            objectives_total: 2,
                            ends_at_unix_ms: None,
                        }),
                    }),
                    crime_stat: 2,
                    player_name: "CmdrTest".to_string(),
                }),
                environment: None,
            }),
            ..Default::default()
        }
    }

    #[test]
    fn applies_full_sdk_frame_and_latches_contract() {
        let mut snap = TelemetrySnapshot::default();
        let mut latch = ContractLatch::default();

        snap.apply_frame(&rich_sample_frame(1), &mut latch);

        assert_eq!(snap.game_state, GameSessionState::InGame);
        assert_eq!(snap.player_name.as_deref(), Some("CmdrTest"));
        assert_eq!(snap.locomotion, LocomotionState::Seated);
        assert_eq!(snap.crew_role, CrewRole::Pilot);
        assert_eq!(snap.operator_mode, OperatorMode::QuantumNavigation);
        assert_eq!(snap.crime_stat, 2);
        assert_eq!(snap.uec_balance, Some(4_200_000));

        let loc = snap.location.as_ref().expect("location present");
        assert_eq!(loc.system(), Some("Stanton"));
        assert_eq!(loc.leaf(), Some("Orison"));
        assert!(loc.armistice_zone);

        let contract = snap.contract.as_ref().expect("contract present");
        assert_eq!(contract.title, "VLRT Bounty Target");
        assert_eq!(contract.objectives_completed, 1);
        assert_eq!(contract.objectives_total, 2);

        let v = snap.vehicle.as_ref().expect("vehicle present");
        assert_eq!(v.display_name, "Aegis Gladius");
        assert_eq!(v.master_mode, MasterMode::Nav);
        assert!(v.under_fire);
        assert!(!v.missile_warning);
        let qt = v.quantum.as_ref().expect("quantum present");
        assert_eq!(qt.state, QuantumState::Traveling);
        assert_eq!(qt.destination.as_deref(), Some("microTech"));

        // Zweiter Frame ohne ContractDetails (nur gleiche Revision) -> Vertrag bleibt erhalten
        let mut frame2 = rich_sample_frame(2);
        frame2.actor.as_mut().unwrap().state.as_mut().unwrap().tracked_contract =
            Some(ActorContract {
                revision: 1,
                details: None,
            });
        snap.apply_frame(&frame2, &mut latch);
        assert_eq!(
            snap.contract.as_ref().map(|c| c.title.as_str()),
            Some("VLRT Bounty Target")
        );
    }

    #[test]
    fn tracks_downed_and_respawn_events() {
        let mut snap = TelemetrySnapshot::default();
        let mut latch = ContractLatch::default();

        snap.apply_frame(
            &TelemetryStreamResponse {
                events: Some(EventsFrame {
                    events: vec![GameEvent {
                        r#type: GameEventType::ActorDowned as i32,
                    }],
                }),
                ..Default::default()
            },
            &mut latch,
        );
        assert!(snap.is_downed);

        snap.apply_frame(
            &TelemetryStreamResponse {
                events: Some(EventsFrame {
                    events: vec![GameEvent {
                        r#type: GameEventType::ActorRespawn as i32,
                    }],
                }),
                ..Default::default()
            },
            &mut latch,
        );
        assert!(!snap.is_downed);
    }

    #[tokio::test]
    async fn mock_server_auth_and_stream_work_end_to_end() {
        let mock = MockServer::builder()
            .frames(vec![rich_sample_frame(1), rich_sample_frame(2)])
            .passphrase("my-secret-passphrase")
            .start()
            .await;

        let port = mock.addr().port();

        // Falscher Passphrase -> Unauthenticated
        let bad = tokio::task::spawn_blocking(move || {
            test_connection_blocking("127.0.0.1", port, "wrong-pass")
        })
        .await
        .unwrap();
        assert_eq!(bad, TelemetryTestOutcome::Unauthenticated);

        // Korrekter Passphrase -> Connected
        let good = tokio::task::spawn_blocking(move || {
            test_connection_blocking("127.0.0.1", port, "my-secret-passphrase")
        })
        .await
        .unwrap();
        assert!(matches!(good, TelemetryTestOutcome::Connected { .. }));

        // Localhost alias -> Connected
        let good_lh = tokio::task::spawn_blocking(move || {
            test_connection_blocking("localhost", port, "my-secret-passphrase")
        })
        .await
        .unwrap();
        assert!(matches!(good_lh, TelemetryTestOutcome::Connected { .. }));

        // Ungültiger Host -> InvalidHost
        let invalid = tokio::task::spawn_blocking(move || {
            test_connection_blocking("192.168.1.50:2942", port, "my-secret-passphrase")
        })
        .await
        .unwrap();
        assert_eq!(invalid, TelemetryTestOutcome::InvalidHost);

        // Nicht erreichbarer Port -> Unreachable
        let unreachable_port = {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            listener.local_addr().unwrap().port()
        };
        let unreachable = tokio::task::spawn_blocking(move || {
            test_connection_blocking("127.0.0.1", unreachable_port, "my-secret-passphrase")
        })
        .await
        .unwrap();
        assert_eq!(unreachable, TelemetryTestOutcome::Unreachable);
    }

    #[test]
    fn actor_downed_not_cleared_by_same_frame_high_hp_and_recovers_on_revive() {
        let mut snap = TelemetrySnapshot::default();
        let mut latch = ContractLatch::default();

        // ActorDowned trifft ein, waehrend HP im selben Frame noch > 50% ist
        let mut downed_frame = rich_sample_frame(1);
        downed_frame.events = Some(EventsFrame {
            events: vec![GameEvent {
                r#type: GameEventType::ActorDowned as i32,
            }],
        });
        snap.apply_frame(&downed_frame, &mut latch);
        assert!(snap.is_downed);
        assert_eq!(snap.vital_state, ActorVitalState::Incapacitated);

        // Naechster Frame sofort danach (noch < 3s, HP noch nicht auf 0 aktualisiert)
        snap.apply_frame(&rich_sample_frame(2), &mut latch);
        assert!(snap.is_downed);
        assert_eq!(snap.vital_state, ActorVitalState::Incapacitated);

        // HP faellt auf 0
        let mut zero_hp = rich_sample_frame(3);
        zero_hp.actor.as_mut().unwrap().vitals.as_mut().unwrap().health = Some(Gauge {
            current: 0.0,
            max: 100.0,
        });
        snap.apply_frame(&zero_hp, &mut latch);
        assert!(snap.is_downed);
        assert_eq!(snap.vital_state, ActorVitalState::Incapacitated);

        // Medic belebt wieder -> HP steigt > 50% -> Alive
        snap.apply_frame(&rich_sample_frame(4), &mut latch);
        assert!(!snap.is_downed);
        assert_eq!(snap.vital_state, ActorVitalState::Alive);
    }

    #[test]
    fn zero_hp_fallback_sets_incapacitated_only_in_game_and_preserves_dead() {
        let mut snap = TelemetrySnapshot::default();
        let mut latch = ContractLatch::default();

        // Im Hauptmenue (FrontEnd) darf HP=0 keinen Downed-State setzen
        let mut frontend_zero = rich_sample_frame(1);
        frontend_zero.game.as_mut().unwrap().state = GameState::FrontEnd as i32;
        frontend_zero
            .actor
            .as_mut()
            .unwrap()
            .vitals
            .as_mut()
            .unwrap()
            .health = Some(Gauge {
            current: 0.0,
            max: 100.0,
        });
        snap.apply_frame(&frontend_zero, &mut latch);
        assert!(!snap.is_downed);
        assert_eq!(snap.vital_state, ActorVitalState::Alive);

        // InGame mit HP=0 ohne ActorDowned-Event -> Fallback auf Incapacitated
        let mut ingame_zero = rich_sample_frame(2);
        ingame_zero
            .actor
            .as_mut()
            .unwrap()
            .vitals
            .as_mut()
            .unwrap()
            .health = Some(Gauge {
            current: 0.0,
            max: 100.0,
        });
        snap.apply_frame(&ingame_zero, &mut latch);
        assert!(snap.is_downed);
        assert_eq!(snap.vital_state, ActorVitalState::Incapacitated);

        // ActorDead + HP=0 im selben Frame bleibt Dead (nicht Incapacitated)
        let mut dead_frame = ingame_zero.clone();
        dead_frame.header.as_mut().unwrap().sequence = 3;
        dead_frame.events = Some(EventsFrame {
            events: vec![GameEvent {
                r#type: GameEventType::ActorDead as i32,
            }],
        });
        snap.apply_frame(&dead_frame, &mut latch);
        assert!(snap.is_downed);
        assert_eq!(snap.vital_state, ActorVitalState::Dead);
    }

    #[tokio::test]
    async fn lossless_stream_captures_single_frame_actor_downed_in_burst() {
        let mut downed_frame = rich_sample_frame(2);
        downed_frame.events = Some(EventsFrame {
            events: vec![GameEvent {
                r#type: GameEventType::ActorDowned as i32,
            }],
        });
        downed_frame
            .actor
            .as_mut()
            .unwrap()
            .vitals
            .as_mut()
            .unwrap()
            .health = Some(Gauge {
            current: 0.0,
            max: 100.0,
        });

        // Mehrere Frames unmittelbar nach dem einmaligen ActorDowned-Event ohne Events
        let mut after_1 = rich_sample_frame(3);
        after_1.actor.as_mut().unwrap().vitals.as_mut().unwrap().health = Some(Gauge {
            current: 10.0,
            max: 100.0,
        });
        let mut after_2 = rich_sample_frame(4);
        after_2.actor.as_mut().unwrap().vitals.as_mut().unwrap().health = Some(Gauge {
            current: 10.0,
            max: 100.0,
        });
        let mut after_3 = rich_sample_frame(5);
        after_3.actor.as_mut().unwrap().vitals.as_mut().unwrap().health = Some(Gauge {
            current: 10.0,
            max: 100.0,
        });

        let mock = MockServer::builder()
            .frames(vec![
                rich_sample_frame(1),
                downed_frame,
                after_1,
                after_2,
                after_3,
            ])
            .passphrase("burst-passphrase")
            .start()
            .await;

        let port = mock.addr().port();
        let client = TelemetryClient::start(
            true,
            "127.0.0.1".to_string(),
            port,
            Some("burst-passphrase".to_string()),
        );

        let deadline = Instant::now() + Duration::from_secs(3);
        let mut observed_incap = false;
        while Instant::now() < deadline {
            if let Some(snap) = client.latest() {
                if snap.vital_state == ActorVitalState::Incapacitated && snap.is_downed {
                    observed_incap = true;
                    break;
                }
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }

        drop(client);
        assert!(
            observed_incap,
            "ActorDowned-Event darf bei schnellem Frame-Burst nicht verloren gehen"
        );
    }

    #[test]
    fn remembers_last_vehicle_on_foot_and_clears_in_frontend() {
        let mut snap = TelemetrySnapshot::default();
        let mut latch = ContractLatch::default();

        // Seated im Schiff -> vehicle und last_vehicle gesetzt
        let seated = rich_sample_frame(1);
        snap.apply_frame(&seated, &mut latch);
        assert!(snap.vehicle.is_some());
        assert_eq!(
            snap.last_vehicle.as_ref().map(|v| v.class_name.as_str()),
            snap.vehicle.as_ref().map(|v| v.class_name.as_str())
        );
        let expected_class = snap.last_vehicle.as_ref().unwrap().class_name.clone();

        // Aussteigen (OnFoot) -> vehicle = None, last_vehicle bleibt erhalten
        let mut on_foot = rich_sample_frame(2);
        on_foot.actor.as_mut().unwrap().state.as_mut().unwrap().locomotion =
            ActorLocomotionState::OnFoot as i32;
        on_foot.vehicle = None;
        snap.apply_frame(&on_foot, &mut latch);
        assert!(snap.vehicle.is_none());
        assert_eq!(
            snap.last_vehicle.as_ref().map(|v| v.class_name.as_str()),
            Some(expected_class.as_str())
        );

        // Zurück ins Hauptmenü (FrontEnd) -> last_vehicle wird zurückgesetzt
        let mut frontend = rich_sample_frame(3);
        frontend.game.as_mut().unwrap().state = GameState::FrontEnd as i32;
        frontend.actor.as_mut().unwrap().state.as_mut().unwrap().locomotion =
            ActorLocomotionState::OnFoot as i32;
        frontend.vehicle = None;
        snap.apply_frame(&frontend, &mut latch);
        assert!(snap.vehicle.is_none());
        assert!(snap.last_vehicle.is_none());
    }

    #[test]
    fn persisted_session_uec_baseline_survives_reopen_and_resets_on_new_sc_process() {
        let tmp = std::env::temp_dir().join(format!(
            "citizenlink_session_economy_test_{}.json",
            std::process::id()
        ));
        let _ = fs::remove_file(&tmp);

        let proc_a = StarCitizenProcess {
            pid: 41508,
            start_time: Some(std::time::UNIX_EPOCH + Duration::from_secs(1_700_000_000)),
        };

        // Erster Prozess (z. B. Tray) speichert Start-Kontostand der Session
        let b1 = resolve_or_store_session_baseline_at(&tmp, proc_a, 13_000_000);
        assert_eq!(b1, 13_000_000);

        // Dashboard-Fenster wird nach Verkäufen neu geöffnet -> übernimmt alten Start-Kontostand
        let b2 = resolve_or_store_session_baseline_at(&tmp, proc_a, 13_379_015);
        assert_eq!(b2, 13_000_000);

        // Neue Star-Citizen-Session (neue PID / Startzeit) -> frische Baseline
        let proc_b = StarCitizenProcess {
            pid: 51200,
            start_time: Some(std::time::UNIX_EPOCH + Duration::from_secs(1_700_010_000)),
        };
        let b3 = resolve_or_store_session_baseline_at(&tmp, proc_b, 13_379_015);
        assert_eq!(b3, 13_379_015);

        let _ = fs::remove_file(&tmp);
    }

    #[tokio::test]
    async fn emits_balance_events_only_for_pu_ingame_positive_balance() {
        let mut frontend = rich_sample_frame(1);
        frontend.game.as_mut().unwrap().state = GameState::FrontEnd as i32;

        let mut ac_frame = rich_sample_frame(2);
        ac_frame.game.as_mut().unwrap().game_mode = "EA_FreeFlight".to_string();

        let mut zero_bal = rich_sample_frame(3);
        zero_bal
            .actor
            .as_mut()
            .unwrap()
            .state
            .as_mut()
            .unwrap()
            .uec_balance = 0;

        let mut pu_1 = rich_sample_frame(4);
        pu_1.actor
            .as_mut()
            .unwrap()
            .state
            .as_mut()
            .unwrap()
            .uec_balance = 1_000_000;

        let mut pu_2 = rich_sample_frame(5);
        pu_2.actor
            .as_mut()
            .unwrap()
            .state
            .as_mut()
            .unwrap()
            .uec_balance = 1_065_000;

        let mock = MockServer::builder()
            .frames(vec![frontend, ac_frame, zero_bal, pu_1, pu_2])
            .passphrase("ledger-passphrase")
            .start()
            .await;

        let port = mock.addr().port();
        let client = TelemetryClient::start_with_recording(
            true,
            "127.0.0.1".to_string(),
            port,
            Some("ledger-passphrase".to_string()),
            true,
        );

        let deadline = Instant::now() + Duration::from_secs(3);
        let mut collected = Vec::new();
        while Instant::now() < deadline {
            collected.extend(client.drain_balance_events());
            if collected.len() >= 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        drop(client);

        assert_eq!(collected.len(), 2);
        assert_eq!(collected[0].balance, 1_000_000);
        assert_eq!(collected[1].balance, 1_065_000);
        assert_eq!(collected[1].contract.as_deref(), Some("VLRT Bounty Target"));
        assert_eq!(collected[1].ship.as_deref(), Some("Aegis Gladius"));
        assert_eq!(
            collected[1].location.as_deref(),
            Some("Stanton • Crusader • Orison")
        );
    }

    #[test]
    fn validates_hosts_formats_addresses_and_detects_loopback() {
        assert_eq!(validate_telemetry_host(""), Ok("127.0.0.1".to_string()));
        assert_eq!(validate_telemetry_host("  "), Ok("127.0.0.1".to_string()));
        assert_eq!(
            validate_telemetry_host("192.168.1.50"),
            Ok("192.168.1.50".to_string())
        );
        assert_eq!(
            validate_telemetry_host("gaming-pc.local"),
            Ok("gaming-pc.local".to_string())
        );
        assert_eq!(
            validate_telemetry_host("[fe80::1]"),
            Ok("fe80::1".to_string())
        );
        assert_eq!(validate_telemetry_host("::1"), Ok("::1".to_string()));

        assert_eq!(
            validate_remote_telemetry_host("   "),
            Err(TelemetryHostError::Empty)
        );
        assert_eq!(
            validate_telemetry_host("192.168.1.50:2942"),
            Err(TelemetryHostError::ContainsPort)
        );
        assert_eq!(
            validate_telemetry_host("http://192.168.1.50"),
            Err(TelemetryHostError::InvalidSyntax)
        );
        assert_eq!(
            validate_telemetry_host("bad host"),
            Err(TelemetryHostError::InvalidSyntax)
        );
        assert_eq!(
            validate_telemetry_host("-bad.local"),
            Err(TelemetryHostError::InvalidSyntax)
        );

        assert!(is_loopback_host(""));
        assert!(is_loopback_host("127.0.0.1"));
        assert!(is_loopback_host("127.0.1.1"));
        assert!(is_loopback_host("localhost"));
        assert!(is_loopback_host("LOCALHOST"));
        assert!(is_loopback_host("app.localhost"));
        assert!(is_loopback_host("::1"));
        assert!(is_loopback_host("[::1]"));
        assert!(!is_loopback_host("192.168.1.50"));
        assert!(!is_loopback_host("gaming-pc.local"));

        assert_eq!(format_telemetry_addr("192.168.1.50", 2942), "192.168.1.50:2942");
        assert_eq!(format_telemetry_addr("::1", 2942), "[::1]:2942");
        assert_eq!(format_telemetry_addr("[fe80::1]", 3942), "[fe80::1]:3942");
        assert_eq!(format_telemetry_addr("gaming-pc", 0), "gaming-pc:2942");
    }

    #[tokio::test]
    async fn client_reconfigure_recovers_from_invalid_host_to_mock_server() {
        let mock = MockServer::builder()
            .frames(vec![rich_sample_frame(1)])
            .passphrase("reconf-pass")
            .start()
            .await;

        let port = mock.addr().port();
        let client = TelemetryClient::start(
            true,
            "192.168.1.50:2942".to_string(),
            port,
            Some("reconf-pass".to_string()),
        );
        assert_eq!(client.connection_state(), TelemetryConnectionState::InvalidHost);

        client.reconfigure(
            true,
            "127.0.0.1".to_string(),
            port,
            Some("reconf-pass".to_string()),
        );

        let deadline = Instant::now() + Duration::from_secs(3);
        let mut connected = false;
        while Instant::now() < deadline {
            if client.connection_state() == TelemetryConnectionState::Connected
                && client.latest().is_some()
            {
                connected = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
        drop(client);
        assert!(connected, "Client sollte nach Reconfigure auf gültigen Host verbinden");
    }

    #[test]
    fn remote_session_baseline_persists_within_gap_and_resets_on_host_or_timeout() {
        let tmp = std::env::temp_dir().join(format!(
            "citizenlink_remote_session_economy_test_{}.json",
            std::process::id()
        ));
        let _ = fs::remove_file(&tmp);

        let t0 = 1_700_000_000;
        let b1 = resolve_or_store_remote_session_baseline_at(&tmp, "192.168.1.50", t0, 5_000_000);
        assert_eq!(b1, 5_000_000);

        // Innerhalb 15 Min auf gleichem Host (case-insensitive) -> Baseline bleibt erhalten
        let b2 = resolve_or_store_remote_session_baseline_at(
            &tmp,
            "192.168.1.50",
            t0 + 600,
            5_250_000,
        );
        assert_eq!(b2, 5_000_000);

        // Anderer Host -> neue Baseline
        let b3 = resolve_or_store_remote_session_baseline_at(
            &tmp,
            "192.168.1.60",
            t0 + 650,
            9_000_000,
        );
        assert_eq!(b3, 9_000_000);

        // Nach > 15 Min Inaktivität -> neue Baseline
        let b4 = resolve_or_store_remote_session_baseline_at(
            &tmp,
            "192.168.1.60",
            t0 + 650 + REMOTE_SESSION_BASELINE_GAP_SECS + 10,
            9_500_000,
        );
        assert_eq!(b4, 9_500_000);

        let _ = fs::remove_file(&tmp);
    }

    #[test]
    fn evaluates_contract_progress_without_misleading_sequential_half() {
        assert_eq!(
            evaluate_contract_progress(Some("Proceed to target location"), 1, 2),
            ContractProgressDisplay::Sequential { completed: 1 }
        );
        assert_eq!(
            evaluate_contract_progress(Some("Fly to area"), 0, 1),
            ContractProgressDisplay::Sequential { completed: 0 }
        );
        assert_eq!(
            evaluate_contract_progress(Some("Deliver 3/5 boxes to Area18"), 1, 2),
            ContractProgressDisplay::Exact { done: 3, total: 5 }
        );
        assert_eq!(
            evaluate_contract_progress(Some("Neutralize hostiles (4/10)"), 0, 1),
            ContractProgressDisplay::Exact { done: 4, total: 10 }
        );
        assert_eq!(
            evaluate_contract_progress(Some("Destroy turrets"), 1, 4),
            ContractProgressDisplay::Exact { done: 1, total: 4 }
        );
        assert_eq!(
            evaluate_contract_progress(Some("Complete"), 2, 2),
            ContractProgressDisplay::Completed
        );
        assert_eq!(
            evaluate_contract_progress(Some("Check date 01/02/2027"), 1, 2),
            ContractProgressDisplay::Sequential { completed: 1 }
        );
        assert_eq!(
            evaluate_contract_progress(None, 0, 0),
            ContractProgressDisplay::None
        );
    }

    #[test]
    fn formats_contract_countdown_compactly() {
        let now = 1_700_000_000_000_i64;
        assert_eq!(format_contract_countdown(None, now), None);
        assert_eq!(format_contract_countdown(Some(now - 5_000), now), None);
        assert_eq!(
            format_contract_countdown(Some(now + 45_000), now),
            Some("45s".to_string())
        );
        assert_eq!(
            format_contract_countdown(Some(now + 12 * 60_000), now),
            Some("12m".to_string())
        );
        assert_eq!(
            format_contract_countdown(Some(now + (2 * 3600 + 15 * 60) * 1000), now),
            Some("2h 15m".to_string())
        );
    }
}
