use crate::config::CitizenLinkSyncConfig;
use crate::lookup::{
    LookupDossierDto, LookupHistoryEntryDto, LookupOrgDossierDto, LookupSuggestionDto,
    OverlayKosAlert, WatchlistEntry,
};
use crate::state::{GameMode, PresenceState};
use crate::telemetry::{
    ActorVitalState, CrewRole, GameSessionState, LocomotionState, MasterMode, OperatorMode,
    QuantumState, TelemetrySnapshot, VehicleKind,
};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EffectiveStatus {
    #[default]
    Offline,
    Online,
    Away,
    Dnd,
    InGame,
}

impl EffectiveStatus {
    pub fn label_de(self) -> &'static str {
        match self {
            Self::InGame => "Im Spiel",
            Self::Online => "Online",
            Self::Away => "Abwesend",
            Self::Dnd => "DND",
            Self::Offline => "Offline",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct PerformanceTelemetryPayload {
    #[serde(default)]
    pub client_fps: Option<f32>,
    #[serde(default)]
    pub server_fps: Option<f32>,
    #[serde(default)]
    pub ping_ms: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AnnunciatorPayload {
    #[serde(default)]
    pub pwr: u8,
    #[serde(default)]
    pub wpn: u8,
    #[serde(default)]
    pub thr: u8,
    #[serde(default)]
    pub shld: u8,
    #[serde(default)]
    pub cool: u8,
    #[serde(default)]
    pub qdrv: u8,
    #[serde(default)]
    pub radr: u8,
    #[serde(default)]
    pub prox: u8,
    #[serde(default)]
    pub hit: u8,
    #[serde(default)]
    pub misl: u8,
}

impl AnnunciatorPayload {
    pub fn has_any(&self) -> bool {
        self.pwr != 0
            || self.wpn != 0
            || self.thr != 0
            || self.shld != 0
            || self.cool != 0
            || self.qdrv != 0
            || self.radr != 0
            || self.prox != 0
            || self.hit != 0
            || self.misl != 0
    }
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ShipTelemetryPayload {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub class_name: Option<String>,
    #[serde(default)]
    pub manufacturer_key: Option<String>,
    #[serde(default)]
    pub vehicle_kind: Option<String>,
    #[serde(default)]
    pub hull: Option<f32>,
    #[serde(default)]
    pub shields: Option<f32>,
    #[serde(default)]
    pub shield_faces: Vec<f32>,
    #[serde(default)]
    pub h2_fuel: Option<f32>,
    #[serde(default)]
    pub qt_fuel: Option<f32>,
    #[serde(default)]
    pub boost_reserves: Option<f32>,
    #[serde(default)]
    pub boost_engaged: bool,
    #[serde(default)]
    pub speed_ms: Option<f32>,
    #[serde(default)]
    pub altitude_m: Option<f32>,
    #[serde(default)]
    pub radar_altitude_m: Option<f32>,
    #[serde(default)]
    pub vertical_speed_ms: Option<f32>,
    #[serde(default)]
    pub heading_deg: Option<f32>,
    #[serde(default)]
    pub gear_deployed: Option<bool>,
    #[serde(default)]
    pub vtol_deployed: Option<bool>,
    #[serde(default)]
    pub lights_enabled: bool,
    #[serde(default)]
    pub coupled: Option<bool>,
    #[serde(default)]
    pub cruise_mode: Option<bool>,
    #[serde(default)]
    pub under_fire: bool,
    #[serde(default)]
    pub missile_warning: bool,
    #[serde(default)]
    pub is_landed: bool,
    #[serde(default)]
    pub master_mode: Option<String>,
    #[serde(default)]
    pub qt_state: Option<String>,
    #[serde(default)]
    pub qt_spooled: bool,
    #[serde(default)]
    pub qt_spool: Option<f32>,
    #[serde(default)]
    pub qt_calibration: Option<f32>,
    #[serde(default)]
    pub qt_destination: Option<String>,
    #[serde(default)]
    pub qt_eta_secs: Option<f32>,
    #[serde(default)]
    pub qt_distance_m: Option<f64>,
    #[serde(default)]
    pub annunciators: Option<AnnunciatorPayload>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ContractTelemetryPayload {
    pub title: String,
    #[serde(default)]
    pub objective: Option<String>,
    #[serde(default)]
    pub completed: u32,
    #[serde(default)]
    pub total: u32,
    #[serde(default)]
    pub ends_at_unix_ms: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct VitalsTelemetryPayload {
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub hp_ratio: Option<f32>,
    #[serde(default)]
    pub o2_ratio: Option<f32>,
    #[serde(default)]
    pub hunger_ratio: Option<f32>,
    #[serde(default)]
    pub thirst_ratio: Option<f32>,
    #[serde(default)]
    pub body_temp_c: Option<f32>,
    #[serde(default)]
    pub heart_rate: Option<f32>,
    #[serde(default)]
    pub breathable_air: Option<bool>,
    #[serde(default)]
    pub radiation_rate: Option<f32>,
    #[serde(default)]
    pub intoxication: i32,
    #[serde(default)]
    pub low_health: bool,
    #[serde(default)]
    pub low_o2: bool,
    #[serde(default)]
    pub crime_stat: i32,
}

#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct TelemetryPayload {
    #[serde(default)]
    pub session_ulid: Option<String>,
    #[serde(default)]
    pub env: Option<String>,
    #[serde(default)]
    pub shard_id: Option<String>,
    #[serde(default)]
    pub shard_name: Option<String>,
    #[serde(default)]
    pub region: Option<String>,
    #[serde(default)]
    pub star_system: Option<String>,
    #[serde(default)]
    pub location_path: Option<String>,
    #[serde(default)]
    pub location_leaf: Option<String>,
    #[serde(default)]
    pub jurisdiction: Option<String>,
    #[serde(default)]
    pub armistice: bool,
    #[serde(default)]
    pub game_mode: Option<String>,
    #[serde(default)]
    pub locomotion: Option<String>,
    #[serde(default)]
    pub crew_role: Option<String>,
    #[serde(default)]
    pub operator_mode: Option<String>,
    #[serde(default)]
    pub activity: Option<String>,
    #[serde(default)]
    pub ship: Option<ShipTelemetryPayload>,
    #[serde(default)]
    pub contract: Option<ContractTelemetryPayload>,
    #[serde(default)]
    pub vitals: Option<VitalsTelemetryPayload>,
    #[serde(default)]
    pub perf: Option<PerformanceTelemetryPayload>,
    #[serde(default)]
    pub sent_at: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FriendSummary {
    pub ulid: String,
    pub name: String,
    #[serde(default)]
    pub rsi_handle: Option<String>,
    #[serde(default)]
    pub status: EffectiveStatus,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PendingInboxItem {
    pub kind: String,
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub subtitle: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GroupOption {
    pub ulid: String,
    pub name: String,
    #[serde(default)]
    pub r#type: String,
    #[serde(default)]
    pub organization_tag: Option<String>,
    #[serde(default)]
    pub joinable: bool,
    #[serde(default)]
    pub members_count: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LiveMemberState {
    pub user_ulid: String,
    pub name: String,
    #[serde(default)]
    pub rsi_handle: Option<String>,
    #[serde(default)]
    pub role: String,
    #[serde(default)]
    pub status: EffectiveStatus,
    #[serde(default)]
    pub syncing: bool,
    #[serde(default)]
    pub telemetry: Option<TelemetryPayload>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BoardAssignment {
    pub user_ulid: String,
    pub user_name: String,
    #[serde(default)]
    pub crew_role: String,
    #[serde(default)]
    pub crew_role_label: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BoardShip {
    pub ulid: String,
    pub name: String,
    #[serde(default)]
    pub ship_model: Option<String>,
    #[serde(default)]
    pub callsign: Option<String>,
    #[serde(default)]
    pub assignments: Vec<BoardAssignment>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct BoardContract {
    pub ulid: String,
    pub title: String,
    #[serde(default)]
    pub location: Option<String>,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub priority: String,
    #[serde(default)]
    pub assigned_ship_name: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct GroupBoardState {
    #[serde(default)]
    pub pinned_note: Option<String>,
    #[serde(default = "default_true")]
    pub allow_member_coordination: bool,
    #[serde(default)]
    pub ships: Vec<BoardShip>,
    #[serde(default)]
    pub contracts: Vec<BoardContract>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ShardConsensus {
    #[serde(default)]
    pub majority_shard: Option<String>,
    #[serde(default)]
    pub mismatched_user_ulids: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SosAlertItem {
    pub alert_id: String,
    pub user_ulid: String,
    pub user_name: String,
    #[serde(default)]
    pub location: Option<String>,
    #[serde(default)]
    pub shard: Option<String>,
    #[serde(default)]
    pub threat_tags: Vec<String>,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub claimed_by_user_ulids: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ReadyCheckState {
    pub check_id: String,
    pub started_by_name: String,
    pub label: String,
    #[serde(default)]
    pub responses: HashMap<String, String>,
    #[serde(default)]
    pub target_user_ulids: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct QuickPingItem {
    pub id: String,
    pub user_ulid: String,
    pub user_name: String,
    pub kind: String,
    #[serde(default)]
    pub message: Option<String>,
    #[serde(default)]
    pub created_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SyncUiState {
    pub revision: u64,
    pub configured: bool,
    pub connected: bool,
    pub status_message: String,
    #[serde(default)]
    pub user_ulid: Option<String>,
    #[serde(default)]
    pub user_name: Option<String>,
    #[serde(default)]
    pub rsi_handle: Option<String>,
    #[serde(default)]
    pub manual_status: String,
    #[serde(default)]
    pub active_group_ulid: Option<String>,
    #[serde(default)]
    pub active_group_name: Option<String>,
    #[serde(default)]
    pub friends: Vec<FriendSummary>,
    #[serde(default)]
    pub groups: Vec<GroupOption>,
    #[serde(default)]
    pub pending_inbox: Vec<PendingInboxItem>,
    #[serde(default)]
    pub live_members: Vec<LiveMemberState>,
    #[serde(default)]
    pub board: GroupBoardState,
    #[serde(default)]
    pub shard_consensus: ShardConsensus,
    #[serde(default)]
    pub active_sos: Vec<SosAlertItem>,
    #[serde(default)]
    pub ready_check: Option<ReadyCheckState>,
    #[serde(default)]
    pub recent_pings: Vec<QuickPingItem>,
    // RSI Lookup & Org KoS Watchlist
    #[serde(default)]
    pub lookup_loading: bool,
    #[serde(default)]
    pub lookup_error: Option<String>,
    #[serde(default)]
    pub lookup_dossier: Option<LookupDossierDto>,
    #[serde(default)]
    pub lookup_org_loading: bool,
    #[serde(default)]
    pub lookup_org_error: Option<String>,
    #[serde(default)]
    pub lookup_org_dossier: Option<LookupOrgDossierDto>,
    #[serde(default)]
    pub lookup_history_count: u32,
    #[serde(default)]
    pub lookup_history: Vec<LookupHistoryEntryDto>,
    #[serde(default)]
    pub lookup_suggest_query: String,
    #[serde(default)]
    pub lookup_suggest_loading: bool,
    #[serde(default)]
    pub lookup_suggest_degraded: bool,
    #[serde(default)]
    pub lookup_suggest_error: Option<String>,
    #[serde(default)]
    pub lookup_suggestions: Vec<LookupSuggestionDto>,
    #[serde(default)]
    pub kos_watchlist_count: u32,
    #[serde(default)]
    pub kos_watchlist: Vec<WatchlistEntry>,
    #[serde(default)]
    pub overlay_kos_alert: Option<OverlayKosAlert>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case")]
pub enum IpcCommand {
    SetStatus { manual_status: String },
    SetActiveGroup { group_ulid: Option<String> },
    JoinOrgGroup { group_ulid: String },
    AssignSelfToShip {
        ship_ulid: Option<String>,
        crew_role: String,
    },
    ToggleContractStatus {
        contract_ulid: String,
        completed: bool,
    },
    CreateContract {
        title: String,
        location: Option<String>,
    },
    StartReadyCheck { label: String },
    RespondReadyCheck {
        check_id: String,
        ready: bool,
    },
    SendQuickPing {
        kind: String,
        message: Option<String>,
    },
    ClaimSos {
        alert_id: String,
        claiming: bool,
    },
    PushEconomyToPayout {
        delta: i64,
        note: String,
    },
    RespondInboxItem {
        kind: String,
        id: String,
        accept: bool,
    },
    LookupCitizen {
        query: String,
        #[serde(default)]
        force_refresh: bool,
        #[serde(default)]
        source: String,
    },
    LookupOrganization {
        sid: String,
        #[serde(default)]
        force_refresh: bool,
    },
    ClearOrganizationLookup,
    SuggestCitizens {
        query: String,
    },
    ClearCitizenSuggestions,
    SaveCitizenRating {
        citizen_ulid: String,
        score: i32,
        #[serde(default = "default_true")]
        share_with_friends: bool,
        #[serde(default)]
        organization_ulids: Vec<String>,
    },
    DeleteCitizenRating {
        citizen_ulid: String,
    },
    AddCitizenNote {
        citizen_ulid: String,
        body: String,
        #[serde(default)]
        tags: Vec<String>,
        #[serde(default = "default_true")]
        share_with_friends: bool,
        #[serde(default)]
        organization_ulids: Vec<String>,
    },
    DeleteCitizenNote {
        note_ulid: String,
    },
    RefreshLookupHistory,
    RefreshKosWatchlist,
    ReportKosToGroup {
        handle: String,
        reason: String,
        #[serde(default)]
        org_tag: String,
        #[serde(default)]
        severity: String,
    },
    DismissOverlayKosAlert,
    ToggleOverlay,
    RefreshAll,
}

pub fn format_quick_ping_label(kind: &str, message: Option<&str>) -> String {
    if let Some(m) = message.map(str::trim).filter(|s| !s.is_empty()) {
        return m.to_string();
    }
    match kind.trim().to_ascii_lowercase().as_str() {
        "regroup" => "Sammeln".to_string(),
        "need_fuel" => "Treibstoff benötigt".to_string(),
        "need_med" => "Med-Hilfe benötigt".to_string(),
        "need_repair" => "Reparatur benötigt".to_string(),
        "hostiles" => "Feindkontakt".to_string(),
        "kos_spotted" => "KoS-Kontakt gesichtet!".to_string(),
        "ready" => "Bereit".to_string(),
        other => {
            let replaced = other.replace('_', " ");
            let mut chars = replaced.chars();
            match chars.next() {
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
                None => String::new(),
            }
        }
    }
}

/// Maps local `PresenceState` + `TelemetrySnapshot` into a privacy-filtered `TelemetryPayload`.
pub fn build_telemetry_payload(
    state: &PresenceState,
    snap: Option<&TelemetrySnapshot>,
    cfg: &CitizenLinkSyncConfig,
    session_ulid: &str,
) -> TelemetryPayload {
    let mut out = TelemetryPayload {
        session_ulid: Some(session_ulid.to_string()),
        env: state.env.clone(),
        sent_at: Some(chrono::Utc::now().to_rfc3339()),
        ..Default::default()
    };

    match &state.mode {
        GameMode::Startup => out.game_mode = Some("loading".into()),
        GameMode::MainMenu => out.game_mode = Some("menu".into()),
        GameMode::Loading { .. } => out.game_mode = Some("loading".into()),
        GameMode::ArenaCommander { .. } => out.game_mode = Some("ac".into()),
        GameMode::PersistentUniverse {
            system,
            shard,
            region,
            location,
            jurisdiction,
            armistice,
            ship,
            manufacturer_key,
            ..
        } => {
            out.game_mode = Some("pu".into());
            if cfg.share_location {
                out.star_system = system.clone();
                out.location_leaf = location.clone();
                out.jurisdiction = jurisdiction.clone();
                out.armistice = *armistice;
            }
            if cfg.share_shard {
                out.shard_name = shard.clone();
                out.shard_id = shard.clone();
                out.region = region.clone();
            }
            if cfg.share_ship && ship.is_some() {
                out.ship = Some(ShipTelemetryPayload {
                    name: ship.clone(),
                    manufacturer_key: manufacturer_key.clone(),
                    ..Default::default()
                });
            }
        }
    }

    if let Some(tel) = snap {
        if cfg.share_location {
            if let Some(ref loc) = tel.location {
                if let Some(sys) = loc.system() {
                    out.star_system = Some(sys.to_string());
                }
                if let Some(leaf) = loc.leaf() {
                    out.location_leaf = Some(leaf.to_string());
                }
                if !loc.hierarchy.is_empty() {
                    out.location_path = Some(loc.full_path());
                }
                if loc.jurisdiction.is_some() {
                    out.jurisdiction = loc.jurisdiction.clone();
                }
                out.armistice = loc.armistice_zone;
            }
        }

        if cfg.share_shard {
            if let Some(ref dbg) = tel.debug {
                if dbg.shard_name.is_some() {
                    out.shard_name = dbg.shard_name.clone();
                }
                if dbg.shard_id.is_some() {
                    out.shard_id = dbg.shard_id.clone();
                }
            }
        }

        let is_on_foot_or_eva = matches!(
            tel.locomotion,
            LocomotionState::OnFoot | LocomotionState::Eva
        );
        let is_frontend = tel.game_state == GameSessionState::FrontEnd;

        out.locomotion = Some(
            match tel.locomotion {
                LocomotionState::Seated => "seated",
                LocomotionState::OnFoot => "on_foot",
                LocomotionState::Eva => "eva",
                LocomotionState::Unknown => "unknown",
            }
            .to_string(),
        );
        out.crew_role = Some(
            if is_on_foot_or_eva || is_frontend {
                "unknown"
            } else {
                match tel.crew_role {
                    CrewRole::Pilot => "pilot",
                    CrewRole::Gunner => "gunner",
                    CrewRole::Crew => "crew",
                    CrewRole::Unknown => "unknown",
                }
            }
            .to_string(),
        );
        out.operator_mode = match tel.operator_mode {
            OperatorMode::Mining => Some("mining".into()),
            OperatorMode::Salvage => Some("salvage".into()),
            OperatorMode::Scanning => Some("scanning".into()),
            OperatorMode::Turret => Some("turret".into()),
            OperatorMode::Missile => Some("missile".into()),
            OperatorMode::Refuel => Some("refuel".into()),
            OperatorMode::Combat => Some("combat".into()),
            OperatorMode::Flight => Some("flight".into()),
            OperatorMode::QuantumNavigation => Some("quantum".into()),
            _ => None,
        };
        out.activity = out.operator_mode.clone();

        if cfg.share_ship {
            if is_on_foot_or_eva || is_frontend {
                out.ship = None;
            } else if let Some(ref v) = tel.vehicle {
                let mut ship = ShipTelemetryPayload {
                    name: (!v.display_name.trim().is_empty())
                        .then(|| v.display_name.clone())
                        .or_else(|| {
                            (!v.class_name.trim().is_empty()).then(|| v.class_name.clone())
                        }),
                    class_name: (!v.class_name.trim().is_empty()).then(|| v.class_name.clone()),
                    manufacturer_key: (!v.manufacturer.trim().is_empty())
                        .then(|| v.manufacturer.to_lowercase()),
                    vehicle_kind: match v.kind {
                        VehicleKind::Spaceship => Some("spaceship".into()),
                        VehicleKind::Ground => Some("ground".into()),
                        VehicleKind::Gravlev => Some("gravlev".into()),
                        VehicleKind::Boat => Some("boat".into()),
                        VehicleKind::Unknown => None,
                    },
                    is_landed: v.is_landed,
                    master_mode: match v.master_mode {
                        MasterMode::Nav => Some("NAV".into()),
                        MasterMode::Scm => Some("SCM".into()),
                        MasterMode::Stealth => Some("STEALTH".into()),
                        MasterMode::Unknown => None,
                    },
                    ..Default::default()
                };
                if cfg.share_ship_vitals {
                    ship.hull = v.health;
                    ship.shields = v.shields_level;
                    ship.shield_faces = v.shield_faces.clone();
                    ship.lights_enabled = v.systems.lights_enabled;
                    ship.gear_deployed = v.systems.gear_deployed;
                    ship.vtol_deployed = v.systems.vtol_deployed;
                    ship.coupled = v.systems.coupled;
                    ship.cruise_mode = v.systems.cruise_mode;
                    if let Some(ref inst) = v.instruments {
                        ship.h2_fuel = Some(inst.hydrogen_fuel);
                        ship.qt_fuel = inst.quantum_fuel;
                        ship.boost_reserves = Some(inst.boost_reserves);
                        ship.boost_engaged = inst.boost_engaged;
                        ship.speed_ms = Some(inst.speed_ms);
                        ship.altitude_m = inst.altitude_m;
                        ship.radar_altitude_m = Some(inst.radar_altitude_m);
                        ship.vertical_speed_ms = Some(inst.vertical_speed_ms);
                        ship.heading_deg = Some(inst.heading_deg);
                    }
                }
                if cfg.share_combat {
                    ship.under_fire = v.under_fire;
                    ship.missile_warning = v.missile_warning;
                    let ap = AnnunciatorPayload {
                        pwr: v.annunciators.pwr_state,
                        wpn: v.annunciators.wpn_state,
                        thr: v.annunciators.thr_state,
                        shld: v.annunciators.shld_state,
                        cool: v.annunciators.cool_state,
                        qdrv: v.annunciators.qdrv_state,
                        radr: v.annunciators.radr_state,
                        prox: v.annunciators.prox_state,
                        hit: v.annunciators.hit_state,
                        misl: v.annunciators.misl_state,
                    };
                    if ap.has_any() {
                        ship.annunciators = Some(ap);
                    }
                }
                if cfg.share_quantum {
                    ship.qt_spooled = v.quantum_spooled;
                    if let Some(ref qt) = v.quantum {
                        ship.qt_state = Some(
                            match qt.state {
                                QuantumState::Traveling => "traveling",
                                QuantumState::Aligning => "aligning",
                                QuantumState::Cooldown => "cooldown",
                                QuantumState::Idle => "idle",
                                QuantumState::Off => "off",
                                QuantumState::Unknown => "unknown",
                            }
                            .to_string(),
                        );
                        ship.qt_spool = Some(qt.spool_ratio);
                        ship.qt_calibration = Some(qt.calibration_ratio);
                        ship.qt_destination = qt.destination.clone();
                        ship.qt_eta_secs = qt.eta_seconds;
                        ship.qt_distance_m = qt.remaining_distance_m;
                    }
                }
                out.ship = Some(ship);
            } else if tel.locomotion == LocomotionState::Seated {
                // Live-Telemetrie meldet Seated ohne VehicleFrame: kein veraltetes Game.log-Schiff senden.
                out.ship = None;
            }
        }

        if cfg.share_contract {
            if let Some(ref c) = tel.contract {
                out.contract = Some(ContractTelemetryPayload {
                    title: c.title.clone(),
                    objective: c.current_objective.clone(),
                    completed: c.objectives_completed,
                    total: c.objectives_total,
                    ends_at_unix_ms: c.ends_at_unix_ms,
                });
            }
        }

        let vital_state = match tel.vital_state {
            ActorVitalState::Incapacitated => "incapacitated",
            ActorVitalState::Dead => "dead",
            ActorVitalState::Alive => {
                if tel.is_downed {
                    "incapacitated"
                } else {
                    "alive"
                }
            }
        };
        let mut vitals = VitalsTelemetryPayload {
            state: vital_state.to_string(),
            breathable_air: Some(tel.breathable_atmosphere),
            radiation_rate: tel.ambient_radiation,
            low_health: tel.low_health,
            low_o2: tel.low_oxygen,
            crime_stat: if cfg.share_crimestat { tel.crime_stat as i32 } else { 0 },
            ..Default::default()
        };
        if let Some(ref v) = tel.vitals {
            vitals.hp_ratio = v.health.map(|g| g.ratio());
            vitals.o2_ratio = v.oxygen.map(|g| g.ratio());
            vitals.hunger_ratio = v.hunger.map(|g| g.ratio());
            vitals.thirst_ratio = v.thirst.map(|g| g.ratio());
            vitals.body_temp_c = v.body_temperature.map(|t| t.current);
            vitals.heart_rate = v.heart_rate;
            vitals.intoxication = v.intoxication_level;
        }
        out.vitals = Some(vitals);

        if let Some(ref dbg) = tel.debug {
            let client_fps = (dbg.client_fps > 0.0).then_some(dbg.client_fps);
            let server_fps = dbg.server_fps.filter(|&v| v > 0.0);
            let ping_ms = dbg.ping_ms.filter(|&v| v >= 0.0);
            if client_fps.is_some() || server_fps.is_some() || ping_ms.is_some() {
                out.perf = Some(PerformanceTelemetryPayload {
                    client_fps,
                    server_fps,
                    ping_ms,
                });
            }
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::telemetry::VehicleTelemetry;

    #[test]
    fn privacy_toggles_strip_sensitive_fields() {
        let state = PresenceState {
            env: Some("LIVE".into()),
            mode: GameMode::PersistentUniverse {
                system: Some("Stanton".into()),
                shard: Some("pub_euw1b_042".into()),
                region: Some("EU".into()),
                location: Some("Orison".into()),
                jurisdiction: None,
                armistice: true,
                hangar_state: None,
                quantum_status: None,
                ship: Some("RSI Polaris".into()),
                ship_owner: None,
                manufacturer_key: Some("rsi".into()),
            },
            ..Default::default()
        };
        let snap = TelemetrySnapshot {
            crime_stat: 4,
            vehicle: Some(VehicleTelemetry {
                display_name: "RSI Polaris".into(),
                health: Some(0.75),
                shields_level: Some(0.5),
                under_fire: true,
                ..Default::default()
            }),
            ..Default::default()
        };

        let cfg = CitizenLinkSyncConfig {
            share_location: false,
            share_shard: false,
            share_ship: true,
            share_ship_vitals: false,
            share_combat: false,
            share_crimestat: false,
            ..Default::default()
        };

        let payload = build_telemetry_payload(&state, Some(&snap), &cfg, "01SESSION00000000000000000");
        assert!(payload.star_system.is_none());
        assert!(payload.location_leaf.is_none());
        assert!(payload.shard_name.is_none());
        let ship = payload.ship.expect("ship should be present");
        assert_eq!(ship.name.as_deref(), Some("RSI Polaris"));
        assert!(ship.hull.is_none());
        assert!(!ship.under_fire);
        assert_eq!(payload.vitals.unwrap().crime_stat, 0);
    }

    #[test]
    fn telemetry_payload_includes_vehicle_kind_and_perf() {
        use crate::telemetry::DebugTelemetry;

        let state = PresenceState::default();
        let snap = TelemetrySnapshot {
            vehicle: Some(VehicleTelemetry {
                display_name: "RSI Ursa Medivac".into(),
                kind: VehicleKind::Ground,
                ..Default::default()
            }),
            debug: Some(DebugTelemetry {
                client_fps: 64.2,
                server_fps: Some(28.5),
                ping_ms: Some(21.0),
                ..Default::default()
            }),
            ..Default::default()
        };
        let cfg = CitizenLinkSyncConfig::default();

        let payload = build_telemetry_payload(&state, Some(&snap), &cfg, "01SESSION00000000000000000");
        let ship = payload.ship.expect("ship should be present");
        assert_eq!(ship.vehicle_kind.as_deref(), Some("ground"));
        let perf = payload.perf.expect("perf should be present");
        assert_eq!(perf.client_fps, Some(64.2));
        assert_eq!(perf.server_fps, Some(28.5));
        assert_eq!(perf.ping_ms, Some(21.0));
    }

    #[test]
    fn format_quick_ping_label_translates_known_kinds_and_preserves_custom_message() {
        assert_eq!(format_quick_ping_label("regroup", None), "Sammeln");
        assert_eq!(
            format_quick_ping_label("need_fuel", None),
            "Treibstoff benötigt"
        );
        assert_eq!(
            format_quick_ping_label("need_med", None),
            "Med-Hilfe benötigt"
        );
        assert_eq!(
            format_quick_ping_label("need_repair", None),
            "Reparatur benötigt"
        );
        assert_eq!(format_quick_ping_label("hostiles", None), "Feindkontakt");
        assert_eq!(
            format_quick_ping_label("kos_spotted", None),
            "KoS-Kontakt gesichtet!"
        );
        assert_eq!(format_quick_ping_label("ready", None), "Bereit");
        assert_eq!(
            format_quick_ping_label("custom_call", None),
            "Custom call"
        );
        assert_eq!(
            format_quick_ping_label("regroup", Some("Treffpunkt Hangar 4")),
            "Treffpunkt Hangar 4"
        );
    }

    #[test]
    fn telemetry_payload_includes_rich_biometrics_and_ship_instruments() {
        use crate::telemetry::{
            AnnunciatorSummary, FlightInstrumentsTelemetry, FlightSystemsTelemetry, GaugeValue,
            LocationTelemetry, QuantumTelemetry, VitalsTelemetry,
        };

        let state = PresenceState::default();
        let snap = TelemetrySnapshot {
            locomotion: LocomotionState::Seated,
            location: Some(LocationTelemetry {
                hierarchy: vec!["Stanton".into(), "ArcCorp".into(), "Area18".into()],
                jurisdiction: Some("ArcCorp".into()),
                armistice_zone: true,
            }),
            breathable_atmosphere: false,
            ambient_radiation: Some(0.42),
            vitals: Some(VitalsTelemetry {
                health: Some(GaugeValue { current: 88.0, max: 100.0 }),
                oxygen: Some(GaugeValue { current: 95.0, max: 100.0 }),
                hunger: Some(GaugeValue { current: 70.0, max: 100.0 }),
                thirst: Some(GaugeValue { current: 65.0, max: 100.0 }),
                body_temperature: Some(GaugeValue { current: 36.8, max: 45.0 }),
                heart_rate: Some(74.0),
                intoxication_level: 1,
                ..Default::default()
            }),
            vehicle: Some(VehicleTelemetry {
                display_name: "RSI Zeus Mk II ES".into(),
                kind: VehicleKind::Spaceship,
                health: Some(0.92),
                shields_level: Some(0.75),
                shield_faces: vec![1.0, 0.8, 0.6, 0.6],
                master_mode: MasterMode::Scm,
                quantum_spooled: true,
                quantum: Some(QuantumTelemetry {
                    state: QuantumState::Aligning,
                    spool_ratio: 1.0,
                    calibration_ratio: 0.55,
                    destination: Some("microTech".into()),
                    eta_seconds: Some(42.0),
                    remaining_distance_m: Some(15_000_000.0),
                }),
                instruments: Some(FlightInstrumentsTelemetry {
                    speed_ms: 215.0,
                    hydrogen_fuel: 0.84,
                    quantum_fuel: Some(0.61),
                    boost_engaged: true,
                    boost_reserves: 0.45,
                    altitude_m: Some(4675.0),
                    radar_altitude_m: 120.0,
                    vertical_speed_ms: -4.2,
                    heading_deg: 76.0,
                    ..Default::default()
                }),
                systems: FlightSystemsTelemetry {
                    gear_deployed: Some(true),
                    vtol_deployed: Some(false),
                    lights_enabled: true,
                    coupled: Some(true),
                    cruise_mode: Some(false),
                    ..Default::default()
                },
                annunciators: AnnunciatorSummary {
                    pwr_state: 1,
                    wpn_state: 1,
                    radr_state: 3,
                    radr_warn: true,
                    hit_state: 5,
                    hit_warn: true,
                    ..Default::default()
                },
                under_fire: true,
                ..Default::default()
            }),
            ..Default::default()
        };

        let full = build_telemetry_payload(
            &state,
            Some(&snap),
            &CitizenLinkSyncConfig::default(),
            "01SESSION00000000000000000",
        );
        assert_eq!(full.jurisdiction.as_deref(), Some("ArcCorp"));
        let vitals = full.vitals.expect("vitals present");
        assert_eq!(vitals.hunger_ratio, Some(0.7));
        assert_eq!(vitals.thirst_ratio, Some(0.65));
        assert_eq!(vitals.body_temp_c, Some(36.8));
        assert_eq!(vitals.heart_rate, Some(74.0));
        assert_eq!(vitals.breathable_air, Some(false));
        assert_eq!(vitals.radiation_rate, Some(0.42));
        assert_eq!(vitals.intoxication, 1);

        let ship = full.ship.expect("ship present");
        assert_eq!(ship.shield_faces, vec![1.0, 0.8, 0.6, 0.6]);
        assert_eq!(ship.speed_ms, Some(215.0));
        assert_eq!(ship.altitude_m, Some(4675.0));
        assert_eq!(ship.radar_altitude_m, Some(120.0));
        assert_eq!(ship.vertical_speed_ms, Some(-4.2));
        assert_eq!(ship.heading_deg, Some(76.0));
        assert_eq!(ship.boost_reserves, Some(0.45));
        assert!(ship.boost_engaged);
        assert_eq!(ship.gear_deployed, Some(true));
        assert_eq!(ship.vtol_deployed, Some(false));
        assert!(ship.lights_enabled);
        assert_eq!(ship.coupled, Some(true));
        assert_eq!(ship.cruise_mode, Some(false));
        assert_eq!(ship.qt_spool, Some(1.0));
        assert_eq!(ship.qt_calibration, Some(0.55));
        assert_eq!(ship.qt_distance_m, Some(15_000_000.0));
        let ann = ship.annunciators.expect("annunciators present");
        assert_eq!(ann.pwr, 1);
        assert_eq!(ann.radr, 3);
        assert_eq!(ann.hit, 5);

        let restricted_cfg = CitizenLinkSyncConfig {
            share_location: false,
            share_ship: true,
            share_ship_vitals: false,
            share_combat: false,
            share_quantum: false,
            ..Default::default()
        };
        let stripped = build_telemetry_payload(
            &state,
            Some(&snap),
            &restricted_cfg,
            "01SESSION00000000000000000",
        );
        assert!(stripped.jurisdiction.is_none());
        let s_ship = stripped.ship.expect("ship still present");
        assert!(s_ship.shield_faces.is_empty());
        assert!(s_ship.speed_ms.is_none());
        assert!(s_ship.boost_reserves.is_none());
        assert!(!s_ship.boost_engaged);
        assert!(s_ship.gear_deployed.is_none());
        assert!(!s_ship.lights_enabled);
        assert!(s_ship.annunciators.is_none());
        assert!(s_ship.qt_spool.is_none());
        assert!(s_ship.qt_calibration.is_none());
        assert!(s_ship.qt_distance_m.is_none());
    }

    #[test]
    fn on_foot_and_eva_clear_stale_game_log_ship() {
        let state = PresenceState {
            env: Some("LIVE".into()),
            mode: GameMode::PersistentUniverse {
                system: Some("Nyx".into()),
                shard: None,
                region: None,
                location: Some("Nyx I".into()),
                jurisdiction: None,
                armistice: false,
                hangar_state: None,
                quantum_status: None,
                ship: Some("RSI Zeus Mk II ES".into()),
                ship_owner: None,
                manufacturer_key: Some("rsi".into()),
            },
            ..Default::default()
        };
        let cfg = CitizenLinkSyncConfig::default();

        // Ohne Live-Telemetrie bleibt der Game.log-Fallback erhalten
        let fallback = build_telemetry_payload(&state, None, &cfg, "01SESSION00000000000000000");
        assert_eq!(
            fallback.ship.as_ref().and_then(|s| s.name.as_deref()),
            Some("RSI Zeus Mk II ES")
        );

        // OnFoot, EVA, Seated ohne VehicleFrame und FrontEnd löschen das veraltete Log-Schiff
        for (game_state, loco) in [
            (GameSessionState::InGame, LocomotionState::OnFoot),
            (GameSessionState::InGame, LocomotionState::Eva),
            (GameSessionState::InGame, LocomotionState::Seated),
            (GameSessionState::FrontEnd, LocomotionState::Unknown),
        ] {
            let snap = TelemetrySnapshot {
                game_state,
                locomotion: loco,
                crew_role: CrewRole::Pilot,
                vehicle: None,
                ..Default::default()
            };
            let payload =
                build_telemetry_payload(&state, Some(&snap), &cfg, "01SESSION00000000000000000");
            assert!(
                payload.ship.is_none(),
                "expected no ship for {:?}/{:?}, got {:?}",
                game_state,
                loco,
                payload.ship
            );
            if matches!(loco, LocomotionState::OnFoot | LocomotionState::Eva)
                || game_state == GameSessionState::FrontEnd
            {
                assert_eq!(payload.crew_role.as_deref(), Some("unknown"));
            }
        }
    }
}
