use crate::alerts::{
    check_dismiss_signal, dispatch_to_endpoint, save_active_alert, ActiveAlertRecord,
    AlertEndpoint, DispatchResult, DispatchedTarget, DownedContext, EndpointKind, ThreatTag,
};
use crate::config::{
    current_unix_ms, is_shutdown_all_requested_since, resolve_config_path, Config,
};
use crate::i18n::Language;
use crate::secret_store;
use crate::settings_ui::{AlertEndpointChoice, DownedAlertTexts, DownedAlertWindow};
use slint::{
    ComponentHandle, ModelRc, PhysicalPosition, SharedString, Timer, TimerMode as SlintTimerMode,
    VecModel, WindowPosition,
};
use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

struct PopupState {
    ctx: DownedContext,
    lang: Language,
    endpoints: Vec<(AlertEndpoint, bool)>,
    tag_safe: bool,
    tag_npc: bool,
    tag_pvp: bool,
    tag_no_o2: bool,
    note: String,
    sending: bool,
    sent_done_at: Option<Instant>,
    status_text: String,
    status_is_error: bool,
    started_at: Instant,
    auto_close_secs: u64,
    dispatch_results: Arc<Mutex<Option<Vec<DispatchResult>>>>,
}

impl PopupState {
    fn selected_tags(&self) -> Vec<ThreatTag> {
        let mut tags = Vec::new();
        if self.tag_safe {
            tags.push(ThreatTag::Safe);
        }
        if self.tag_npc {
            tags.push(ThreatTag::NpcHostiles);
        }
        if self.tag_pvp {
            tags.push(ThreatTag::PvpHostiles);
        }
        if self.tag_no_o2 {
            tags.push(ThreatTag::NoOxygen);
        }
        tags
    }

    fn has_selected_endpoint(&self) -> bool {
        self.endpoints.iter().any(|(_, sel)| *sel)
    }
}

fn kind_label(kind: EndpointKind, lang: Language) -> &'static str {
    match (kind, lang) {
        (EndpointKind::DiscordWebhook, _) => "Discord Webhook",
        (EndpointKind::CustomHttp, Language::De) => "Custom HTTP API",
        (EndpointKind::CustomHttp, Language::Fr) => "API HTTP personnalisée",
        (EndpointKind::CustomHttp, Language::En) => "Custom HTTP API",
        (EndpointKind::WebPortal, Language::De) => "Web-Portal + Kopie",
        (EndpointKind::WebPortal, Language::Fr) => "Portail Web + Copie",
        (EndpointKind::WebPortal, Language::En) => "Web Portal + Copy",
    }
}

fn build_texts(lang: Language) -> DownedAlertTexts {
    match lang {
        Language::De => DownedAlertTexts {
            window_title: "Notruf senden? – CitizenLink".into(),
            header_title: "Du bist bewusstlos!".into(),
            header_subtitle: "Möchtest du einen automatischen Notruf an deine ausgewählten Endpunkte senden?".into(),
            test_badge: "TEST".into(),
            summary_pilot: "Pilot:".into(),
            summary_location: "Position:".into(),
            summary_server: "Server / Shard:".into(),
            summary_crimestat: "CrimeStat:".into(),
            summary_contract: "Mission:".into(),
            endpoints_title: "Notruf-Endpunkte".into(),
            endpoints_empty: "Keine aktiven Endpunkte konfiguriert. Öffne Einstellungen → Notrufe, um einen Discord-Webhook oder Med-Service anzulegen.".into(),
            threats_title: "Lage / Gefahr (optional)".into(),
            threat_safe: "Sicher".into(),
            threat_npc: "NPC-Feinde".into(),
            threat_pvp: "PvP-Gefahr".into(),
            threat_no_o2: "Kein O2".into(),
            note_label: "Kurzer Hinweis (optional):".into(),
            note_placeholder: "z. B. 2 Feinde am Wrack, Schiff steht nebenan...".into(),
            btn_send: "Notruf senden".into(),
            btn_sending: "Wird gesendet...".into(),
            btn_dismiss: "Ignorieren (Esc)".into(),
        },
        Language::Fr => DownedAlertTexts {
            window_title: "Envoyer un SOS ? – CitizenLink".into(),
            header_title: "Vous êtes inconscient !".into(),
            header_subtitle: "Voulez-vous envoyer un appel de détresse automatique vers les destinations choisies ?".into(),
            test_badge: "TEST".into(),
            summary_pilot: "Pilote :".into(),
            summary_location: "Position :".into(),
            summary_server: "Serveur / Shard :".into(),
            summary_crimestat: "CrimeStat :".into(),
            summary_contract: "Mission :".into(),
            endpoints_title: "Destinations d'alerte".into(),
            endpoints_empty: "Aucune destination active configurée. Ouvrez Paramètres → Alertes pour ajouter un webhook Discord ou un service médical.".into(),
            threats_title: "Situation / Menace (optionnel)".into(),
            threat_safe: "Sûr".into(),
            threat_npc: "Ennemis PNJ".into(),
            threat_pvp: "Menace PvP".into(),
            threat_no_o2: "Pas d'O2".into(),
            note_label: "Note courte (optionnel) :".into(),
            note_placeholder: "ex. 2 ennemis près de l'épave...".into(),
            btn_send: "Envoyer l'alerte".into(),
            btn_sending: "Envoi en cours...".into(),
            btn_dismiss: "Ignorer (Échap)".into(),
        },
        Language::En => DownedAlertTexts {
            window_title: "Send Distress Call? – CitizenLink".into(),
            header_title: "You are incapacitated!".into(),
            header_subtitle: "Would you like to send an automatic distress call to your configured endpoints?".into(),
            test_badge: "TEST".into(),
            summary_pilot: "Pilot:".into(),
            summary_location: "Location:".into(),
            summary_server: "Server / Shard:".into(),
            summary_crimestat: "CrimeStat:".into(),
            summary_contract: "Contract:".into(),
            endpoints_title: "Distress Endpoints".into(),
            endpoints_empty: "No active endpoints configured. Open Settings → Alerts to add a Discord webhook or medical service.".into(),
            threats_title: "Situation / Threat (optional)".into(),
            threat_safe: "Safe".into(),
            threat_npc: "NPC Hostiles".into(),
            threat_pvp: "PvP Threat".into(),
            threat_no_o2: "No O2".into(),
            note_label: "Short note (optional):".into(),
            note_placeholder: "e.g. 2 hostiles near wreck, ship parked nearby...".into(),
            btn_send: "Send Distress Call".into(),
            btn_sending: "Sending...".into(),
            btn_dismiss: "Dismiss (Esc)".into(),
        },
    }
}

fn sync_popup_ui(win: &DownedAlertWindow, st: &PopupState) {
    win.set_is_test(st.ctx.is_test);
    win.set_pilot_text(st.ctx.player_name.clone().unwrap_or_default().into());
    win.set_location_text(st.ctx.location_display.clone().unwrap_or_default().into());

    let server_str = match (&st.ctx.env, &st.ctx.region, &st.ctx.shard) {
        (Some(e), Some(r), Some(s)) => format!("{e} • {r} ({s})"),
        (Some(e), Some(r), None) => format!("{e} • {r}"),
        (None, Some(r), Some(s)) => format!("{r} ({s})"),
        (_, Some(r), None) => r.clone(),
        (_, None, Some(s)) => s.clone(),
        (Some(e), None, None) => e.clone(),
        _ => String::new(),
    };
    win.set_server_text(server_str.into());

    let cs_str = st
        .ctx
        .crime_stat
        .map(|cs| {
            if cs == 0 {
                "CS 0".to_string()
            } else {
                format!("⚠️ CS {cs}")
            }
        })
        .unwrap_or_default();
    win.set_crimestat_text(cs_str.into());

    let contract_str = st
        .ctx
        .contract
        .as_ref()
        .map(|c| {
            match crate::telemetry::evaluate_contract_progress(
                c.current_objective.as_deref(),
                c.objectives_completed,
                c.objectives_total,
            ) {
                crate::telemetry::ContractProgressDisplay::Exact { done, total } => {
                    format!("{} ({done}/{total})", c.title)
                }
                crate::telemetry::ContractProgressDisplay::Completed => {
                    format!("{} (✓)", c.title)
                }
                crate::telemetry::ContractProgressDisplay::Sequential { .. }
                | crate::telemetry::ContractProgressDisplay::None => c.title.clone(),
            }
        })
        .unwrap_or_default();
    win.set_contract_text(contract_str.into());

    let choices: Vec<AlertEndpointChoice> = st
        .endpoints
        .iter()
        .map(|(ep, selected)| AlertEndpointChoice {
            id: ep.id.clone().into(),
            name: ep.name.clone().into(),
            kind_label: kind_label(ep.kind, st.lang).into(),
            selected: *selected,
        })
        .collect();
    win.set_endpoints(ModelRc::new(VecModel::from(choices)));

    win.set_tag_safe(st.tag_safe);
    win.set_tag_npc(st.tag_npc);
    win.set_tag_pvp(st.tag_pvp);
    win.set_tag_no_o2(st.tag_no_o2);

    win.set_sending(st.sending);
    win.set_can_send(st.has_selected_endpoint() && st.sent_done_at.is_none());
    win.set_status_text(SharedString::from(st.status_text.as_str()));
    win.set_status_is_error(st.status_is_error);

    let countdown = if st.auto_close_secs > 0 && !st.sending && st.sent_done_at.is_none() {
        let elapsed = st.started_at.elapsed().as_secs();
        let rem = st.auto_close_secs.saturating_sub(elapsed);
        format!("{rem}s")
    } else {
        String::new()
    };
    win.set_countdown_text(countdown.into());
}

pub fn run_downed_alert_window(ctx: DownedContext) {
    let Some(_instance_guard) = crate::single_instance::SingleInstanceGuard::try_acquire(
        crate::single_instance::SingleInstanceSlot::DownedAlertWindow,
    ) else {
        crate::overlay_win32::allow_any_foreground_window();
        crate::config::request_downed_focus();
        return;
    };

    let process_started_ms = current_unix_ms();
    let config = Config::load(&resolve_config_path());
    let lang = Language::from_config_str(&config.language);

    let Ok(win) = DownedAlertWindow::new() else {
        return;
    };
    win.set_tr(build_texts(lang));

    // Monitor des aktiven Fensters (z. B. Star Citizen) VOR win.show() ermitteln
    #[cfg(windows)]
    let target_work_area = active_monitor_work_area();

    let endpoints: Vec<(AlertEndpoint, bool)> = config
        .downed_alerts
        .endpoints
        .iter()
        .filter(|ep| ep.enabled)
        .map(|ep| (ep.clone(), ep.selected_by_default))
        .collect();

    let low_o2 = ctx.environment.as_ref().is_some_and(|e| e.low_oxygen || !e.breathable_atmosphere);

    let state = Rc::new(RefCell::new(PopupState {
        ctx,
        lang,
        endpoints,
        tag_safe: false,
        tag_npc: false,
        tag_pvp: false,
        tag_no_o2: low_o2,
        note: String::new(),
        sending: false,
        sent_done_at: None,
        status_text: String::new(),
        status_is_error: false,
        started_at: Instant::now(),
        auto_close_secs: config.downed_alerts.auto_close_seconds,
        dispatch_results: Arc::new(Mutex::new(None)),
    }));

    sync_popup_ui(&win, &state.borrow());

    {
        let st_rc = Rc::clone(&state);
        let weak = win.as_weak();
        win.on_toggle_endpoint(move |idx| {
            let mut st = st_rc.borrow_mut();
            let i = idx as usize;
            if let Some((_, sel)) = st.endpoints.get_mut(i) {
                *sel = !*sel;
            }
            if let Some(w) = weak.upgrade() {
                sync_popup_ui(&w, &st);
            }
        });
    }

    {
        let st_rc = Rc::clone(&state);
        let weak = win.as_weak();
        win.on_toggle_threat(move |idx| {
            let mut st = st_rc.borrow_mut();
            match idx {
                0 => st.tag_safe = !st.tag_safe,
                1 => st.tag_npc = !st.tag_npc,
                2 => st.tag_pvp = !st.tag_pvp,
                3 => st.tag_no_o2 = !st.tag_no_o2,
                _ => {}
            }
            if let Some(w) = weak.upgrade() {
                sync_popup_ui(&w, &st);
            }
        });
    }

    {
        let st_rc = Rc::clone(&state);
        win.on_note_edited(move |val| {
            st_rc.borrow_mut().note = val.to_string();
        });
    }

    {
        let weak = win.as_weak();
        win.on_dismiss_clicked(move || {
            if let Some(w) = weak.upgrade() {
                let _ = w.hide();
            }
        });
    }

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
            }
        });
    }

    {
        let st_rc = Rc::clone(&state);
        let weak = win.as_weak();
        win.on_send_clicked(move || {
            let mut st = st_rc.borrow_mut();
            if st.sending || !st.has_selected_endpoint() {
                return;
            }
            st.sending = true;
            st.status_text.clear();
            st.status_is_error = false;
            if let Some(w) = weak.upgrade() {
                sync_popup_ui(&w, &st);
            }

            let selected_eps: Vec<AlertEndpoint> = st
                .endpoints
                .iter()
                .filter(|(_, sel)| *sel)
                .map(|(ep, _)| ep.clone())
                .collect();
            let ctx = st.ctx.clone();
            let tags = st.selected_tags();
            let note = st.note.clone();
            let lang = st.lang;
            let result_slot = Arc::clone(&st.dispatch_results);

            thread::spawn(move || {
                let secrets = secret_store::load_alert_secrets();
                let mut results = Vec::new();
                for ep in &selected_eps {
                    let secret = secrets.get(&ep.id);
                    results.push(dispatch_to_endpoint(ep, secret, &ctx, &tags, &note, lang));
                }
                if let Ok(mut guard) = result_slot.lock() {
                    *guard = Some(results);
                }
            });
        });
    }

    let timer = Timer::default();
    {
        let st_rc = Rc::clone(&state);
        let weak = win.as_weak();
        timer.start(SlintTimerMode::Repeated, Duration::from_millis(250), move || {
            let Some(w) = weak.upgrade() else {
                return;
            };
            if is_shutdown_all_requested_since(process_started_ms) {
                let _ = w.hide();
                return;
            }
            if crate::config::take_downed_focus_request() {
                if let Some(hwnd) = crate::overlay_win32::find_current_process_hwnd() {
                    crate::overlay_win32::bring_hwnd_to_front(hwnd);
                }
            }
            let mut st = st_rc.borrow_mut();

            // 1. Prüfen ob Spieler gestorben oder wiederbelebt wurde (nur bei echtem Notruf)
            if !st.ctx.is_test && check_dismiss_signal().is_some() {
                let _ = w.hide();
                return;
            }

            // 2. Prüfen ob Hintergrund-Versand abgeschlossen ist
            let finished = st
                .dispatch_results
                .lock()
                .ok()
                .and_then(|mut g| g.take());
            if let Some(results) = finished {
                st.sending = false;
                let ok_count = results.iter().filter(|r| r.ok).count();
                let total = results.len();

                let targets: Vec<DispatchedTarget> = results
                    .iter()
                    .filter_map(|r| r.dispatched_target.clone())
                    .collect();
                if !st.ctx.is_test && !targets.is_empty() {
                    save_active_alert(&ActiveAlertRecord {
                        alert_id: st.ctx.alert_id.clone(),
                        player_name: st.ctx.player_name.clone(),
                        location_display: st.ctx.location_display.clone(),
                        targets,
                    });
                }

                if ok_count == total && total > 0 {
                    st.status_is_error = false;
                    st.status_text = match st.lang {
                        Language::De => format!("Notruf erfolgreich an {ok_count}/{total} Endpunkt(e) gesendet!"),
                        Language::Fr => format!("Alerte envoyée avec succès vers {ok_count}/{total} destination(s) !"),
                        Language::En => format!("Distress call sent to {ok_count}/{total} endpoint(s)!"),
                    };
                    st.sent_done_at = Some(Instant::now());
                } else {
                    st.status_is_error = true;
                    let details: Vec<String> = results
                        .iter()
                        .map(|r| format!("{}: {}", r.endpoint_name, r.message))
                        .collect();
                    st.status_text = details.join(" | ");
                }
                sync_popup_ui(&w, &st);
                return;
            }

            // 3. Nach erfolgreichem Versand nach 2s automatisch schließen
            if let Some(done_at) = st.sent_done_at {
                if done_at.elapsed() >= Duration::from_secs(2) {
                    let _ = w.hide();
                    return;
                }
            }

            // 4. Auto-Close Countdown
            if st.auto_close_secs > 0
                && !st.sending
                && st.sent_done_at.is_none()
                && st.started_at.elapsed().as_secs() >= st.auto_close_secs
            {
                let _ = w.hide();
                return;
            }

            sync_popup_ui(&w, &st);
        });
    }

    if win.show().is_ok() {
        #[cfg(windows)]
        if let Some(work_area) = target_work_area {
            center_window_in_rect(&win, work_area);
        }
    }

    let _ = win.run();
    drop(timer);
}

#[cfg(windows)]
fn active_monitor_work_area() -> Option<(i32, i32, i32, i32)> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
        MONITOR_DEFAULTTOPRIMARY,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;

    unsafe {
        let fg = GetForegroundWindow();
        let flags = if fg.is_null() {
            MONITOR_DEFAULTTOPRIMARY
        } else {
            MONITOR_DEFAULTTONEAREST
        };
        let hmon = MonitorFromWindow(fg, flags);
        if hmon.is_null() {
            return None;
        }
        let mut info = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            rcMonitor: RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            rcWork: RECT {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            dwFlags: 0,
        };
        if GetMonitorInfoW(hmon, &mut info) != 0 {
            let r = info.rcWork;
            Some((r.left, r.top, r.right, r.bottom))
        } else {
            None
        }
    }
}

#[cfg(windows)]
fn center_window_in_rect(win: &DownedAlertWindow, work_area: (i32, i32, i32, i32)) {
    let (left, top, right, bottom) = work_area;
    let scale = win.window().scale_factor().max(1.0);
    let size = win.window().size();
    let w = if size.width > 0 {
        size.width as i32
    } else {
        (500.0 * scale).round() as i32
    };
    let h = if size.height > 0 {
        size.height as i32
    } else {
        (500.0 * scale).round() as i32
    };

    let area_w = (right - left).max(1);
    let area_h = (bottom - top).max(1);
    let x = left + ((area_w - w) / 2).max(0);
    let y = top + ((area_h - h) / 2).max(0);

    win.window()
        .set_position(WindowPosition::Physical(PhysicalPosition::new(x, y)));
}
