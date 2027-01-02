use crate::config::{Config, UnknownVehicleMode};
use crate::i18n::{Language, Strings};
use crate::layout::{
    truncate_discord_field, LargeImageMode, LargeTextMode, LocationDetail, PresenceBlock,
    SmallImageMode, SmallTextMode, TimerMode,
};
use crate::telemetry::{
    ActorVitalState, ContractTelemetry, CrewRole, DebugTelemetry, GameSessionState,
    LocationTelemetry, LocomotionState, MasterMode, OperatorMode, QuantumState, QuantumTelemetry,
    TelemetrySnapshot, VehicleKind, VehicleTelemetry,
};
use std::fmt;
use std::time::Instant;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GameMode {
    Startup,
    MainMenu,
    Loading {
        target: String,
    },
    PersistentUniverse {
        system: Option<String>,
        shard: Option<String>,
        region: Option<String>,
        location: Option<String>,
        jurisdiction: Option<String>,
        armistice: bool,
        hangar_state: Option<String>,
        quantum_status: Option<String>,
        ship: Option<String>,
        ship_owner: Option<String>,
        manufacturer_key: Option<String>,
    },
    ArenaCommander {
        map: String,
        mode: String,
        ship: Option<String>,
        manufacturer_key: Option<String>,
    },
}

impl Default for GameMode {
    fn default() -> Self {
        Self::Startup
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct PresenceState {
    pub env: Option<String>,
    pub build: Option<String>,
    pub player_name: Option<String>,
    pub session_start: Option<i64>,
    pub mode_start: Option<i64>,
    pub mode: GameMode,
    pub pending_pu_shard: Option<String>,
    pub pending_pu_region: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderedPresence {
    pub details: String,
    pub state: String,
    pub large_image: String,
    pub large_text: String,
    pub small_image: Option<String>,
    pub small_text: Option<String>,
    pub start_timestamp: Option<i64>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PreviewScenario {
    #[default]
    QuantumFlight,
    Mining,
    ActiveContract,
    Combat,
    OnFootEva,
    Downed,
}

impl PresenceState {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn render(&self, lang: Language) -> RenderedPresence {
        self.render_with_telemetry(lang, &Config::default(), None)
    }

    pub fn render_with_telemetry(
        &self,
        lang: Language,
        config: &Config,
        telemetry: Option<&TelemetrySnapshot>,
    ) -> RenderedPresence {
        let tr = lang.strings();
        let active_telemetry = telemetry.filter(|_| config.use_telemetry);
        let env_suffix = match &self.env {
            Some(env) if !env.is_empty() => format!(" ({})", normalize_env_name(env)),
            _ => String::new(),
        };

        let effective_player = active_telemetry
            .and_then(|t| t.player_name.as_deref())
            .or(self.player_name.as_deref());

        let player_prefix = effective_player
            .map(|p| format!("{p} • "))
            .unwrap_or_default();

        let timer_timestamp = match config.layout.timer {
            TimerMode::ModeElapsed => self.mode_start.or(self.session_start),
            TimerMode::SessionElapsed => self.session_start.or(self.mode_start),
            TimerMode::Off => None,
        };

        // Wenn Telemetrie bereits InGame meldet, aber Log noch Startup/Loading zeigt,
        // synthetisch als PU rendern, damit Live-Daten sofort sichtbar werden.
        let effective_mode_override: Option<GameMode> = if let Some(tel) = active_telemetry {
            match (&self.mode, tel.game_state) {
                (GameMode::Startup, GameSessionState::FrontEnd) => Some(GameMode::MainMenu),
                (GameMode::Startup | GameMode::MainMenu | GameMode::Loading { .. }, GameSessionState::InGame)
                    if tel.game_mode.as_deref().is_none_or(|m| !m.starts_with("EA_")) =>
                {
                    Some(GameMode::PersistentUniverse {
                        system: tel
                            .location
                            .as_ref()
                            .and_then(|l| l.system())
                            .map(ToString::to_string),
                        shard: tel
                            .debug
                            .as_ref()
                            .and_then(|d| d.shard_name.clone().or_else(|| d.shard_id.clone())),
                        region: self.pending_pu_region.clone(),
                        location: tel
                            .location
                            .as_ref()
                            .and_then(|l| l.leaf())
                            .map(ToString::to_string),
                        jurisdiction: tel.location.as_ref().and_then(|l| l.jurisdiction.clone()),
                        armistice: tel.location.as_ref().is_some_and(|l| l.armistice_zone),
                        hangar_state: None,
                        quantum_status: None,
                        ship: None,
                        ship_owner: None,
                        manufacturer_key: None,
                    })
                }
                _ => None,
            }
        } else {
            None
        };

        let mode_ref = effective_mode_override.as_ref().unwrap_or(&self.mode);

        match mode_ref {
            GameMode::Startup => RenderedPresence {
                details: truncate_discord_field(&format!(
                    "{}{env_suffix}",
                    tr.startup_details_prefix
                )),
                state: truncate_discord_field(tr.startup_state),
                large_image: "starcitizen_white".to_string(),
                large_text: truncate_discord_field(&format!("Star Citizen{env_suffix}")),
                small_image: None,
                small_text: None,
                start_timestamp: match config.layout.timer {
                    TimerMode::Off => None,
                    _ => self.session_start,
                },
            },
            GameMode::MainMenu => RenderedPresence {
                details: truncate_discord_field(&format!(
                    "{}{env_suffix}",
                    tr.main_menu_details_prefix
                )),
                state: truncate_discord_field(
                    &effective_player
                        .map(|p| format!("{}{p}", tr.main_menu_pilot_prefix))
                        .unwrap_or_else(|| tr.main_menu_ready.to_string()),
                ),
                large_image: "starcitizen_white".to_string(),
                large_text: truncate_discord_field(
                    &self
                        .build
                        .as_deref()
                        .map(|b| format!("Build {b}"))
                        .unwrap_or_else(|| format!("Star Citizen{env_suffix}")),
                ),
                small_image: None,
                small_text: None,
                start_timestamp: timer_timestamp,
            },
            GameMode::Loading { target } => {
                let target_label = translate_known_token(target, tr);
                RenderedPresence {
                    details: truncate_discord_field(&format!(
                        "{}{target_label}{env_suffix}",
                        tr.loading_prefix
                    )),
                    state: truncate_discord_field(
                        &self
                            .pending_pu_region
                            .as_deref()
                            .map(|r| format!("{}{r}", tr.loading_region_prefix))
                            .unwrap_or_else(|| tr.loading_connecting.to_string()),
                    ),
                    large_image: "starcitizen_white".to_string(),
                    large_text: truncate_discord_field(&format!("Star Citizen{env_suffix}")),
                    small_image: None,
                    small_text: None,
                    start_timestamp: timer_timestamp,
                }
            }
            GameMode::PersistentUniverse {
                system,
                shard,
                region,
                location,
                jurisdiction,
                armistice,
                hangar_state,
                quantum_status,
                ship,
                ship_owner,
                manufacturer_key,
            } => self.render_pu_with_layout(
                lang,
                tr,
                config,
                &env_suffix,
                effective_player,
                &player_prefix,
                timer_timestamp,
                active_telemetry,
                PuContext {
                    log_system: system.as_deref(),
                    log_shard: shard.as_deref(),
                    log_region: region.as_deref(),
                    log_location: location.as_deref(),
                    log_jurisdiction: jurisdiction.as_deref(),
                    log_armistice: *armistice,
                    log_hangar_state: hangar_state.as_deref(),
                    log_quantum_status: quantum_status.as_deref(),
                    log_ship: ship.as_deref(),
                    log_ship_owner: ship_owner.as_deref(),
                    log_manufacturer_key: manufacturer_key.as_deref(),
                },
            ),
            GameMode::ArenaCommander {
                map,
                mode,
                ship,
                manufacturer_key,
            } => {
                let details = format!("AC{env_suffix}: {mode} ({map})");
                let state = ship
                    .as_deref()
                    .map(|s| format!("{player_prefix}{s}"))
                    .unwrap_or_else(|| format!("{player_prefix}Arena Commander"));

                let (small_image, small_text) = match (config.layout.small_image, manufacturer_key, ship) {
                    (SmallImageMode::ManufacturerWhenSeated, Some(mkey), Some(sname)) => {
                        (Some(mkey.clone()), Some(truncate_discord_field(sname)))
                    }
                    _ => (None, None),
                };

                RenderedPresence {
                    details: truncate_discord_field(&details),
                    state: truncate_discord_field(&state),
                    large_image: "starcitizen_white".to_string(),
                    large_text: truncate_discord_field(&format!("Arena Commander{env_suffix}")),
                    small_image,
                    small_text,
                    start_timestamp: timer_timestamp,
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn render_pu_with_layout(
        &self,
        _lang: Language,
        tr: &Strings,
        config: &Config,
        env_suffix: &str,
        effective_player: Option<&str>,
        player_prefix: &str,
        timer_timestamp: Option<i64>,
        tel: Option<&TelemetrySnapshot>,
        ctx: PuContext<'_>,
    ) -> RenderedPresence {
        let layout = &config.layout;
        let sep = layout.separator.as_str();

        // Aufgelöste Fahrzeugdaten (Telemetrie vor Log)
        let (resolved_ship, resolved_role_prefix, resolved_mfr_key, resolved_op_mode_label) =
            resolve_vehicle_info(tr, config, tel, &ctx);

        // Aufgelöste Ortsdaten (Telemetrie vor Log)
        let resolved_system = tel
            .and_then(|t| t.location.as_ref())
            .and_then(|l| l.system())
            .or(ctx.log_system)
            .unwrap_or("Persistent Universe");

        let resolved_full_loc_path = tel
            .and_then(|t| t.location.as_ref())
            .filter(|l| !l.hierarchy.is_empty())
            .map(|l| l.full_path())
            .or_else(|| ctx.log_location.map(ToString::to_string));

        let render_block = |block: PresenceBlock| -> Option<String> {
            match block {
                PresenceBlock::ModeAndSystem => Some(resolved_system.to_string()),
                PresenceBlock::Location => {
                    if !config.show_location {
                        return None;
                    }
                    if let Some(loc) = tel.and_then(|t| t.location.as_ref()) {
                        let base = match layout.location_detail {
                            LocationDetail::Short => loc.leaf().map(ToString::to_string),
                            LocationDetail::Full => loc
                                .sub_location()
                                .or_else(|| loc.leaf().map(ToString::to_string)),
                        };
                        let loc_str = base.or_else(|| loc.jurisdiction.clone());
                        if let Some(s) = loc_str {
                            // Vermeide Dopplung, wenn leaf == system (z. B. nur "Stanton")
                            if s.eq_ignore_ascii_case(resolved_system) {
                                return loc
                                    .armistice_zone
                                    .then(|| tr.pu_armistice_zone.to_string());
                            }
                            return Some(s);
                        }
                        if loc.armistice_zone {
                            return Some(tr.pu_armistice_zone.to_string());
                        }
                    }

                    if let Some(loc) = ctx.log_location {
                        return Some(loc.to_string());
                    }
                    if let Some(hangar) = ctx.log_hangar_state {
                        return Some(translate_known_token(hangar, tr));
                    }
                    if let Some(qt) = ctx.log_quantum_status {
                        return Some(translate_known_token(qt, tr));
                    }
                    if let Some(jur) = ctx.log_jurisdiction {
                        return Some(jur.to_string());
                    }
                    if ctx.log_armistice {
                        return Some(tr.pu_armistice_zone.to_string());
                    }
                    None
                }
                PresenceBlock::RegionOrShard => {
                    if !config.show_region_or_shard {
                        return None;
                    }
                    let shard_from_tel = tel
                        .and_then(|t| t.debug.as_ref())
                        .and_then(|d| d.shard_name.as_deref().or(d.shard_id.as_deref()));
                    let region_str = ctx.log_region.map(ToString::to_string).or_else(|| {
                        shard_from_tel
                            .or(ctx.log_shard)
                            .and_then(region_from_shard)
                    });
                    match (region_str, shard_from_tel) {
                        (Some(r), Some(sh)) if !sh.eq_ignore_ascii_case(&r) => {
                            Some(format!("{r} ({sh})"))
                        }
                        (Some(r), _) => Some(r),
                        (None, Some(sh)) => Some(sh.to_string()),
                        (None, None) => None,
                    }
                }
                PresenceBlock::DownedStatus => {
                    let t = tel?;
                    if config.show_downed_status && t.is_downed {
                        Some(tr.tel_downed.to_string())
                    } else {
                        None
                    }
                }
                PresenceBlock::ShipAndRole => {
                    if let Some(t) = tel {
                        match t.locomotion {
                            LocomotionState::Seated => {
                                let name = resolved_ship.as_deref()?;
                                Some(format!("{resolved_role_prefix}{name}"))
                            }
                            LocomotionState::Eva => config
                                .show_eva_and_on_foot
                                .then(|| tr.tel_eva.to_string()),
                            LocomotionState::OnFoot => config
                                .show_eva_and_on_foot
                                .then(|| tr.tel_on_foot.to_string()),
                            LocomotionState::Unknown => format_log_ship(&ctx, tr),
                        }
                    } else {
                        format_log_ship(&ctx, tr)
                    }
                }
                PresenceBlock::OperatorMode => {
                    if !config.show_operator_mode {
                        return None;
                    }
                    let t = tel?;
                    if t.locomotion != LocomotionState::Seated {
                        return None;
                    }
                    resolved_op_mode_label.clone()
                }
                PresenceBlock::FlightAndQuantum => {
                    if !config.show_flight_details {
                        return None;
                    }
                    let t = tel?;
                    if t.locomotion != LocomotionState::Seated {
                        return None;
                    }
                    let v = t.vehicle.as_ref()?;
                    // Primär: detaillierter Quantum-Travel-Zustand aus offiziellem SDK
                    if let Some(qt) = &v.quantum {
                        match qt.state {
                            QuantumState::Traveling => {
                                let dest = qt.destination.as_deref();
                                let eta = qt.eta_seconds.map(format_eta);
                                return Some(match (dest, eta) {
                                    (Some(d), Some(e)) => {
                                        format!("{} → {d} ({e})", tr.tel_quantum_traveling)
                                    }
                                    (Some(d), None) => format!("{} → {d}", tr.tel_quantum_traveling),
                                    (None, Some(e)) => format!("{} ({e})", tr.tel_quantum_traveling),
                                    (None, None) => tr.tel_quantum_traveling.to_string(),
                                });
                            }
                            QuantumState::Aligning => {
                                return Some(match qt.destination.as_deref() {
                                    Some(d) => format!("{} → {d}", tr.tel_quantum_aligning),
                                    None => tr.tel_quantum_aligning.to_string(),
                                });
                            }
                            QuantumState::Cooldown => {
                                return Some(tr.tel_quantum_cooldown.to_string());
                            }
                            QuantumState::Off | QuantumState::Idle | QuantumState::Unknown => {}
                        }
                    }
                    if v.quantum_spooled {
                        Some(tr.tel_quantum_ready.to_string())
                    } else if v.is_landed {
                        Some(tr.tel_landed.to_string())
                    } else {
                        match v.master_mode {
                            MasterMode::Nav => Some("NAV".to_string()),
                            MasterMode::Scm => Some("SCM".to_string()),
                            MasterMode::Stealth => Some("Stealth".to_string()),
                            MasterMode::Unknown => None,
                        }
                    }
                }
                PresenceBlock::ActiveContract => {
                    if !config.show_contract {
                        return None;
                    }
                    let c = tel?.contract.as_ref()?;
                    match crate::telemetry::evaluate_contract_progress(
                        c.current_objective.as_deref(),
                        c.objectives_completed,
                        c.objectives_total,
                    ) {
                        crate::telemetry::ContractProgressDisplay::Exact { done, total } => {
                            Some(format!(
                                "{}: {} ({}/{})",
                                tr.tel_contract_prefix, c.title, done, total
                            ))
                        }
                        crate::telemetry::ContractProgressDisplay::Completed => {
                            Some(format!("{}: {} (✓)", tr.tel_contract_prefix, c.title))
                        }
                        crate::telemetry::ContractProgressDisplay::Sequential { .. }
                        | crate::telemetry::ContractProgressDisplay::None => {
                            Some(format!("{}: {}", tr.tel_contract_prefix, c.title))
                        }
                    }
                }
                PresenceBlock::CombatStatus => {
                    if !config.show_combat_status {
                        return None;
                    }
                    let v = tel?.vehicle.as_ref()?;
                    if v.missile_warning {
                        Some(tr.tel_missile_warning.to_string())
                    } else if v.under_fire {
                        Some(tr.tel_under_fire.to_string())
                    } else {
                        None
                    }
                }
                PresenceBlock::ShipHealth => {
                    if !config.show_ship_health {
                        return None;
                    }
                    let v = tel?.vehicle.as_ref()?;
                    if v.shields_level.is_some_and(|s| s <= 0.05) {
                        Some(tr.tel_shields_down.to_string())
                    } else if let Some(h) = v.health.filter(|h| *h > 0.0 && *h < 0.5) {
                        let pct = (h * 100.0).round() as u32;
                        Some(format!("{} {pct}%", tr.tel_hull_prefix))
                    } else {
                        None
                    }
                }
                PresenceBlock::CrimeStat => {
                    if !config.show_crime_stat {
                        return None;
                    }
                    let cs = tel?.crime_stat;
                    (cs > 0).then(|| format!("{} {cs}", tr.tel_crimestat_prefix))
                }
                PresenceBlock::EnvironmentAndVitals => {
                    let t = tel?;
                    let mut env_parts = Vec::new();
                    if config.show_vitals_warning {
                        if t.low_oxygen {
                            env_parts.push(tr.tel_low_oxygen.to_string());
                        } else if t.low_health && !t.is_downed {
                            env_parts.push(tr.tel_low_health.to_string());
                        }
                    }
                    if config.show_environment
                        && matches!(t.locomotion, LocomotionState::OnFoot | LocomotionState::Eva)
                    {
                        if !t.breathable_atmosphere && t.locomotion == LocomotionState::OnFoot {
                            env_parts.push(tr.tel_no_air.to_string());
                        } else if t.ambient_radiation.is_some_and(|r| r >= 1.0) {
                            env_parts.push(tr.tel_radiation.to_string());
                        } else if t
                            .external_temperature
                            .is_some_and(|temp| temp <= -80.0 || temp >= 80.0)
                        {
                            env_parts.push(tr.tel_extreme_temp.to_string());
                        }
                    }
                    if env_parts.is_empty() {
                        None
                    } else {
                        Some(env_parts.join(sep))
                    }
                }
                PresenceBlock::BalanceAuec => {
                    if !config.show_balance_auec {
                        return None;
                    }
                    tel?.uec_balance.map(format_auec)
                }
                PresenceBlock::DebugPerf => {
                    if !config.show_debug_perf {
                        return None;
                    }
                    let d = tel?.debug.as_ref()?;
                    let mut perf = Vec::new();
                    if let Some(sfps) = d.server_fps {
                        perf.push(format!("SFPS {:.0}", sfps));
                    }
                    if let Some(ping) = d.ping_ms {
                        perf.push(format!("{:.0} ms", ping));
                    }
                    if perf.is_empty() && d.client_fps > 0.0 {
                        perf.push(format!("{:.0} FPS", d.client_fps));
                    }
                    if perf.is_empty() {
                        None
                    } else {
                        Some(perf.join(sep))
                    }
                }
            }
        };

        let details_parts: Vec<String> = layout
            .details_blocks
            .iter()
            .filter_map(|&b| render_block(b))
            .collect();
        let state_parts: Vec<String> = layout
            .state_blocks
            .iter()
            .filter_map(|&b| render_block(b))
            .collect();

        let details = if details_parts.is_empty() {
            resolved_system.to_string()
        } else {
            details_parts.join(sep)
        };

        let state = if state_parts.is_empty() {
            format!("{player_prefix}{}", tr.pu_in_verse)
        } else {
            state_parts.join(sep)
        };

        // Bilder & Hover-Texte nach Layout-Konfiguration
        let seated_mfr = resolved_mfr_key.clone();
        let large_image = match (layout.large_image, seated_mfr.as_deref()) {
            (LargeImageMode::ManufacturerWhenSeated, Some(mkey)) => mkey.to_string(),
            _ => "starcitizen_white".to_string(),
        };

        let large_text = match layout.large_text {
            LargeTextMode::ModeAndBuild => self
                .build
                .as_deref()
                .map(|b| format!("Persistent Universe{env_suffix} • Build {b}"))
                .unwrap_or_else(|| format!("Persistent Universe{env_suffix}")),
            LargeTextMode::PlayerAndLocation => match (effective_player, resolved_full_loc_path.as_deref()) {
                (Some(p), Some(l)) => format!("{p} • {l}"),
                (Some(p), None) => p.to_string(),
                (None, Some(l)) => l.to_string(),
                (None, None) => format!("Persistent Universe{env_suffix}"),
            },
            LargeTextMode::FullLocationPath => resolved_full_loc_path
                .clone()
                .unwrap_or_else(|| format!("Persistent Universe{env_suffix}")),
            LargeTextMode::ShipName => resolved_ship
                .clone()
                .unwrap_or_else(|| format!("Persistent Universe{env_suffix}")),
        };

        let (small_image, small_text) = match layout.small_image {
            SmallImageMode::Off => (None, None),
            SmallImageMode::ManufacturerWhenSeated => {
                if let Some(mkey) = seated_mfr {
                    let text = match layout.small_text {
                        SmallTextMode::ShipName => resolved_ship.clone(),
                        SmallTextMode::RoleAndShip => resolved_ship
                            .as_deref()
                            .map(|s| format!("{resolved_role_prefix}{s}")),
                        SmallTextMode::OperatorMode => {
                            resolved_op_mode_label.clone().or_else(|| resolved_ship.clone())
                        }
                    };
                    match text {
                        Some(t) => (Some(mkey), Some(truncate_discord_field(&t))),
                        None => (None, None),
                    }
                } else {
                    (None, None)
                }
            }
        };

        RenderedPresence {
            details: truncate_discord_field(&details),
            state: truncate_discord_field(&state),
            large_image,
            large_text: truncate_discord_field(&large_text),
            small_image,
            small_text,
            start_timestamp: timer_timestamp,
        }
    }
}

struct PuContext<'a> {
    log_system: Option<&'a str>,
    log_shard: Option<&'a str>,
    log_region: Option<&'a str>,
    log_location: Option<&'a str>,
    log_jurisdiction: Option<&'a str>,
    log_armistice: bool,
    log_hangar_state: Option<&'a str>,
    log_quantum_status: Option<&'a str>,
    log_ship: Option<&'a str>,
    log_ship_owner: Option<&'a str>,
    log_manufacturer_key: Option<&'a str>,
}

fn format_log_ship(ctx: &PuContext<'_>, tr: &Strings) -> Option<String> {
    let ship_name = ctx.log_ship?;
    if let Some(owner) = ctx.log_ship_owner {
        Some(format!("{ship_name} ({}: {owner})", tr.pu_crew_label))
    } else {
        Some(ship_name.to_string())
    }
}

fn resolve_vehicle_info(
    tr: &Strings,
    config: &Config,
    tel: Option<&TelemetrySnapshot>,
    ctx: &PuContext<'_>,
) -> (Option<String>, &'static str, Option<String>, Option<String>) {
    if let Some(t) = tel {
        if t.locomotion == LocomotionState::Seated {
            let role_prefix = if config.show_crew_role {
                match t.crew_role {
                    CrewRole::Pilot => tr.tel_role_pilot,
                    CrewRole::Gunner => tr.tel_role_gunner,
                    CrewRole::Crew => tr.tel_role_crew,
                    CrewRole::Unknown => "",
                }
            } else {
                ""
            };

            let op_label = operator_mode_label(t.operator_mode, tr).map(ToString::to_string);

            if let Some(v) = &t.vehicle {
                let v_name = if !v.display_name.trim().is_empty()
                    && !v.display_name.contains('_')
                {
                    v.display_name.clone()
                } else if !v.class_name.trim().is_empty() {
                    prettify_vehicle_class(&v.class_name)
                } else if let Some(s) = ctx.log_ship {
                    s.to_string()
                } else {
                    v.display_name.clone()
                };

                let mfr = manufacturer_asset_key(&v.manufacturer)
                    .or_else(|| manufacturer_asset_key(&v.class_name))
                    .or_else(|| ctx.log_manufacturer_key.map(ToString::to_string));

                return (Some(v_name), role_prefix, mfr, op_label);
            }

            // Telemetrie meldet Seated, liefert aber keinen VehicleFrame (z. B. Bodenfahrzeuge):
            // kein veraltetes Game.log-Schiff anzeigen, sondern konfigurierbares Verhalten nutzen.
            let fallback_name = match config.unknown_vehicle_mode {
                UnknownVehicleMode::Fallback => Some(tr.tel_in_vehicle.to_string()),
                UnknownVehicleMode::Hide => None,
            };
            return (fallback_name, role_prefix, None, op_label);
        }

        if matches!(t.locomotion, LocomotionState::OnFoot | LocomotionState::Eva) {
            return (None, "", None, None);
        }
    }

    (
        ctx.log_ship.map(ToString::to_string),
        "",
        ctx.log_manufacturer_key.map(ToString::to_string),
        None,
    )
}

fn operator_mode_label(mode: OperatorMode, tr: &Strings) -> Option<&'static str> {
    match mode {
        OperatorMode::Mining => Some(tr.tel_op_mining),
        OperatorMode::Salvage => Some(tr.tel_op_salvage),
        OperatorMode::Scanning => Some(tr.tel_op_scanning),
        OperatorMode::Turret => Some(tr.tel_op_turret),
        OperatorMode::Missile => Some(tr.tel_op_missile),
        OperatorMode::Refuel => Some(tr.tel_op_refuel),
        OperatorMode::Combat => Some(tr.tel_op_combat),
        OperatorMode::Flight
        | OperatorMode::QuantumNavigation
        | OperatorMode::Inactive
        | OperatorMode::Unknown => None,
    }
}

pub fn build_preview_fixture(
    scenario: PreviewScenario,
    preferred_env: &str,
) -> (PresenceState, TelemetrySnapshot) {
    let env = if preferred_env.trim().is_empty() {
        "LIVE".to_string()
    } else {
        preferred_env.trim().to_string()
    };

    let state = PresenceState {
        env: Some(env),
        build: Some("5.0.4-LIVE".to_string()),
        player_name: Some("CmdrNova".to_string()),
        session_start: Some(1_700_000_000),
        mode_start: Some(1_700_001_200),
        mode: GameMode::PersistentUniverse {
            system: Some("Stanton".to_string()),
            shard: Some("pub_euw1b_042".to_string()),
            region: Some("EU".to_string()),
            location: Some("Orison".to_string()),
            jurisdiction: Some("Crusader".to_string()),
            armistice: false,
            hangar_state: None,
            quantum_status: None,
            ship: Some("Anvil Carrack".to_string()),
            ship_owner: None,
            manufacturer_key: Some("anvil".to_string()),
        },
        pending_pu_shard: None,
        pending_pu_region: Some("EU".to_string()),
    };

    let base_loc = LocationTelemetry {
        hierarchy: vec![
            "Stanton".to_string(),
            "Crusader".to_string(),
            "Orison".to_string(),
        ],
        jurisdiction: Some("Crusader".to_string()),
        armistice_zone: false,
    };

    let base_debug = DebugTelemetry {
        client_fps: 78.0,
        server_fps: Some(24.0),
        ping_ms: Some(26.0),
        shard_name: Some("EU-042".to_string()),
        shard_id: Some("pub_euw1b_042".to_string()),
        ..Default::default()
    };

    let mut snap = TelemetrySnapshot {
        updated_at: Instant::now(),
        game_state: GameSessionState::InGame,
        menu_open: false,
        game_mode: Some("SC_Default".to_string()),
        player_name: Some("CmdrNova".to_string()),
        locomotion: LocomotionState::Seated,
        crew_role: CrewRole::Pilot,
        operator_mode: OperatorMode::Flight,
        location: Some(base_loc),
        contract: Some(ContractTelemetry {
            title: "VHRT Group Bounty".to_string(),
            giver_name: Some("Bounty Hunters Guild".to_string()),
            current_objective: Some("Neutralize target near Yela".to_string()),
            objectives_completed: 2,
            objectives_total: 3,
            ..Default::default()
        }),
        crime_stat: 0,
        uec_balance: Some(4_250_000),
        is_downed: false,
        vital_state: ActorVitalState::Alive,
        low_health: false,
        low_oxygen: false,
        breathable_atmosphere: true,
        external_temperature: Some(21.0),
        ambient_radiation: Some(0.0),
        vehicle: None,
        debug: Some(base_debug),
        ..Default::default()
    };

    match scenario {
        PreviewScenario::QuantumFlight => {
            snap.operator_mode = OperatorMode::QuantumNavigation;
            snap.vehicle = Some(VehicleTelemetry {
                display_name: "Anvil Carrack".to_string(),
                class_name: "ANVL_Carrack".to_string(),
                manufacturer: "Anvil Aerospace".to_string(),
                kind: VehicleKind::Spaceship,
                is_landed: false,
                master_mode: MasterMode::Nav,
                quantum_spooled: true,
                quantum: Some(QuantumTelemetry {
                    state: QuantumState::Traveling,
                    destination: Some("microTech".to_string()),
                    eta_seconds: Some(98.0),
                    remaining_distance_m: Some(18_500_000_000.0),
                    ..Default::default()
                }),
                health: Some(0.96),
                shields_level: Some(1.0),
                under_fire: false,
                missile_warning: false,
                ..Default::default()
            });
        }
        PreviewScenario::Mining => {
            snap.operator_mode = OperatorMode::Mining;
            snap.location = Some(LocationTelemetry {
                hierarchy: vec![
                    "Stanton".to_string(),
                    "Crusader".to_string(),
                    "Yela".to_string(),
                ],
                jurisdiction: Some("Crusader".to_string()),
                armistice_zone: false,
            });
            snap.vehicle = Some(VehicleTelemetry {
                display_name: "MISC Prospector".to_string(),
                class_name: "MISC_Prospector".to_string(),
                manufacturer: "Musashi Industrial & Starflight Concern".to_string(),
                kind: VehicleKind::Spaceship,
                is_landed: false,
                master_mode: MasterMode::Scm,
                quantum_spooled: false,
                quantum: None,
                health: Some(0.92),
                shields_level: Some(0.88),
                under_fire: false,
                missile_warning: false,
                ..Default::default()
            });
        }
        PreviewScenario::ActiveContract => {
            snap.operator_mode = OperatorMode::Scanning;
            snap.contract = Some(ContractTelemetry {
                title: "Cargo Haul: Area18".to_string(),
                giver_name: Some("Covalex Shipping".to_string()),
                current_objective: Some("Deliver 4/6 SCU to Area18".to_string()),
                objectives_completed: 4,
                objectives_total: 6,
                ..Default::default()
            });
            snap.vehicle = Some(VehicleTelemetry {
                display_name: "Crusader C2 Hercules".to_string(),
                class_name: "CRUS_Starlifter".to_string(),
                manufacturer: "Crusader Industries".to_string(),
                kind: VehicleKind::Spaceship,
                is_landed: true,
                master_mode: MasterMode::Nav,
                quantum_spooled: false,
                quantum: None,
                health: Some(1.0),
                shields_level: Some(1.0),
                under_fire: false,
                missile_warning: false,
                ..Default::default()
            });
        }
        PreviewScenario::Combat => {
            snap.operator_mode = OperatorMode::Combat;
            snap.crime_stat = 3;
            snap.vehicle = Some(VehicleTelemetry {
                display_name: "Aegis Gladius".to_string(),
                class_name: "AEGS_Gladius".to_string(),
                manufacturer: "Aegis Dynamics".to_string(),
                kind: VehicleKind::Spaceship,
                is_landed: false,
                master_mode: MasterMode::Scm,
                quantum_spooled: false,
                quantum: None,
                health: Some(0.41),
                shields_level: Some(0.02),
                under_fire: true,
                missile_warning: true,
                ..Default::default()
            });
        }
        PreviewScenario::OnFootEva => {
            snap.locomotion = LocomotionState::Eva;
            snap.crew_role = CrewRole::Unknown;
            snap.operator_mode = OperatorMode::Unknown;
            snap.breathable_atmosphere = false;
            snap.external_temperature = Some(-142.0);
            snap.low_oxygen = true;
            snap.location = Some(LocationTelemetry {
                hierarchy: vec![
                    "Pyro".to_string(),
                    "Bloom".to_string(),
                    "Orbituary".to_string(),
                ],
                jurisdiction: None,
                armistice_zone: false,
            });
        }
        PreviewScenario::Downed => {
            snap.locomotion = LocomotionState::OnFoot;
            snap.crew_role = CrewRole::Unknown;
            snap.operator_mode = OperatorMode::Unknown;
            snap.is_downed = true;
            snap.low_health = true;
            snap.breathable_atmosphere = false;
        }
    }

    (state, snap)
}

impl fmt::Display for RenderedPresence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "[{} | {}] (img: {})",
            self.details, self.state, self.large_image
        )
    }
}

fn format_eta(seconds: f32) -> String {
    let total = seconds.round().max(0.0) as u32;
    let mins = total / 60;
    let secs = total % 60;
    if mins > 0 {
        format!("{mins:02}:{secs:02}")
    } else {
        format!("{secs}s")
    }
}

fn format_auec(amount: i64) -> String {
    if amount >= 1_000_000 {
        format!("{:.1}M aUEC", amount as f64 / 1_000_000.0)
    } else if amount >= 1_000 {
        format!("{:.0}K aUEC", amount as f64 / 1_000.0)
    } else {
        format!("{amount} aUEC")
    }
}

fn translate_known_token(raw: &str, tr: &Strings) -> String {
    match raw {
        "Hauptmenü" => tr.loading_main_menu.to_string(),
        "Wartet auf Hangar" => tr.pu_waiting_for_hangar.to_string(),
        "Im Hangar" => tr.pu_in_hangar.to_string(),
        "Quantum-Ziel erreicht" => tr.pu_quantum_arrived.to_string(),
        other => other.to_string(),
    }
}

pub fn normalize_env_name(raw: &str) -> String {
    let upper = raw.trim().to_ascii_uppercase();
    match upper.as_str() {
        "PUB" | "LIVE" => "LIVE".to_string(),
        "PTU" => "PTU".to_string(),
        "EPTU" => "EPTU".to_string(),
        "TECH-PREVIEW" | "TECH_PREVIEW" | "TECHPREVIEW" | "TECH PREVIEW" => {
            "TECH PREVIEW".to_string()
        }
        _ => upper,
    }
}

pub fn region_from_shard(shard: &str) -> Option<String> {
    let lower = shard.to_ascii_lowercase();
    if lower.contains("_use1") || lower.contains("_us1") {
        Some("US-East".to_string())
    } else if lower.contains("_usw") {
        Some("US-West".to_string())
    } else if lower.contains("_euw") || lower.contains("_eu1") {
        Some("EU".to_string())
    } else if lower.contains("_apse") || lower.contains("_au") {
        Some("AUS".to_string())
    } else if lower.contains("_ap") {
        Some("APAC".to_string())
    } else {
        None
    }
}

/// Mappt Hersteller-Namen oder Fahrzeug-Klassenpräfixe auf die Asset-Keys aus `images/manufactures/*.png`.
pub fn manufacturer_asset_key(name_or_class: &str) -> Option<String> {
    let upper = name_or_class.trim().to_ascii_uppercase();
    let code = upper.split(['_', ' ']).next().unwrap_or("");

    let key = match code {
        "AEGS" | "AEGIS" => "aegis",
        "ANVL" | "ANVIL" => "anvil",
        "AOPO" | "AOPOA" | "XIAN" => "aopoa",
        "ARGO" => "argo",
        "BANU" => "banu",
        "CNOU" | "CONSOLIDATED" => "cnou",
        "CRSD" | "CRUS" | "CRUSADER" => "crusader",
        "DRAK" | "DRAKE" => "drake",
        "ESPR" | "ESPERIA" => "esperia",
        "GATC" | "GATAC" => "gatac",
        "KRIG" | "KRUGER" => "kruger",
        "MIRA" | "MIRAI" => "mirai",
        "MISC" | "MUSASHI" => "misc",
        "ORIG" | "ORIGIN" => "origin",
        "RSI" | "ROBERTS" => "rsi",
        "TMBL" | "TUMBRIL" => "tumbril",
        _ => return None,
    };

    Some(key.to_string())
}

pub fn prettify_vehicle_class(raw: &str) -> String {
    let parts: Vec<&str> = raw
        .split('_')
        .filter(|p| !p.is_empty() && !p.chars().all(|c| c.is_ascii_digit()))
        .collect();

    if parts.is_empty() {
        return raw.to_string();
    }

    let mfr_upper = parts[0].to_ascii_uppercase();
    let mfr = match mfr_upper.as_str() {
        "AEGS" => "Aegis",
        "ANVL" => "Anvil",
        "AOPO" => "Aopoa",
        "ARGO" => "ARGO",
        "BANU" => "Banu",
        "CNOU" => "Consolidated Outland",
        "CRSD" | "CRUS" => "Crusader",
        "DRAK" => "Drake",
        "ESPR" => "Esperia",
        "GATC" => "Gatac",
        "KRIG" => "Kruger",
        "MIRA" => "Mirai",
        "MISC" => "MISC",
        "ORIG" => "Origin",
        "RSI" => "RSI",
        "TMBL" => "Tumbril",
        other => other,
    };

    if parts.len() == 1 {
        mfr.to_string()
    } else {
        format!("{mfr} {}", parts[1..].join(" "))
    }
}

pub fn prettify_location(raw: &str) -> String {
    let tail = raw.split('_').last().unwrap_or(raw);
    split_pascal_case(tail)
}

pub fn prettify_ac_name(raw: &str) -> String {
    let trimmed = raw.strip_prefix("EA_").unwrap_or(raw);
    split_pascal_case(trimmed)
}

fn split_pascal_case(input: &str) -> String {
    let mut out = String::with_capacity(input.len() + 4);
    let chars: Vec<char> = input.chars().collect();
    for (i, &ch) in chars.iter().enumerate() {
        if i > 0 && ch.is_uppercase() {
            let prev = chars[i - 1];
            let next_is_lower = chars.get(i + 1).is_some_and(|c| c.is_lowercase());
            if prev.is_lowercase() || (prev.is_uppercase() && next_is_lower) {
                out.push(' ');
            }
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::layout::{BlockSlot, LayoutPreset, SeparatorStyle};

    #[test]
    fn telemetry_overrides_ship_and_handles_eva_and_downed() {
        let mut s = PresenceState::default();
        s.mode = GameMode::PersistentUniverse {
            system: Some("Stanton".to_string()),
            shard: None,
            region: Some("EU".to_string()),
            location: Some("Orison".to_string()),
            jurisdiction: None,
            armistice: false,
            hangar_state: None,
            quantum_status: None,
            ship: Some("Old Log Ship".to_string()),
            ship_owner: None,
            manufacturer_key: None,
        };

        let mut cfg = Config::default();
        let mut snap = TelemetrySnapshot::default();
        snap.locomotion = LocomotionState::Seated;
        snap.crew_role = CrewRole::Gunner;
        snap.vehicle = Some(VehicleTelemetry {
            display_name: "Aegis Hammerhead".to_string(),
            class_name: "AEGS_Hammerhead".to_string(),
            manufacturer: "Aegis Dynamics".to_string(),
            kind: VehicleKind::Spaceship,
            is_landed: false,
            master_mode: MasterMode::Scm,
            quantum_spooled: false,
            quantum: None,
            health: Some(1.0),
            shields_level: Some(1.0),
            under_fire: false,
            missile_warning: false,
            ..Default::default()
        });

        let r1 = s.render_with_telemetry(Language::De, &cfg, Some(&snap));
        assert_eq!(r1.details, "Stanton • EU • Orison");
        assert_eq!(r1.state, "Geschütz: Aegis Hammerhead • SCM");
        assert_eq!(r1.small_image.as_deref(), Some("aegis"));

        // EVA + Downed
        snap.locomotion = LocomotionState::Eva;
        snap.vehicle = None;
        snap.is_downed = true;
        let r2 = s.render_with_telemetry(Language::De, &cfg, Some(&snap));
        assert_eq!(r2.state, "⚠ Kampfunfähig (Downed) • EVA im All");
        assert_eq!(r2.small_image, None);

        // Downed-Anzeige deaktiviert
        cfg.show_downed_status = false;
        let r3 = s.render_with_telemetry(Language::En, &cfg, Some(&snap));
        assert_eq!(r3.state, "EVA in Space");
    }

    #[test]
    fn custom_layout_renders_quantum_contract_crimestat_and_separator() {
        let (state, mut snap) = build_preview_fixture(PreviewScenario::QuantumFlight, "LIVE");
        snap.crime_stat = 3;

        let mut cfg = Config::default();
        cfg.show_contract = true;
        cfg.show_crime_stat = true;
        cfg.layout.apply_preset(LayoutPreset::DetailedPilot);
        cfg.layout.set_block_slot(PresenceBlock::CrimeStat, BlockSlot::Details);
        cfg.layout.separator = SeparatorStyle::Pipe;

        let rendered = state.render_with_telemetry(Language::De, &cfg, Some(&snap));
        assert!(rendered.details.contains("Stanton | EU (EU-042)"));
        assert!(rendered.details.contains("CrimeStat 3"));
        assert!(rendered.state.contains("Quantum → microTech (01:38)"));
        // Sequential HUD contract (2 done, 3 total = only 1 active) omits misleading "(2/3)"
        assert!(rendered.state.contains("VHRT Group Bounty"));
        assert!(!rendered.state.contains("(2/3)"));

        // Inline counter or parallel objectives keep explicit "(4/6)"
        snap.contract.as_mut().unwrap().current_objective =
            Some("Deliver 4/6 SCU to Area18".to_string());
        let rendered_exact = state.render_with_telemetry(Language::De, &cfg, Some(&snap));
        assert!(rendered_exact.state.contains("VHRT Group Bounty (4/6)"));
    }

    #[test]
    fn privacy_streamer_preset_hides_location_and_sensitive_fields() {
        let (state, snap) = build_preview_fixture(PreviewScenario::Combat, "LIVE");
        let mut cfg = Config::default();
        cfg.layout.apply_preset(LayoutPreset::PrivacyStreamer);
        let rendered = state.render_with_telemetry(Language::En, &cfg, Some(&snap));
        assert_eq!(rendered.details, "Stanton");
        assert!(!rendered.details.contains("Orison"));
        assert!(!rendered.state.contains("CrimeStat"));
    }

    #[test]
    fn seated_without_vehicle_telemetry_respects_unknown_vehicle_mode() {
        let (state, mut snap) = build_preview_fixture(PreviewScenario::QuantumFlight, "LIVE");
        // Log hat noch "Anvil Carrack" + "anvil", Telemetrie meldet aber Seated ohne VehicleFrame (z. B. Bodenfahrzeug)
        snap.locomotion = LocomotionState::Seated;
        snap.crew_role = CrewRole::Pilot;
        snap.operator_mode = OperatorMode::Combat;
        snap.vehicle = None;

        // Standard: Neutraler Fallback, KEIN veraltetes Log-Schiff und KEIN Hersteller-Logo
        let mut cfg = Config::default();
        assert_eq!(cfg.unknown_vehicle_mode, UnknownVehicleMode::Fallback);
        let r_fallback = state.render_with_telemetry(Language::De, &cfg, Some(&snap));
        assert!(r_fallback.state.contains("Pilot: Im Fahrzeug"));
        assert!(!r_fallback.state.contains("Carrack"));
        assert_eq!(r_fallback.small_image, None);

        // Option "Ausblenden": Fahrzeug-Block komplett weg, andere Telemetrie-Blöcke bleiben
        cfg.unknown_vehicle_mode = UnknownVehicleMode::Hide;
        let r_hide = state.render_with_telemetry(Language::De, &cfg, Some(&snap));
        assert!(!r_hide.state.contains("Im Fahrzeug"));
        assert!(!r_hide.state.contains("Carrack"));
        assert!(r_hide.state.contains("Kampf-Modus"));
        assert_eq!(r_hide.small_image, None);
    }
}
