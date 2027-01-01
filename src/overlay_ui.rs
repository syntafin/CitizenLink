use crate::config::{
    current_unix_ms, is_shutdown_all_requested_since, resolve_config_path,
    take_overlay_close_request, Config,
};
use crate::ipc::IpcClient;
use crate::overlay_win32;
use crate::settings_ui::{
    OverlayBoardShipOption, OverlayContractItem, OverlayGroupOption, OverlayMemberCard,
    OverlayPingItem, OverlaySosItem, OverlayWindow,
};
use crate::sync_protocol::{
    format_quick_ping_label, BoardAssignment, BoardShip, EffectiveStatus, IpcCommand,
    SyncUiState,
};
use chrono::{DateTime, Utc};
use slint::{
    ComponentHandle, ModelRc, PhysicalPosition, Timer, TimerMode as SlintTimerMode, VecModel,
    WindowPosition,
};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::{Duration, Instant};

const PING_MAX_AGE_SECS: i64 = 120;
const PING_MAX_VISIBLE: usize = 3;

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

fn build_overlay_members(state: &SyncUiState) -> Vec<OverlayMemberCard> {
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

    for m in &state.live_members {
        let is_online = m.status != EffectiveStatus::Offline;
        let is_shard_mismatch = mismatched_set.contains(m.user_ulid.as_str());
        let tel = m.telemetry.as_ref();
        let ship_tel = tel.and_then(|t| t.ship.as_ref());
        let vitals_tel = tel.and_then(|t| t.vitals.as_ref());

        let is_downed = vitals_tel.is_some_and(|v| v.state == "incapacitated");
        let is_dead = vitals_tel.is_some_and(|v| v.state == "dead");
        let is_combat = ship_tel.is_some_and(|s| s.under_fire || s.missile_warning);
        let low_vitals = vitals_tel.is_some_and(|v| v.low_health || v.low_o2) || is_downed || is_dead;
        let crime_stat = vitals_tel.map(|v| v.crime_stat).unwrap_or(0);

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
        } else {
            tel.and_then(|t| t.crew_role.as_deref())
                .map(format_crew_role_label)
                .unwrap_or("")
                .to_string()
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

        let vehicle_line = if let Some(s) = ship_tel {
            if let Some(name) = s.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
                let prefix = match s.vehicle_kind.as_deref() {
                    Some("ground") => "Fahrzeug",
                    Some("gravlev") => "Gravlev",
                    Some("boat") => "Boot",
                    _ => "Schiff",
                };
                let mut line = format!("{prefix}: {name}");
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
            parts.join(" · ")
        };

        let hp_opt = vitals_tel.and_then(|v| v.hp_ratio);
        let o2_opt = vitals_tel.and_then(|v| v.o2_ratio);
        let has_vitals = hp_opt.is_some() || o2_opt.is_some() || low_vitals;
        let (hp_ratio, hp_text) = match hp_opt {
            Some(r) => (r.clamp(0.0, 1.0), format_ratio_pct(r)),
            None => (0.0, String::new()),
        };
        let o2_text = match o2_opt {
            Some(r) => format!("O2 {}", format_ratio_pct(r)),
            None => String::new(),
        };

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

        let is_alert = is_combat || is_downed || is_dead;
        let is_warn = !is_alert && (is_shard_mismatch || crime_stat > 0 || low_vitals);

        let group_bucket = if is_alert {
            0
        } else if m.syncing {
            1
        } else if is_online {
            2
        } else {
            3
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
    ranked.into_iter().map(|(_, card)| card).collect()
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

fn build_overlay_contracts(state: &SyncUiState) -> Vec<OverlayContractItem> {
    let mut items = Vec::new();
    let mut seen_auto = HashSet::new();

    for m in &state.live_members {
        if let Some(c) = m.telemetry.as_ref().and_then(|t| t.contract.as_ref()) {
            let key = c.title.trim().to_lowercase();
            if seen_auto.insert(key) {
                let meta = if c.total > 0 {
                    format!("{}/{}", c.completed, c.total)
                } else {
                    "LIVE".to_string()
                };
                items.push(OverlayContractItem {
                    ulid: String::new().into(),
                    title: c.title.clone().into(),
                    meta: meta.into(),
                    is_auto: true,
                    completed: false,
                });
            }
        }
    }

    for c in &state.board.contracts {
        items.push(OverlayContractItem {
            ulid: c.ulid.clone().into(),
            title: c.title.clone().into(),
            meta: c.location.clone().unwrap_or_default().into(),
            is_auto: false,
            completed: c.status == "completed",
        });
    }

    items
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

    let ipc = IpcClient::start();
    let visible = Rc::new(RefCell::new(true));
    let interactive = Rc::new(RefCell::new(false));
    let opacity = Rc::new(RefCell::new(cfg.overlay.opacity.clamp(0.35, 1.0)));

    win.set_overlay_opacity(*opacity.borrow());
    win.set_show_sos(cfg.overlay.show_sos);
    win.set_show_ships(cfg.overlay.show_ships);
    win.set_show_contracts(cfg.overlay.show_contracts);
    win.set_show_pings(cfg.overlay.show_pings);
    win.set_show_shard_warning(cfg.overlay.show_shard_warning);

    win.window().set_position(WindowPosition::Physical(
        PhysicalPosition::new(cfg.overlay.pos_x, cfg.overlay.pos_y),
    ));

    // Callbacks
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

    {
        let op_rc = Rc::clone(&opacity);
        let inter_rc = Rc::clone(&interactive);
        win.on_opacity_changed(move |val| {
            let clamped = val.clamp(0.35, 1.0);
            *op_rc.borrow_mut() = clamped;
            #[cfg(windows)]
            if let Some(hwnd) = overlay_win32::find_hwnd_by_title("CitizenLink Overlay") {
                overlay_win32::apply_overlay_styles(hwnd, !*inter_rc.borrow(), clamped);
            }
            let path = resolve_config_path();
            let mut c = Config::load(&path);
            c.overlay.opacity = clamped;
            let _ = c.save(&path);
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
        win.on_claim_sos(move |alert_id, claiming| {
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
        let vis = Rc::clone(&visible);
        win.on_hide_overlay(move || {
            *vis.borrow_mut() = false;
            if let Some(w) = weak.upgrade() {
                let _ = w.hide();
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
            #[cfg(windows)]
            if let Some(hwnd) = overlay_win32::find_hwnd_by_title("CitizenLink Overlay") {
                // Restore click-through and WS_EX_NOACTIVATE so game regains input cleanly.
                overlay_win32::apply_overlay_styles_with_focus(hwnd, true, *op.borrow(), false);
            }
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

    #[cfg(windows)]
    if let Some(hwnd) = overlay_win32::find_hwnd_by_title("CitizenLink Overlay") {
        overlay_win32::apply_overlay_styles(hwnd, true, *opacity.borrow());
    }

    let mut last_rev = u64::MAX;
    let mut last_sos_count = 0usize;
    let mut last_ping_tick = Instant::now();
    let timer = Timer::default();
    {
        let weak = win.as_weak();
        let inter = Rc::clone(&interactive);
        let op = Rc::clone(&opacity);
        let ipc_c = ipc.clone();

        timer.start(SlintTimerMode::Repeated, Duration::from_millis(120), move || {
            let Some(w) = weak.upgrade() else {
                return;
            };
            if take_overlay_close_request()
                || is_shutdown_all_requested_since(process_started_ms)
            {
                let _ = w.hide();
                let _ = slint::quit_event_loop();
                return;
            }

            if crate::config::take_overlay_toggle_interactive_request() {
                let next = !*inter.borrow();
                *inter.borrow_mut() = next;
                w.set_interactive_mode(next);
                if !next {
                    w.set_quick_lookup_open(false);
                }
                #[cfg(windows)]
                if let Some(hwnd) = overlay_win32::find_hwnd_by_title("CitizenLink Overlay") {
                    overlay_win32::apply_overlay_styles_with_focus(hwnd, !next, *op.borrow(), next);
                }
            }

            if crate::config::take_overlay_quick_lookup_request() {
                *inter.borrow_mut() = true;
                w.set_interactive_mode(true);
                // Re-create the conditional FocusScope/LineEdit so `init => { quick-lookup-input.focus(); }` fires every time.
                w.set_quick_lookup_open(false);
                w.set_quick_lookup_open(true);
                let _ = w.show();
                #[cfg(windows)]
                if let Some(hwnd) = overlay_win32::find_hwnd_by_title("CitizenLink Overlay") {
                    // Clear both WS_EX_TRANSPARENT and WS_EX_NOACTIVATE so keyboard typing goes to LineEdit immediately.
                    overlay_win32::apply_overlay_styles_with_focus(hwnd, false, *op.borrow(), true);
                    overlay_win32::bring_hwnd_to_front(hwnd as isize);
                }
            }

            let state = ipc_c.latest();
            if state.revision == last_rev {
                if !state.recent_pings.is_empty()
                    && last_ping_tick.elapsed() >= Duration::from_secs(1)
                {
                    last_ping_tick = Instant::now();
                    w.set_pings(ModelRc::new(VecModel::from(build_overlay_pings(
                        &state,
                        Utc::now(),
                    ))));
                }
                return;
            }
            last_rev = state.revision;
            last_ping_tick = Instant::now();

            // Play subtle cue on new SOS alert (unless DND)
            if state.active_sos.len() > last_sos_count {
                let cur_cfg = Config::load(&resolve_config_path());
                overlay_win32::play_alert_cue(
                    cur_cfg.sync.overlay_sound_alerts,
                    &state.manual_status,
                );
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

            let show_kos_banner = Config::load(&resolve_config_path()).lookup.overlay_show_kos_banner;
            if show_kos_banner {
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
            w.set_sos_items(ModelRc::new(VecModel::from(sos_rows)));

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

            w.set_members(ModelRc::new(VecModel::from(build_overlay_members(&state))));
            w.set_board_ships(ModelRc::new(VecModel::from(build_overlay_board_ships(
                &state,
            ))));
            w.set_contracts(ModelRc::new(VecModel::from(build_overlay_contracts(&state))));
            w.set_pings(ModelRc::new(VecModel::from(build_overlay_pings(
                &state,
                Utc::now(),
            ))));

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
        });
    }

    let _ = win.run();
    drop(timer);
    // Avoid unused warning for cfg
    cfg.overlay.enabled = true;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sync_protocol::{
        LiveMemberState, PerformanceTelemetryPayload, QuickPingItem, ShipTelemetryPayload,
        TelemetryPayload, VitalsTelemetryPayload,
    };

    #[test]
    fn build_overlay_members_renders_spaceship_vehicle_foot_downed_and_offline() {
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

        let cards = build_overlay_members(&state);
        assert_eq!(cards.len(), 5);

        // Downed alert sorts first
        assert_eq!(cards[0].name.as_str(), "Delta");
        assert_eq!(cards[0].status_label.as_str(), "DOWNED");
        assert!(cards[0].is_alert);
        assert_eq!(cards[0].alert_badge.as_str(), "SOS / DOWNED");

        // Self (syncing) sorts before other syncing members
        assert_eq!(cards[1].name.as_str(), "Alpha");
        assert_eq!(cards[1].role_text.as_str(), "Zeus · Pilot");
        assert_eq!(cards[1].status_label.as_str(), "Im Schiff");
        assert_eq!(cards[1].vehicle_line.as_str(), "Schiff: RSI Zeus ES · SCM");
        assert_eq!(cards[1].hull_text.as_str(), "95%");
        assert_eq!(cards[1].shields_text.as_str(), "60%");
        assert_eq!(cards[1].fuel_text.as_str(), "H2 74% · QT 52%");
        assert_eq!(cards[1].metrics_line.as_str(), "64 FPS · Srv 28 FPS · 22 ms");

        // Ground vehicle
        assert_eq!(cards[2].name.as_str(), "Bravo");
        assert_eq!(cards[2].status_label.as_str(), "Im Fahrzeug");
        assert_eq!(cards[2].vehicle_line.as_str(), "Fahrzeug: Ursa Medivac");

        // On foot with location & vitals
        assert_eq!(cards[3].name.as_str(), "Charlie");
        assert_eq!(cards[3].status_label.as_str(), "Zu Fuß");
        assert_eq!(cards[3].location_line.as_str(), "Stanton · Orison · Armistice");
        assert_eq!(cards[3].hp_text.as_str(), "92%");
        assert_eq!(cards[3].o2_text.as_str(), "O2 88%");

        // Offline sorts last
        assert_eq!(cards[4].name.as_str(), "Echo");
        assert!(!cards[4].is_online);
        assert_eq!(cards[4].status_label.as_str(), "Offline");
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
}
