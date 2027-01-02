use crate::alert_sound;
use crate::config::{
    current_unix_ms, is_shutdown_all_requested_since, resolve_config_path,
    take_overlay_close_request, Config, OverlayTilePos, OverlayTilesConfig,
};
use crate::fleetyards::FleetYardsCache;
use crate::ipc::IpcClient;
use crate::overlay_win32;
use crate::settings_ui::{
    OverlayBoardShipOption, OverlayContractItem, OverlayContractsTileWindow, OverlayCrewTileWindow,
    OverlayGroupOption, OverlayMemberCard, OverlayPingItem, OverlayPingsTileWindow, OverlaySosItem,
    OverlaySosTileWindow, OverlayWindow,
};
use crate::ship_visual::{
    render_person_medallion, render_ship_medallion, PersonVisualCacheKey, PersonVisualSpec,
    ShipVisualCacheKey, ShipVisualSpec,
};
use crate::sync_protocol::{
    format_quick_ping_label, BoardAssignment, BoardShip, EffectiveStatus, IpcCommand,
    SyncUiState,
};
use crate::telemetry::{evaluate_contract_progress, format_contract_countdown, ContractProgressDisplay};
use chrono::{DateTime, Utc};
use slint::{
    ComponentHandle, Image, ModelRc, PhysicalPosition, Timer, TimerMode as SlintTimerMode, VecModel,
    WindowPosition,
};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

const PING_MAX_AGE_SECS: i64 = 120;
const PING_MAX_VISIBLE: usize = 3;
const INJURY_ALERT_COOLDOWN: Duration = Duration::from_secs(25);
const DOWNED_ALERT_COOLDOWN: Duration = Duration::from_secs(15);

const TITLE_MAIN: &str = "CitizenLink Overlay";
const TITLE_CREW: &str = "CitizenLink Overlay - Crew";
const TITLE_CONTRACTS: &str = "CitizenLink Overlay - Aufträge";
const TITLE_SOS: &str = "CitizenLink Overlay - SOS";
const TITLE_PINGS: &str = "CitizenLink Overlay - Pings";

#[derive(Default)]
struct MedallionRenderCache {
    ships: HashMap<String, (ShipVisualCacheKey, Image)>,
    persons: HashMap<String, (PersonVisualCacheKey, Image)>,
}

fn status_level_for_effective(status: EffectiveStatus) -> i32 {
    match status {
        EffectiveStatus::InGame | EffectiveStatus::Online => 1,
        EffectiveStatus::Away => 3,
        EffectiveStatus::Dnd => 4,
        EffectiveStatus::Offline => 0,
    }
}

fn format_ratio_pct(ratio: f32) -> String {
    format!("{}%", (ratio.clamp(0.0, 1.0) * 100.0).round() as i32)
}

fn format_crew_role_label(role: &str) -> &'static str {
    match role.trim().to_ascii_lowercase().as_str() {
        "pilot" => "Pilot",
        "gunner" => "Gunner",
        "crew" => "Crew",
        _ => "",
    }
}

fn format_activity_label(mode: &str) -> Option<&'static str> {
    match mode.trim().to_ascii_lowercase().as_str() {
        "mining" => Some("Mining"),
        "salvage" => Some("Salvage"),
        "scanning" => Some("Scanning"),
        "turret" => Some("Turret"),
        _ => None,
    }
}

fn classify_injury_level(
    is_downed: bool,
    is_dead: bool,
    hp_opt: Option<f32>,
    o2_opt: Option<f32>,
    low_health_flag: bool,
    low_o2_flag: bool,
) -> (i32, String) {
    if is_dead {
        return (2, "PILOT TOT · RESPAWN".to_string());
    }
    if is_downed {
        return (2, "MEDIC BENÖTIGT · DOWNED".to_string());
    }
    if low_health_flag || hp_opt.is_some_and(|hp| hp <= 0.45) {
        let detail = match hp_opt {
            Some(hp) => format!("VERLETZT · HP {}", format_ratio_pct(hp)),
            None => "VERLETZT · KRITISCHE HP".to_string(),
        };
        return (1, detail);
    }
    if low_o2_flag || o2_opt.is_some_and(|o2| o2 <= 0.25) {
        let detail = match o2_opt {
            Some(o2) => format!("O2 KRITISCH · {}", format_ratio_pct(o2)),
            None => "O2 KRITISCH".to_string(),
        };
        return (1, detail);
    }
    (0, String::new())
}

struct MembersBuildResult {
    cards: Vec<OverlayMemberCard>,
    downed_names: Vec<String>,
    injury_map: HashMap<String, u8>,
    has_pulse_target: bool,
}

fn build_overlay_members(
    state: &SyncUiState,
    fleetyards: Option<&FleetYardsCache>,
    render_cache: &mut MedallionRenderCache,
    pulse_high: bool,
) -> MembersBuildResult {
    let mut board_assignment_map: HashMap<&str, (&BoardShip, &BoardAssignment)> = HashMap::new();
    for ship in &state.board.ships {
        for a in &ship.assignments {
            board_assignment_map.insert(a.user_ulid.as_str(), (ship, a));
        }
    }

    let mismatched_set: HashSet<&str> = state
        .shard_consensus
        .mismatched_user_ulids
        .iter()
        .map(String::as_str)
        .collect();
    let my_ulid = state.user_ulid.as_deref().unwrap_or("");

    let mut ranked: Vec<((u8, u8, String), OverlayMemberCard)> = Vec::new();
    let mut downed_names: Vec<String> = Vec::new();
    let mut injury_map: HashMap<String, u8> = HashMap::new();
    let mut has_pulse_target = false;

    for m in &state.live_members {
        let is_online = m.status != EffectiveStatus::Offline;
        let is_shard_mismatch = mismatched_set.contains(m.user_ulid.as_str());
        let tel = m.telemetry.as_ref();
        let loco = tel.and_then(|t| t.locomotion.as_deref());
        let is_eva = loco == Some("eva");
        let is_on_foot = matches!(loco, Some("on_foot") | Some("eva"));
        let ship_tel = if is_on_foot {
            None
        } else {
            tel.and_then(|t| t.ship.as_ref())
        };
        let vitals_tel = tel.and_then(|t| t.vitals.as_ref());

        let is_downed = vitals_tel.is_some_and(|v| v.state == "incapacitated");
        let is_dead = vitals_tel.is_some_and(|v| v.state == "dead");
        let is_combat = ship_tel.is_some_and(|s| s.under_fire || s.missile_warning);
        let hp_opt = vitals_tel.and_then(|v| v.hp_ratio);
        let o2_opt = vitals_tel.and_then(|v| v.o2_ratio);
        let low_health_flag = vitals_tel.is_some_and(|v| v.low_health);
        let low_o2_flag = vitals_tel.is_some_and(|v| v.low_o2);
        let low_vitals = low_health_flag || low_o2_flag || is_downed || is_dead;
        let crime_stat = vitals_tel.map(|v| v.crime_stat).unwrap_or(0);

        let (injury_level, injury_banner) = classify_injury_level(
            is_downed,
            is_dead,
            hp_opt,
            o2_opt,
            low_health_flag,
            low_o2_flag,
        );
        if injury_level > 0 {
            injury_map.insert(m.user_ulid.clone(), injury_level as u8);
        }
        if injury_level == 2 {
            downed_names.push(m.name.clone());
            has_pulse_target = true;
        }
        if is_combat {
            has_pulse_target = true;
        }

        let (status_label, status_level) = if is_downed {
            ("DOWNED".to_string(), 4)
        } else if is_dead {
            ("Tot".to_string(), 4)
        } else if let Some(t) = tel {
            match t.locomotion.as_deref() {
                Some("seated") => match ship_tel.and_then(|s| s.vehicle_kind.as_deref()) {
                    Some("ground") => ("Im Fahrzeug".to_string(), 2),
                    Some("gravlev") => ("Gravlev".to_string(), 2),
                    Some("boat") => ("Im Boot".to_string(), 2),
                    Some("spaceship") => ("Im Schiff".to_string(), 2),
                    _ => {
                        if ship_tel.is_some() {
                            ("Im Schiff".to_string(), 2)
                        } else {
                            ("Im Sitz".to_string(), 2)
                        }
                    }
                },
                Some("eva") => ("EVA".to_string(), 2),
                Some("on_foot") => ("Zu Fuß".to_string(), 1),
                _ => match t.game_mode.as_deref() {
                    Some("menu") => ("Im Menü".to_string(), 3),
                    Some("loading") => ("Laden".to_string(), 3),
                    Some("ac") => ("Arena Cmdr".to_string(), 2),
                    _ => (
                        m.status.label_de().to_string(),
                        status_level_for_effective(m.status),
                    ),
                },
            }
        } else {
            (
                m.status.label_de().to_string(),
                status_level_for_effective(m.status),
            )
        };

        let role_text = if let Some((bs, ba)) = board_assignment_map.get(m.user_ulid.as_str()) {
            let role_lbl = ba.crew_role_label.trim();
            if !role_lbl.is_empty() {
                format!("{} · {}", bs.name, role_lbl)
            } else {
                bs.name.clone()
            }
        } else if !is_on_foot {
            tel.and_then(|t| t.crew_role.as_deref())
                .map(format_crew_role_label)
                .unwrap_or("")
                .to_string()
        } else {
            String::new()
        };

        let (alert_badge, alert_level) = if ship_tel.is_some_and(|s| s.missile_warning) {
            ("RAKETE!".to_string(), 4)
        } else if ship_tel.is_some_and(|s| s.under_fire) {
            ("BESCHUSS".to_string(), 4)
        } else if is_downed {
            ("SOS / DOWNED".to_string(), 4)
        } else if let Some(s) = ship_tel.filter(|s| s.qt_state.as_deref() == Some("traveling")) {
            let dest = s
                .qt_destination
                .as_deref()
                .map(str::trim)
                .filter(|d| !d.is_empty())
                .unwrap_or("...");
            let badge = match s.qt_eta_secs.filter(|&e| e > 0.0) {
                Some(eta) => format!("QT → {dest} · {eta:.0}s"),
                None => format!("QT → {dest}"),
            };
            (badge, 2)
        } else if ship_tel.is_some_and(|s| s.qt_spooled) {
            ("QT Bereit".to_string(), 2)
        } else if crime_stat > 0 {
            (format!("CS {crime_stat}"), 3)
        } else if is_shard_mismatch {
            ("Andere Shard".to_string(), 3)
        } else {
            (String::new(), 0)
        };

        let ship_name = ship_tel
            .and_then(|s| s.name.as_deref())
            .map(str::trim)
            .filter(|n| !n.is_empty())
            .unwrap_or("")
            .to_string();

        let ship_mode_pill = if let Some(s) = ship_tel {
            if s.is_landed {
                "LANDED".to_string()
            } else if let Some(mm) = s
                .master_mode
                .as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
            {
                mm.to_ascii_uppercase()
            } else {
                String::new()
            }
        } else {
            String::new()
        };

        let ship_speed_text = ship_tel
            .and_then(|s| s.speed_ms)
            .filter(|&v| v.is_finite())
            .map(|v| format!("{v:.0} m/s"))
            .unwrap_or_default();

        let vehicle_line = if let Some(s) = ship_tel {
            if !ship_name.is_empty() {
                let prefix = match s.vehicle_kind.as_deref() {
                    Some("ground") => "Fahrzeug",
                    Some("gravlev") => "Gravlev",
                    Some("boat") => "Boot",
                    _ => "Schiff",
                };
                let mut line = format!("{prefix}: {ship_name}");
                if let Some(mm) = s
                    .master_mode
                    .as_deref()
                    .map(str::trim)
                    .filter(|v| !v.is_empty())
                {
                    line.push_str(" · ");
                    line.push_str(mm);
                }
                if s.is_landed {
                    line.push_str(" · Gelandet");
                }
                line
            } else {
                String::new()
            }
        } else if let Some(act) = tel
            .and_then(|t| t.operator_mode.as_deref())
            .and_then(format_activity_label)
        {
            format!("Aktivität: {act}")
        } else {
            String::new()
        };

        let location_line = if let Some(t) = tel {
            let mut parts: Vec<&str> = Vec::new();
            let sys = t.star_system.as_deref().map(str::trim).filter(|s| !s.is_empty());
            let leaf = t
                .location_leaf
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(s) = sys {
                parts.push(s);
            }
            if let Some(l) = leaf {
                if sys.is_none_or(|s| !s.eq_ignore_ascii_case(l)) {
                    parts.push(l);
                }
            }
            let mut loc = parts.join(" · ");
            if t.armistice && !loc.is_empty() {
                loc.push_str(" · Armistice");
            } else if t.armistice {
                loc = "Armistice".to_string();
            }
            loc
        } else {
            String::new()
        };

        let (has_hull, hull_ratio, hull_text) = match ship_tel.and_then(|s| s.hull) {
            Some(r) => (true, r.clamp(0.0, 1.0), format_ratio_pct(r)),
            None => (false, 0.0, String::new()),
        };
        let (has_shields, shields_ratio, shields_text) = match ship_tel.and_then(|s| s.shields) {
            Some(r) => (true, r.clamp(0.0, 1.0), format_ratio_pct(r)),
            None => (false, 0.0, String::new()),
        };
        let fuel_text = {
            let mut parts = Vec::new();
            if let Some(h2) = ship_tel.and_then(|s| s.h2_fuel) {
                parts.push(format!("H2 {}", format_ratio_pct(h2)));
            }
            if let Some(qt) = ship_tel.and_then(|s| s.qt_fuel) {
                parts.push(format!("QT {}", format_ratio_pct(qt)));
            }
            if let Some(bst) = ship_tel.and_then(|s| s.boost_reserves) {
                parts.push(format!("BST {}", format_ratio_pct(bst)));
            }
            parts.join(" · ")
        };

        let (hp_ratio, hp_text) = match hp_opt {
            Some(r) => (r.clamp(0.0, 1.0), format_ratio_pct(r)),
            None => (0.0, String::new()),
        };
        let o2_text = {
            let mut parts: Vec<String> = Vec::new();
            if let Some(r) = o2_opt {
                parts.push(format!("O2 {}", format_ratio_pct(r)));
            }
            if vitals_tel.is_some_and(|v| v.breathable_air == Some(false)) && !is_eva {
                parts.push("Keine Atemluft".to_string());
            }
            if vitals_tel
                .and_then(|v| v.radiation_rate)
                .is_some_and(|r| r >= 1.0)
            {
                parts.push("Strahlung".to_string());
            }
            if let Some(thirst) = vitals_tel.and_then(|v| v.thirst_ratio) {
                parts.push(format!("Wasser {}", format_ratio_pct(thirst)));
            }
            if let Some(hunger) = vitals_tel.and_then(|v| v.hunger_ratio) {
                parts.push(format!("Nahrung {}", format_ratio_pct(hunger)));
            }
            parts.join(" · ")
        };
        let has_vitals = hp_opt.is_some() || !o2_text.is_empty() || low_vitals;

        let metrics_line = if let Some(p) = tel.and_then(|t| t.perf.as_ref()) {
            let mut parts = Vec::new();
            if let Some(fps) = p.client_fps.filter(|&v| v > 0.0) {
                parts.push(format!("{fps:.0} FPS"));
            }
            if let Some(sfps) = p.server_fps.filter(|&v| v > 0.0) {
                parts.push(format!("Srv {sfps:.0} FPS"));
            }
            if let Some(ping) = p.ping_ms.filter(|&v| v >= 0.0) {
                parts.push(format!("{ping:.0} ms"));
            }
            parts.join(" · ")
        } else {
            String::new()
        };

        // Medallion generation (VerseMFD-style for ships, vehicles, and on-foot/EVA/downed FPS)
        let (has_medallion, medallion_image, medallion_caption, medallion_caption_level) =
            if is_online && (is_downed || is_dead || is_on_foot) {
                let spec = PersonVisualSpec {
                    hp_ratio: hp_opt,
                    o2_ratio: o2_opt,
                    is_eva,
                    injury_level: injury_level as u8,
                    is_dead,
                    pulse_high,
                };
                let key = spec.cache_key();
                let img = match render_cache.persons.get(&m.user_ulid) {
                    Some((k, existing)) if k == &key => existing.clone(),
                    _ => {
                        let rendered = render_person_medallion(&spec);
                        render_cache
                            .persons
                            .insert(m.user_ulid.clone(), (key, rendered.clone()));
                        rendered
                    }
                };
                let (caption, cap_lvl) = if is_dead {
                    ("TOT".to_string(), 4)
                } else if is_downed {
                    ("DOWNED".to_string(), 4)
                } else if let Some(hp) = hp_opt {
                    let lvl = if hp <= 0.25 {
                        4
                    } else if hp <= 0.60 {
                        3
                    } else {
                        1
                    };
                    (format!("HP {}", format_ratio_pct(hp)), lvl)
                } else {
                    (if is_eva { "EVA" } else { "FPS" }.to_string(), 2)
                };
                (true, img, caption, cap_lvl)
            } else if let Some(s) = ship_tel.filter(|_| is_online) {
                let (slug, ship_img) = fleetyards
                    .map(|fy| {
                        fy.get_or_request_ship_image(
                            s.class_name.as_deref(),
                            s.name.as_deref(),
                            s.is_landed,
                        )
                    })
                    .unwrap_or((None, None));
                let spec = ShipVisualSpec {
                    shields_ratio: s.shields,
                    shield_faces: s.shield_faces.clone(),
                    hull_ratio: s.hull,
                    combat_alert: is_combat,
                    pulse_high,
                };
                let img_tag = if ship_img.is_some() {
                    slug.as_deref()
                } else {
                    None
                };
                let key = spec.cache_key(img_tag, s.is_landed);
                let img = match render_cache.ships.get(&m.user_ulid) {
                    Some((k, existing)) if k == &key => existing.clone(),
                    _ => {
                        let rendered = render_ship_medallion(&spec, ship_img.as_deref());
                        render_cache
                            .ships
                            .insert(m.user_ulid.clone(), (key, rendered.clone()));
                        rendered
                    }
                };
                let (caption, cap_lvl) = if let Some(sr) = s.shields {
                    let lvl = if sr <= 0.20 {
                        4
                    } else if sr <= 0.50 {
                        3
                    } else {
                        2
                    };
                    (format!("SHIELDS {}", format_ratio_pct(sr)), lvl)
                } else if !s.shield_faces.is_empty() {
                    let avg = s.shield_faces.iter().copied().sum::<f32>()
                        / s.shield_faces.len() as f32;
                    let lvl = if avg <= 0.20 {
                        4
                    } else if avg <= 0.50 {
                        3
                    } else {
                        2
                    };
                    (format!("SHIELDS {}", format_ratio_pct(avg)), lvl)
                } else if let Some(h) = s.hull {
                    let lvl = if h < 0.4 {
                        4
                    } else if h < 0.7 {
                        3
                    } else {
                        1
                    };
                    (format!("HÜLLE {}", format_ratio_pct(h)), lvl)
                } else {
                    (String::new(), 0)
                };
                (true, img, caption, cap_lvl)
            } else {
                (false, Image::default(), String::new(), 0)
            };

        let is_alert = is_combat || is_downed || is_dead;
        let is_warn = !is_alert && (is_shard_mismatch || crime_stat > 0 || low_vitals || injury_level == 1);

        let group_bucket = if is_alert {
            0
        } else if injury_level == 1 {
            1
        } else if m.syncing {
            2
        } else if is_online {
            3
        } else {
            4
        };
        let self_bucket = if !my_ulid.is_empty() && m.user_ulid == my_ulid {
            0
        } else {
            1
        };
        let sort_key = (group_bucket, self_bucket, m.name.to_ascii_lowercase());

        ranked.push((
            sort_key,
            OverlayMemberCard {
                user_ulid: m.user_ulid.clone().into(),
                name: m.name.clone().into(),
                role_text: role_text.into(),
                status_label: status_label.into(),
                status_level,
                alert_badge: alert_badge.into(),
                alert_level,
                vehicle_line: vehicle_line.into(),
                ship_name: ship_name.into(),
                ship_mode_pill: ship_mode_pill.into(),
                ship_speed_text: ship_speed_text.into(),
                has_medallion,
                medallion_image,
                medallion_caption: medallion_caption.into(),
                medallion_caption_level,
                injury_level,
                injury_banner: injury_banner.into(),
                location_line: location_line.into(),
                has_hull,
                hull_ratio,
                hull_text: hull_text.into(),
                has_shields,
                shields_ratio,
                shields_text: shields_text.into(),
                fuel_text: fuel_text.into(),
                has_vitals,
                hp_ratio,
                hp_text: hp_text.into(),
                o2_text: o2_text.into(),
                low_vitals,
                metrics_line: metrics_line.into(),
                is_online,
                is_alert,
                is_warn,
            },
        ));
    }

    ranked.sort_by(|a, b| a.0.cmp(&b.0));
    MembersBuildResult {
        cards: ranked.into_iter().map(|(_, card)| card).collect(),
        downed_names,
        injury_map,
        has_pulse_target,
    }
}

fn build_overlay_board_ships(state: &SyncUiState) -> Vec<OverlayBoardShipOption> {
    let my_ulid = state.user_ulid.as_deref().unwrap_or("");
    state
        .board
        .ships
        .iter()
        .map(|s| {
            let mut label = s.name.clone();
            if let Some(cs) = s.callsign.as_deref().map(str::trim).filter(|c| !c.is_empty()) {
                label.push_str(&format!(" [{cs}]"));
            }
            label.push_str(&format!(" ({} Crew)", s.assignments.len()));
            let is_mine = !my_ulid.is_empty()
                && s.assignments.iter().any(|a| a.user_ulid == my_ulid);
            OverlayBoardShipOption {
                ulid: s.ulid.clone().into(),
                label: label.into(),
                is_mine,
            }
        })
        .collect()
}

fn format_ping_age(age_secs: i64) -> String {
    if age_secs < 5 {
        "gerade".to_string()
    } else if age_secs < 60 {
        format!("vor {age_secs} s")
    } else {
        format!("vor {} m", age_secs / 60)
    }
}

fn ping_level_for_kind(kind: &str) -> i32 {
    match kind.trim().to_ascii_lowercase().as_str() {
        "hostiles" | "need_med" | "kos_spotted" => 4,
        "need_fuel" | "need_repair" => 3,
        _ => 2,
    }
}

fn build_overlay_pings(state: &SyncUiState, now: DateTime<Utc>) -> Vec<OverlayPingItem> {
    state
        .recent_pings
        .iter()
        .filter_map(|p| {
            let age_text = if let Ok(parsed) = DateTime::parse_from_rfc3339(p.created_at.trim()) {
                let age_secs = (now - parsed.with_timezone(&Utc)).num_seconds().max(0);
                if age_secs > PING_MAX_AGE_SECS {
                    return None;
                }
                format_ping_age(age_secs)
            } else {
                String::new()
            };
            Some(OverlayPingItem {
                sender: p.user_name.clone().into(),
                text: format_quick_ping_label(&p.kind, p.message.as_deref()).into(),
                age_text: age_text.into(),
                level: ping_level_for_kind(&p.kind),
            })
        })
        .take(PING_MAX_VISIBLE)
        .collect()
}

fn build_overlay_contracts(state: &SyncUiState, now_unix_ms: i64) -> Vec<OverlayContractItem> {
    struct AutoContractAgg {
        title: String,
        objective: Option<String>,
        completed: u32,
        total: u32,
        ends_at_unix_ms: Option<i64>,
        pilots: usize,
    }

    let mut auto_list: Vec<AutoContractAgg> = Vec::new();
    let mut auto_idx: HashMap<String, usize> = HashMap::new();

    for m in &state.live_members {
        if let Some(c) = m.telemetry.as_ref().and_then(|t| t.contract.as_ref()) {
            let key = c.title.trim().to_lowercase();
            if key.is_empty() {
                continue;
            }
            let obj = c
                .objective
                .as_deref()
                .map(str::trim)
                .filter(|o| !o.is_empty())
                .map(ToString::to_string);

            if let Some(&idx) = auto_idx.get(&key) {
                let agg = &mut auto_list[idx];
                agg.pilots += 1;
                if c.completed > agg.completed
                    || (c.completed == agg.completed && c.total > agg.total)
                {
                    agg.completed = c.completed;
                    agg.total = c.total;
                }
                if agg.objective.is_none() {
                    agg.objective = obj;
                }
                if let Some(end) = c.ends_at_unix_ms.filter(|&e| e > now_unix_ms) {
                    agg.ends_at_unix_ms = Some(
                        agg.ends_at_unix_ms
                            .map_or(end, |prev| prev.min(end)),
                    );
                }
            } else {
                auto_idx.insert(key, auto_list.len());
                auto_list.push(AutoContractAgg {
                    title: c.title.clone(),
                    objective: obj,
                    completed: c.completed,
                    total: c.total,
                    ends_at_unix_ms: c.ends_at_unix_ms.filter(|&e| e > now_unix_ms),
                    pilots: 1,
                });
            }
        }
    }

    let mut items = Vec::with_capacity(auto_list.len() + state.board.contracts.len());
    for agg in auto_list {
        let countdown = format_contract_countdown(agg.ends_at_unix_ms, now_unix_ms);
        let meta = match evaluate_contract_progress(
            agg.objective.as_deref(),
            agg.completed,
            agg.total,
        ) {
            ContractProgressDisplay::Exact { done, total } => match countdown {
                Some(cd) => format!("{done}/{total} · {cd}"),
                None => format!("{done}/{total}"),
            },
            ContractProgressDisplay::Completed => "Erledigt".to_string(),
            ContractProgressDisplay::Sequential { .. } | ContractProgressDisplay::None => {
                if let Some(cd) = countdown {
                    cd
                } else if agg.pilots > 1 {
                    format!("{} Piloten", agg.pilots)
                } else {
                    "LIVE".to_string()
                }
            }
        };
        items.push(OverlayContractItem {
            ulid: String::new().into(),
            title: agg.title.into(),
            objective: agg.objective.unwrap_or_default().into(),
            meta: meta.into(),
            is_auto: true,
            completed: false,
        });
    }

    for c in &state.board.contracts {
        items.push(OverlayContractItem {
            ulid: c.ulid.clone().into(),
            title: c.title.clone().into(),
            objective: String::new().into(),
            meta: c.location.clone().unwrap_or_default().into(),
            is_auto: false,
            completed: c.status == "completed",
        });
    }

    items
}

fn apply_style_to_title(title: &str, click_through: bool, opacity: f32, allow_activate: bool) {
    #[cfg(windows)]
    if let Some(hwnd) = overlay_win32::find_hwnd_by_title(title) {
        overlay_win32::apply_overlay_styles_with_focus(hwnd, click_through, opacity, allow_activate);
    }
    #[cfg(not(windows))]
    {
        let _ = (title, click_through, opacity, allow_activate);
    }
}

fn apply_style_all_windows(click_through: bool, opacity: f32, main_allow_activate: bool) {
    apply_style_to_title(TITLE_MAIN, click_through, opacity, main_allow_activate);
    for t in [TITLE_CREW, TITLE_CONTRACTS, TITLE_SOS, TITLE_PINGS] {
        apply_style_to_title(t, click_through, opacity, false);
    }
}

fn persist_tile_pos(slot: &'static str, pos: OverlayTilePos) {
    let path = resolve_config_path();
    let mut c = Config::load(&path);
    match slot {
        "crew" => c.overlay.tiles.crew = pos,
        "contracts" => c.overlay.tiles.contracts = pos,
        "sos" => c.overlay.tiles.sos = pos,
        "pings" => c.overlay.tiles.pings = pos,
        _ => return,
    }
    let _ = c.save(&path);
}

fn position_satellite_windows(
    tiles: &OverlayTilesConfig,
    crew_win: &OverlayCrewTileWindow,
    contracts_win: &OverlayContractsTileWindow,
    sos_win: &OverlaySosTileWindow,
    pings_win: &OverlayPingsTileWindow,
) {
    crew_win
        .window()
        .set_position(WindowPosition::Physical(PhysicalPosition::new(
            tiles.crew.x,
            tiles.crew.y,
        )));
    contracts_win
        .window()
        .set_position(WindowPosition::Physical(PhysicalPosition::new(
            tiles.contracts.x,
            tiles.contracts.y,
        )));
    sos_win
        .window()
        .set_position(WindowPosition::Physical(PhysicalPosition::new(
            tiles.sos.x,
            tiles.sos.y,
        )));
    pings_win
        .window()
        .set_position(WindowPosition::Physical(PhysicalPosition::new(
            tiles.pings.x,
            tiles.pings.y,
        )));
}

fn sync_satellite_visibility(
    detached: bool,
    visible: bool,
    interactive: bool,
    opacity: f32,
    cfg: &Config,
    has_members: bool,
    has_contracts: bool,
    has_sos: bool,
    has_pings: bool,
    crew_win: &OverlayCrewTileWindow,
    contracts_win: &OverlayContractsTileWindow,
    sos_win: &OverlaySosTileWindow,
    pings_win: &OverlayPingsTileWindow,
) {
    let show_crew = detached && visible && cfg.overlay.show_ships && (has_members || interactive);
    let show_contracts =
        detached && visible && cfg.overlay.show_contracts && (has_contracts || interactive);
    let show_sos = detached && visible && cfg.overlay.show_sos && (has_sos || interactive);
    let show_pings = detached && visible && cfg.overlay.show_pings && (has_pings || interactive);

    let toggle = |w: &slint::Window, want: bool, title: &str| {
        if want {
            let _ = w.show();
            apply_style_to_title(title, !interactive, opacity, false);
        } else {
            let _ = w.hide();
        }
    };

    toggle(crew_win.window(), show_crew, TITLE_CREW);
    toggle(contracts_win.window(), show_contracts, TITLE_CONTRACTS);
    toggle(sos_win.window(), show_sos, TITLE_SOS);
    toggle(pings_win.window(), show_pings, TITLE_PINGS);
}

pub fn run_overlay_window() {
    let Some(_instance_guard) = crate::single_instance::SingleInstanceGuard::try_acquire(
        crate::single_instance::SingleInstanceSlot::OverlayWindow,
    ) else {
        return;
    };

    let process_started_ms = current_unix_ms();
    let cfg_path = resolve_config_path();
    let mut cfg = Config::load(&cfg_path);

    let Ok(win) = OverlayWindow::new() else {
        return;
    };
    let Ok(crew_win) = OverlayCrewTileWindow::new() else {
        return;
    };
    let Ok(contracts_win) = OverlayContractsTileWindow::new() else {
        return;
    };
    let Ok(sos_win) = OverlaySosTileWindow::new() else {
        return;
    };
    let Ok(pings_win) = OverlayPingsTileWindow::new() else {
        return;
    };

    let ipc = IpcClient::start();
    let fleetyards = FleetYardsCache::new();
    let render_cache = Rc::new(RefCell::new(MedallionRenderCache::default()));
    let visible = Rc::new(RefCell::new(true));
    let interactive = Rc::new(RefCell::new(false));
    let opacity = Rc::new(RefCell::new(cfg.overlay.opacity.clamp(0.35, 1.0)));
    let detached = Rc::new(RefCell::new(cfg.overlay.detached_tiles));
    let cfg_rc = Rc::new(RefCell::new(cfg.clone()));

    win.set_overlay_opacity(*opacity.borrow());
    win.set_detached_tiles(*detached.borrow());
    win.set_show_sos(cfg.overlay.show_sos);
    win.set_show_ships(cfg.overlay.show_ships);
    win.set_show_contracts(cfg.overlay.show_contracts);
    win.set_show_pings(cfg.overlay.show_pings);
    win.set_show_shard_warning(cfg.overlay.show_shard_warning);

    win.window().set_position(WindowPosition::Physical(
        PhysicalPosition::new(cfg.overlay.pos_x, cfg.overlay.pos_y),
    ));
    position_satellite_windows(&cfg.overlay.tiles, &crew_win, &contracts_win, &sos_win, &pings_win);

    // Drag callbacks for main window + satellite tiles
    {
        let weak = win.as_weak();
        win.on_drag_window(move |dx, dy| {
            if let Some(w) = weak.upgrade() {
                let scale = w.window().scale_factor();
                let pos = w.window().position();
                let nx = pos.x + (dx * scale).round() as i32;
                let ny = pos.y + (dy * scale).round() as i32;
                w.window()
                    .set_position(WindowPosition::Physical(PhysicalPosition::new(nx, ny)));
                let path = resolve_config_path();
                let mut c = Config::load(&path);
                c.overlay.pos_x = nx;
                c.overlay.pos_y = ny;
                let _ = c.save(&path);
            }
        });
    }
    macro_rules! wire_tile_drag {
        ($tile_win:expr, $slot:literal) => {{
            let weak = $tile_win.as_weak();
            $tile_win.on_drag_window(move |dx, dy| {
                if let Some(w) = weak.upgrade() {
                    let scale = w.window().scale_factor();
                    let pos = w.window().position();
                    let nx = pos.x + (dx * scale).round() as i32;
                    let ny = pos.y + (dy * scale).round() as i32;
                    w.window()
                        .set_position(WindowPosition::Physical(PhysicalPosition::new(nx, ny)));
                    persist_tile_pos($slot, OverlayTilePos { x: nx, y: ny });
                }
            });
        }};
    }
    wire_tile_drag!(crew_win, "crew");
    wire_tile_drag!(contracts_win, "contracts");
    wire_tile_drag!(sos_win, "sos");
    wire_tile_drag!(pings_win, "pings");

    {
        let op_rc = Rc::clone(&opacity);
        let inter_rc = Rc::clone(&interactive);
        win.on_opacity_changed(move |val| {
            let clamped = val.clamp(0.35, 1.0);
            *op_rc.borrow_mut() = clamped;
            apply_style_all_windows(!*inter_rc.borrow(), clamped, *inter_rc.borrow());
            let path = resolve_config_path();
            let mut c = Config::load(&path);
            c.overlay.opacity = clamped;
            let _ = c.save(&path);
        });
    }

    {
        let det_rc = Rc::clone(&detached);
        let weak = win.as_weak();
        let cfg_r = Rc::clone(&cfg_rc);
        win.on_toggle_detached_tiles(move || {
            let next = !*det_rc.borrow();
            *det_rc.borrow_mut() = next;
            if let Some(w) = weak.upgrade() {
                w.set_detached_tiles(next);
            }
            let path = resolve_config_path();
            let mut c = Config::load(&path);
            c.overlay.detached_tiles = next;
            let _ = c.save(&path);
            *cfg_r.borrow_mut() = c;
        });
    }

    {
        let crew_w = crew_win.as_weak();
        let ct_w = contracts_win.as_weak();
        let sos_w = sos_win.as_weak();
        let ping_w = pings_win.as_weak();
        let cfg_r = Rc::clone(&cfg_rc);
        win.on_reset_tile_positions(move || {
            let defaults = OverlayTilesConfig::default();
            let path = resolve_config_path();
            let mut c = Config::load(&path);
            c.overlay.tiles = defaults.clone();
            let _ = c.save(&path);
            *cfg_r.borrow_mut() = c;
            if let (Some(cw), Some(tw), Some(sw), Some(pw)) = (
                crew_w.upgrade(),
                ct_w.upgrade(),
                sos_w.upgrade(),
                ping_w.upgrade(),
            ) {
                position_satellite_windows(&defaults, &cw, &tw, &sw, &pw);
            }
        });
    }

    {
        let ipc_c = ipc.clone();
        win.on_set_status(move |status| {
            ipc_c.send(IpcCommand::SetStatus {
                manual_status: status.to_string(),
            });
        });
    }

    {
        let ipc_c = ipc.clone();
        win.on_select_group(move |ulid| {
            let g = (!ulid.is_empty()).then(|| ulid.to_string());
            ipc_c.send(IpcCommand::SetActiveGroup { group_ulid: g });
        });
    }

    {
        let ipc_c = ipc.clone();
        win.on_join_ship(move |ulid| {
            if !ulid.is_empty() {
                ipc_c.send(IpcCommand::AssignSelfToShip {
                    ship_ulid: Some(ulid.to_string()),
                    crew_role: "crew".to_string(),
                });
            }
        });
    }

    {
        let ipc_c = ipc.clone();
        win.on_toggle_contract(move |ulid, completed| {
            if !ulid.is_empty() {
                ipc_c.send(IpcCommand::ToggleContractStatus {
                    contract_ulid: ulid.to_string(),
                    completed,
                });
            }
        });
    }
    {
        let ipc_c = ipc.clone();
        contracts_win.on_toggle_contract(move |ulid, completed| {
            if !ulid.is_empty() {
                ipc_c.send(IpcCommand::ToggleContractStatus {
                    contract_ulid: ulid.to_string(),
                    completed,
                });
            }
        });
    }

    {
        let ipc_c = ipc.clone();
        win.on_claim_sos(move |alert_id, claiming| {
            ipc_c.send(IpcCommand::ClaimSos {
                alert_id: alert_id.to_string(),
                claiming,
            });
        });
    }
    {
        let ipc_c = ipc.clone();
        sos_win.on_claim_sos(move |alert_id, claiming| {
            ipc_c.send(IpcCommand::ClaimSos {
                alert_id: alert_id.to_string(),
                claiming,
            });
        });
    }

    {
        let ipc_c = ipc.clone();
        win.on_start_ready_check(move || {
            ipc_c.send(IpcCommand::StartReadyCheck {
                label: "Bereit für Op?".to_string(),
            });
        });
    }

    {
        let ipc_c = ipc.clone();
        let weak = win.as_weak();
        win.on_respond_ready_check(move |ready| {
            if let Some(w) = weak.upgrade() {
                let cid = w.get_ready_check_id().to_string();
                if !cid.is_empty() {
                    ipc_c.send(IpcCommand::RespondReadyCheck {
                        check_id: cid,
                        ready,
                    });
                }
            }
        });
    }

    {
        let ipc_c = ipc.clone();
        win.on_send_ping(move |kind| {
            ipc_c.send(IpcCommand::SendQuickPing {
                kind: kind.to_string(),
                message: None,
            });
        });
    }

    {
        let weak = win.as_weak();
        let crew_w = crew_win.as_weak();
        let ct_w = contracts_win.as_weak();
        let sos_w = sos_win.as_weak();
        let ping_w = pings_win.as_weak();
        let vis = Rc::clone(&visible);
        win.on_hide_overlay(move || {
            *vis.borrow_mut() = false;
            if let Some(w) = weak.upgrade() {
                let _ = w.hide();
            }
            if let Some(cw) = crew_w.upgrade() {
                let _ = cw.hide();
            }
            if let Some(tw) = ct_w.upgrade() {
                let _ = tw.hide();
            }
            if let Some(sw) = sos_w.upgrade() {
                let _ = sw.hide();
            }
            if let Some(pw) = ping_w.upgrade() {
                let _ = pw.hide();
            }
        });
    }

    {
        let ipc_c = ipc.clone();
        win.on_submit_quick_lookup(move |raw| {
            let q = raw.trim().to_string();
            if !q.is_empty() {
                ipc_c.send(IpcCommand::LookupCitizen {
                    query: q,
                    force_refresh: false,
                    source: "overlay".to_string(),
                });
            }
        });
    }

    {
        let weak = win.as_weak();
        let inter = Rc::clone(&interactive);
        let op = Rc::clone(&opacity);
        win.on_close_quick_lookup(move || {
            *inter.borrow_mut() = false;
            if let Some(w) = weak.upgrade() {
                w.set_quick_lookup_open(false);
                w.set_interactive_mode(false);
            }
            apply_style_all_windows(true, *op.borrow(), false);
        });
    }

    {
        let ipc_c = ipc.clone();
        win.on_dismiss_kos_alert(move || {
            ipc_c.send(IpcCommand::DismissOverlayKosAlert);
        });
    }

    {
        let ipc_c = ipc.clone();
        win.on_report_kos_alert(move || {
            let st = ipc_c.latest();
            if let Some(ref alert) = st.overlay_kos_alert {
                ipc_c.send(IpcCommand::ReportKosToGroup {
                    handle: alert.handle.clone(),
                    reason: alert.reason.clone(),
                    org_tag: alert.org_tag.clone(),
                    severity: alert.severity.clone(),
                });
            }
        });
    }

    let _ = win.show();
    apply_style_to_title(TITLE_MAIN, true, *opacity.borrow(), false);

    let mut last_rev = u64::MAX;
    let mut last_asset_rev = u64::MAX;
    let mut last_detached_applied = *detached.borrow();
    let mut last_inter_applied = *interactive.borrow();
    let mut last_sos_count = 0usize;
    let mut last_injury_state: HashMap<String, (u8, Instant)> = HashMap::new();
    let mut last_ping_tick = Instant::now();
    let mut last_pulse_tick = Instant::now();
    let mut last_cfg_poll = Instant::now();
    let mut pulse_high = false;
    let mut has_pulse_target = false;
    let mut last_counts = (false, false, false, false); // members, contracts, sos, pings

    let timer = Timer::default();
    {
        let weak = win.as_weak();
        let crew_w = crew_win.as_weak();
        let ct_w = contracts_win.as_weak();
        let sos_w = sos_win.as_weak();
        let ping_w = pings_win.as_weak();
        let inter = Rc::clone(&interactive);
        let op = Rc::clone(&opacity);
        let det = Rc::clone(&detached);
        let vis = Rc::clone(&visible);
        let cfg_r = Rc::clone(&cfg_rc);
        let ipc_c = ipc.clone();
        let fy_c = fleetyards.clone();
        let rcache_rc = Rc::clone(&render_cache);

        timer.start(SlintTimerMode::Repeated, Duration::from_millis(120), move || {
            let (Some(w), Some(cw), Some(tw), Some(sw), Some(pw)) = (
                weak.upgrade(),
                crew_w.upgrade(),
                ct_w.upgrade(),
                sos_w.upgrade(),
                ping_w.upgrade(),
            ) else {
                return;
            };

            if take_overlay_close_request()
                || is_shutdown_all_requested_since(process_started_ms)
            {
                let _ = w.hide();
                let _ = cw.hide();
                let _ = tw.hide();
                let _ = sw.hide();
                let _ = pw.hide();
                let _ = slint::quit_event_loop();
                return;
            }

            // Periodically pick up Settings changes (detached tiles, visibility toggles, sound/volume)
            if last_cfg_poll.elapsed() >= Duration::from_secs(2) {
                last_cfg_poll = Instant::now();
                let fresh = Config::load(&resolve_config_path());
                let prev_det = *det.borrow();
                if fresh.overlay.detached_tiles != prev_det {
                    *det.borrow_mut() = fresh.overlay.detached_tiles;
                    w.set_detached_tiles(fresh.overlay.detached_tiles);
                }
                if fresh.overlay.tiles != cfg_r.borrow().overlay.tiles {
                    position_satellite_windows(&fresh.overlay.tiles, &cw, &tw, &sw, &pw);
                }
                w.set_show_sos(fresh.overlay.show_sos);
                w.set_show_ships(fresh.overlay.show_ships);
                w.set_show_contracts(fresh.overlay.show_contracts);
                w.set_show_pings(fresh.overlay.show_pings);
                w.set_show_shard_warning(fresh.overlay.show_shard_warning);
                *cfg_r.borrow_mut() = fresh;
            }

            let mut force_style_sync = false;
            if crate::config::take_overlay_toggle_interactive_request() {
                let next = !*inter.borrow();
                *inter.borrow_mut() = next;
                w.set_interactive_mode(next);
                cw.set_interactive_mode(next);
                tw.set_interactive_mode(next);
                sw.set_interactive_mode(next);
                pw.set_interactive_mode(next);
                if !next {
                    w.set_quick_lookup_open(false);
                }
                apply_style_all_windows(!next, *op.borrow(), next);
                force_style_sync = true;
            }

            if crate::config::take_overlay_quick_lookup_request() {
                *inter.borrow_mut() = true;
                *vis.borrow_mut() = true;
                w.set_interactive_mode(true);
                cw.set_interactive_mode(true);
                tw.set_interactive_mode(true);
                sw.set_interactive_mode(true);
                pw.set_interactive_mode(true);
                w.set_quick_lookup_open(false);
                w.set_quick_lookup_open(true);
                let _ = w.show();
                #[cfg(windows)]
                if let Some(hwnd) = overlay_win32::find_hwnd_by_title(TITLE_MAIN) {
                    overlay_win32::apply_overlay_styles_with_focus(hwnd, false, *op.borrow(), true);
                    overlay_win32::bring_hwnd_to_front(hwnd as isize);
                }
                force_style_sync = true;
            }

            let state = ipc_c.latest();
            let asset_rev = fy_c.asset_revision();
            let mut pulse_changed = false;
            if has_pulse_target && last_pulse_tick.elapsed() >= Duration::from_millis(620) {
                last_pulse_tick = Instant::now();
                pulse_high = !pulse_high;
                pulse_changed = true;
                w.set_alert_pulse(pulse_high);
                cw.set_alert_pulse(pulse_high);
                sw.set_alert_pulse(pulse_high);
            } else if !has_pulse_target && pulse_high {
                pulse_high = false;
                w.set_alert_pulse(false);
                cw.set_alert_pulse(false);
                sw.set_alert_pulse(false);
            }

            let cur_detached = *det.borrow();
            let cur_inter = *inter.borrow();
            if cur_detached != last_detached_applied || cur_inter != last_inter_applied || force_style_sync {
                last_detached_applied = cur_detached;
                last_inter_applied = cur_inter;
                cw.set_interactive_mode(cur_inter);
                tw.set_interactive_mode(cur_inter);
                sw.set_interactive_mode(cur_inter);
                pw.set_interactive_mode(cur_inter);
                let cur_cfg = cfg_r.borrow();
                sync_satellite_visibility(
                    cur_detached,
                    *vis.borrow(),
                    cur_inter,
                    *op.borrow(),
                    &cur_cfg,
                    last_counts.0,
                    last_counts.1,
                    last_counts.2,
                    last_counts.3,
                    &cw,
                    &tw,
                    &sw,
                    &pw,
                );
            }

            if state.revision == last_rev && asset_rev == last_asset_rev && !pulse_changed {
                if !state.recent_pings.is_empty()
                    && last_ping_tick.elapsed() >= Duration::from_secs(1)
                {
                    last_ping_tick = Instant::now();
                    let ping_model =
                        ModelRc::new(VecModel::from(build_overlay_pings(&state, Utc::now())));
                    w.set_pings(ping_model.clone());
                    pw.set_pings(ping_model);
                }
                return;
            }
            let is_new_state = state.revision != last_rev;
            last_rev = state.revision;
            last_asset_rev = asset_rev;
            last_ping_tick = Instant::now();

            let cur_cfg = cfg_r.borrow().clone();
            let dnd_muted = state.manual_status == "dnd";

            // Build members + medallions
            let mut rcache = rcache_rc.borrow_mut();
            let members_res = build_overlay_members(&state, Some(&fy_c), &mut rcache, pulse_high);
            drop(rcache);
            has_pulse_target = members_res.has_pulse_target;

            // Play configurable audio on new SOS, downed transition, or injured transition
            if is_new_state && !dnd_muted && cur_cfg.sync.overlay_sound_alerts {
                let mut play_urgent = false;
                let mut play_injured = false;
                let now = Instant::now();

                if state.active_sos.len() > last_sos_count && cur_cfg.sync.alert_sound_on_downed {
                    play_urgent = true;
                }

                for (uid, &lvl) in &members_res.injury_map {
                    match last_injury_state.get(uid).copied() {
                        Some((prev_lvl, last_at)) => {
                            if lvl == 2 && prev_lvl < 2 && cur_cfg.sync.alert_sound_on_downed {
                                if now.duration_since(last_at) >= DOWNED_ALERT_COOLDOWN {
                                    play_urgent = true;
                                    last_injury_state.insert(uid.clone(), (lvl, now));
                                }
                            } else if lvl == 1
                                && prev_lvl == 0
                                && cur_cfg.sync.alert_sound_on_injured
                            {
                                if now.duration_since(last_at) >= INJURY_ALERT_COOLDOWN {
                                    play_injured = true;
                                    last_injury_state.insert(uid.clone(), (lvl, now));
                                }
                            } else if lvl != prev_lvl {
                                last_injury_state.insert(uid.clone(), (lvl, last_at));
                            }
                        }
                        None => {
                            if lvl == 2 && cur_cfg.sync.alert_sound_on_downed {
                                play_urgent = true;
                            } else if lvl == 1 && cur_cfg.sync.alert_sound_on_injured {
                                play_injured = true;
                            }
                            last_injury_state.insert(uid.clone(), (lvl, now));
                        }
                    }
                }
                last_injury_state.retain(|uid, _| members_res.injury_map.contains_key(uid));

                if play_urgent {
                    alert_sound::play_alert(&cur_cfg.sync, true);
                } else if play_injured {
                    alert_sound::play_alert(&cur_cfg.sync, false);
                }
            }
            last_sos_count = state.active_sos.len();

            w.set_connected(state.connected);
            w.set_group_name(
                state
                    .active_group_name
                    .clone()
                    .unwrap_or_else(|| "Privat / Keine Gruppe".to_string())
                    .into(),
            );
            let syncing_count = state.live_members.iter().filter(|m| m.syncing).count() as i32;
            w.set_syncing_count(syncing_count);
            w.set_pinned_note(state.board.pinned_note.clone().unwrap_or_default().into());
            w.set_manual_status(state.manual_status.clone().into());
            w.set_has_shard_mismatch(!state.shard_consensus.mismatched_user_ulids.is_empty());
            w.set_shard_text(
                state
                    .shard_consensus
                    .majority_shard
                    .clone()
                    .unwrap_or_default()
                    .into(),
            );

            // Quick-Lookup result & KoS Alert Banner
            w.set_quick_lookup_loading(state.lookup_loading);
            w.set_quick_lookup_error(state.lookup_error.clone().unwrap_or_default().into());
            if let Some(ref d) = state.lookup_dossier {
                w.set_quick_lookup_has_result(true);
                w.set_quick_lookup_handle(d.citizen.handle.as_str().into());
                w.set_quick_lookup_uee_id(format!("#{}", d.citizen.uee_record_id).into());
                let standing_txt = match d.standing.average {
                    Some(avg) => {
                        let signed = if avg > 0.0 {
                            format!("+{avg:.1}")
                        } else {
                            format!("{avg:.1}")
                        };
                        format!("{signed} · {}", d.standing.label.as_deref().unwrap_or(""))
                    }
                    None => "Keine Bewertung".to_string(),
                };
                w.set_quick_lookup_standing(standing_txt.into());
                if let Some(km) = d.kos_matches.first() {
                    w.set_quick_lookup_is_kos(true);
                    w.set_quick_lookup_kos_text(
                        format!("[{}] {}: {}", km.organization_tag, km.severity_label, km.reason)
                            .into(),
                    );
                } else {
                    w.set_quick_lookup_is_kos(false);
                    w.set_quick_lookup_kos_text("".into());
                }
                w.set_quick_lookup_top_note(
                    d.notes
                        .first()
                        .map(|n| n.body.as_str())
                        .unwrap_or("")
                        .into(),
                );
            } else {
                w.set_quick_lookup_has_result(false);
            }

            if cur_cfg.lookup.overlay_show_kos_banner {
                if let Some(ref alert) = state.overlay_kos_alert {
                    w.set_has_kos_alert(true);
                    w.set_kos_alert_handle(alert.handle.as_str().into());
                    w.set_kos_alert_meta(
                        format!(
                            "[{}] {} · {}",
                            alert.org_tag,
                            crate::lookup::severity_label_de(&alert.severity),
                            alert.source_label
                        )
                        .into(),
                    );
                    w.set_kos_alert_reason(alert.reason.as_str().into());
                } else {
                    w.set_has_kos_alert(false);
                }
            } else {
                w.set_has_kos_alert(false);
            }

            // SOS
            let my_ulid = state.user_ulid.as_deref().unwrap_or("");
            let sos_rows: Vec<OverlaySosItem> = state
                .active_sos
                .iter()
                .map(|s| {
                    let rescuer_names: Vec<String> = s
                        .claimed_by_user_ulids
                        .iter()
                        .map(|uid| {
                            state
                                .live_members
                                .iter()
                                .find(|m| &m.user_ulid == uid)
                                .map(|m| m.name.clone())
                                .or_else(|| {
                                    state
                                        .friends
                                        .iter()
                                        .find(|f| &f.ulid == uid)
                                        .map(|f| f.name.clone())
                                })
                                .or_else(|| {
                                    (state.user_ulid.as_deref() == Some(uid.as_str()))
                                        .then(|| state.user_name.clone())
                                        .flatten()
                                })
                                .unwrap_or_else(|| uid.clone())
                        })
                        .collect();
                    OverlaySosItem {
                        alert_id: s.alert_id.clone().into(),
                        pilot: s.user_name.clone().into(),
                        location: s.location.clone().unwrap_or_default().into(),
                        shard: s.shard.clone().unwrap_or_default().into(),
                        rescuers: rescuer_names.join(", ").into(),
                        is_claimed_by_me: s
                            .claimed_by_user_ulids
                            .iter()
                            .any(|u| u == my_ulid),
                        can_claim: s.user_ulid != my_ulid,
                    }
                })
                .collect();
            let has_sos_items = !sos_rows.is_empty();
            let sos_model = ModelRc::new(VecModel::from(sos_rows));

            let has_downed = !members_res.downed_names.is_empty();
            let downed_str = members_res.downed_names.join(", ");
            w.set_has_downed_member(has_downed);
            w.set_downed_member_names(downed_str.as_str().into());
            sw.set_has_downed_member(has_downed);
            sw.set_downed_member_names(downed_str.as_str().into());

            w.set_sos_items(sos_model.clone());
            sw.set_sos_items(sos_model);

            // Ready-Check
            if let Some(ref rc) = state.ready_check {
                let ready_count = rc.responses.values().filter(|v| v.as_str() == "ready").count();
                w.set_has_ready_check(true);
                w.set_ready_check_id(rc.check_id.clone().into());
                w.set_ready_check_label(rc.label.clone().into());
                w.set_ready_check_progress(
                    format!("{ready_count}/{}", rc.target_user_ulids.len()).into(),
                );
            } else {
                w.set_has_ready_check(false);
            }

            let has_members = !members_res.cards.is_empty();
            let members_model = ModelRc::new(VecModel::from(members_res.cards));
            w.set_members(members_model.clone());
            cw.set_members(members_model.clone());
            sw.set_members(members_model);

            w.set_board_ships(ModelRc::new(VecModel::from(build_overlay_board_ships(
                &state,
            ))));

            let contract_rows = build_overlay_contracts(&state, current_unix_ms() as i64);
            let has_contracts = !contract_rows.is_empty();
            let contracts_model = ModelRc::new(VecModel::from(contract_rows));
            w.set_contracts(contracts_model.clone());
            tw.set_contracts(contracts_model);

            let ping_rows = build_overlay_pings(&state, Utc::now());
            let has_pings = !ping_rows.is_empty();
            let pings_model = ModelRc::new(VecModel::from(ping_rows));
            w.set_pings(pings_model.clone());
            pw.set_pings(pings_model);

            let mut grp_opts = vec![OverlayGroupOption {
                ulid: String::new().into(),
                name: "Privat / Aus".into(),
                selected: state.active_group_ulid.is_none(),
            }];
            for g in state.groups.iter().filter(|g| !g.joinable) {
                grp_opts.push(OverlayGroupOption {
                    ulid: g.ulid.clone().into(),
                    name: g.name.clone().into(),
                    selected: state.active_group_ulid.as_deref() == Some(g.ulid.as_str()),
                });
            }
            w.set_group_options(ModelRc::new(VecModel::from(grp_opts)));

            last_counts = (has_members, has_contracts, has_sos_items || has_downed, has_pings);
            if cur_detached {
                sync_satellite_visibility(
                    true,
                    *vis.borrow(),
                    cur_inter,
                    *op.borrow(),
                    &cur_cfg,
                    last_counts.0,
                    last_counts.1,
                    last_counts.2,
                    last_counts.3,
                    &cw,
                    &tw,
                    &sw,
                    &pw,
                );
            }
        });
    }

    let _ = slint::run_event_loop_until_quit();
    drop(timer);
    cfg.overlay.enabled = true;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync_protocol::{
        ContractTelemetryPayload, LiveMemberState, PerformanceTelemetryPayload, QuickPingItem,
        ShipTelemetryPayload, TelemetryPayload, VitalsTelemetryPayload,
    };

    #[test]
    fn build_overlay_members_renders_medallions_and_medical_alert_levels() {
        let state = SyncUiState {
            user_ulid: Some("u_ship".into()),
            board: crate::sync_protocol::GroupBoardState {
                ships: vec![BoardShip {
                    ulid: "s1".into(),
                    name: "Zeus".into(),
                    callsign: Some("Z1".into()),
                    assignments: vec![BoardAssignment {
                        user_ulid: "u_ship".into(),
                        user_name: "Alpha".into(),
                        crew_role: "pilot".into(),
                        crew_role_label: "Pilot".into(),
                    }],
                    ..Default::default()
                }],
                ..Default::default()
            },
            live_members: vec![
                LiveMemberState {
                    user_ulid: "u_off".into(),
                    name: "Echo".into(),
                    status: EffectiveStatus::Offline,
                    ..Default::default()
                },
                LiveMemberState {
                    user_ulid: "u_foot".into(),
                    name: "Charlie".into(),
                    status: EffectiveStatus::InGame,
                    syncing: true,
                    telemetry: Some(TelemetryPayload {
                        locomotion: Some("on_foot".into()),
                        star_system: Some("Stanton".into()),
                        location_leaf: Some("Orison".into()),
                        armistice: true,
                        vitals: Some(VitalsTelemetryPayload {
                            state: "alive".into(),
                            hp_ratio: Some(0.92),
                            o2_ratio: Some(0.88),
                            ..Default::default()
                        }),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                LiveMemberState {
                    user_ulid: "u_injured".into(),
                    name: "Foxtrot".into(),
                    status: EffectiveStatus::InGame,
                    syncing: true,
                    telemetry: Some(TelemetryPayload {
                        locomotion: Some("eva".into()),
                        vitals: Some(VitalsTelemetryPayload {
                            state: "alive".into(),
                            hp_ratio: Some(0.32),
                            o2_ratio: Some(0.75),
                            ..Default::default()
                        }),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                LiveMemberState {
                    user_ulid: "u_down".into(),
                    name: "Delta".into(),
                    status: EffectiveStatus::InGame,
                    syncing: true,
                    telemetry: Some(TelemetryPayload {
                        locomotion: Some("on_foot".into()),
                        vitals: Some(VitalsTelemetryPayload {
                            state: "incapacitated".into(),
                            hp_ratio: Some(0.0),
                            low_health: true,
                            ..Default::default()
                        }),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                LiveMemberState {
                    user_ulid: "u_ground".into(),
                    name: "Bravo".into(),
                    status: EffectiveStatus::InGame,
                    syncing: true,
                    telemetry: Some(TelemetryPayload {
                        locomotion: Some("seated".into()),
                        ship: Some(ShipTelemetryPayload {
                            name: Some("Ursa Medivac".into()),
                            vehicle_kind: Some("ground".into()),
                            hull: Some(0.81),
                            ..Default::default()
                        }),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                LiveMemberState {
                    user_ulid: "u_ship".into(),
                    name: "Alpha".into(),
                    status: EffectiveStatus::InGame,
                    syncing: true,
                    telemetry: Some(TelemetryPayload {
                        locomotion: Some("seated".into()),
                        ship: Some(ShipTelemetryPayload {
                            name: Some("RSI Zeus ES".into()),
                            vehicle_kind: Some("spaceship".into()),
                            master_mode: Some("SCM".into()),
                            hull: Some(0.95),
                            shields: Some(0.60),
                            h2_fuel: Some(0.74),
                            qt_fuel: Some(0.52),
                            boost_reserves: Some(0.90),
                            speed_ms: Some(142.0),
                            ..Default::default()
                        }),
                        perf: Some(PerformanceTelemetryPayload {
                            client_fps: Some(64.0),
                            server_fps: Some(28.0),
                            ping_ms: Some(22.0),
                        }),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        let mut cache = MedallionRenderCache::default();
        let res = build_overlay_members(&state, None, &mut cache, true);
        let cards = res.cards;
        assert_eq!(cards.len(), 6);
        assert_eq!(res.downed_names, vec!["Delta".to_string()]);
        assert!(res.has_pulse_target);

        // Downed alert sorts first with injury_level 2 and medallion
        assert_eq!(cards[0].name.as_str(), "Delta");
        assert_eq!(cards[0].injury_level, 2);
        assert!(cards[0].has_medallion);
        assert_eq!(cards[0].medallion_caption.as_str(), "DOWNED");
        assert!(cards[0].injury_banner.as_str().contains("MEDIC"));

        // Injured member sorts second (above normal syncing)
        assert_eq!(cards[1].name.as_str(), "Foxtrot");
        assert_eq!(cards[1].injury_level, 1);
        assert!(cards[1].has_medallion);
        assert!(cards[1].injury_banner.as_str().contains("VERLETZT"));

        // Self ship medallion
        assert_eq!(cards[2].name.as_str(), "Alpha");
        assert!(cards[2].has_medallion);
        assert_eq!(cards[2].medallion_caption.as_str(), "SHIELDS 60%");
        assert_eq!(cards[2].ship_name.as_str(), "RSI Zeus ES");
        assert_eq!(cards[2].ship_mode_pill.as_str(), "SCM");
        assert_eq!(cards[2].ship_speed_text.as_str(), "142 m/s");
        assert_eq!(cards[2].fuel_text.as_str(), "H2 74% · QT 52% · BST 90%");

        // Ground vehicle medallion
        assert_eq!(cards[3].name.as_str(), "Bravo");
        assert!(cards[3].has_medallion);
        assert_eq!(cards[3].medallion_caption.as_str(), "HÜLLE 81%");

        // Healthy on-foot person medallion
        assert_eq!(cards[4].name.as_str(), "Charlie");
        assert!(cards[4].has_medallion);
        assert_eq!(cards[4].medallion_caption.as_str(), "HP 92%");

        // Offline has no medallion
        assert_eq!(cards[5].name.as_str(), "Echo");
        assert!(!cards[5].has_medallion);
    }

    #[test]
    fn build_overlay_contracts_avoids_misleading_one_half_and_deduplicates() {
        let now = 1_700_000_000_000_i64;
        let state = SyncUiState {
            live_members: vec![
                LiveMemberState {
                    user_ulid: "u1".into(),
                    name: "Alpha".into(),
                    telemetry: Some(TelemetryPayload {
                        contract: Some(ContractTelemetryPayload {
                            title: "Bounty Assessment".into(),
                            objective: Some("Proceed to Yela".into()),
                            completed: 1,
                            total: 2,
                            ends_at_unix_ms: None,
                        }),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                LiveMemberState {
                    user_ulid: "u2".into(),
                    name: "Bravo".into(),
                    telemetry: Some(TelemetryPayload {
                        contract: Some(ContractTelemetryPayload {
                            title: "Bounty Assessment".into(),
                            objective: Some("Neutralize target".into()),
                            completed: 1,
                            total: 2,
                            ends_at_unix_ms: Some(now + 12 * 60_000),
                        }),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
                LiveMemberState {
                    user_ulid: "u3".into(),
                    name: "Charlie".into(),
                    telemetry: Some(TelemetryPayload {
                        contract: Some(ContractTelemetryPayload {
                            title: "Hauling Run".into(),
                            objective: Some("Deliver 3/5 SCU to Area18".into()),
                            completed: 1,
                            total: 2,
                            ends_at_unix_ms: None,
                        }),
                        ..Default::default()
                    }),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };

        let items = build_overlay_contracts(&state, now);
        assert_eq!(items.len(), 2);

        // Deduplicated sequential contract shows countdown instead of "1/2" and preserves objective
        assert_eq!(items[0].title.as_str(), "Bounty Assessment");
        assert_eq!(items[0].objective.as_str(), "Proceed to Yela");
        assert_eq!(items[0].meta.as_str(), "12m");

        // Inline counter overrides sequential "1/2"
        assert_eq!(items[1].title.as_str(), "Hauling Run");
        assert_eq!(items[1].objective.as_str(), "Deliver 3/5 SCU to Area18");
        assert_eq!(items[1].meta.as_str(), "3/5");
    }

    #[test]
    fn build_overlay_pings_translates_and_expires_old_entries() {
        let now = DateTime::parse_from_rfc3339("2027-01-01T21:00:00Z")
            .unwrap()
            .with_timezone(&Utc);
        let state = SyncUiState {
            recent_pings: vec![
                QuickPingItem {
                    id: "1".into(),
                    user_ulid: "u1".into(),
                    user_name: "syntafin".into(),
                    kind: "regroup".into(),
                    message: None,
                    created_at: "2027-01-01T20:59:58Z".into(),
                },
                QuickPingItem {
                    id: "2".into(),
                    user_ulid: "u2".into(),
                    user_name: "Alex".into(),
                    kind: "need_fuel".into(),
                    message: None,
                    created_at: "2027-01-01T20:59:30Z".into(),
                },
                QuickPingItem {
                    id: "3".into(),
                    user_ulid: "u3".into(),
                    user_name: "Sam".into(),
                    kind: "hostiles".into(),
                    message: None,
                    created_at: "2027-01-01T20:58:40Z".into(),
                },
                QuickPingItem {
                    id: "4".into(),
                    user_ulid: "u4".into(),
                    user_name: "Old".into(),
                    kind: "need_med".into(),
                    message: None,
                    created_at: "2027-01-01T20:50:00Z".into(),
                },
            ],
            ..Default::default()
        };

        let pings = build_overlay_pings(&state, now);
        assert_eq!(pings.len(), 3);
        assert_eq!(pings[0].text.as_str(), "Sammeln");
        assert_eq!(pings[0].age_text.as_str(), "gerade");
        assert_eq!(pings[0].level, 2);

        assert_eq!(pings[1].text.as_str(), "Treibstoff benötigt");
        assert_eq!(pings[1].age_text.as_str(), "vor 30 s");
        assert_eq!(pings[1].level, 3);

        assert_eq!(pings[2].text.as_str(), "Feindkontakt");
        assert_eq!(pings[2].age_text.as_str(), "vor 1 m");
        assert_eq!(pings[2].level, 4);
    }

    #[test]
    fn on_foot_ignores_stale_ship_payload_and_renders_person_medallion() {
        let state = SyncUiState {
            live_members: vec![LiveMemberState {
                user_ulid: "u_foot_stale".into(),
                name: "syntafin".into(),
                status: EffectiveStatus::InGame,
                syncing: true,
                telemetry: Some(TelemetryPayload {
                    locomotion: Some("on_foot".into()),
                    crew_role: Some("pilot".into()),
                    star_system: Some("Nyx".into()),
                    location_leaf: Some("Nyx I".into()),
                    ship: Some(ShipTelemetryPayload {
                        name: Some("RSI Zeus Mk II ES".into()),
                        vehicle_kind: Some("spaceship".into()),
                        hull: Some(0.95),
                        ..Default::default()
                    }),
                    vitals: Some(VitalsTelemetryPayload {
                        state: "alive".into(),
                        hp_ratio: Some(1.0),
                        thirst_ratio: Some(0.76),
                        hunger_ratio: Some(0.84),
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                ..Default::default()
            }],
            ..Default::default()
        };

        let mut cache = MedallionRenderCache::default();
        let res = build_overlay_members(&state, None, &mut cache, false);
        assert_eq!(res.cards.len(), 1);
        let card = &res.cards[0];
        assert_eq!(card.status_label.as_str(), "Zu Fuß");
        assert_eq!(card.role_text.as_str(), "");
        assert_eq!(card.ship_name.as_str(), "");
        assert_eq!(card.vehicle_line.as_str(), "");
        assert!(!card.has_hull);
        assert!(card.has_medallion);
        assert_eq!(card.medallion_caption.as_str(), "HP 100%");
        assert!(card.has_vitals);
        assert_eq!(card.o2_text.as_str(), "Wasser 76% · Nahrung 84%");
        assert!(cache.persons.contains_key("u_foot_stale"));
        assert!(!cache.ships.contains_key("u_foot_stale"));
    }

    #[test]
    fn downed_while_seated_prioritizes_person_emergency_medallion() {
        let state = SyncUiState {
            live_members: vec![LiveMemberState {
                user_ulid: "u_down_seated".into(),
                name: "PilotDown".into(),
                status: EffectiveStatus::InGame,
                syncing: true,
                telemetry: Some(TelemetryPayload {
                    locomotion: Some("seated".into()),
                    ship: Some(ShipTelemetryPayload {
                        name: Some("Drake Dragonfly".into()),
                        vehicle_kind: Some("gravlev".into()),
                        hull: Some(0.5),
                        ..Default::default()
                    }),
                    vitals: Some(VitalsTelemetryPayload {
                        state: "incapacitated".into(),
                        hp_ratio: Some(0.0),
                        o2_ratio: Some(0.5),
                        low_health: true,
                        ..Default::default()
                    }),
                    ..Default::default()
                }),
                ..Default::default()
            }],
            ..Default::default()
        };

        let mut cache = MedallionRenderCache::default();
        let res = build_overlay_members(&state, None, &mut cache, true);
        assert_eq!(res.cards.len(), 1);
        let card = &res.cards[0];
        assert_eq!(card.injury_level, 2);
        assert!(card.has_medallion);
        assert_eq!(card.medallion_caption.as_str(), "DOWNED");
        assert!(cache.persons.contains_key("u_down_seated"));
        assert!(!cache.ships.contains_key("u_down_seated"));
    }
}
