use crate::config::{
    current_unix_ms, is_shutdown_all_requested_since, resolve_config_path,
    take_overlay_close_request, Config,
};
use crate::ipc::IpcClient;
use crate::overlay_win32::{self, HotkeyAction};
use crate::settings_ui::{
    OverlayContractItem, OverlayCrewRow, OverlayGroupOption, OverlayPingItem, OverlayShipCard,
    OverlaySosItem, OverlayWindow,
};
use crate::sync_protocol::{IpcCommand, SyncUiState};
use slint::{
    ComponentHandle, ModelRc, PhysicalPosition, Timer, TimerMode as SlintTimerMode, VecModel,
    WindowPosition,
};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

fn build_overlay_ships(state: &SyncUiState) -> Vec<OverlayShipCard> {
    let member_map: HashMap<_, _> = state
        .live_members
        .iter()
        .map(|m| (m.user_ulid.as_str(), m))
        .collect();
    let mut assigned = HashSet::new();
    let mut cards = Vec::new();

    for ship in &state.board.ships {
        let mut lead_tel = None;
        let mut crew_rows = Vec::new();

        for a in &ship.assignments {
            assigned.insert(a.user_ulid.as_str());
            let live = member_map.get(a.user_ulid.as_str()).copied();
            if lead_tel.is_none() && a.crew_role == "pilot" {
                lead_tel = live.and_then(|m| m.telemetry.as_ref());
            }
            let is_downed = live
                .and_then(|m| m.telemetry.as_ref())
                .and_then(|t| t.vitals.as_ref())
                .is_some_and(|v| v.state == "incapacitated");
            let state_text = if is_downed {
                "DOWNED".to_string()
            } else if let Some(loc) = live
                .and_then(|m| m.telemetry.as_ref())
                .and_then(|t| t.locomotion.as_deref())
            {
                match loc {
                    "seated" => "Sitzt".to_string(),
                    "eva" => "EVA".to_string(),
                    "on_foot" => "Zu Fuß".to_string(),
                    _ => "Online".to_string(),
                }
            } else {
                live.map(|m| m.status.label_de().to_string())
                    .unwrap_or_else(|| "Offline".to_string())
            };

            crew_rows.push(OverlayCrewRow {
                user_ulid: a.user_ulid.clone().into(),
                name: a.user_name.clone().into(),
                role: a.crew_role_label.clone().into(),
                state_text: state_text.into(),
                is_downed,
                is_online: live.is_some_and(|m| m.status != crate::sync_protocol::EffectiveStatus::Offline),
            });
        }

        if lead_tel.is_none() {
            for a in &ship.assignments {
                if let Some(tel) = member_map
                    .get(a.user_ulid.as_str())
                    .and_then(|m| m.telemetry.as_ref())
                {
                    if tel.ship.is_some() {
                        lead_tel = Some(tel);
                        break;
                    }
                }
            }
        }

        let ship_tel = lead_tel.and_then(|t| t.ship.as_ref());
        let is_combat = ship_tel.is_some_and(|s| s.under_fire || s.missile_warning);
        let status_badge = if let Some(s) = ship_tel {
            if s.missile_warning {
                "RAKETE!".to_string()
            } else if s.under_fire {
                "BESCHUSS".to_string()
            } else if s.qt_state.as_deref() == Some("traveling") {
                format!("QT → {}", s.qt_destination.as_deref().unwrap_or("..."))
            } else if s.qt_spooled {
                "QT Bereit".to_string()
            } else {
                String::new()
            }
        } else {
            String::new()
        };

        cards.push(OverlayShipCard {
            ulid: ship.ulid.clone().into(),
            name: ship.name.clone().into(),
            callsign: ship.callsign.clone().unwrap_or_default().into(),
            hull_ratio: ship_tel.and_then(|s| s.hull).unwrap_or(1.0).clamp(0.0, 1.0),
            has_hull: ship_tel.and_then(|s| s.hull).is_some(),
            shields_ratio: ship_tel
                .and_then(|s| s.shields)
                .unwrap_or(1.0)
                .clamp(0.0, 1.0),
            has_shields: ship_tel.and_then(|s| s.shields).is_some(),
            status_badge: status_badge.into(),
            is_combat,
            location_text: lead_tel
                .and_then(|t| t.location_leaf.clone())
                .unwrap_or_default()
                .into(),
            crew: ModelRc::new(VecModel::from(crew_rows)),
            can_join: true,
        });
    }

    // Add unassigned live syncing members as solo cards
    for m in &state.live_members {
        if assigned.contains(m.user_ulid.as_str()) {
            continue;
        }
        let Some(ref tel) = m.telemetry else {
            continue;
        };
        let ship_tel = tel.ship.as_ref();
        let is_downed = tel
            .vitals
            .as_ref()
            .is_some_and(|v| v.state == "incapacitated");
        let is_combat = ship_tel.is_some_and(|s| s.under_fire || s.missile_warning);
        let ship_title = ship_tel
            .and_then(|s| s.name.clone())
            .unwrap_or_else(|| m.name.clone());
        let badge = if is_downed {
            "DOWNED".to_string()
        } else if ship_tel.is_some_and(|s| s.missile_warning) {
            "RAKETE!".to_string()
        } else if ship_tel.is_some_and(|s| s.under_fire) {
            "BESCHUSS".to_string()
        } else if ship_tel.and_then(|s| s.qt_state.as_deref()) == Some("traveling") {
            "QT".to_string()
        } else {
            tel.location_leaf.clone().unwrap_or_default()
        };

        cards.push(OverlayShipCard {
            ulid: String::new().into(),
            name: ship_title.into(),
            callsign: String::new().into(),
            hull_ratio: ship_tel.and_then(|s| s.hull).unwrap_or(1.0).clamp(0.0, 1.0),
            has_hull: ship_tel.and_then(|s| s.hull).is_some(),
            shields_ratio: ship_tel
                .and_then(|s| s.shields)
                .unwrap_or(1.0)
                .clamp(0.0, 1.0),
            has_shields: ship_tel.and_then(|s| s.shields).is_some(),
            status_badge: badge.into(),
            is_combat: is_combat || is_downed,
            location_text: tel.location_leaf.clone().unwrap_or_default().into(),
            crew: ModelRc::new(VecModel::from(vec![OverlayCrewRow {
                user_ulid: m.user_ulid.clone().into(),
                name: m.name.clone().into(),
                role: String::new().into(),
                state_text: if is_downed {
                    "DOWNED".into()
                } else {
                    m.status.label_de().into()
                },
                is_downed,
                is_online: true,
            }])),
            can_join: false,
        });
    }

    cards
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

    let hotkey_queue = Arc::new(Mutex::new(VecDeque::<HotkeyAction>::new()));
    let hotkey_stop = Arc::new(AtomicBool::new(false));
    #[cfg(windows)]
    overlay_win32::spawn_hotkey_listener(
        cfg.overlay.hotkey_toggle_visible.clone(),
        cfg.overlay.hotkey_toggle_interactive.clone(),
        Arc::clone(&hotkey_queue),
        Arc::clone(&hotkey_stop),
    );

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

    let _ = win.show();

    #[cfg(windows)]
    if let Some(hwnd) = overlay_win32::find_hwnd_by_title("CitizenLink Overlay") {
        overlay_win32::apply_overlay_styles(hwnd, true, *opacity.borrow());
    }

    let mut last_rev = u64::MAX;
    let mut last_sos_count = 0usize;
    let timer = Timer::default();
    {
        let weak = win.as_weak();
        let vis = Rc::clone(&visible);
        let inter = Rc::clone(&interactive);
        let op = Rc::clone(&opacity);
        let hq = Arc::clone(&hotkey_queue);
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

            // Process global hotkeys
            let actions: Vec<HotkeyAction> = hq
                .lock()
                .ok()
                .map(|mut q| q.drain(..).collect())
                .unwrap_or_default();
            for act in actions {
                match act {
                    HotkeyAction::ToggleVisible => {
                        let next = !*vis.borrow();
                        *vis.borrow_mut() = next;
                        if next {
                            let _ = w.show();
                            #[cfg(windows)]
                            if let Some(hwnd) =
                                overlay_win32::find_hwnd_by_title("CitizenLink Overlay")
                            {
                                overlay_win32::apply_overlay_styles(
                                    hwnd,
                                    !*inter.borrow(),
                                    *op.borrow(),
                                );
                            }
                        } else {
                            let _ = w.hide();
                        }
                    }
                    HotkeyAction::ToggleInteractive => {
                        let next = !*inter.borrow();
                        *inter.borrow_mut() = next;
                        w.set_interactive_mode(next);
                        #[cfg(windows)]
                        if let Some(hwnd) =
                            overlay_win32::find_hwnd_by_title("CitizenLink Overlay")
                        {
                            overlay_win32::apply_overlay_styles(hwnd, !next, *op.borrow());
                        }
                    }
                }
            }

            let state = ipc_c.latest();
            if state.revision == last_rev {
                return;
            }
            last_rev = state.revision;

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

            w.set_ships(ModelRc::new(VecModel::from(build_overlay_ships(&state))));
            w.set_contracts(ModelRc::new(VecModel::from(build_overlay_contracts(&state))));

            let pings: Vec<OverlayPingItem> = state
                .recent_pings
                .iter()
                .take(2)
                .map(|p| OverlayPingItem {
                    sender: p.user_name.clone().into(),
                    text: p
                        .message
                        .clone()
                        .unwrap_or_else(|| p.kind.clone())
                        .into(),
                })
                .collect();
            w.set_pings(ModelRc::new(VecModel::from(pings)));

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
    hotkey_stop.store(true, Ordering::SeqCst);
    drop(timer);
    // Avoid unused warning for cfg
    cfg.overlay.enabled = true;
}
