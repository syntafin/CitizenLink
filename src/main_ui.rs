use crate::alerts;
use crate::blueprints::{
    self, BlueprintEvent, BlueprintHistoryStore, BlueprintInfoCache, BlueprintInfoSite,
    BlueprintRecipeInfo,
};
use crate::config::{
    clear_main_window_close_request, current_unix_ms, is_presence_paused,
    is_shutdown_all_requested_since, request_config_reload, resolve_config_path,
    resolve_writable_config_path, set_presence_paused, take_main_window_close_request, Config,
    WidgetId,
};
use crate::economy::{EconomySession, EconomyStore, LedgerTimeframe, TxFilter};
use crate::economy_chart::{build_chart_points, render_wealth_chart};
use crate::i18n::Language;
use crate::layout::TimerMode;
use crate::log_watcher::{find_star_citizen_process, LogWatcher, StarCitizenProcess};
use crate::parser::apply_log_line;
use crate::secret_store;
use crate::settings_ui::{
    build_ui_texts, BlueprintHistoryItem, BlueprintMaterialRow, BlueprintModifierChip,
    BlueprintQualitySlot, CombatWidgetData, ContractWidgetData, EnvWidgetData, IconCache,
    LedgerSessionItem, LedgerSummaryData, LedgerTransactionItem, MainWindow, PerfWidgetData,
    QuantumWidgetData, SessionWidgetData, ShipWidgetData, VitalsWidgetData, WidgetRowPair,
    WidgetTexts, WidgetWeaponItem,
};
use crate::state::{
    build_preview_fixture, normalize_env_name, GameMode, PresenceState, PreviewScenario,
};
use crate::telemetry::{
    ActorVitalState, MasterMode, OperatorMode, QuantumState, TelemetryClient,
    TelemetryConnectionState, TelemetrySnapshot,
};
use chrono::{DateTime, Local, Utc};
use slint::{
    ComponentHandle, Model, ModelRc, SharedString, Timer, TimerMode as SlintTimerMode, VecModel,
    Weak,
};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

fn build_widget_texts(lang: Language) -> WidgetTexts {
    match lang {
        Language::De => WidgetTexts {
            no_telemetry: "Warte auf Live-Telemetrie aus Star Citizen...".into(),
            no_ship: "Aktuell in keinem Schiff oder Fahrzeug.".into(),
            no_contract: "Kein aktiver Vertrag verfolgt.".into(),
            vitals_title: "Vitalwerte".into(),
            vitals_hp: "Gesundheit".into(),
            vitals_o2: "Sauerstoff".into(),
            vitals_hunger: "Hunger".into(),
            vitals_thirst: "Durst".into(),
            vitals_hr: "Puls".into(),
            vitals_temp: "Körper".into(),
            vitals_no_air: "Kein O₂".into(),
            ship_title: "Schiffsinformationen".into(),
            ship_hull: "Hülle".into(),
            ship_shields: "Schilde".into(),
            ship_h2: "H₂".into(),
            ship_qt_fuel: "QT".into(),
            ship_boost: "Boost".into(),
            ship_speed: "Geschw.".into(),
            ship_alt: "Höhe".into(),
            combat_title: "Combat-Infos".into(),
            combat_misl_alert: "⚠ RAKETENWARNUNG".into(),
            combat_hit_alert: "⚠ UNTER BESCHUSS".into(),
            combat_prox_alert: "⚠ NÄHERUNGSALARM".into(),
            combat_decoys: "Decoys".into(),
            combat_noise: "Noise".into(),
            combat_preset: "Waffen / Modus".into(),
            combat_armistice: "Armistice".into(),
            combat_all_clear: "Keine akuten Bedrohungen.".into(),
            quantum_title: "Quantum & Navigation".into(),
            quantum_dest: "Zielort".into(),
            quantum_eta: "ETA".into(),
            quantum_dist: "Distanz".into(),
            quantum_spool: "Spool".into(),
            quantum_calib: "Kalibrierung".into(),
            quantum_loc: "Aktuelle Position".into(),
            contract_title: "Aktive Mission".into(),
            contract_objective: "Aktuelles Ziel".into(),
            contract_progress: "Fortschritt".into(),
            perf_title: "Server & Performance".into(),
            perf_client_fps: "Client FPS".into(),
            perf_server_fps: "Server FPS".into(),
            perf_ping: "Ping".into(),
            perf_vram: "VRAM".into(),
            perf_shard: "Shard".into(),
            env_title: "Umgebung & Planet".into(),
            env_temp: "Außentemp.".into(),
            env_atmo: "Atmosphäre".into(),
            env_breathable: "Atembar".into(),
            env_helmet: "Helm nötig".into(),
            env_rad: "Strahlung".into(),
            env_grav: "Schwerkraft".into(),
            env_pressure: "Druck".into(),
            env_heading: "Kurs".into(),
            session_title: "Session & Wirtschaft".into(),
            session_balance: "Kontostand".into(),
            session_delta: "Session-Delta".into(),
            session_recent_bp: "Letzte Blueprints".into(),
            session_no_bp: "Noch keine Blueprints in dieser Sitzung.".into(),
        },
        Language::Fr => WidgetTexts {
            no_telemetry: "En attente de la télémétrie en direct de Star Citizen...".into(),
            no_ship: "Aucun vaisseau ou véhicule actif.".into(),
            no_contract: "Aucun contrat suivi actuellement.".into(),
            vitals_title: "Signes vitaux".into(),
            vitals_hp: "Santé".into(),
            vitals_o2: "Oxygène".into(),
            vitals_hunger: "Faim".into(),
            vitals_thirst: "Soif".into(),
            vitals_hr: "Pouls".into(),
            vitals_temp: "Corps".into(),
            vitals_no_air: "Pas d'O₂".into(),
            ship_title: "Infos vaisseau".into(),
            ship_hull: "Coque".into(),
            ship_shields: "Boucliers".into(),
            ship_h2: "H₂".into(),
            ship_qt_fuel: "QT".into(),
            ship_boost: "Boost".into(),
            ship_speed: "Vitesse".into(),
            ship_alt: "Altitude".into(),
            combat_title: "Infos combat".into(),
            combat_misl_alert: "⚠ ALERTE MISSILE".into(),
            combat_hit_alert: "⚠ SOUS LE FEU".into(),
            combat_prox_alert: "⚠ PROXIMITÉ".into(),
            combat_decoys: "Leurres".into(),
            combat_noise: "Brouilleur".into(),
            combat_preset: "Armes / Mode".into(),
            combat_armistice: "Armistice".into(),
            combat_all_clear: "Aucune menace immédiate.".into(),
            quantum_title: "Quantum & Navigation".into(),
            quantum_dest: "Destination".into(),
            quantum_eta: "ETA".into(),
            quantum_dist: "Distance".into(),
            quantum_spool: "Spool".into(),
            quantum_calib: "Calibration".into(),
            quantum_loc: "Position actuelle".into(),
            contract_title: "Mission active".into(),
            contract_objective: "Objectif actuel".into(),
            contract_progress: "Progression".into(),
            perf_title: "Serveur & Performances".into(),
            perf_client_fps: "FPS Client".into(),
            perf_server_fps: "FPS Serveur".into(),
            perf_ping: "Ping".into(),
            perf_vram: "VRAM".into(),
            perf_shard: "Shard".into(),
            env_title: "Environnement & Planète".into(),
            env_temp: "Temp. ext.".into(),
            env_atmo: "Atmosphère".into(),
            env_breathable: "Respirable".into(),
            env_helmet: "Casque requis".into(),
            env_rad: "Radiation".into(),
            env_grav: "Gravité".into(),
            env_pressure: "Pression".into(),
            env_heading: "Cap".into(),
            session_title: "Session & Économie".into(),
            session_balance: "Solde".into(),
            session_delta: "Delta session".into(),
            session_recent_bp: "Derniers plans".into(),
            session_no_bp: "Aucun plan reçu pour l'instant.".into(),
        },
        Language::En => WidgetTexts {
            no_telemetry: "Waiting for live Star Citizen telemetry...".into(),
            no_ship: "Not currently in a ship or vehicle.".into(),
            no_contract: "No active contract tracked.".into(),
            vitals_title: "Vitals".into(),
            vitals_hp: "Health".into(),
            vitals_o2: "Oxygen".into(),
            vitals_hunger: "Hunger".into(),
            vitals_thirst: "Thirst".into(),
            vitals_hr: "HR".into(),
            vitals_temp: "Body".into(),
            vitals_no_air: "No O₂".into(),
            ship_title: "Ship Info".into(),
            ship_hull: "Hull".into(),
            ship_shields: "Shields".into(),
            ship_h2: "H₂".into(),
            ship_qt_fuel: "QT".into(),
            ship_boost: "Boost".into(),
            ship_speed: "Speed".into(),
            ship_alt: "Altitude".into(),
            combat_title: "Combat Info".into(),
            combat_misl_alert: "⚠ MISSILE WARNING".into(),
            combat_hit_alert: "⚠ UNDER FIRE".into(),
            combat_prox_alert: "⚠ PROXIMITY ALERT".into(),
            combat_decoys: "Decoys".into(),
            combat_noise: "Noise".into(),
            combat_preset: "Weapons / Mode".into(),
            combat_armistice: "Armistice".into(),
            combat_all_clear: "No immediate threats.".into(),
            quantum_title: "Quantum & Navigation".into(),
            quantum_dest: "Destination".into(),
            quantum_eta: "ETA".into(),
            quantum_dist: "Distance".into(),
            quantum_spool: "Spool".into(),
            quantum_calib: "Calibration".into(),
            quantum_loc: "Current Location".into(),
            contract_title: "Active Contract".into(),
            contract_objective: "Current Objective".into(),
            contract_progress: "Progress".into(),
            perf_title: "Server & Performance".into(),
            perf_client_fps: "Client FPS".into(),
            perf_server_fps: "Server FPS".into(),
            perf_ping: "Ping".into(),
            perf_vram: "VRAM".into(),
            perf_shard: "Shard".into(),
            env_title: "Environment & Planet".into(),
            env_temp: "Ext. Temp".into(),
            env_atmo: "Atmosphere".into(),
            env_breathable: "Breathable".into(),
            env_helmet: "Helmet Req.".into(),
            env_rad: "Radiation".into(),
            env_grav: "Gravity".into(),
            env_pressure: "Pressure".into(),
            env_heading: "Heading".into(),
            session_title: "Session & Economy".into(),
            session_balance: "Balance".into(),
            session_delta: "Session Delta".into(),
            session_recent_bp: "Recent Blueprints".into(),
            session_no_bp: "No blueprints received yet.".into(),
        },
    }
}

fn format_thousands(n: i64) -> String {
    let neg = n < 0;
    let digits = n.unsigned_abs().to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3 + 1);
    if neg {
        out.push('-');
    }
    let len = digits.len();
    for (i, ch) in digits.chars().enumerate() {
        if i > 0 && (len - i) % 3 == 0 {
            out.push('.');
        }
        out.push(ch);
    }
    out
}

fn format_eta(secs: f32) -> String {
    let s = secs.max(0.0).round() as u64;
    if s >= 3600 {
        format!("{}h {:02}m", s / 3600, (s % 3600) / 60)
    } else if s >= 60 {
        format!("{}:{:02} min", s / 60, s % 60)
    } else {
        format!("{s} s")
    }
}

fn format_distance(meters: f64) -> String {
    let km = meters / 1_000.0;
    if km >= 1_000_000.0 {
        format!("{:.1} Gm", km / 1_000_000.0)
    } else if km >= 1_000.0 {
        format!("{:.1} Mm", km / 1_000.0)
    } else if km >= 1.0 {
        format!("{:.0} km", km)
    } else {
        format!("{:.0} m", meters)
    }
}

fn build_widget_rows(enabled: &[WidgetId]) -> ModelRc<WidgetRowPair> {
    let mut rows = Vec::new();
    let mut i = 0;
    while i < enabled.len() {
        let left = enabled[i].to_id();
        let right = if i + 1 < enabled.len() {
            enabled[i + 1].to_id()
        } else {
            -1
        };
        rows.push(WidgetRowPair {
            left_id: left,
            right_id: right,
        });
        i += 2;
    }
    ModelRc::new(VecModel::from(rows))
}

fn build_vitals_data(snap: Option<&TelemetrySnapshot>, lang: Language) -> VitalsWidgetData {
    let Some(s) = snap else {
        return VitalsWidgetData::default();
    };
    let Some(v) = &s.vitals else {
        return VitalsWidgetData::default();
    };

    let hp_r = v.health.map(|g| g.ratio()).unwrap_or(1.0);
    let o2_r = v.oxygen.map(|g| g.ratio()).unwrap_or(1.0);
    let hu_r = v.hunger.map(|g| g.ratio()).unwrap_or(1.0);
    let th_r = v.thirst.map(|g| g.ratio()).unwrap_or(1.0);

    let vital_state_text = match (s.vital_state, lang) {
        (ActorVitalState::Alive, Language::De) => "Aktiv",
        (ActorVitalState::Alive, Language::Fr) => "Vivant",
        (ActorVitalState::Alive, Language::En) => "Alive",
        (ActorVitalState::Incapacitated, Language::De) => "Bewusstlos",
        (ActorVitalState::Incapacitated, Language::Fr) => "Inconscient",
        (ActorVitalState::Incapacitated, Language::En) => "Downed",
        (ActorVitalState::Dead, Language::De) => "Tot",
        (ActorVitalState::Dead, Language::Fr) => "Mort",
        (ActorVitalState::Dead, Language::En) => "Dead",
    };

    let intox_text = match (v.intoxication_level, lang) {
        (1, Language::De) => "Leicht berauscht",
        (2, Language::De) => "Berauscht",
        (3.., Language::De) => "Überdosis!",
        (1, Language::Fr) => "Légèrement ivre",
        (2, Language::Fr) => "Intoxiqué",
        (3.., Language::Fr) => "Overdose !",
        (1, Language::En) => "Mild Intox.",
        (2, Language::En) => "Intoxicated",
        (3.., Language::En) => "Overdosed!",
        _ => "",
    };

    VitalsWidgetData {
        has_data: true,
        health_ratio: hp_r,
        health_text: format!("{}%", (hp_r * 100.0).round() as i32).into(),
        oxygen_ratio: o2_r,
        oxygen_text: format!("{}%", (o2_r * 100.0).round() as i32).into(),
        hunger_ratio: hu_r,
        hunger_text: format!("{}%", (hu_r * 100.0).round() as i32).into(),
        thirst_ratio: th_r,
        thirst_text: format!("{}%", (th_r * 100.0).round() as i32).into(),
        heart_rate_text: v
            .heart_rate
            .map(|hr| format!("{} BPM", hr.round() as i32))
            .unwrap_or_default()
            .into(),
        body_temp_text: v
            .body_temperature
            .map(|t| format!("{:.1}°C", t.current))
            .unwrap_or_default()
            .into(),
        intox_level: v.intoxication_level,
        intox_text: intox_text.into(),
        breathable: s.breathable_atmosphere,
        vital_state_text: vital_state_text.into(),
        is_downed: s.is_downed || s.vital_state != ActorVitalState::Alive,
    }
}

fn build_ship_data(
    snap: Option<&TelemetrySnapshot>,
    fleetyards: &crate::fleetyards::FleetYardsCache,
    visual_cache: &mut Option<(crate::ship_visual::ShipVisualCacheKey, slint::Image)>,
) -> ShipWidgetData {
    let Some(v) = snap.and_then(|s| s.vehicle.as_ref()) else {
        *visual_cache = None;
        return ShipWidgetData::default();
    };

    let master_mode = match v.master_mode {
        MasterMode::Nav => {
            if v.quantum_spooled {
                "NAV • QT"
            } else {
                "NAV"
            }
        }
        MasterMode::Scm => "SCM",
        MasterMode::Stealth => "STEALTH",
        MasterMode::Unknown => "",
    };

    let hull_r = v.health.unwrap_or(1.0).clamp(0.0, 1.0);
    let shield_r = v.shields_level.unwrap_or(0.0).clamp(0.0, 1.0);

    let (h2_r, has_qt, qt_r, boost_r, boost_crit, speed_text, alt_text, g_text) =
        if let Some(inst) = &v.instruments {
            let alt = if let Some(asl) = inst.altitude_m {
                if inst.radar_altitude_m > 0.0 && inst.radar_altitude_m < 2000.0 {
                    format!("{:.0} m (R)", inst.radar_altitude_m)
                } else {
                    format!("{:.0} m", asl)
                }
            } else if inst.radar_altitude_m > 0.0 {
                format!("{:.0} m", inst.radar_altitude_m)
            } else {
                "—".to_string()
            };
            let g_str = inst
                .g_force_current
                .map(|g| format!("{:.1} G", g))
                .unwrap_or_default();
            (
                inst.hydrogen_fuel,
                inst.quantum_fuel.is_some(),
                inst.quantum_fuel.unwrap_or(0.0),
                inst.boost_reserves,
                inst.boost_critical,
                format!("{:.0} m/s", inst.speed_ms),
                alt,
                g_str,
            )
        } else {
            (
                0.0,
                false,
                0.0,
                0.0,
                false,
                "—".to_string(),
                "—".to_string(),
                String::new(),
            )
        };

    let gear_text = match v.systems.gear_deployed {
        Some(true) => "GEAR ▼",
        Some(false) => "GEAR ▲",
        None => "",
    };
    let vtol_text = match v.systems.vtol_deployed {
        Some(true) => "VTOL ON",
        _ => "",
    };
    let doors_text = match (v.systems.doors_open, v.systems.doors_locked) {
        (Some(true), _) => "DOORS OPEN",
        (Some(false), Some(true)) => "LOCKED",
        _ => "",
    };
    let coupled_text = match v.systems.coupled {
        Some(true) => "CPLD",
        Some(false) => "DECPLD",
        None => "",
    };

    let (resolved_slug, ship_img) = fleetyards.get_or_request_ship_image(
        (!v.class_name.trim().is_empty()).then_some(v.class_name.as_str()),
        (!v.display_name.trim().is_empty()).then_some(v.display_name.as_str()),
        v.is_landed,
    );
    let spec = crate::ship_visual::ShipVisualSpec {
        shields_ratio: v.shields_level,
        shield_faces: v.shield_faces.clone(),
        hull_ratio: v.health,
        combat_alert: v.under_fire || v.missile_warning,
        pulse_high: false,
    };
    let img_tag = if ship_img.is_some() {
        resolved_slug.as_deref()
    } else {
        None
    };
    let cache_key = spec.cache_key(img_tag, v.is_landed);
    let ship_visual = match visual_cache.as_ref() {
        Some((k, img)) if k == &cache_key => img.clone(),
        _ => {
            let rendered = crate::ship_visual::render_ship_medallion(
                &spec,
                ship_img.as_deref(),
            );
            *visual_cache = Some((cache_key, rendered.clone()));
            rendered
        }
    };

    ShipWidgetData {
        has_data: true,
        has_visual: true,
        ship_visual,
        name: if !v.display_name.is_empty() {
            v.display_name.clone()
        } else {
            v.class_name.clone()
        }
        .into(),
        manufacturer: v.manufacturer.clone().into(),
        master_mode: master_mode.into(),
        hull_ratio: hull_r,
        hull_text: format!("{}%", (hull_r * 100.0).round() as i32).into(),
        shield_ratio: shield_r,
        shield_text: if v.shields_level.is_some() {
            format!("{}%", (shield_r * 100.0).round() as i32)
        } else {
            "—".to_string()
        }
        .into(),
        shield_face_count: v.shield_faces.len() as i32,
        shield_f0: v.shield_faces.first().copied().unwrap_or(0.0),
        shield_f1: v.shield_faces.get(1).copied().unwrap_or(0.0),
        shield_f2: v.shield_faces.get(2).copied().unwrap_or(0.0),
        shield_f3: v.shield_faces.get(3).copied().unwrap_or(0.0),
        hydrogen_ratio: h2_r,
        hydrogen_text: format!("{}%", (h2_r * 100.0).round() as i32).into(),
        has_quantum_fuel: has_qt,
        quantum_fuel_ratio: qt_r,
        quantum_fuel_text: format!("{}%", (qt_r * 100.0).round() as i32).into(),
        boost_ratio: boost_r,
        boost_text: format!("{}%", (boost_r * 100.0).round() as i32).into(),
        boost_critical: boost_crit,
        speed_text: speed_text.into(),
        altitude_text: alt_text.into(),
        g_force_text: g_text.into(),
        is_landed: v.is_landed,
        gear_text: gear_text.into(),
        vtol_text: vtol_text.into(),
        doors_text: doors_text.into(),
        coupled_text: coupled_text.into(),
        cruise_active: v.systems.cruise_mode.unwrap_or(false),
    }
}

fn build_combat_data(snap: Option<&TelemetrySnapshot>) -> CombatWidgetData {
    let Some(s) = snap else {
        return CombatWidgetData::default();
    };
    let ann = s
        .vehicle
        .as_ref()
        .map(|v| v.annunciators.clone())
        .unwrap_or_default();
    let op_str = match s.operator_mode {
        OperatorMode::Combat => "Combat",
        OperatorMode::Missile => "Missile",
        OperatorMode::Turret => "Turret",
        OperatorMode::Mining => "Mining",
        OperatorMode::Salvage => "Salvage",
        OperatorMode::Scanning => "Scanning",
        OperatorMode::Flight => "Flight",
        OperatorMode::QuantumNavigation => "Quantum",
        _ => "",
    };

    let (decoy, noise, preset, gimbals, weapons) = if let Some(wf) = &s.weapons {
        let items: Vec<WidgetWeaponItem> = wf
            .weapons
            .iter()
            .take(5)
            .map(|w| WidgetWeaponItem {
                name: w.name.clone().into(),
                powered: w.is_powered,
                ready: w.ready_to_fire,
                in_preset: w.in_preset,
            })
            .collect();
        (
            wf.decoy_count as i32,
            wf.noise_count as i32,
            wf.preset_name.clone(),
            wf.gimbals_locked,
            ModelRc::new(VecModel::from(items)),
        )
    } else {
        (0, 0, String::new(), false, ModelRc::default())
    };

    CombatWidgetData {
        has_data: true,
        missile_warning: ann.misl_warn,
        under_fire: ann.hit_warn,
        prox_warning: ann.prox_warn,
        decoy_count: decoy,
        noise_count: noise,
        preset_name: preset.into(),
        gimbals_locked: gimbals,
        operator_mode: op_str.into(),
        crime_stat: s.crime_stat as i32,
        armistice: s.location.as_ref().is_some_and(|l| l.armistice_zone),
        warn_pwr: ann.pwr_warn,
        warn_wpn: ann.wpn_warn,
        warn_thr: ann.thr_warn,
        warn_shld: ann.shld_warn,
        warn_cool: ann.cool_warn,
        weapons,
    }
}

fn build_quantum_data(snap: Option<&TelemetrySnapshot>, lang: Language) -> QuantumWidgetData {
    let Some(s) = snap else {
        return QuantumWidgetData::default();
    };
    let qt = s.vehicle.as_ref().and_then(|v| v.quantum.as_ref());
    let (qt_state_text, qt_active, dest, spool, calib, eta, dist) = if let Some(q) = qt {
        let st = match (q.state, lang) {
            (QuantumState::Off, _) => "OFF",
            (QuantumState::Idle, Language::De) => "Bereit",
            (QuantumState::Idle, Language::Fr) => "Prêt",
            (QuantumState::Idle, Language::En) => "Idle",
            (QuantumState::Aligning, Language::De) => "Kalibriert",
            (QuantumState::Aligning, Language::Fr) => "Alignement",
            (QuantumState::Aligning, Language::En) => "Aligning",
            (QuantumState::Traveling, Language::De) => "Im Sprung",
            (QuantumState::Traveling, Language::Fr) => "En saut",
            (QuantumState::Traveling, Language::En) => "Traveling",
            (QuantumState::Cooldown, _) => "Cooldown",
            (QuantumState::Unknown, _) => "",
        };
        let active = matches!(q.state, QuantumState::Aligning | QuantumState::Traveling);
        (
            st.to_string(),
            active,
            q.destination.clone().unwrap_or_default(),
            q.spool_ratio,
            q.calibration_ratio,
            q.eta_seconds.map(format_eta).unwrap_or_default(),
            q.remaining_distance_m
                .map(format_distance)
                .unwrap_or_default(),
        )
    } else {
        (String::new(), false, String::new(), 0.0, 0.0, String::new(), String::new())
    };

    let (loc_path, juris, armistice) = if let Some(l) = &s.location {
        (
            l.full_path(),
            l.jurisdiction.clone().unwrap_or_default(),
            l.armistice_zone,
        )
    } else {
        (String::new(), String::new(), false)
    };

    QuantumWidgetData {
        has_data: qt.is_some() || !loc_path.is_empty(),
        qt_state_text: qt_state_text.into(),
        qt_active,
        destination: dest.into(),
        spool_ratio: spool,
        calib_ratio: calib,
        eta_text: eta.into(),
        distance_text: dist.into(),
        location_path: loc_path.into(),
        jurisdiction: juris.into(),
        armistice,
    }
}

fn build_contract_data(snap: Option<&TelemetrySnapshot>) -> ContractWidgetData {
    let Some(c) = snap.and_then(|s| s.contract.as_ref()) else {
        return ContractWidgetData::default();
    };
    let (ratio, progress_text) = match crate::telemetry::evaluate_contract_progress(
        c.current_objective.as_deref(),
        c.objectives_completed,
        c.objectives_total,
    ) {
        crate::telemetry::ContractProgressDisplay::Exact { done, total } => (
            (done as f32 / total as f32).clamp(0.0, 1.0),
            format!("{done} / {total}"),
        ),
        crate::telemetry::ContractProgressDisplay::Completed => (1.0, "100%".to_string()),
        crate::telemetry::ContractProgressDisplay::Sequential { .. }
        | crate::telemetry::ContractProgressDisplay::None => (0.0, String::new()),
    };
    let expiry_text = c
        .ends_at_unix_ms
        .and_then(|end_ms| {
            let now_ms = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .ok()?
                .as_millis() as i64;
            let rem_s = (end_ms - now_ms) / 1000;
            if rem_s > 0 {
                Some(format!("⏱ {}", format_eta(rem_s as f32)))
            } else {
                None
            }
        })
        .unwrap_or_default();

    ContractWidgetData {
        has_data: true,
        title: c.title.clone().into(),
        giver: c.giver_name.clone().unwrap_or_default().into(),
        objective: c.current_objective.clone().unwrap_or_default().into(),
        progress_ratio: ratio,
        progress_text: progress_text.into(),
        expiry_text: expiry_text.into(),
    }
}

fn build_perf_data(snap: Option<&TelemetrySnapshot>) -> PerfWidgetData {
    let Some(d) = snap.and_then(|s| s.debug.as_ref()) else {
        return PerfWidgetData::default();
    };
    let c_lvl = if d.client_fps >= 45.0 {
        1
    } else if d.client_fps >= 25.0 {
        2
    } else {
        3
    };
    let s_lvl = match d.server_fps {
        Some(sf) if sf >= 15.0 => 1,
        Some(sf) if sf >= 8.0 => 2,
        Some(_) => 3,
        None => 2,
    };
    let (has_vram, vram_ratio, vram_text) = match (d.vram_used_mb, d.vram_budget_mb) {
        (Some(used), Some(budget)) if budget > 0 => (
            true,
            (used as f32 / budget as f32).clamp(0.0, 1.0),
            format!("{:.1} / {:.1} GB", used as f32 / 1024.0, budget as f32 / 1024.0),
        ),
        _ => (false, 0.0, String::new()),
    };

    PerfWidgetData {
        has_data: true,
        client_fps_text: format!("{:.0}", d.client_fps).into(),
        client_fps_level: c_lvl,
        frame_time_text: if d.frame_time_ms > 0.0 {
            format!("{:.1} ms", d.frame_time_ms)
        } else {
            String::new()
        }
        .into(),
        server_fps_text: d
            .server_fps
            .map(|sf| format!("{:.1}", sf))
            .unwrap_or_else(|| "—".to_string())
            .into(),
        server_fps_level: s_lvl,
        server_hitches_text: d
            .server_hitch_count
            .filter(|&h| h > 0)
            .map(|h| format!("Hitches: {h}"))
            .unwrap_or_default()
            .into(),
        ping_text: d
            .ping_ms
            .map(|p| format!("{:.0} ms", p))
            .unwrap_or_else(|| "—".to_string())
            .into(),
        packet_loss_text: d
            .packet_loss_percent
            .filter(|&pl| pl > 0.05)
            .map(|pl| format!("Loss: {:.1}%", pl))
            .unwrap_or_default()
            .into(),
        has_vram,
        vram_ratio,
        vram_text: vram_text.into(),
        shard_text: d
            .shard_name
            .clone()
            .or_else(|| d.shard_id.clone())
            .unwrap_or_default()
            .into(),
    }
}

fn build_env_data(snap: Option<&TelemetrySnapshot>) -> EnvWidgetData {
    let Some(s) = snap else {
        return EnvWidgetData::default();
    };
    let has_any = s.external_temperature.is_some()
        || s.ambient_radiation.is_some()
        || s.vitals.as_ref().is_some_and(|v| v.gravity.is_some());
    if !has_any {
        return EnvWidgetData::default();
    }

    let ext_temp = s.external_temperature;
    let rad = s.ambient_radiation.unwrap_or(0.0);
    let grav = s.vitals.as_ref().and_then(|v| v.gravity);
    let press = s.vitals.as_ref().and_then(|v| v.pressure);
    let heading = s
        .vehicle
        .as_ref()
        .and_then(|v| v.instruments.as_ref())
        .map(|i| i.heading_deg);

    EnvWidgetData {
        has_data: true,
        ext_temp_text: ext_temp
            .map(|t| format!("{:.1}°C", t))
            .unwrap_or_else(|| "—".to_string())
            .into(),
        ext_temp_extreme: ext_temp.is_some_and(|t| t <= -35.0 || t >= 55.0),
        breathable: s.breathable_atmosphere,
        radiation_text: format!("{:.2} mSv", rad).into(),
        radiation_high: rad > 0.5,
        gravity_text: grav
            .map(|g| format!("{:.2} G", g))
            .unwrap_or_else(|| "—".to_string())
            .into(),
        pressure_text: press
            .map(|p| format!("{:.2} atm", p))
            .unwrap_or_else(|| "—".to_string())
            .into(),
        atmo_density_text: String::new().into(),
        heading_text: heading
            .map(|h| format!("{:.0}°", h))
            .unwrap_or_default()
            .into(),
    }
}

fn build_session_data(
    snap: Option<&TelemetrySnapshot>,
    bp_history: &[BlueprintEvent],
    show_delta: bool,
) -> SessionWidgetData {
    let balance = snap.and_then(|s| s.uec_balance);
    let initial = snap.and_then(|s| s.initial_uec_balance);
    let delta = match (balance, initial) {
        (Some(cur), Some(init)) => Some(cur - init),
        _ => None,
    };
    let (has_delta, delta_text, delta_pos, delta_neg) = match delta {
        Some(d) if d > 0 => (true, format!("+{} aUEC", format_thousands(d)), true, false),
        Some(d) if d < 0 => (true, format!("{} aUEC", format_thousands(d)), false, true),
        Some(_) => (true, "±0 aUEC".to_string(), false, false),
        None => (false, String::new(), false, false),
    };

    let recent: Vec<String> = bp_history
        .iter()
        .take(3)
        .map(|ev| ev.name.clone())
        .collect();

    SessionWidgetData {
        has_balance: balance.is_some(),
        balance_text: balance
            .map(|b| format!("{} aUEC", format_thousands(b)))
            .unwrap_or_default()
            .into(),
        show_delta,
        has_delta,
        delta_text: delta_text.into(),
        delta_positive: delta_pos,
        delta_negative: delta_neg,
        crime_stat: snap.map(|s| s.crime_stat as i32).unwrap_or(0),
        recent_bp_count: recent.len() as i32,
        recent_bp_1: recent.first().cloned().unwrap_or_default().into(),
        recent_bp_2: recent.get(1).cloned().unwrap_or_default().into(),
        recent_bp_3: recent.get(2).cloned().unwrap_or_default().into(),
    }
}

const MAX_VISIBLE_TRANSACTIONS: usize = 100;

fn format_signed_auec(value: i64) -> String {
    if value > 0 {
        format!("+{} aUEC", format_thousands(value))
    } else if value < 0 {
        format!("{} aUEC", format_thousands(value))
    } else {
        "±0 aUEC".to_string()
    }
}

fn format_spaced_signed_num(value: i64) -> String {
    if value > 0 {
        format!("+ {}", format_thousands(value))
    } else if value < 0 {
        format!("- {}", format_thousands(value.unsigned_abs() as i64))
    } else {
        "± 0".to_string()
    }
}

fn format_short_time(ts_unix: i64, same_day: bool, lang: Language) -> String {
    let Some(dt_utc) = DateTime::from_timestamp(ts_unix, 0) else {
        return String::new();
    };
    let local: DateTime<Local> = dt_utc.with_timezone(&Local);
    if same_day {
        local.format("%H:%M").to_string()
    } else if matches!(lang, Language::En) {
        local.format("%m-%d %H:%M").to_string()
    } else {
        local.format("%d.%m. %H:%M").to_string()
    }
}

fn format_duration_compact(secs: i64) -> String {
    let s = secs.max(0);
    let h = s / 3600;
    let m = (s % 3600) / 60;
    if h > 0 {
        format!("{h}h {m:02}m")
    } else if m > 0 {
        format!("{m} min")
    } else {
        format!("{s} s")
    }
}

fn format_local_datetime(ts_unix: i64, lang: Language) -> String {
    let Some(dt_utc) = DateTime::from_timestamp(ts_unix, 0) else {
        return String::new();
    };
    let local: DateTime<Local> = dt_utc.with_timezone(&Local);
    if matches!(lang, Language::En) {
        local.format("%Y-%m-%d %H:%M").to_string()
    } else {
        local.format("%d.%m.%Y %H:%M").to_string()
    }
}

fn format_local_datetime_sec(ts_unix: i64, lang: Language) -> String {
    let Some(dt_utc) = DateTime::from_timestamp(ts_unix, 0) else {
        return String::new();
    };
    let local: DateTime<Local> = dt_utc.with_timezone(&Local);
    if matches!(lang, Language::En) {
        local.format("%Y-%m-%d %H:%M:%S").to_string()
    } else {
        local.format("%d.%m.%Y %H:%M:%S").to_string()
    }
}

fn is_session_live(
    sess: &EconomySession,
    active_proc: Option<StarCitizenProcess>,
    tel_connected: bool,
    now_unix: i64,
) -> bool {
    if !tel_connected {
        return false;
    }
    if let Some(p) = active_proc {
        if sess.sc_pid == p.pid && sess.sc_start_ts == p.start_timestamp() {
            return true;
        }
    }
    now_unix - sess.last_seen_at_unix <= 60
}

fn sync_ledger_ui(win: &MainWindow, st: &MainAppState, lang: Language) {
    let preferred_or_active = st
        .log_state
        .env
        .as_deref()
        .filter(|s| !s.trim().is_empty())
        .or_else(|| {
            (!st.config.preferred_env.trim().is_empty())
                .then_some(st.config.preferred_env.as_str())
        });
    let envs = st.economy_store.available_envs(preferred_or_active);
    let selected_env = if envs.iter().any(|e| e == &st.ledger_selected_env) {
        st.ledger_selected_env.clone()
    } else {
        envs.first()
            .cloned()
            .unwrap_or_else(|| "LIVE".to_string())
    };

    let env_model: Vec<SharedString> = envs.iter().map(|e| SharedString::from(e.as_str())).collect();
    win.set_ledger_envs(ModelRc::new(VecModel::from(env_model)));
    win.set_ledger_selected_env(selected_env.clone().into());
    win.set_ledger_timeframe(st.ledger_timeframe.to_index());
    win.set_ledger_tx_filter(st.ledger_tx_filter.to_index());
    win.set_ledger_confirm_clear(st.ledger_confirm_clear);

    let tel_state = st.telemetry.connection_state();
    let telemetry_ready = st.config.use_telemetry
        && !matches!(
            tel_state,
            TelemetryConnectionState::Disabled
                | TelemetryConnectionState::MissingPassphrase
                | TelemetryConnectionState::InvalidHost
                | TelemetryConnectionState::Unauthenticated
        );
    let tel_connected = st.config.use_telemetry && tel_state == TelemetryConnectionState::Connected;

    let now_unix = Utc::now().timestamp();
    let filtered = st
        .economy_store
        .filter_sessions(&selected_env, st.ledger_timeframe, now_unix);
    let all_env_sessions = st
        .economy_store
        .filter_sessions(&selected_env, LedgerTimeframe::All, now_unix);

    if filtered.is_empty() {
        let empty_chart = render_wealth_chart(&[], lang);
        win.set_ledger_chart_image(empty_chart.image);
        win.set_ledger_summary(LedgerSummaryData {
            has_data: false,
            telemetry_ready,
            ..Default::default()
        });
        win.set_ledger_sessions(ModelRc::default());
        win.set_ledger_transactions(ModelRc::default());
        return;
    }

    let active_selected_sess = st
        .ledger_selected_session_id
        .as_deref()
        .and_then(|sel_id| filtered.iter().copied().find(|s| s.id == sel_id));
    let view_sessions: Vec<&EconomySession> = if let Some(s) = active_selected_sess {
        vec![s]
    } else {
        filtered.clone()
    };

    let total_income: i64 = view_sessions
        .iter()
        .map(|s| s.total_income)
        .fold(0i64, i64::saturating_add);
    let total_expense: i64 = view_sessions
        .iter()
        .map(|s| s.total_expense)
        .fold(0i64, i64::saturating_add);
    let net_delta = total_income.saturating_sub(total_expense);
    let offline_sum: i64 = view_sessions
        .iter()
        .filter_map(|s| s.offline_delta)
        .fold(0i64, i64::saturating_add);
    let wallet_balance = view_sessions
        .last()
        .or_else(|| filtered.last())
        .or_else(|| all_env_sessions.last())
        .map(|s| s.end_balance)
        .unwrap_or(0);

    let single_detail = view_sessions.len() == 1;
    let total_view_tx: usize = view_sessions.iter().map(|s| s.transactions.len()).sum();
    let chart_uses_tx_detail = single_detail || (total_view_tx > 0 && total_view_tx <= 60);
    let points = build_chart_points(&view_sessions, single_detail);
    let chart = render_wealth_chart(&points, lang);

    let (chart_title, chart_subtitle) = match (single_detail, chart_uses_tx_detail, lang) {
        (true, _, Language::De) => (
            "Guthaben-Entwicklung (Sitzung)",
            "Verlauf der Kontostandsänderungen in dieser Sitzung",
        ),
        (true, _, Language::Fr) => (
            "Évolution du solde (Session)",
            "Variations du solde durant cette session",
        ),
        (true, _, Language::En) => (
            "Balance History (Session)",
            "Balance changes during this session",
        ),
        (false, true, Language::De) => (
            "Guthaben-Entwicklung",
            "Buchungsgenauer Verlauf über die Sitzungen im gewählten Zeitraum",
        ),
        (false, true, Language::Fr) => (
            "Évolution du solde",
            "Courbe détaillée des opérations sur la période",
        ),
        (false, true, Language::En) => (
            "Balance History",
            "Transaction-level curve across sessions in the selected period",
        ),
        (false, false, Language::De) => (
            "Guthaben-Entwicklung über Sitzungen",
            "Endstand je Sitzung im gewählten Zeitraum",
        ),
        (false, false, Language::Fr) => (
            "Évolution du solde entre sessions",
            "Solde final par session sur la période",
        ),
        (false, false, Language::En) => (
            "Balance Over Sessions",
            "Ending balance per session in the selected period",
        ),
    };

    let session_count_text = match (filtered.len(), lang) {
        (1, Language::De) => "1 Sitzung".to_string(),
        (n, Language::De) => format!("{n} Sitzungen"),
        (1, Language::Fr) => "1 session".to_string(),
        (n, Language::Fr) => format!("{n} sessions"),
        (1, Language::En) => "1 session".to_string(),
        (n, Language::En) => format!("{n} sessions"),
    };

    let ui_tr = build_ui_texts(lang);
    let scope_label = if single_detail {
        ui_tr.ledger_hero_diff_session
    } else {
        ui_tr.ledger_hero_diff_period
    };
    let selected_session_label = active_selected_sess
        .map(|s| match lang {
            Language::De => format!("Sitzung {}", format_local_datetime(s.started_at_unix, lang)),
            Language::Fr => format!("Session {}", format_local_datetime(s.started_at_unix, lang)),
            Language::En => format!("Session {}", format_local_datetime(s.started_at_unix, lang)),
        })
        .unwrap_or_default();

    win.set_ledger_chart_image(chart.image);
    win.set_ledger_summary(LedgerSummaryData {
        has_data: true,
        telemetry_ready,
        scope_label,
        has_selected_session: active_selected_sess.is_some(),
        selected_session_label: selected_session_label.into(),
        current_balance_text: format!("{} aUEC", format_thousands(wallet_balance)).into(),
        wallet_balance_text: format_thousands(wallet_balance).into(),
        net_delta_text: format_signed_auec(net_delta).into(),
        net_value_text: format_spaced_signed_num(net_delta).into(),
        net_positive: net_delta > 0,
        net_negative: net_delta < 0,
        total_income_text: format!("+{} aUEC", format_thousands(total_income)).into(),
        income_value_text: if total_income > 0 {
            format!("+ {}", format_thousands(total_income))
        } else {
            "0".to_string()
        }
        .into(),
        total_expense_text: if total_expense > 0 {
            format!("-{} aUEC", format_thousands(total_expense))
        } else {
            "0 aUEC".to_string()
        }
        .into(),
        expense_value_text: if total_expense > 0 {
            format!("- {}", format_thousands(total_expense))
        } else {
            "0".to_string()
        }
        .into(),
        has_offline_delta: offline_sum != 0,
        offline_delta_text: format_signed_auec(offline_sum).into(),
        session_count_text: format!("({session_count_text})").into(),
        chart_title: chart_title.into(),
        chart_subtitle: chart_subtitle.into(),
        chart_y_max: chart.y_max_label.into(),
        chart_y_mid: chart.y_mid_label.into(),
        chart_y_min: chart.y_min_label.into(),
        chart_x_start: chart.x_start_label.into(),
        chart_x_mid: chart.x_mid_label.into(),
        chart_x_end: chart.x_end_label.into(),
        has_offline_jump: chart.has_offline_jump,
    });

    // Session bars scaled relative to the largest income/expense bar in view.
    let max_bar = filtered
        .iter()
        .map(|s| s.total_income.max(s.total_expense))
        .max()
        .unwrap_or(0)
        .max(1) as f32;

    let session_items: Vec<LedgerSessionItem> = filtered
        .iter()
        .rev()
        .map(|s| {
            let net = s.net_delta();
            let tx_count = s.transactions.len();
            let tx_count_text = match (tx_count, lang) {
                (0, _) => String::new(),
                (1, Language::De) => "1 Buchung".to_string(),
                (n, Language::De) => format!("{n} Buchungen"),
                (1, Language::Fr) => "1 op.".to_string(),
                (n, Language::Fr) => format!("{n} op."),
                (1, Language::En) => "1 entry".to_string(),
                (n, Language::En) => format!("{n} entries"),
            };
            let proc_for_live = if st.config.is_remote_telemetry() {
                None
            } else {
                st.active_proc
            };
            LedgerSessionItem {
                id: s.id.clone().into(),
                selected: active_selected_sess.is_some_and(|sel| sel.id == s.id),
                date_label: format_local_datetime(s.started_at_unix, lang).into(),
                duration_label: format_duration_compact(s.duration_secs()).into(),
                is_live: is_session_live(s, proc_for_live, tel_connected, now_unix),
                balance_range_text: format!(
                    "{} -> {} aUEC",
                    format_thousands(s.start_balance),
                    format_thousands(s.end_balance)
                )
                .into(),
                net_text: format_signed_auec(net).into(),
                net_positive: net > 0,
                net_negative: net < 0,
                income_text: if s.total_income > 0 {
                    format!("+{} aUEC", format_thousands(s.total_income))
                } else {
                    "0 aUEC".to_string()
                }
                .into(),
                income_ratio: (s.total_income as f32 / max_bar).clamp(0.0, 1.0),
                expense_text: if s.total_expense > 0 {
                    format!("-{} aUEC", format_thousands(s.total_expense))
                } else {
                    "0 aUEC".to_string()
                }
                .into(),
                expense_ratio: (s.total_expense as f32 / max_bar).clamp(0.0, 1.0),
                has_offline_delta: s.offline_delta.is_some_and(|d| d != 0),
                offline_delta_text: s
                    .offline_delta
                    .map(format_signed_auec)
                    .unwrap_or_default()
                    .into(),
                tx_count_text: tx_count_text.into(),
            }
        })
        .collect();
    win.set_ledger_sessions(ModelRc::new(VecModel::from(session_items)));

    let first_tx_ts = view_sessions
        .first()
        .map(|s| s.started_at_unix)
        .unwrap_or(0);
    let last_tx_ts = view_sessions
        .last()
        .map(|s| s.last_seen_at_unix)
        .unwrap_or(0);
    let same_day_tx = single_detail
        || match (
            DateTime::from_timestamp(first_tx_ts, 0),
            DateTime::from_timestamp(last_tx_ts, 0),
        ) {
            (Some(a), Some(b)) => {
                a.with_timezone(&Local).date_naive() == b.with_timezone(&Local).date_naive()
            }
            _ => true,
        };

    // Transactions newest first, filtered and capped for responsiveness.
    let mut tx_items = Vec::new();
    'outer: for s in view_sessions.iter().rev() {
        for tx in s.transactions.iter().rev() {
            match st.ledger_tx_filter {
                TxFilter::IncomeOnly if tx.delta <= 0 => continue,
                TxFilter::ExpenseOnly if tx.delta >= 0 => continue,
                _ => {}
            }
            let mut ctx_parts = Vec::new();
            if let Some(ref c) = tx.contract {
                if !c.trim().is_empty() {
                    ctx_parts.push(c.trim().to_string());
                }
            }
            if let Some(ref act) = tx.activity {
                if !act.trim().is_empty() {
                    ctx_parts.push(act.trim().to_string());
                }
            }
            if let Some(ref loc) = tx.location {
                if !loc.trim().is_empty() {
                    ctx_parts.push(loc.trim().to_string());
                }
            }
            if let Some(ref ship) = tx.ship {
                if !ship.trim().is_empty() {
                    ctx_parts.push(ship.trim().to_string());
                }
            }
            tx_items.push(LedgerTransactionItem {
                delta_text: format_signed_auec(tx.delta).into(),
                short_delta_text: format_spaced_signed_num(tx.delta).into(),
                short_time_text: format_short_time(tx.timestamp_unix, same_day_tx, lang).into(),
                is_income: tx.delta > 0,
                balance_after_text: format!("{} aUEC", format_thousands(tx.balance_after)).into(),
                context_text: ctx_parts.join(" • ").into(),
                timestamp_text: format_local_datetime_sec(tx.timestamp_unix, lang).into(),
            });
            if tx_items.len() >= MAX_VISIBLE_TRANSACTIONS {
                break 'outer;
            }
        }
    }
    win.set_ledger_transactions(ModelRc::new(VecModel::from(tx_items)));
}

struct MainUiModels {
    bp_history: Rc<VecModel<BlueprintHistoryItem>>,
    bp_materials: Rc<VecModel<BlueprintMaterialRow>>,
    bp_quality_slots: Rc<VecModel<BlueprintQualitySlot>>,
    bp_total_stats: Rc<VecModel<BlueprintModifierChip>>,
}

impl MainUiModels {
    fn new(win: &MainWindow) -> Self {
        let bp_history = Rc::new(VecModel::default());
        let bp_materials = Rc::new(VecModel::default());
        let bp_quality_slots = Rc::new(VecModel::default());
        let bp_total_stats = Rc::new(VecModel::default());
        win.set_bp_history(ModelRc::from(bp_history.clone()));
        win.set_bp_materials(ModelRc::from(bp_materials.clone()));
        win.set_bp_quality_slots(ModelRc::from(bp_quality_slots.clone()));
        win.set_bp_total_stats(ModelRc::from(bp_total_stats.clone()));
        Self {
            bp_history,
            bp_materials,
            bp_quality_slots,
            bp_total_stats,
        }
    }
}

#[derive(Debug, Clone)]
enum BlueprintLookupState {
    Loading,
    Found(BlueprintRecipeInfo),
    NotFound,
    Error(String),
}

struct MainAppState {
    config: Config,
    config_mtime: Option<SystemTime>,
    telemetry: TelemetryClient,
    log_watcher: LogWatcher,
    log_state: PresenceState,
    bp_history: Vec<BlueprintEvent>,
    bp_history_sig: Option<(i32, Vec<(String, String, bool)>)>,
    bp_selected_key: Option<String>,
    bp_selected_name: Option<String>,
    bp_batch_count: u32,
    bp_slot_qualities: Vec<u32>,
    bp_slot_qualities_for: Option<String>,
    bp_loading_step: i32,
    bp_info_cache: Arc<Mutex<BlueprintInfoCache>>,
    bp_lookup_states: Arc<Mutex<HashMap<String, BlueprintLookupState>>>,
    bp_locations_loading: Arc<Mutex<HashSet<String>>>,
    bp_feedback: Option<(String, Instant)>,
    bp_last_lang: Option<i32>,
    economy_store: EconomyStore,
    economy_mtime: Option<SystemTime>,
    active_proc: Option<StarCitizenProcess>,
    ledger_selected_env: String,
    ledger_selected_session_id: Option<String>,
    ledger_timeframe: LedgerTimeframe,
    ledger_tx_filter: TxFilter,
    ledger_confirm_clear: bool,
    fleetyards: crate::fleetyards::FleetYardsCache,
    ship_visual_cache: Option<(crate::ship_visual::ShipVisualCacheKey, slint::Image)>,
    tick: u32,
}

impl MainAppState {
    fn new() -> Self {
        let cfg_path = resolve_config_path();
        let config_mtime = fs::metadata(&cfg_path).and_then(|m| m.modified()).ok();
        let config = Config::load(&cfg_path);
        let stored_pass = secret_store::load_passphrase();
        let telemetry = TelemetryClient::start(
            config.use_telemetry,
            config.telemetry_host.clone(),
            config.telemetry_port,
            stored_pass,
        );
        let mut log_watcher = LogWatcher::new();
        let mut log_state = PresenceState::default();
        let (lines, reset) = log_watcher.poll(&config);
        if reset {
            log_state.reset();
        }
        for line in &lines {
            apply_log_line(&mut log_state, line);
        }
        let bp_history = BlueprintHistoryStore::load_default().entries().to_vec();
        let bp_info_cache = Arc::new(Mutex::new(BlueprintInfoCache::load_default()));
        let bp_lookup_states = Arc::new(Mutex::new(HashMap::new()));
        let bp_locations_loading = Arc::new(Mutex::new(HashSet::new()));
        let economy_store = EconomyStore::load_default();
        let economy_mtime = fs::metadata(economy_store.path())
            .and_then(|m| m.modified())
            .ok();
        let active_proc = find_star_citizen_process();
        let initial_env = log_state
            .env
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| {
                (!config.preferred_env.trim().is_empty()).then_some(config.preferred_env.as_str())
            })
            .map(normalize_env_name)
            .unwrap_or_else(|| "LIVE".to_string());

        Self {
            config,
            config_mtime,
            telemetry,
            log_watcher,
            log_state,
            bp_history,
            bp_history_sig: None,
            bp_selected_key: None,
            bp_selected_name: None,
            bp_batch_count: 1,
            bp_slot_qualities: Vec::new(),
            bp_slot_qualities_for: None,
            bp_loading_step: 0,
            bp_info_cache,
            bp_lookup_states,
            bp_locations_loading,
            bp_feedback: None,
            bp_last_lang: None,
            economy_store,
            economy_mtime,
            active_proc,
            ledger_selected_env: initial_env,
            ledger_selected_session_id: None,
            ledger_timeframe: LedgerTimeframe::All,
            ledger_tx_filter: TxFilter::All,
            ledger_confirm_clear: false,
            fleetyards: crate::fleetyards::FleetYardsCache::new(),
            ship_visual_cache: None,
            tick: 0,
        }
    }

    fn ensure_commodity_locations(&self, recipe: &BlueprintRecipeInfo, weak_win: &Weak<MainWindow>) {
        let now_unix = Utc::now().timestamp();
        let mut to_fetch = Vec::new();
        {
            let Ok(cache) = self.bp_info_cache.lock() else {
                return;
            };
            let Ok(mut loading) = self.bp_locations_loading.lock() else {
                return;
            };
            for slot in &recipe.slots {
                if slot.kind != "resource" {
                    continue;
                }
                let Some(url) = slot
                    .commodity_api_url
                    .as_deref()
                    .filter(|u| u.starts_with("https://api.star-citizen.wiki/api/commodities/"))
                else {
                    continue;
                };
                if cache.get_fresh_locations(url, now_unix).is_some() {
                    continue;
                }
                if loading.insert(url.to_string()) {
                    to_fetch.push(url.to_string());
                    if to_fetch.len() >= 6 {
                        break;
                    }
                }
            }
        }

        if to_fetch.is_empty() {
            return;
        }

        let cache_arc = Arc::clone(&self.bp_info_cache);
        let loading_arc = Arc::clone(&self.bp_locations_loading);
        let weak_thread = weak_win.clone();
        thread::spawn(move || {
            for url in to_fetch {
                let done_unix = Utc::now().timestamp();
                if let Ok(locs) = blueprints::fetch_commodity_mining_locations(&url) {
                    if let Ok(mut cache) = cache_arc.lock() {
                        cache.insert_locations_and_save(&url, locs, done_unix);
                    }
                }
                if let Ok(mut loading) = loading_arc.lock() {
                    loading.remove(&url);
                }
            }
            let _ = weak_thread.upgrade_in_event_loop(|w| {
                w.invoke_sync_blueprint_async();
            });
        });
    }

    fn ensure_blueprint_lookup(&self, name: &str, force: bool, weak_win: &Weak<MainWindow>) {
        let key = blueprints::normalize_blueprint_lookup_key(name);
        if key.is_empty() {
            return;
        }
        let now_unix = Utc::now().timestamp();

        if !force {
            if let Ok(states) = self.bp_lookup_states.lock() {
                match states.get(&key) {
                    Some(BlueprintLookupState::Found(recipe)) => {
                        let r = recipe.clone();
                        drop(states);
                        self.ensure_commodity_locations(&r, weak_win);
                        return;
                    }
                    Some(BlueprintLookupState::Loading | BlueprintLookupState::NotFound) => {
                        return;
                    }
                    _ => {}
                }
            }
            if let Ok(cache) = self.bp_info_cache.lock() {
                if let Some(cached) = cache.get_fresh(name, now_unix) {
                    let recipe_opt = cached.clone();
                    drop(cache);
                    if let Ok(mut states) = self.bp_lookup_states.lock() {
                        let next_state = match &recipe_opt {
                            Some(recipe) => BlueprintLookupState::Found(recipe.clone()),
                            None => BlueprintLookupState::NotFound,
                        };
                        states.insert(key, next_state);
                    }
                    if let Some(recipe) = recipe_opt {
                        self.ensure_commodity_locations(&recipe, weak_win);
                    }
                    return;
                }
            }
        }

        if let Ok(mut states) = self.bp_lookup_states.lock() {
            states.insert(key.clone(), BlueprintLookupState::Loading);
        }

        let name_owned = name.trim().to_string();
        let cache_arc = Arc::clone(&self.bp_info_cache);
        let states_arc = Arc::clone(&self.bp_lookup_states);
        let loading_arc = Arc::clone(&self.bp_locations_loading);
        let weak_thread = weak_win.clone();
        thread::spawn(move || {
            let result = blueprints::fetch_blueprint_recipe(&name_owned);
            let done_unix = Utc::now().timestamp();
            let mut found_recipe = None;
            match result {
                Ok(Some(recipe)) => {
                    found_recipe = Some(recipe.clone());
                    if let Ok(mut states) = states_arc.lock() {
                        states.insert(key, BlueprintLookupState::Found(recipe.clone()));
                    }
                    if let Ok(mut cache) = cache_arc.lock() {
                        cache.insert_and_save(&name_owned, Some(recipe), done_unix);
                    }
                }
                Ok(None) => {
                    if let Ok(mut states) = states_arc.lock() {
                        states.insert(key, BlueprintLookupState::NotFound);
                    }
                    if let Ok(mut cache) = cache_arc.lock() {
                        cache.insert_and_save(&name_owned, None, done_unix);
                    }
                }
                Err(err) => {
                    if let Ok(mut states) = states_arc.lock() {
                        states.insert(key, BlueprintLookupState::Error(err));
                    }
                }
            }

            let _ = weak_thread.upgrade_in_event_loop(|w| {
                w.invoke_sync_blueprint_async();
            });

            // Immediately fetch mining locations in the same background worker if not cached yet.
            if let Some(recipe) = found_recipe {
                let mut to_fetch = Vec::new();
                if let (Ok(cache), Ok(mut loading)) = (cache_arc.lock(), loading_arc.lock()) {
                    let loc_now = Utc::now().timestamp();
                    for slot in &recipe.slots {
                        if slot.kind != "resource" {
                            continue;
                        }
                        if let Some(url) = slot.commodity_api_url.as_deref() {
                            if cache.get_fresh_locations(url, loc_now).is_none()
                                && loading.insert(url.to_string())
                            {
                                to_fetch.push(url.to_string());
                                if to_fetch.len() >= 6 {
                                    break;
                                }
                            }
                        }
                    }
                }
                if !to_fetch.is_empty() {
                    for url in to_fetch {
                        let loc_done = Utc::now().timestamp();
                        if let Ok(locs) = blueprints::fetch_commodity_mining_locations(&url) {
                            if let Ok(mut cache) = cache_arc.lock() {
                                cache.insert_locations_and_save(&url, locs, loc_done);
                            }
                        }
                        if let Ok(mut loading) = loading_arc.lock() {
                            loading.remove(&url);
                        }
                    }
                    let _ = weak_thread.upgrade_in_event_loop(|w| {
                        w.invoke_sync_blueprint_async();
                    });
                }
            }
        });
    }

    fn selected_recipe(&self) -> Option<BlueprintRecipeInfo> {
        let name = self.bp_selected_name.as_deref()?;
        let key = blueprints::normalize_blueprint_lookup_key(name);
        if let Ok(states) = self.bp_lookup_states.lock() {
            if let Some(BlueprintLookupState::Found(recipe)) = states.get(&key) {
                return Some(recipe.clone());
            }
        }
        let now_unix = Utc::now().timestamp();
        if let Ok(cache) = self.bp_info_cache.lock() {
            if let Some(Some(recipe)) = cache.get_fresh(name, now_unix) {
                return Some(recipe.clone());
            }
        }
        None
    }

    fn ensure_slot_qualities(&mut self, lookup_key: &str, recipe: &BlueprintRecipeInfo) {
        if self.bp_slot_qualities_for.as_deref() != Some(lookup_key)
            || self.bp_slot_qualities.len() != recipe.slots.len()
        {
            self.bp_slot_qualities = recipe
                .slots
                .iter()
                .map(|s| 500u32.max(s.min_quality).min(1000))
                .collect();
            self.bp_slot_qualities_for = Some(lookup_key.to_string());
        }
    }

    fn direct_wiki_db_url(&self, name: &str) -> Option<String> {
        let key = blueprints::normalize_blueprint_lookup_key(name);
        if let Ok(states) = self.bp_lookup_states.lock() {
            if let Some(BlueprintLookupState::Found(recipe)) = states.get(&key) {
                if let Some(url) = recipe.web_url.as_ref().filter(|u| u.starts_with("https://")) {
                    return Some(url.clone());
                }
            }
        }
        let now_unix = Utc::now().timestamp();
        if let Ok(cache) = self.bp_info_cache.lock() {
            if let Some(Some(recipe)) = cache.get_fresh(name, now_unix) {
                if let Some(url) = recipe.web_url.as_ref().filter(|u| u.starts_with("https://")) {
                    return Some(url.clone());
                }
            }
        }
        None
    }

    fn reload_economy_if_changed(&mut self, force: bool) {
        let path = self.economy_store.path().to_path_buf();
        let cur_mtime = fs::metadata(&path).and_then(|m| m.modified()).ok();
        if force || cur_mtime != self.economy_mtime {
            self.economy_mtime = cur_mtime;
            self.economy_store = EconomyStore::load_from(path);
        }
    }

    fn reload_if_config_changed(&mut self) {
        let cfg_path = resolve_config_path();
        let cur_mtime = fs::metadata(&cfg_path).and_then(|m| m.modified()).ok();
        if cur_mtime != self.config_mtime {
            self.config_mtime = cur_mtime;
            self.config = Config::load(&cfg_path);
            self.telemetry.reconfigure(
                self.config.use_telemetry,
                self.config.telemetry_host.clone(),
                self.config.telemetry_port,
                secret_store::load_passphrase(),
            );
        }
    }

    fn poll_log(&mut self) {
        let (lines, reset) = self.log_watcher.poll(&self.config);
        if reset {
            self.log_state.reset();
        }
        for line in &lines {
            apply_log_line(&mut self.log_state, line);
        }
    }
}

fn lang_id(lang: Language) -> i32 {
    match lang {
        Language::De => 0,
        Language::En => 1,
        Language::Fr => 2,
    }
}

fn quality_level(quality: u32) -> i32 {
    if quality > 500 {
        1
    } else if quality < 500 {
        -1
    } else {
        0
    }
}

fn build_quality_slot_item(
    idx: usize,
    slot: &blueprints::BlueprintAssemblySlot,
    quality: u32,
) -> BlueprintQualitySlot {
    let clamped = quality.clamp(slot.min_quality.min(1000), 1000);
    let mods: Vec<BlueprintModifierChip> = slot
        .modifiers
        .iter()
        .filter(|m| m.has_scaling())
        .filter_map(|m| {
            let delta = m.delta_percent_at(clamped)?;
            let label = if !m.name.trim().is_empty() {
                m.name.trim()
            } else {
                m.key.trim()
            };
            Some(BlueprintModifierChip {
                text: format!("{label}: {}", blueprints::format_delta_percent(delta)).into(),
                level: blueprints::delta_level(delta),
            })
        })
        .collect();
    let display_key = if !slot.key.trim().is_empty() {
        slot.key.trim()
    } else {
        slot.name.trim()
    };
    BlueprintQualitySlot {
        slot_index: idx as i32,
        slot_key: display_key.into(),
        material_name: slot.material_name.as_str().into(),
        min_quality: slot.min_quality.min(1000) as i32,
        quality: clamped as i32,
        quality_text: format!("{clamped} / 1000").into(),
        quality_level: quality_level(clamped),
        has_scaling: !mods.is_empty(),
        modifiers: ModelRc::new(VecModel::from(mods)),
    }
}

fn compute_quality_preset(slots: &[blueprints::BlueprintAssemblySlot], qualities: &[u32]) -> i32 {
    let scaling: Vec<(u32, u32)> = slots
        .iter()
        .enumerate()
        .filter(|(_, s)| s.has_quality_scaling())
        .filter_map(|(i, s)| Some((s.min_quality.min(1000), *qualities.get(i)?)))
        .collect();
    if scaling.is_empty() {
        return 1;
    }
    if scaling.iter().all(|&(min_q, q)| q == min_q) {
        0
    } else if scaling.iter().all(|&(min_q, q)| q == 500u32.max(min_q)) {
        1
    } else if scaling.iter().all(|&(_, q)| q == 1000) {
        2
    } else {
        -1
    }
}

fn build_combined_stat_chips(
    recipe: &BlueprintRecipeInfo,
    slot_qualities: &[u32],
) -> Vec<BlueprintModifierChip> {
    recipe
        .compute_combined_stats(slot_qualities)
        .into_iter()
        .map(|(label, delta)| BlueprintModifierChip {
            text: format!("{label}: {}", blueprints::format_delta_percent(delta)).into(),
            level: blueprints::delta_level(delta),
        })
        .collect()
}

fn sync_blueprint_history_if_dirty(
    win: &MainWindow,
    st: &mut MainAppState,
    models: &MainUiModels,
    lang: Language,
) {
    let lid = lang_id(lang);
    let sig_items: Vec<(String, String, bool)> = st
        .bp_history
        .iter()
        .map(|ev| {
            (
                ev.event_key.clone(),
                ev.formatted_local_time_for(lang),
                ev.api_dispatched,
            )
        })
        .collect();
    let new_sig = (lid, sig_items);
    if st.bp_history_sig.as_ref() == Some(&new_sig) {
        return;
    }

    let bp_items: Vec<BlueprintHistoryItem> = st
        .bp_history
        .iter()
        .zip(new_sig.1.iter())
        .map(|(ev, (_, formatted_time, _))| BlueprintHistoryItem {
            event_key: ev.event_key.clone().into(),
            name: ev.name.clone().into(),
            timestamp: formatted_time.as_str().into(),
            meta: ev.formatted_meta().into(),
            api_sent: ev.api_dispatched,
        })
        .collect();

    let count_label = if bp_items.is_empty() {
        String::new()
    } else {
        format!("({})", bp_items.len())
    };
    models.bp_history.set_vec(bp_items);
    win.set_bp_count_label(count_label.into());
    st.bp_history_sig = Some(new_sig);
}

fn sync_blueprint_detail(
    win: &MainWindow,
    st: &mut MainAppState,
    models: &MainUiModels,
    lang: Language,
) {
    let Some(sel_key) = st.bp_selected_key.clone() else {
        win.set_bp_selected_key("".into());
        win.set_bp_detail_state(0);
        return;
    };
    let Some(sel_name) = st.bp_selected_name.clone() else {
        win.set_bp_selected_key("".into());
        win.set_bp_detail_state(0);
        return;
    };

    win.set_bp_selected_key(sel_key.into());
    win.set_bp_batch_count(st.bp_batch_count as i32);

    let lookup_key = blueprints::normalize_blueprint_lookup_key(&sel_name);
    let now_unix = Utc::now().timestamp();
    let state_opt = st
        .bp_lookup_states
        .lock()
        .ok()
        .and_then(|g| g.get(&lookup_key).cloned());

    let resolved = state_opt.or_else(|| {
        st.bp_info_cache
            .lock()
            .ok()
            .and_then(|c| c.get_fresh(&sel_name, now_unix).cloned())
            .map(|opt| match opt {
                Some(r) => BlueprintLookupState::Found(r),
                None => BlueprintLookupState::NotFound,
            })
    });

    match resolved {
        Some(BlueprintLookupState::Loading) | None => {
            win.set_bp_detail_state(1);
            win.set_bp_loading_step(st.bp_loading_step);
            win.set_bp_has_quality_slots(false);
        }
        Some(BlueprintLookupState::NotFound) => {
            win.set_bp_detail_state(3);
            win.set_bp_has_quality_slots(false);
            models.bp_materials.set_vec(Vec::new());
            models.bp_quality_slots.set_vec(Vec::new());
            models.bp_total_stats.set_vec(Vec::new());
        }
        Some(BlueprintLookupState::Error(err)) => {
            win.set_bp_detail_state(4);
            win.set_bp_detail_error_text(err.into());
            win.set_bp_has_quality_slots(false);
        }
        Some(BlueprintLookupState::Found(recipe)) => {
            win.set_bp_detail_state(2);
            win.set_bp_detail_category(recipe.category_label.as_deref().unwrap_or("").into());

            let batch = st.bp_batch_count.max(1);
            let time_label = match lang {
                Language::De => format!("Gesamtzeit ({batch}×):"),
                Language::Fr => format!("Temps total ({batch}×) :"),
                Language::En => format!("Total time ({batch}×):"),
            };
            let time_val = recipe.format_craft_time_scaled(batch, lang);
            let time_text = if time_val.is_empty() {
                String::new()
            } else {
                format!("{time_label} {time_val}")
            };
            win.set_bp_detail_time_text(time_text.into());
            win.set_bp_detail_output_text(format!("{batch}× {}", recipe.output_name).into());
            win.set_bp_detail_dismantle_text(recipe.format_dismantle().into());

            let effective_slots = recipe.effective_slots();
            let cache_guard = st.bp_info_cache.lock().ok();
            let loading_guard = st.bp_locations_loading.lock().ok();
            let loading_label = match lang {
                Language::De => "Lade...",
                Language::Fr => "Chargement...",
                Language::En => "Loading...",
            };

            let mat_rows: Vec<BlueprintMaterialRow> = effective_slots
                .iter()
                .map(|slot| {
                    let min_q_label = if slot.min_quality > 0 {
                        format!("(min. Q{})", slot.min_quality)
                    } else {
                        String::new()
                    };
                    let loc_text = if slot.kind == "resource" {
                        if let Some(url) = slot.commodity_api_url.as_deref() {
                            if let Some(locs) = cache_guard
                                .as_ref()
                                .and_then(|c| c.get_fresh_locations(url, now_unix))
                            {
                                if locs.is_empty() {
                                    "-".to_string()
                                } else {
                                    locs.join(" • ")
                                }
                            } else if loading_guard.as_ref().is_some_and(|l| l.contains(url)) {
                                loading_label.to_string()
                            } else {
                                "-".to_string()
                            }
                        } else {
                            "-".to_string()
                        }
                    } else {
                        "-".to_string()
                    };

                    BlueprintMaterialRow {
                        material_name: slot.material_name.as_str().into(),
                        min_quality_label: min_q_label.into(),
                        slot_badge: slot.key.as_str().into(),
                        locations_text: loc_text.into(),
                        amount_single: slot.format_amount(1, lang).into(),
                        amount_total: slot.format_amount(batch, lang).into(),
                        is_resource: slot.kind == "resource",
                    }
                })
                .collect();
            drop(cache_guard);
            drop(loading_guard);
            models.bp_materials.set_vec(mat_rows);

            // Quality simulator slots (only populated from tier slots)
            if recipe.slots.is_empty() {
                win.set_bp_has_quality_slots(false);
                models.bp_quality_slots.set_vec(Vec::new());
                models.bp_total_stats.set_vec(Vec::new());
            } else {
                st.ensure_slot_qualities(&lookup_key, &recipe);
                let has_any_scaling = recipe.slots.iter().any(|s| s.has_quality_scaling());
                win.set_bp_has_quality_slots(has_any_scaling);
                if has_any_scaling {
                    let q_slots: Vec<BlueprintQualitySlot> = recipe
                        .slots
                        .iter()
                        .enumerate()
                        .map(|(i, s)| {
                            let q = st
                                .bp_slot_qualities
                                .get(i)
                                .copied()
                                .unwrap_or_else(|| 500u32.max(s.min_quality));
                            build_quality_slot_item(i, s, q)
                        })
                        .collect();
                    let preset = compute_quality_preset(&recipe.slots, &st.bp_slot_qualities);
                    win.set_bp_quality_preset(preset);
                    models.bp_quality_slots.set_vec(q_slots);
                    models
                        .bp_total_stats
                        .set_vec(build_combined_stat_chips(&recipe, &st.bp_slot_qualities));
                } else {
                    models.bp_quality_slots.set_vec(Vec::new());
                    models.bp_total_stats.set_vec(Vec::new());
                }
            }
        }
    }
}

fn sync_main_window(
    win: &MainWindow,
    st: &mut MainAppState,
    models: &MainUiModels,
    icons: &IconCache,
) {
    let lang = Language::from_config_str(&st.config.language);
    let lid = lang_id(lang);
    let lang_changed = st.bp_last_lang != Some(lid);
    st.bp_last_lang = Some(lid);

    win.set_tr(build_ui_texts(lang));
    win.set_wt(build_widget_texts(lang));

    let live_snap = if st.config.use_telemetry {
        st.telemetry.latest()
    } else {
        None
    };

    // Concise, steady telemetry status label (no flickering with Game.log fallback text)
    let (tel_text, tel_level) = if !st.config.use_telemetry {
        (
            match lang {
                Language::De => "Deaktiviert",
                Language::Fr => "Désactivé",
                Language::En => "Disabled",
            },
            0,
        )
    } else {
        match st.telemetry.connection_state() {
            TelemetryConnectionState::Connected => (
                if st.config.is_remote_telemetry() {
                    match lang {
                        Language::De => "Verbunden (LAN)",
                        Language::Fr => "Connecté (LAN)",
                        Language::En => "Connected (LAN)",
                    }
                } else {
                    match lang {
                        Language::De => "Verbunden",
                        Language::Fr => "Connecté",
                        Language::En => "Connected",
                    }
                },
                1,
            ),
            TelemetryConnectionState::Disabled => (
                match lang {
                    Language::De => "Deaktiviert",
                    Language::Fr => "Désactivé",
                    Language::En => "Disabled",
                },
                0,
            ),
            TelemetryConnectionState::InvalidHost => (
                match lang {
                    Language::De => "Adresse ungültig",
                    Language::Fr => "Hôte invalide",
                    Language::En => "Invalid host",
                },
                3,
            ),
            TelemetryConnectionState::Unauthenticated => (
                match lang {
                    Language::De => "Passphrase ungültig",
                    Language::Fr => "Phrase secrète invalide",
                    Language::En => "Invalid passphrase",
                },
                3,
            ),
            TelemetryConnectionState::MissingPassphrase => (
                match lang {
                    Language::De => "Passphrase fehlt",
                    Language::Fr => "Sans phrase secrète",
                    Language::En => "No passphrase",
                },
                2,
            ),
            TelemetryConnectionState::Connecting | TelemetryConnectionState::Disconnected => (
                match lang {
                    Language::De => "Verbinde...",
                    Language::Fr => "Connexion...",
                    Language::En => "Connecting...",
                },
                2,
            ),
        }
    };
    win.set_telemetry_status_text(tel_text.into());
    win.set_telemetry_status_level(tel_level);

    // Pilot headline
    let pilot_name = live_snap
        .as_ref()
        .and_then(|s| s.player_name.clone())
        .or_else(|| st.log_state.player_name.clone());
    let headline = match pilot_name {
        Some(name) if !name.trim().is_empty() => format!("Citizen {name}"),
        _ => "CitizenLink".to_string(),
    };
    win.set_dash_pilot_headline(headline.into());
    win.set_rich_presence_enabled(st.config.rich_presence_enabled);
    win.set_rp_optout_notice_pending(st.config.rich_presence_opt_out_notice_pending);
    win.set_dash_presence_active(st.config.rich_presence_enabled && !is_presence_paused());

    // Discord Rich Presence preview
    let (rendered, is_live) = if let Some(ref snap) = live_snap {
        let mut s = st.log_state.clone();
        if s.env.is_none() {
            s.env = Some(if !st.config.preferred_env.trim().is_empty() {
                st.config.preferred_env.trim().to_string()
            } else {
                "LIVE".to_string()
            });
        }
        (s.render_with_telemetry(lang, &st.config, Some(snap)), true)
    } else if st.log_watcher.current_path().is_some()
        && !matches!(st.log_state.mode, GameMode::Startup)
    {
        (st.log_state.render_with_telemetry(lang, &st.config, None), true)
    } else {
        let (fs, fsnap) =
            build_preview_fixture(PreviewScenario::QuantumFlight, &st.config.preferred_env);
        let tel_opt = st.config.use_telemetry.then_some(&fsnap);
        (fs.render_with_telemetry(lang, &st.config, tel_opt), false)
    };

    let timer_str = match st.config.layout.timer {
        TimerMode::Off => String::new(),
        TimerMode::ModeElapsed => "00:14:28".to_string(),
        TimerMode::SessionElapsed => "01:22:05".to_string(),
    };
    win.set_show_live_data(is_live);
    win.set_preview_details(rendered.details.into());
    win.set_preview_state(rendered.state.into());
    win.set_preview_timer(timer_str.into());
    win.set_preview_large_icon(icons.get_large(&rendered.large_image));
    if let Some(ref small_key) = rendered.small_image {
        win.set_preview_has_small_icon(true);
        win.set_preview_small_icon(icons.get_small(small_key));
    } else {
        win.set_preview_has_small_icon(false);
    }

    // Widgets
    win.set_widget_rows(build_widget_rows(&st.config.widgets.enabled));
    win.set_vitals_data(build_vitals_data(live_snap.as_ref(), lang));
    win.set_ship_data(build_ship_data(
        live_snap.as_ref(),
        &st.fleetyards,
        &mut st.ship_visual_cache,
    ));
    win.set_combat_data(build_combat_data(live_snap.as_ref()));
    win.set_quantum_data(build_quantum_data(live_snap.as_ref(), lang));
    win.set_contract_data(build_contract_data(live_snap.as_ref()));
    win.set_perf_data(build_perf_data(live_snap.as_ref()));
    win.set_env_data(build_env_data(live_snap.as_ref()));
    win.set_session_data(build_session_data(
        live_snap.as_ref(),
        &st.bp_history,
        st.config.widgets.show_session_auec_delta,
    ));

    // Blueprints feedback expiry & dirty-tracked history sync (keeps detail sliders alive!)
    let feedback_expired = st
        .bp_feedback
        .as_ref()
        .is_some_and(|(_, at)| at.elapsed() >= Duration::from_millis(3500));
    if feedback_expired {
        st.bp_feedback = None;
    }
    let feedback_text = st
        .bp_feedback
        .as_ref()
        .map(|(msg, _)| msg.as_str())
        .unwrap_or("");
    win.set_bp_feedback_text(feedback_text.into());

    sync_blueprint_history_if_dirty(win, st, models, lang);

    // Only animate the loading indicator when the detail panel is actively loading.
    if win.get_bp_detail_state() == 1 {
        st.bp_loading_step = (st.bp_loading_step + 1) % 4;
        win.set_bp_loading_step(st.bp_loading_step);
    } else if lang_changed && st.bp_selected_key.is_some() {
        sync_blueprint_detail(win, st, models, lang);
    }

    // Ledger / Bilanz
    sync_ledger_ui(win, st, lang);
}

pub fn run_main_window(initial_tab: i32) {
    let Some(_instance_guard) = crate::single_instance::SingleInstanceGuard::try_acquire(
        crate::single_instance::SingleInstanceSlot::MainWindow,
    ) else {
        crate::overlay_win32::allow_any_foreground_window();
        crate::config::request_main_window_focus_tab(initial_tab);
        return;
    };

    let process_started_ms = current_unix_ms();
    clear_main_window_close_request();

    let Ok(win) = MainWindow::new() else {
        return;
    };
    win.set_active_tab(initial_tab.clamp(0, 3));

    let icons = Rc::new(IconCache::load());
    let models = Rc::new(MainUiModels::new(&win));
    let state = Rc::new(RefCell::new(MainAppState::new()));

    {
        let mut st = state.borrow_mut();
        sync_main_window(&win, &mut st, &models, &icons);
    }

    {
        let st_rc = Rc::clone(&state);
        let models_rc = Rc::clone(&models);
        let icons_rc = Rc::clone(&icons);
        let weak = win.as_weak();
        win.on_toggle_presence_paused(move || {
            let mut st = st_rc.borrow_mut();
            if !st.config.rich_presence_enabled {
                return;
            }
            let next_paused = !is_presence_paused();
            set_presence_paused(next_paused);
            if let Some(w) = weak.upgrade() {
                sync_main_window(&w, &mut st, &models_rc, &icons_rc);
            }
        });
    }
    {
        let st_rc = Rc::clone(&state);
        let models_rc = Rc::clone(&models);
        let icons_rc = Rc::clone(&icons);
        let weak = win.as_weak();
        win.on_dismiss_rp_optout_notice(move || {
            let mut st = st_rc.borrow_mut();
            st.config.rich_presence_opt_out_notice_pending = false;
            if let Err(err) = st.config.save(&resolve_writable_config_path()) {
                eprintln!("Warnung: Konnte Konfiguration nicht speichern ({err})");
            }
            st.config_mtime = fs::metadata(resolve_config_path())
                .and_then(|m| m.modified())
                .ok();
            request_config_reload();
            if let Some(w) = weak.upgrade() {
                sync_main_window(&w, &mut st, &models_rc, &icons_rc);
            }
        });
    }
    {
        let st_rc = Rc::clone(&state);
        let models_rc = Rc::clone(&models);
        let icons_rc = Rc::clone(&icons);
        let weak = win.as_weak();
        win.on_disable_rich_presence_from_notice(move || {
            let mut st = st_rc.borrow_mut();
            st.config.rich_presence_enabled = false;
            st.config.rich_presence_opt_out_notice_pending = false;
            if let Err(err) = st.config.save(&resolve_writable_config_path()) {
                eprintln!("Warnung: Konnte Konfiguration nicht speichern ({err})");
            }
            st.config_mtime = fs::metadata(resolve_config_path())
                .and_then(|m| m.modified())
                .ok();
            request_config_reload();
            if let Some(w) = weak.upgrade() {
                sync_main_window(&w, &mut st, &models_rc, &icons_rc);
            }
        });
    }
    {
        win.on_open_settings(move |tab| {
            crate::overlay_win32::allow_any_foreground_window();
            if let Ok(exe) = std::env::current_exe() {
                let mut cmd = std::process::Command::new(exe);
                if tab >= 0 {
                    cmd.arg("--settings-tab").arg(tab.to_string());
                } else {
                    cmd.arg("--settings");
                }
                let _ = cmd.spawn();
            }
        });
    }
    {
        let st_rc = Rc::clone(&state);
        let models_rc = Rc::clone(&models);
        let weak = win.as_weak();
        win.on_refresh_blueprints(move || {
            if let Some(w) = weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.bp_history = BlueprintHistoryStore::load_default().entries().to_vec();
                let lang = Language::from_config_str(&st.config.language);
                sync_blueprint_history_if_dirty(&w, &mut st, &models_rc, lang);
            }
        });
    }
    {
        let st_rc = Rc::clone(&state);
        let models_rc = Rc::clone(&models);
        let weak = win.as_weak();
        win.on_clear_blueprints(move || {
            let mut store = BlueprintHistoryStore::load_default();
            let _ = store.clear();
            if let Some(w) = weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.bp_history.clear();
                st.bp_selected_key = None;
                st.bp_selected_name = None;
                st.bp_slot_qualities.clear();
                st.bp_slot_qualities_for = None;
                let lang = Language::from_config_str(&st.config.language);
                sync_blueprint_history_if_dirty(&w, &mut st, &models_rc, lang);
                sync_blueprint_detail(&w, &mut st, &models_rc, lang);
            }
        });
    }
    {
        let st_rc = Rc::clone(&state);
        let models_rc = Rc::clone(&models);
        let weak = win.as_weak();
        win.on_toggle_blueprint_details(move |event_key, name| {
            if let Some(w) = weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                let key_str = event_key.to_string();
                let closing = st.bp_selected_key.as_deref() == Some(key_str.as_str());
                if closing {
                    st.bp_selected_key = None;
                    st.bp_selected_name = None;
                } else {
                    st.bp_selected_key = Some(key_str);
                    st.bp_selected_name = Some(name.to_string());
                    st.bp_loading_step = 0;
                    st.ensure_blueprint_lookup(name.as_str(), false, &weak);
                }
                let lang = Language::from_config_str(&st.config.language);
                sync_blueprint_detail(&w, &mut st, &models_rc, lang);
            }
        });
    }
    {
        let st_rc = Rc::clone(&state);
        let models_rc = Rc::clone(&models);
        let weak = win.as_weak();
        win.on_retry_blueprint_lookup(move |name| {
            if let Some(w) = weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.bp_loading_step = 0;
                st.ensure_blueprint_lookup(name.as_str(), true, &weak);
                let lang = Language::from_config_str(&st.config.language);
                sync_blueprint_detail(&w, &mut st, &models_rc, lang);
            }
        });
    }
    {
        let st_rc = Rc::clone(&state);
        let models_rc = Rc::clone(&models);
        let weak = win.as_weak();
        win.on_sync_blueprint_async(move || {
            if let Some(w) = weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                let lang = Language::from_config_str(&st.config.language);
                sync_blueprint_detail(&w, &mut st, &models_rc, lang);
            }
        });
    }
    {
        let st_rc = Rc::clone(&state);
        let models_rc = Rc::clone(&models);
        let weak = win.as_weak();
        win.on_select_blueprint_batch(move |batch| {
            let clamped = match batch {
                2 => 2,
                5 => 5,
                10 => 10,
                25 => 25,
                _ => 1,
            };
            if let Some(w) = weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.bp_batch_count = clamped;
                let lang = Language::from_config_str(&st.config.language);
                sync_blueprint_detail(&w, &mut st, &models_rc, lang);
            }
        });
    }
    {
        let st_rc = Rc::clone(&state);
        let models_rc = Rc::clone(&models);
        let weak = win.as_weak();
        win.on_select_blueprint_quality_preset(move |preset| {
            if let Some(w) = weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                if let Some(recipe) = st.selected_recipe() {
                    st.bp_slot_qualities = recipe
                        .slots
                        .iter()
                        .map(|s| match preset {
                            0 => s.min_quality.min(1000),
                            2 => 1000,
                            _ => 500u32.max(s.min_quality).min(1000),
                        })
                        .collect();
                    if let Some(name) = st.bp_selected_name.as_deref() {
                        st.bp_slot_qualities_for =
                            Some(blueprints::normalize_blueprint_lookup_key(name));
                    }
                    let lang = Language::from_config_str(&st.config.language);
                    sync_blueprint_detail(&w, &mut st, &models_rc, lang);
                }
            }
        });
    }
    {
        let st_rc = Rc::clone(&state);
        let models_rc = Rc::clone(&models);
        let weak = win.as_weak();
        win.on_set_blueprint_slot_quality(move |slot_idx, raw_q| {
            if let Some(w) = weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                let Some(recipe) = st.selected_recipe() else {
                    return;
                };
                let idx = slot_idx as usize;
                let Some(slot) = recipe.slots.get(idx) else {
                    return;
                };
                let lookup_key = st
                    .bp_selected_name
                    .as_deref()
                    .map(blueprints::normalize_blueprint_lookup_key)
                    .unwrap_or_default();
                st.ensure_slot_qualities(&lookup_key, &recipe);
                let clamped = (raw_q.max(0) as u32).clamp(slot.min_quality.min(1000), 1000);
                if st.bp_slot_qualities.get(idx).copied() == Some(clamped) {
                    return;
                }
                if let Some(entry) = st.bp_slot_qualities.get_mut(idx) {
                    *entry = clamped;
                }
                // Update only the affected row so the active Slint Slider stays alive mid-drag!
                if idx < models_rc.bp_quality_slots.row_count() {
                    models_rc
                        .bp_quality_slots
                        .set_row_data(idx, build_quality_slot_item(idx, slot, clamped));
                }
                models_rc
                    .bp_total_stats
                    .set_vec(build_combined_stat_chips(&recipe, &st.bp_slot_qualities));
                w.set_bp_quality_preset(compute_quality_preset(
                    &recipe.slots,
                    &st.bp_slot_qualities,
                ));
            }
        });
    }
    {
        let st_rc = Rc::clone(&state);
        let weak = win.as_weak();
        win.on_open_blueprint_link(move |name, site_idx| {
            let Some(site) = BlueprintInfoSite::from_index(site_idx) else {
                return;
            };
            let name_str = name.as_str().trim();
            let mut st = st_rc.borrow_mut();
            let direct_url = if matches!(site, BlueprintInfoSite::ScWikiDb) {
                st.direct_wiki_db_url(name_str)
            } else {
                None
            };
            let url = blueprints::build_info_site_url(site, name_str, direct_url.as_deref());
            if blueprints::site_needs_clipboard_copy(site) {
                let lang = Language::from_config_str(&st.config.language);
                let copied = alerts::copy_to_clipboard(name_str);
                let msg = if copied {
                    match lang {
                        Language::De => format!("„{name_str}“ kopiert (SCMDB im Browser geöffnet)"),
                        Language::Fr => format!("« {name_str} » copié (SCMDB ouvert)"),
                        Language::En => format!("\"{name_str}\" copied (SCMDB opened in browser)"),
                    }
                } else {
                    match lang {
                        Language::De => "SCMDB im Browser geöffnet".to_string(),
                        Language::Fr => "SCMDB ouvert dans le navigateur".to_string(),
                        Language::En => "SCMDB opened in browser".to_string(),
                    }
                };
                st.bp_feedback = Some((msg.clone(), Instant::now()));
                if let Some(w) = weak.upgrade() {
                    w.set_bp_feedback_text(msg.into());
                }
            }
            alerts::open_url_in_browser(&url);
        });
    }
    {
        let st_rc = Rc::clone(&state);
        let weak = win.as_weak();
        win.on_copy_blueprint_name(move |name| {
            let name_str = name.as_str().trim();
            let mut st = st_rc.borrow_mut();
            let lang = Language::from_config_str(&st.config.language);
            let msg = if alerts::copy_to_clipboard(name_str) {
                match lang {
                    Language::De => format!("„{name_str}“ in Zwischenablage kopiert"),
                    Language::Fr => format!("« {name_str} » copié dans le presse-papiers"),
                    Language::En => format!("\"{name_str}\" copied to clipboard"),
                }
            } else {
                match lang {
                    Language::De => "Kopieren in die Zwischenablage fehlgeschlagen".to_string(),
                    Language::Fr => "Échec de la copie dans le presse-papiers".to_string(),
                    Language::En => "Failed to copy to clipboard".to_string(),
                }
            };
            st.bp_feedback = Some((msg.clone(), Instant::now()));
            if let Some(w) = weak.upgrade() {
                w.set_bp_feedback_text(msg.into());
            }
        });
    }
    {
        let st_rc = Rc::clone(&state);
        let models_rc = Rc::clone(&models);
        let icons_rc = Rc::clone(&icons);
        let weak = win.as_weak();
        win.on_select_ledger_env(move |env_str| {
            if let Some(w) = weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.ledger_selected_env = normalize_env_name(env_str.as_str());
                st.ledger_selected_session_id = None;
                st.ledger_confirm_clear = false;
                sync_main_window(&w, &mut st, &models_rc, &icons_rc);
            }
        });
    }
    {
        let st_rc = Rc::clone(&state);
        let models_rc = Rc::clone(&models);
        let icons_rc = Rc::clone(&icons);
        let weak = win.as_weak();
        win.on_select_ledger_timeframe(move |idx| {
            if let Some(w) = weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.ledger_timeframe = LedgerTimeframe::from_index(idx);
                st.ledger_selected_session_id = None;
                st.ledger_confirm_clear = false;
                sync_main_window(&w, &mut st, &models_rc, &icons_rc);
            }
        });
    }
    {
        let st_rc = Rc::clone(&state);
        let models_rc = Rc::clone(&models);
        let icons_rc = Rc::clone(&icons);
        let weak = win.as_weak();
        win.on_select_ledger_tx_filter(move |idx| {
            if let Some(w) = weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.ledger_tx_filter = TxFilter::from_index(idx);
                sync_main_window(&w, &mut st, &models_rc, &icons_rc);
            }
        });
    }
    {
        let st_rc = Rc::clone(&state);
        let models_rc = Rc::clone(&models);
        let icons_rc = Rc::clone(&icons);
        let weak = win.as_weak();
        win.on_select_ledger_session(move |session_id| {
            if let Some(w) = weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                let id_str = session_id.as_str();
                if id_str.is_empty() || st.ledger_selected_session_id.as_deref() == Some(id_str) {
                    st.ledger_selected_session_id = None;
                } else {
                    st.ledger_selected_session_id = Some(id_str.to_string());
                }
                st.ledger_confirm_clear = false;
                sync_main_window(&w, &mut st, &models_rc, &icons_rc);
            }
        });
    }
    {
        let st_rc = Rc::clone(&state);
        let models_rc = Rc::clone(&models);
        let icons_rc = Rc::clone(&icons);
        let weak = win.as_weak();
        win.on_refresh_ledger(move || {
            if let Some(w) = weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                st.ledger_confirm_clear = false;
                st.active_proc = find_star_citizen_process();
                st.reload_economy_if_changed(true);
                sync_main_window(&w, &mut st, &models_rc, &icons_rc);
            }
        });
    }
    {
        let st_rc = Rc::clone(&state);
        let models_rc = Rc::clone(&models);
        let icons_rc = Rc::clone(&icons);
        let weak = win.as_weak();
        win.on_clear_ledger_env(move || {
            if let Some(w) = weak.upgrade() {
                let mut st = st_rc.borrow_mut();
                if !st.ledger_confirm_clear {
                    st.ledger_confirm_clear = true;
                } else {
                    let target_env = st.ledger_selected_env.clone();
                    let _ = st.economy_store.clear_env(&target_env);
                    st.economy_mtime = fs::metadata(st.economy_store.path())
                        .and_then(|m| m.modified())
                        .ok();
                    st.ledger_confirm_clear = false;
                }
                sync_main_window(&w, &mut st, &models_rc, &icons_rc);
            }
        });
    }

    let ipc_client = crate::ipc::IpcClient::start();
    {
        let ipc_c = ipc_client.clone();
        let weak = win.as_weak();
        win.on_sync_refresh(move || {
            ipc_c.send(crate::sync_protocol::IpcCommand::RefreshAll);
            if let Some(w) = weak.upgrade() {
                w.set_sync_feedback_text("Aktualisiere Freunde, Gruppen & Anfragen...".into());
            }
        });
    }
    {
        let ipc_c = ipc_client.clone();
        let weak = win.as_weak();
        win.on_sync_respond_inbox(move |kind, id, accept| {
            ipc_c.send(crate::sync_protocol::IpcCommand::RespondInboxItem {
                kind: kind.to_string(),
                id: id.to_string(),
                accept,
            });
            if let Some(w) = weak.upgrade() {
                let msg = if accept {
                    "Anfrage / Einladung wird angenommen..."
                } else {
                    "Anfrage / Einladung wird abgelehnt..."
                };
                w.set_sync_feedback_text(msg.into());
            }
        });
    }
    {
        let ipc_c = ipc_client.clone();
        win.on_sync_set_status(move |status| {
            ipc_c.send(crate::sync_protocol::IpcCommand::SetStatus {
                manual_status: status.to_string(),
            });
        });
    }
    {
        let ipc_c = ipc_client.clone();
        win.on_sync_select_group(move |ulid| {
            let g = (!ulid.is_empty()).then(|| ulid.to_string());
            ipc_c.send(crate::sync_protocol::IpcCommand::SetActiveGroup { group_ulid: g });
        });
    }
    {
        let ipc_c = ipc_client.clone();
        win.on_sync_join_org_group(move |ulid| {
            ipc_c.send(crate::sync_protocol::IpcCommand::JoinOrgGroup {
                group_ulid: ulid.to_string(),
            });
        });
    }
    {
        let ipc_c = ipc_client.clone();
        win.on_sync_join_ship(move |ulid| {
            ipc_c.send(crate::sync_protocol::IpcCommand::AssignSelfToShip {
                ship_ulid: Some(ulid.to_string()),
                crew_role: "crew".to_string(),
            });
        });
    }
    {
        let ipc_c = ipc_client.clone();
        win.on_sync_toggle_contract(move |ulid, completed| {
            ipc_c.send(crate::sync_protocol::IpcCommand::ToggleContractStatus {
                contract_ulid: ulid.to_string(),
                completed,
            });
        });
    }
    {
        let ipc_c = ipc_client.clone();
        win.on_sync_claim_sos(move |alert_id, claiming| {
            ipc_c.send(crate::sync_protocol::IpcCommand::ClaimSos {
                alert_id: alert_id.to_string(),
                claiming,
            });
        });
    }
    {
        let ipc_c = ipc_client.clone();
        win.on_sync_start_ready_check(move || {
            ipc_c.send(crate::sync_protocol::IpcCommand::StartReadyCheck {
                label: "Bereit für Op?".to_string(),
            });
        });
    }
    {
        let ipc_c = ipc_client.clone();
        let weak = win.as_weak();
        win.on_sync_respond_ready_check(move |ready| {
            if let Some(w) = weak.upgrade() {
                let cid = w.get_sync_ready_check_id().to_string();
                if !cid.is_empty() {
                    ipc_c.send(crate::sync_protocol::IpcCommand::RespondReadyCheck {
                        check_id: cid,
                        ready,
                    });
                }
            }
        });
    }
    {
        let ipc_c = ipc_client.clone();
        win.on_sync_send_ping(move |kind| {
            ipc_c.send(crate::sync_protocol::IpcCommand::SendQuickPing {
                kind: kind.to_string(),
                message: None,
            });
        });
    }
    {
        let ipc_c = ipc_client.clone();
        win.on_sync_toggle_overlay(move || {
            ipc_c.send(crate::sync_protocol::IpcCommand::ToggleOverlay);
        });
    }
    {
        let ipc_c = ipc_client.clone();
        let st_rc = Rc::clone(&state);
        let weak = win.as_weak();
        win.on_sync_push_economy_payout(move || {
            let st = st_rc.borrow();
            let env_name = st.ledger_selected_env.clone();
            let now_unix = Utc::now().timestamp();
            let delta = st
                .economy_store
                .filter_sessions(&env_name, LedgerTimeframe::CurrentSession, now_unix)
                .into_iter()
                .last()
                .map(|s| s.net_delta())
                .unwrap_or(0);
            ipc_c.send(crate::sync_protocol::IpcCommand::PushEconomyToPayout {
                delta,
                note: format!("Desktop-Bilanz ({env_name})"),
            });
            if let Some(w) = weak.upgrade() {
                w.set_sync_feedback_text(
                    format!("Session-Delta ({delta} aUEC) an Gruppen-Payout gesendet.").into(),
                );
            }
        });
    }

    // Lookup tab (tab 4) callbacks
    let selected_share_orgs: Rc<RefCell<HashSet<String>>> = Rc::new(RefCell::new(HashSet::new()));
    let suggest_timer = Rc::new(Timer::default());
    let suggest_pending = Rc::new(std::cell::Cell::new(false));
    {
        let ipc_c = ipc_client.clone();
        let weak = win.as_weak();
        win.on_lookup_open_org(move |sid, force_refresh| {
            let clean = sid.trim().to_ascii_uppercase();
            if clean.is_empty() {
                return;
            }
            if let Some(w) = weak.upgrade() {
                w.set_lookup_suggestions_open(false);
                w.set_lookup_show_history(false);
                w.set_lookup_show_watchlist(false);
                w.set_lookup_show_org_profile(true);
                if !force_refresh && w.get_lookup_org_sid().as_str() != clean.as_str() {
                    w.set_lookup_org_has_data(false);
                    w.set_lookup_org_sid(clean.as_str().into());
                }
            }
            ipc_c.send(crate::sync_protocol::IpcCommand::LookupOrganization {
                sid: clean,
                force_refresh,
            });
        });
    }
    {
        let ipc_c = ipc_client.clone();
        let weak = win.as_weak();
        win.on_lookup_close_org(move || {
            if let Some(w) = weak.upgrade() {
                w.set_lookup_show_org_profile(false);
            }
            ipc_c.send(crate::sync_protocol::IpcCommand::ClearOrganizationLookup);
        });
    }
    {
        let ipc_c = ipc_client.clone();
        let st_timer = Rc::clone(&suggest_timer);
        let pending = Rc::clone(&suggest_pending);
        let weak = win.as_weak();
        win.on_lookup_search(move |query, force_refresh| {
            st_timer.stop();
            pending.set(false);
            if let Some(w) = weak.upgrade() {
                w.set_lookup_suggestions_open(false);
                w.set_lookup_show_history(false);
                w.set_lookup_show_watchlist(false);
                w.set_lookup_show_org_profile(false);
                w.set_lookup_suggest_loading(false);
                w.set_lookup_suggest_degraded(false);
                w.set_lookup_suggest_error("".into());
                w.set_lookup_suggestion_rows(ModelRc::new(VecModel::from(Vec::new())));
            }
            let q = query.trim().to_string();
            if !q.is_empty() {
                ipc_c.send(crate::sync_protocol::IpcCommand::LookupCitizen {
                    query: q,
                    force_refresh,
                    source: "desktop".to_string(),
                });
            }
        });
    }
    {
        let ipc_c = ipc_client.clone();
        let weak = win.as_weak();
        win.on_lookup_open_org(move |sid, force_refresh| {
            let clean = sid.trim().to_ascii_uppercase();
            if clean.is_empty() {
                return;
            }
            if let Some(w) = weak.upgrade() {
                w.set_lookup_suggestions_open(false);
                w.set_lookup_show_history(false);
                w.set_lookup_show_watchlist(false);
                w.set_lookup_show_org_profile(true);
                if !force_refresh && w.get_lookup_org_sid().as_str() != clean.as_str() {
                    w.set_lookup_org_has_data(false);
                    w.set_lookup_org_sid(clean.as_str().into());
                }
            }
            ipc_c.send(crate::sync_protocol::IpcCommand::LookupOrganization {
                sid: clean,
                force_refresh,
            });
        });
    }
    {
        let ipc_c = ipc_client.clone();
        let weak = win.as_weak();
        win.on_lookup_close_org(move || {
            if let Some(w) = weak.upgrade() {
                w.set_lookup_show_org_profile(false);
            }
            ipc_c.send(crate::sync_protocol::IpcCommand::ClearOrganizationLookup);
        });
    }
    {
        let ipc_c = ipc_client.clone();
        let st_timer = Rc::clone(&suggest_timer);
        let pending = Rc::clone(&suggest_pending);
        let weak = win.as_weak();
        win.on_lookup_query_edited(move |raw| {
            let trimmed = raw.trim().to_string();
            st_timer.stop();
            if trimmed.chars().count() < 2 {
                pending.set(false);
                if let Some(w) = weak.upgrade() {
                    w.set_lookup_suggestions_open(false);
                    w.set_lookup_suggest_loading(false);
                    w.set_lookup_suggest_degraded(false);
                    w.set_lookup_suggest_error("".into());
                    w.set_lookup_suggestion_rows(ModelRc::new(VecModel::from(Vec::new())));
                }
                ipc_c.send(crate::sync_protocol::IpcCommand::ClearCitizenSuggestions);
                return;
            }
            pending.set(true);
            if let Some(w) = weak.upgrade() {
                w.set_lookup_suggestions_open(true);
                w.set_lookup_show_history(false);
                w.set_lookup_show_watchlist(false);
                w.set_lookup_suggest_loading(true);
                w.set_lookup_suggest_error("".into());
            }
            let ipc_inner = ipc_c.clone();
            let pending_inner = Rc::clone(&pending);
            st_timer.start(SlintTimerMode::SingleShot, Duration::from_millis(220), move || {
                pending_inner.set(false);
                ipc_inner.send(crate::sync_protocol::IpcCommand::SuggestCitizens {
                    query: trimmed.clone(),
                });
            });
        });
    }
    {
        let ipc_c = ipc_client.clone();
        let weak = win.as_weak();
        win.on_lookup_open_org(move |sid, force_refresh| {
            let clean = sid.trim().to_ascii_uppercase();
            if clean.is_empty() {
                return;
            }
            if let Some(w) = weak.upgrade() {
                w.set_lookup_suggestions_open(false);
                w.set_lookup_show_history(false);
                w.set_lookup_show_watchlist(false);
                w.set_lookup_show_org_profile(true);
                if !force_refresh && w.get_lookup_org_sid().as_str() != clean.as_str() {
                    w.set_lookup_org_has_data(false);
                    w.set_lookup_org_sid(clean.as_str().into());
                }
            }
            ipc_c.send(crate::sync_protocol::IpcCommand::LookupOrganization {
                sid: clean,
                force_refresh,
            });
        });
    }
    {
        let ipc_c = ipc_client.clone();
        let weak = win.as_weak();
        win.on_lookup_close_org(move || {
            if let Some(w) = weak.upgrade() {
                w.set_lookup_show_org_profile(false);
            }
            ipc_c.send(crate::sync_protocol::IpcCommand::ClearOrganizationLookup);
        });
    }
    {
        let ipc_c = ipc_client.clone();
        let st_timer = Rc::clone(&suggest_timer);
        let pending = Rc::clone(&suggest_pending);
        let weak = win.as_weak();
        win.on_lookup_select_suggestion(move |handle| {
            st_timer.stop();
            pending.set(false);
            let h = handle.trim().to_string();
            if h.is_empty() {
                return;
            }
            if let Some(w) = weak.upgrade() {
                w.set_lookup_query(h.as_str().into());
                w.set_lookup_suggestions_open(false);
                w.set_lookup_show_history(false);
                w.set_lookup_show_watchlist(false);
                w.set_lookup_show_org_profile(false);
                w.set_lookup_suggest_loading(false);
                w.set_lookup_suggest_degraded(false);
                w.set_lookup_suggest_error("".into());
                w.set_lookup_suggestion_rows(ModelRc::new(VecModel::from(Vec::new())));
            }
            ipc_c.send(crate::sync_protocol::IpcCommand::ClearCitizenSuggestions);
            ipc_c.send(crate::sync_protocol::IpcCommand::LookupCitizen {
                query: h,
                force_refresh: false,
                source: "desktop".to_string(),
            });
        });
    }
    {
        let ipc_c = ipc_client.clone();
        let weak = win.as_weak();
        win.on_lookup_open_org(move |sid, force_refresh| {
            let clean = sid.trim().to_ascii_uppercase();
            if clean.is_empty() {
                return;
            }
            if let Some(w) = weak.upgrade() {
                w.set_lookup_suggestions_open(false);
                w.set_lookup_show_history(false);
                w.set_lookup_show_watchlist(false);
                w.set_lookup_show_org_profile(true);
                if !force_refresh && w.get_lookup_org_sid().as_str() != clean.as_str() {
                    w.set_lookup_org_has_data(false);
                    w.set_lookup_org_sid(clean.as_str().into());
                }
            }
            ipc_c.send(crate::sync_protocol::IpcCommand::LookupOrganization {
                sid: clean,
                force_refresh,
            });
        });
    }
    {
        let ipc_c = ipc_client.clone();
        let weak = win.as_weak();
        win.on_lookup_close_org(move || {
            if let Some(w) = weak.upgrade() {
                w.set_lookup_show_org_profile(false);
            }
            ipc_c.send(crate::sync_protocol::IpcCommand::ClearOrganizationLookup);
        });
    }
    {
        let ipc_c = ipc_client.clone();
        let st_timer = Rc::clone(&suggest_timer);
        let pending = Rc::clone(&suggest_pending);
        let weak = win.as_weak();
        win.on_lookup_close_suggestions(move || {
            st_timer.stop();
            pending.set(false);
            if let Some(w) = weak.upgrade() {
                w.set_lookup_suggestions_open(false);
                w.set_lookup_suggest_loading(false);
                w.set_lookup_suggest_degraded(false);
                w.set_lookup_suggest_error("".into());
                w.set_lookup_suggestion_rows(ModelRc::new(VecModel::from(Vec::new())));
            }
            ipc_c.send(crate::sync_protocol::IpcCommand::ClearCitizenSuggestions);
        });
    }
    {
        win.on_lookup_open_profile(move |url| {
            let u = url.trim().to_string();
            if u.starts_with("https://") || u.starts_with("http://") {
                let _ = std::process::Command::new("cmd")
                    .args(["/C", "start", "", &u])
                    .spawn();
            }
        });
    }
    {
        let ipc_c = ipc_client.clone();
        let weak = win.as_weak();
        let share_orgs = Rc::clone(&selected_share_orgs);
        win.on_lookup_rate(move |score| {
            if let Some(w) = weak.upgrade() {
                let cid = w.get_lookup_citizen_ulid().to_string();
                if cid.is_empty() {
                    return;
                }
                let is_private = w.get_lookup_share_private();
                let share_friends = !is_private && w.get_lookup_share_friends();
                let org_ulids: Vec<String> = if is_private {
                    Vec::new()
                } else {
                    share_orgs.borrow().iter().cloned().collect()
                };
                ipc_c.send(crate::sync_protocol::IpcCommand::SaveCitizenRating {
                    citizen_ulid: cid,
                    score,
                    share_with_friends: share_friends,
                    organization_ulids: org_ulids,
                });
            }
        });
    }
    {
        let ipc_c = ipc_client.clone();
        let weak = win.as_weak();
        win.on_lookup_delete_rating(move || {
            if let Some(w) = weak.upgrade() {
                let cid = w.get_lookup_citizen_ulid().to_string();
                if !cid.is_empty() {
                    ipc_c.send(crate::sync_protocol::IpcCommand::DeleteCitizenRating {
                        citizen_ulid: cid,
                    });
                }
            }
        });
    }
    {
        let ipc_c = ipc_client.clone();
        let weak = win.as_weak();
        let share_orgs = Rc::clone(&selected_share_orgs);
        win.on_lookup_add_note(move |body| {
            let trimmed = body.trim().to_string();
            if trimmed.is_empty() {
                return;
            }
            if let Some(w) = weak.upgrade() {
                let cid = w.get_lookup_citizen_ulid().to_string();
                if cid.is_empty() {
                    return;
                }
                let is_private = w.get_lookup_share_private();
                let share_friends = !is_private && w.get_lookup_share_friends();
                let org_ulids: Vec<String> = if is_private {
                    Vec::new()
                } else {
                    share_orgs.borrow().iter().cloned().collect()
                };
                ipc_c.send(crate::sync_protocol::IpcCommand::AddCitizenNote {
                    citizen_ulid: cid,
                    body: trimmed,
                    tags: Vec::new(),
                    share_with_friends: share_friends,
                    organization_ulids: org_ulids,
                });
                w.set_lookup_note_input("".into());
            }
        });
    }
    {
        let ipc_c = ipc_client.clone();
        win.on_lookup_delete_note(move |note_ulid| {
            if !note_ulid.is_empty() {
                ipc_c.send(crate::sync_protocol::IpcCommand::DeleteCitizenNote {
                    note_ulid: note_ulid.to_string(),
                });
            }
        });
    }
    {
        let ipc_c = ipc_client.clone();
        let weak = win.as_weak();
        win.on_lookup_report_kos(move || {
            if let Some(w) = weak.upgrade() {
                let handle = w.get_lookup_handle().to_string();
                if !handle.is_empty() {
                    ipc_c.send(crate::sync_protocol::IpcCommand::ReportKosToGroup {
                        handle,
                        reason: w.get_lookup_kos_reason().to_string(),
                        org_tag: w.get_lookup_kos_org_tag().to_string(),
                        severity: w.get_lookup_kos_severity().to_string(),
                    });
                }
            }
        });
    }
    {
        let ipc_c = ipc_client.clone();
        win.on_lookup_refresh_watchlist(move || {
            ipc_c.send(crate::sync_protocol::IpcCommand::RefreshKosWatchlist);
        });
    }
    {
        let ipc_c = ipc_client.clone();
        let weak = win.as_weak();
        let share_orgs = Rc::clone(&selected_share_orgs);
        let suggest_pending_toggle = Rc::clone(&suggest_pending);
        win.on_lookup_toggle_share_org(move |ulid| {
            let key = ulid.to_string();
            {
                let mut set = share_orgs.borrow_mut();
                if !set.remove(&key) {
                    set.insert(key);
                }
            }
            if let Some(w) = weak.upgrade() {
                let st = ipc_c.latest();
                apply_lookup_state_to_main_window(
                    &w,
                    &st,
                    &share_orgs.borrow(),
                    suggest_pending_toggle.get(),
                );
            }
        });
    }

    let mut last_sync_rev = u64::MAX;
    let timer = Timer::default();
    {
        let st_rc = Rc::clone(&state);
        let models_rc = Rc::clone(&models);
        let icons_rc = Rc::clone(&icons);
        let weak = win.as_weak();
        let ipc_c = ipc_client.clone();
        let share_orgs_timer = Rc::clone(&selected_share_orgs);
        let suggest_pending_timer = Rc::clone(&suggest_pending);
        timer.start(SlintTimerMode::Repeated, Duration::from_millis(150), move || {
            if take_main_window_close_request()
                || is_shutdown_all_requested_since(process_started_ms)
            {
                if let Some(w) = weak.upgrade() {
                    let _ = w.hide();
                }
                return;
            }
            if let Some(w) = weak.upgrade() {
                if let Some(req) = crate::config::take_main_window_tab_request() {
                    let target_tab = req.tab.clamp(0, 4);
                    if let Some(hwnd) = crate::overlay_win32::find_current_process_hwnd() {
                        if req.toggle_if_foreground
                            && w.get_active_tab() == target_tab
                            && crate::overlay_win32::is_hwnd_foreground(hwnd)
                        {
                            let _ = w.hide();
                            return;
                        }
                        w.set_active_tab(target_tab);
                        crate::overlay_win32::bring_hwnd_to_front(hwnd);
                    } else {
                        w.set_active_tab(target_tab);
                    }
                }
                let mut st = st_rc.borrow_mut();
                st.tick = st.tick.wrapping_add(1);
                if st.tick % 8 == 0 {
                    st.reload_if_config_changed();
                }
                if st.tick % 13 == 0 {
                    st.poll_log();
                    st.bp_history = BlueprintHistoryStore::load_default().entries().to_vec();
                    st.active_proc = find_star_citizen_process();
                    st.reload_economy_if_changed(false);
                }
                sync_main_window(&w, &mut st, &models_rc, &icons_rc);

                let sync_st = ipc_c.latest();
                if sync_st.revision != last_sync_rev {
                    last_sync_rev = sync_st.revision;
                    apply_sync_state_to_main_window(&w, &sync_st);
                    apply_lookup_state_to_main_window(
                        &w,
                        &sync_st,
                        &share_orgs_timer.borrow(),
                        suggest_pending_timer.get(),
                    );
                }
            }
        });
    }

    let _ = win.run();
    drop(suggest_timer);
    drop(timer);
}

fn apply_sync_state_to_main_window(
    win: &MainWindow,
    st: &crate::sync_protocol::SyncUiState,
) {
    use crate::settings_ui::{
        SocialContractItem, SocialFriendItem, SocialGroupItem, SocialInboxItem, SocialShipItem,
        SocialSosItem,
    };
    use crate::sync_protocol::EffectiveStatus;

    win.set_sync_connected(st.connected);
    win.set_sync_status_text(st.status_message.as_str().into());
    win.set_sync_manual_status(st.manual_status.as_str().into());
    win.set_sync_has_active_group(st.active_group_ulid.is_some());
    win.set_sync_active_group_name(
        st.active_group_name
            .clone()
            .unwrap_or_else(|| "Privat / Aus".to_string())
            .into(),
    );
    win.set_sync_pinned_note(st.board.pinned_note.clone().unwrap_or_default().into());

    let mismatched = &st.shard_consensus.mismatched_user_ulids;
    win.set_sync_has_shard_mismatch(!mismatched.is_empty());
    if !mismatched.is_empty() {
        let maj = st.shard_consensus.majority_shard.as_deref().unwrap_or("?");
        win.set_sync_shard_warning(
            format!(
                "Shard-Abweichung! Mehrheit: {maj} · {} abweichend",
                mismatched.len()
            )
            .into(),
        );
    }

    if let Some(ref rc) = st.ready_check {
        let ready = rc.responses.values().filter(|v| v.as_str() == "ready").count();
        win.set_sync_has_ready_check(true);
        win.set_sync_ready_check_id(rc.check_id.as_str().into());
        win.set_sync_ready_check_label(rc.label.as_str().into());
        win.set_sync_ready_check_progress(format!("{ready}/{}", rc.target_user_ulids.len()).into());
    } else {
        win.set_sync_has_ready_check(false);
    }

    let friends: Vec<SocialFriendItem> = st
        .friends
        .iter()
        .map(|f| SocialFriendItem {
            ulid: f.ulid.as_str().into(),
            name: f.name.as_str().into(),
            rsi_handle: f.rsi_handle.clone().unwrap_or_default().into(),
            status_text: f.status.label_de().into(),
            status_level: match f.status {
                EffectiveStatus::InGame => 2,
                EffectiveStatus::Online => 1,
                EffectiveStatus::Away => 3,
                EffectiveStatus::Dnd => 4,
                EffectiveStatus::Offline => 0,
            },
        })
        .collect();
    win.set_sync_friends(ModelRc::new(VecModel::from(friends)));

    let inbox_items: Vec<SocialInboxItem> = st
        .pending_inbox
        .iter()
        .map(|item| SocialInboxItem {
            kind: item.kind.as_str().into(),
            kind_label: match item.kind.as_str() {
                "friend_request" => "Freund",
                "group_invitation" => "Gruppe",
                "organization_invitation" => "Org",
                _ => "Hinweis",
            }
            .into(),
            id: item.id.as_str().into(),
            title: item.title.as_str().into(),
            subtitle: item.subtitle.as_str().into(),
        })
        .collect();
    win.set_sync_inbox(ModelRc::new(VecModel::from(inbox_items)));

    let groups: Vec<SocialGroupItem> = st
        .groups
        .iter()
        .map(|g| SocialGroupItem {
            ulid: g.ulid.as_str().into(),
            name: g.name.as_str().into(),
            meta: g
                .organization_tag
                .clone()
                .map(|t| format!("[{t}]"))
                .unwrap_or_default()
                .into(),
            selected: st.active_group_ulid.as_deref() == Some(g.ulid.as_str()),
            joinable: g.joinable,
        })
        .collect();
    win.set_sync_groups(ModelRc::new(VecModel::from(groups)));

    let ships: Vec<SocialShipItem> = st
        .board
        .ships
        .iter()
        .map(|s| {
            let crew_txt = s
                .assignments
                .iter()
                .map(|a| format!("{} ({})", a.user_name, a.crew_role_label))
                .collect::<Vec<_>>()
                .join(" · ");
            SocialShipItem {
                ulid: s.ulid.as_str().into(),
                name: s.name.as_str().into(),
                meta: s.callsign.clone().unwrap_or_default().into(),
                crew_summary: if crew_txt.is_empty() {
                    "Keine Crew zugewiesen".into()
                } else {
                    crew_txt.into()
                },
                is_combat: false,
                can_join: true,
            }
        })
        .collect();
    win.set_sync_ships(ModelRc::new(VecModel::from(ships)));

    let mut contracts: Vec<SocialContractItem> = Vec::new();
    let mut seen_auto: HashMap<String, usize> = HashMap::new();
    struct AutoEntry {
        title: String,
        objective: Option<String>,
        completed: u32,
        total: u32,
        pilots: Vec<String>,
    }
    let mut auto_entries: Vec<AutoEntry> = Vec::new();
    for m in &st.live_members {
        if let Some(c) = m.telemetry.as_ref().and_then(|t| t.contract.as_ref()) {
            let key = c.title.trim().to_lowercase();
            if let Some(&idx) = seen_auto.get(&key) {
                let entry = &mut auto_entries[idx];
                if !entry.pilots.contains(&m.name) {
                    entry.pilots.push(m.name.clone());
                }
                if c.completed > entry.completed || (c.completed == entry.completed && c.total > entry.total) {
                    entry.completed = c.completed;
                    entry.total = c.total;
                }
                if entry.objective.is_none() {
                    entry.objective = c.objective.clone().filter(|o| !o.trim().is_empty());
                }
            } else {
                seen_auto.insert(key, auto_entries.len());
                auto_entries.push(AutoEntry {
                    title: c.title.clone(),
                    objective: c.objective.clone().filter(|o| !o.trim().is_empty()),
                    completed: c.completed,
                    total: c.total,
                    pilots: vec![m.name.clone()],
                });
            }
        }
    }
    for e in auto_entries {
        let mut meta_parts = Vec::new();
        if !e.pilots.is_empty() {
            meta_parts.push(e.pilots.join(", "));
        }
        match crate::telemetry::evaluate_contract_progress(
            e.objective.as_deref(),
            e.completed,
            e.total,
        ) {
            crate::telemetry::ContractProgressDisplay::Exact { done, total } => {
                meta_parts.push(format!("{done}/{total}"));
            }
            crate::telemetry::ContractProgressDisplay::Completed => {
                meta_parts.push("Erledigt".to_string());
            }
            crate::telemetry::ContractProgressDisplay::Sequential { .. }
            | crate::telemetry::ContractProgressDisplay::None => {}
        }
        let title = match e.objective {
            Some(ref obj) if !obj.trim().is_empty() => format!("{} · {}", e.title, obj.trim()),
            _ => e.title,
        };
        contracts.push(SocialContractItem {
            ulid: "".into(),
            title: title.into(),
            meta: meta_parts.join(" · ").into(),
            is_auto: true,
            completed: false,
        });
    }
    for c in &st.board.contracts {
        contracts.push(SocialContractItem {
            ulid: c.ulid.as_str().into(),
            title: c.title.as_str().into(),
            meta: c.location.clone().unwrap_or_default().into(),
            is_auto: false,
            completed: c.status == "completed",
        });
    }
    win.set_sync_contracts(ModelRc::new(VecModel::from(contracts)));

    let my_ulid = st.user_ulid.as_deref().unwrap_or("");
    let sos_items: Vec<SocialSosItem> = st
        .active_sos
        .iter()
        .map(|s| {
            let rescuer_names: Vec<String> = s
                .claimed_by_user_ulids
                .iter()
                .map(|uid| {
                    st.live_members
                        .iter()
                        .find(|m| &m.user_ulid == uid)
                        .map(|m| m.name.clone())
                        .or_else(|| {
                            st.friends
                                .iter()
                                .find(|f| &f.ulid == uid)
                                .map(|f| f.name.clone())
                        })
                        .or_else(|| {
                            (st.user_ulid.as_deref() == Some(uid.as_str()))
                                .then(|| st.user_name.clone())
                                .flatten()
                        })
                        .unwrap_or_else(|| uid.clone())
                })
                .collect();
            SocialSosItem {
                alert_id: s.alert_id.as_str().into(),
                pilot: s.user_name.as_str().into(),
                location: s.location.clone().unwrap_or_default().into(),
                rescuers: rescuer_names.join(", ").into(),
                is_claimed_by_me: s.claimed_by_user_ulids.iter().any(|u| u == my_ulid),
                can_claim: s.user_ulid != my_ulid,
            }
        })
        .collect();
    win.set_sync_sos(ModelRc::new(VecModel::from(sos_items)));
}

fn apply_lookup_state_to_main_window(
    win: &MainWindow,
    st: &crate::sync_protocol::SyncUiState,
    selected_share_orgs: &HashSet<String>,
    suggest_pending: bool,
) {
    use crate::settings_ui::{
        LookupHistoryRow, LookupNoteRow, LookupOrgKnownMemberRow, LookupOrgRow,
        LookupShareOrgOption, LookupSuggestionRow, LookupWatchlistRow,
    };

    win.set_lookup_loading(st.lookup_loading);
    win.set_lookup_error(st.lookup_error.clone().unwrap_or_default().into());
    win.set_lookup_history_count(st.lookup_history_count as i32);
    win.set_lookup_watchlist_count(st.kos_watchlist_count as i32);

    win.set_lookup_suggest_loading(st.lookup_suggest_loading || suggest_pending);
    win.set_lookup_suggest_degraded(st.lookup_suggest_degraded);
    win.set_lookup_suggest_error(st.lookup_suggest_error.clone().unwrap_or_default().into());

    let suggestion_rows: Vec<LookupSuggestionRow> = st
        .lookup_suggestions
        .iter()
        .map(|s| {
            let is_local = s.source == "local";
            let display_moniker = if s.moniker.trim().is_empty() {
                s.handle.as_str()
            } else {
                s.moniker.as_str()
            };
            let initials: String = display_moniker
                .chars()
                .take(2)
                .collect::<String>()
                .to_uppercase();

            let mut secondary_parts = vec![s.handle.clone()];
            if let Some(id) = s.uee_record_id {
                secondary_parts.push(format!("#{id}"));
            }
            if let Some(ref sid) = s.org_sid {
                if !sid.trim().is_empty() {
                    secondary_parts.push(format!("[{sid}]"));
                }
            }
            if let Some(ref alias) = s.matched_alias {
                if !alias.trim().is_empty() {
                    secondary_parts.push(format!("Alias: {alias}"));
                }
            }

            let mut meta_parts = Vec::new();
            if let Some(avg) = s.standing_average {
                if avg > 0.0 {
                    meta_parts.push(format!("+{avg:.1}"));
                } else {
                    meta_parts.push(format!("{avg:.1}"));
                }
            }
            if s.note_count == 1 {
                meta_parts.push("1 Notiz".to_string());
            } else if s.note_count > 1 {
                meta_parts.push(format!("{} Notizen", s.note_count));
            }

            LookupSuggestionRow {
                handle: s.handle.as_str().into(),
                moniker: display_moniker.into(),
                secondary_text: secondary_parts.join(" · ").into(),
                meta_text: meta_parts.join(" · ").into(),
                source_label: if is_local { "Lokal" } else { "RSI" }.into(),
                initials: if initials.is_empty() {
                    "CL".into()
                } else {
                    initials.into()
                },
                is_local,
                is_kos: s.is_kos,
            }
        })
        .collect();
    win.set_lookup_suggestion_rows(ModelRc::new(VecModel::from(suggestion_rows)));

    let history_rows: Vec<LookupHistoryRow> = st
        .lookup_history
        .iter()
        .map(|h| LookupHistoryRow {
            handle: h.handle.as_str().into(),
            uee_id: format!("#{}", h.uee_record_id).into(),
            standing: h
                .standing_average
                .map(|a| {
                    if a > 0.0 {
                        format!("+{a:.1}")
                    } else {
                        format!("{a:.1}")
                    }
                })
                .unwrap_or_else(|| "—".to_string())
                .into(),
            note_count: if h.note_count > 0 {
                format!("{} Not.", h.note_count).into()
            } else {
                "".into()
            },
            is_kos: h.is_kos,
        })
        .collect();
    win.set_lookup_history_rows(ModelRc::new(VecModel::from(history_rows)));

    let wl_rows: Vec<LookupWatchlistRow> = st
        .kos_watchlist
        .iter()
        .map(|w| {
            let (label, lookup_handle, org_sid, uee_id, external_url) = if w.target_type == "rsi_org" {
                let name = w
                    .target_rsi_org_name
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let sid = w
                    .target_rsi_org_sid
                    .as_deref()
                    .map(str::trim)
                    .filter(|s| !s.is_empty());
                let lbl = match (name, sid) {
                    (Some(n), Some(s)) if !n.eq_ignore_ascii_case(s) => format!("{n} [{s}]"),
                    (Some(n), _) => n.to_string(),
                    (None, Some(s)) => s.to_string(),
                    (None, None) => "RSI-Org".to_string(),
                };
                let url = sid
                    .map(|s| format!("https://robertsspaceindustries.com/orgs/{s}"))
                    .unwrap_or_default();
                (
                    lbl,
                    String::new(),
                    sid.map(|s| s.to_ascii_uppercase()).unwrap_or_default(),
                    String::new(),
                    url,
                )
            } else {
                let handle = w
                    .handles
                    .first()
                    .map(|h| h.trim().to_string())
                    .unwrap_or_default();
                let lbl = if !handle.is_empty() {
                    handle.clone()
                } else {
                    "Spieler".to_string()
                };
                let id_str = w
                    .uee_record_id
                    .map(|id| format!("#{id}"))
                    .unwrap_or_default();
                (lbl, handle, String::new(), id_str, String::new())
            };
            LookupWatchlistRow {
                label: label.into(),
                org_tag: w.organization_tag.as_str().into(),
                severity: crate::lookup::severity_label_de(&w.severity).into(),
                reason: w.reason.as_str().into(),
                target_type: w.target_type.as_str().into(),
                lookup_handle: lookup_handle.into(),
                org_sid: org_sid.into(),
                uee_id: uee_id.into(),
                external_url: external_url.into(),
            }
        })
        .collect();
    win.set_lookup_watchlist_rows(ModelRc::new(VecModel::from(wl_rows)));

    // Organization profile state (independent from citizen dossier so Back is instant)
    win.set_lookup_org_loading(st.lookup_org_loading);
    win.set_lookup_org_error(st.lookup_org_error.clone().unwrap_or_default().into());
    if let Some(ref od) = st.lookup_org_dossier {
        let prev_sid = win.get_lookup_org_sid().to_string();
        let org = &od.organization;
        win.set_lookup_org_has_data(true);
        win.set_lookup_org_sid(org.sid.as_str().into());
        win.set_lookup_org_name(org.name.as_str().into());
        win.set_lookup_org_members_text(
            org.member_count
                .map(|c| format!("{} Mitglieder", format_thousands(c as i64)))
                .unwrap_or_default()
                .into(),
        );
        win.set_lookup_org_primary_focus(
            org.primary_focus
                .as_deref()
                .map(translate_rsi_focus_de)
                .unwrap_or_default()
                .into(),
        );
        win.set_lookup_org_secondary_focus(
            org.secondary_focus
                .as_deref()
                .map(translate_rsi_focus_de)
                .unwrap_or_default()
                .into(),
        );
        win.set_lookup_org_archetype(
            org.archetype
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("Keine Angabe")
                .into(),
        );
        win.set_lookup_org_commitment(
            org.commitment
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("Keine Angabe")
                .into(),
        );
        win.set_lookup_org_language(
            org.language
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or("Keine Angabe")
                .into(),
        );
        win.set_lookup_org_recruiting(
            match org.recruiting {
                Some(true) => "Offen",
                Some(false) => "Geschlossen",
                None => "Keine Angabe",
            }
            .into(),
        );
        win.set_lookup_org_roleplay(if org.roleplay { "Ja" } else { "Nein" }.into());
        win.set_lookup_org_headline(org.headline.clone().unwrap_or_default().into());
        win.set_lookup_org_history(org.history.clone().unwrap_or_default().into());
        win.set_lookup_org_manifesto(org.manifesto.clone().unwrap_or_default().into());
        win.set_lookup_org_charter(org.charter.clone().unwrap_or_default().into());
        win.set_lookup_org_rsi_url(org.rsi_url.as_str().into());
        win.set_lookup_org_rsi_members_url(org.rsi_members_url.as_str().into());

        if prev_sid != org.sid {
            let default_tab = if org.history.as_deref().is_some_and(|s| !s.trim().is_empty()) {
                0
            } else if org.manifesto.as_deref().is_some_and(|s| !s.trim().is_empty()) {
                1
            } else if org.charter.as_deref().is_some_and(|s| !s.trim().is_empty()) {
                2
            } else {
                0
            };
            win.set_lookup_org_doc_tab(default_tab);
        }

        if let Some(km) = od.kos_matches.first() {
            win.set_lookup_org_is_kos(true);
            win.set_lookup_org_kos_summary(
                format!(
                    "[{}] {} ({}): {}",
                    km.organization_tag, km.organization_name, km.severity_label, km.reason
                )
                .into(),
            );
        } else {
            win.set_lookup_org_is_kos(false);
            win.set_lookup_org_kos_summary("".into());
        }

        let members: Vec<LookupOrgKnownMemberRow> = od
            .known_citizens
            .iter()
            .map(|m| {
                let mut meta_parts = vec![m.handle.clone(), format!("#{}", m.uee_record_id)];
                if let Some(ref r) = m.rank {
                    if !r.trim().is_empty() {
                        meta_parts.push(r.clone());
                    }
                }
                if m.is_main {
                    meta_parts.push("Hauptorg".to_string());
                }
                LookupOrgKnownMemberRow {
                    handle: m.handle.as_str().into(),
                    moniker: if m.moniker.trim().is_empty() {
                        m.handle.as_str().into()
                    } else {
                        m.moniker.as_str().into()
                    },
                    meta: meta_parts.join(" · ").into(),
                    is_kos: m.is_kos,
                }
            })
            .collect();
        win.set_lookup_org_known_members(ModelRc::new(VecModel::from(members)));
    } else if !st.lookup_org_loading {
        win.set_lookup_org_has_data(false);
    }

    let Some(ref d) = st.lookup_dossier else {
        win.set_lookup_has_dossier(false);
        return;
    };

    win.set_lookup_has_dossier(true);
    win.set_lookup_citizen_ulid(d.citizen.ulid.as_str().into());
    win.set_lookup_uee_id(format!("#{}", d.citizen.uee_record_id).into());
    win.set_lookup_moniker(d.citizen.moniker.as_str().into());
    win.set_lookup_handle(d.citizen.handle.as_str().into());
    win.set_lookup_aliases(
        d.citizen
            .aliases
            .iter()
            .map(|a| a.handle.as_str())
            .collect::<Vec<_>>()
            .join(", ")
            .into(),
    );
    win.set_lookup_badge(d.citizen.badge_title.clone().unwrap_or_default().into());
    win.set_lookup_enlisted(
        d.citizen
            .enlisted_label
            .clone()
            .unwrap_or_else(|| "—".to_string())
            .into(),
    );
    win.set_lookup_location(
        d.citizen
            .location
            .clone()
            .unwrap_or_else(|| "—".to_string())
            .into(),
    );
    win.set_lookup_fluency(
        if d.citizen.fluency.is_empty() {
            "—".to_string()
        } else {
            d.citizen.fluency.join(", ")
        }
        .into(),
    );
    win.set_lookup_bio(d.citizen.bio.clone().unwrap_or_default().into());
    win.set_lookup_profile_url(d.citizen.rsi_profile_url.as_str().into());

    let id_text = if d.citizenlink_identity.matched {
        let name = d.citizenlink_identity.name.as_deref().unwrap_or("Nutzer");
        if d.citizenlink_identity.is_friend {
            format!("✓ CitizenLink-Nutzer: {name} (Freund)")
        } else {
            format!("✓ CitizenLink-Nutzer: {name}")
        }
    } else {
        String::new()
    };
    win.set_lookup_identity_text(id_text.into());

    let tags_txt = d
        .tags
        .iter()
        .map(|t| format!("{} ({})", t.label, t.count))
        .collect::<Vec<_>>()
        .join(" · ");
    win.set_lookup_tags_text(tags_txt.into());

    win.set_lookup_standing_label(
        d.standing
            .label
            .clone()
            .unwrap_or_else(|| "Keine Bewertung".to_string())
            .into(),
    );
    win.set_lookup_standing_score(
        d.standing
            .average
            .map(|a| {
                if a > 0.0 {
                    format!("+{a:.1} / +2.0")
                } else {
                    format!("{a:.1} / +2.0")
                }
            })
            .unwrap_or_else(|| "—".to_string())
            .into(),
    );
    win.set_lookup_standing_count(format!("{} Bew.", d.standing.count).into());
    win.set_lookup_has_my_rating(d.standing.my_rating.is_some());
    win.set_lookup_my_score(d.standing.my_rating.as_ref().map(|r| r.score).unwrap_or(0));

    if let Some(km) = d.kos_matches.first() {
        win.set_lookup_is_kos(true);
        win.set_lookup_kos_org_tag(km.organization_tag.as_str().into());
        win.set_lookup_kos_severity(km.severity.as_str().into());
        win.set_lookup_kos_reason(km.reason.as_str().into());
        win.set_lookup_kos_summary(
            format!(
                "[{}] {} ({}): {}",
                km.organization_tag,
                if km.match_type == "rsi_org" {
                    format!("RSI-Org [{}]", km.target_rsi_org_sid.as_deref().unwrap_or("?"))
                } else {
                    "Direkt".to_string()
                },
                km.severity_label,
                km.reason
            )
            .into(),
        );
    } else {
        win.set_lookup_is_kos(false);
    }

    let org_rows: Vec<LookupOrgRow> = d
        .citizen
        .organizations
        .iter()
        .map(|o| {
            let sid_clean = o
                .sid
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(|s| s.to_ascii_uppercase())
                .unwrap_or_default();
            let clickable = !o.is_redacted && !sid_clean.is_empty();
            let mut parts = Vec::new();
            if !sid_clean.is_empty() {
                parts.push(format!("[{sid_clean}]"));
            }
            if let Some(ref r) = o.rank {
                parts.push(r.clone());
            }
            if o.is_main {
                parts.push("Hauptorg".to_string());
            }
            LookupOrgRow {
                sid: sid_clean.into(),
                name: o.name.as_str().into(),
                meta: parts.join(" · ").into(),
                is_kos: o.is_kos,
                clickable,
            }
        })
        .collect();
    win.set_lookup_org_rows(ModelRc::new(VecModel::from(org_rows)));

    let note_rows: Vec<LookupNoteRow> = d
        .notes
        .iter()
        .map(|n| {
            let mut meta_parts = Vec::new();
            if !n.scope_labels.is_empty() {
                meta_parts.push(n.scope_labels.join(", "));
            }
            if !n.tags.is_empty() {
                let ts = n
                    .tags
                    .iter()
                    .map(|t| t.label.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                meta_parts.push(ts);
            }
            LookupNoteRow {
                ulid: n.ulid.as_str().into(),
                author: n.author_name.as_str().into(),
                body: n.body.as_str().into(),
                meta: meta_parts.join(" · ").into(),
                is_mine: n.is_mine,
            }
        })
        .collect();
    win.set_lookup_note_rows(ModelRc::new(VecModel::from(note_rows)));

    let share_opts: Vec<LookupShareOrgOption> = d
        .viewer_organizations
        .iter()
        .map(|o| LookupShareOrgOption {
            ulid: o.ulid.as_str().into(),
            tag: o.tag.as_str().into(),
            selected: selected_share_orgs.contains(&o.ulid),
        })
        .collect();
    win.set_lookup_share_orgs(ModelRc::new(VecModel::from(share_opts)));
}

fn translate_rsi_focus_de(raw: &str) -> String {
    let trimmed = raw.trim();
    match trimmed.to_ascii_lowercase().as_str() {
        "bounty hunting" => "Kopfgeldjagd (Bounty Hunting)".to_string(),
        "engineering" => "Technik & Wartung (Engineering)".to_string(),
        "exploration" => "Erkundung (Exploration)".to_string(),
        "freelancing" => "Freelancing".to_string(),
        "infiltration" => "Infiltration".to_string(),
        "piracy" => "Piraterie (Piracy)".to_string(),
        "resources" => "Ressourcen & Abbau (Resources)".to_string(),
        "scouting" => "Aufklärung (Scouting)".to_string(),
        "security" => "Sicherheit (Security)".to_string(),
        "smuggling" => "Schmuggel (Smuggling)".to_string(),
        "social" => "Gemeinschaft (Social)".to_string(),
        "trading" => "Handel (Trading)".to_string(),
        "transport" => "Transport".to_string(),
        _ => trimmed.to_string(),
    }
}
