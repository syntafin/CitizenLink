use crate::config::CitizenLinkSyncConfig;
use crate::state::{GameMode, PresenceState};
use crate::telemetry::{
    ActorVitalState, CrewRole, LocomotionState, MasterMode, OperatorMode, QuantumState,
    TelemetrySnapshot, VehicleKind,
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
    pub h2_fuel: Option<f32>,
    #[serde(default)]
    pub qt_fuel: Option<f32>,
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
    pub qt_destination: Option<String>,
    #[serde(default)]
    pub qt_eta_secs: Option<f32>,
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
            armistice,
            ship,
            manufacturer_key,
            ..
        } => {
            out.game_mode = Some("pu".into());
            if cfg.share_location {
                out.star_system = system.clone();
                out.location_leaf = location.clone();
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
            match tel.crew_role {
                CrewRole::Pilot => "pilot",
                CrewRole::Gunner => "gunner",
                CrewRole::Crew => "crew",
                CrewRole::Unknown => "unknown",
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
            if let Some(ref v) = tel.vehicle {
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
                    ship.h2_fuel = v.instruments.as_ref().map(|i| i.hydrogen_fuel);
                    ship.qt_fuel = v.instruments.as_ref().and_then(|i| i.quantum_fuel);
                }
                if cfg.share_combat {
                    ship.under_fire = v.under_fire;
                    ship.missile_warning = v.missile_warning;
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
                        ship.qt_destination = qt.destination.clone();
                        ship.qt_eta_secs = qt.eta_seconds;
                    }
                }
                out.ship = Some(ship);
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
            low_health: tel.low_health,
            low_o2: tel.low_oxygen,
            crime_stat: if cfg.share_crimestat { tel.crime_stat as i32 } else { 0 },
            ..Default::default()
        };
        if let Some(ref v) = tel.vitals {
            vitals.hp_ratio = v.health.map(|g| g.ratio());
            vitals.o2_ratio = v.oxygen.map(|g| g.ratio());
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
}
