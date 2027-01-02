#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod alert_sound;
mod alerts;
mod autostart;
mod blueprints;
mod config;
mod discord;
mod downed_ui;
mod economy;
mod economy_chart;
mod fleetyards;
mod hotkeys;
mod i18n;
mod ipc;
mod layout;
mod log_watcher;
mod lookup;
mod main_ui;
mod overlay_ui;
mod overlay_win32;
mod parser;
mod secret_store;
mod settings_ui;
mod ship_visual;
mod single_instance;
mod state;
mod sync_client;
mod sync_protocol;
mod telemetry;
mod telemetry_setup;
mod updater;
mod wizard;

use crate::alerts::{DownedContext, DownedTrigger, DownedTriggerEvent};
use crate::blueprints::{parse_blueprint_line, BlueprintEvent, BlueprintHistoryStore};
use crate::config::{resolve_config_path, Config};
use crate::discord::DiscordClient;
use crate::i18n::Language;
use crate::log_watcher::{find_star_citizen_process, LogWatcher, StarCitizenProcess};
use crate::parser::apply_log_line;
use crate::state::PresenceState;
use crate::telemetry::{TelemetryClient, TelemetryConnectionState};
use crate::updater::UpdateResult;
use image::imageops::FilterType;
use std::env;
use std::path::PathBuf;
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};
use tray_icon::menu::{Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::WindowId;

const ICON_BYTES: &[u8] = include_bytes!("../images/app_icon.png");
const AUTO_UPDATE_INTERVAL: Duration = Duration::from_secs(6 * 60 * 60);

fn load_tray_icon() -> Icon {
    let img = image::load_from_memory(ICON_BYTES)
        .expect("Eingebettetes Tray-Icon konnte nicht geladen werden")
        .resize_exact(32, 32, FilterType::Lanczos3)
        .into_rgba8();
    let (w, h) = img.dimensions();
    Icon::from_rgba(img.into_raw(), w, h).expect("Tray-Icon RGBA ungültig")
}

struct WorkerState {
    active: Arc<AtomicBool>,
    reload: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

fn spawn_worker(proxy: winit::event_loop::EventLoopProxy<AppEvent>) -> WorkerState {
    let active = Arc::new(AtomicBool::new(true));
    let reload = Arc::new(AtomicBool::new(false));
    let shutdown = Arc::new(AtomicBool::new(false));

    let w_active = Arc::clone(&active);
    let w_reload = Arc::clone(&reload);
    let w_shutdown = Arc::clone(&shutdown);

    let handle = thread::spawn(move || {
        let mut config = Config::load(&resolve_config_path());
        let mut watcher = LogWatcher::new();
        let mut state = PresenceState::default();
        let mut discord = DiscordClient::new(config.discord_app_id.clone());
        let telemetry = TelemetryClient::start_with_recording(
            config.use_telemetry,
            config.telemetry_host.clone(),
            config.telemetry_port,
            secret_store::load_passphrase(),
            true,
        );
        let mut economy_store = economy::EconomyStore::load_default();
        let mut economy_mtime = std::fs::metadata(economy_store.path())
            .and_then(|m| m.modified())
            .ok();
        let mut last_tel_state: Option<TelemetryConnectionState> = None;
        let mut downed_trigger = DownedTrigger::default();
        let mut clipboard_watcher = lookup::ClipboardWatcher::default();
        let mut seen_ship_owners = std::collections::HashSet::<String>::new();
        let sync_handle = sync_client::start_sync_service();
        let mut last_game_running_for_overlay = false;

        let mut last_process_check = Instant::now() - Duration::from_secs(10);
        let mut active_process: Option<StarCitizenProcess> = None;
        let mut was_remote_connected = false;
        let mut was_discord_active = config.rich_presence_enabled;

        // Hintergrund-Updatecheck (5s nach Start, dann alle 6h)
        let mut last_update_check = Instant::now() - AUTO_UPDATE_INTERVAL + Duration::from_secs(5);

        while !w_shutdown.load(Ordering::SeqCst) {
            let cur_tel_state = telemetry.connection_state();
            if last_tel_state != Some(cur_tel_state) {
                last_tel_state = Some(cur_tel_state);
                let _ = proxy.send_event(AppEvent::TelemetryStateChanged(cur_tel_state));
            }

            if config::take_app_restart_request() {
                let _ = proxy.send_event(AppEvent::RestartApp);
                break;
            }

            if last_update_check.elapsed() >= AUTO_UPDATE_INTERVAL {
                last_update_check = Instant::now();
                if let Ok(UpdateResult::Updated { .. }) = updater::check_and_update() {
                    let _ = proxy.send_event(AppEvent::RestartApp);
                    break;
                }
            }

            if w_reload.swap(false, Ordering::SeqCst) || config::take_config_reload_request() {
                config = Config::load(&resolve_config_path());
                telemetry.reconfigure(
                    config.use_telemetry,
                    config.telemetry_host.clone(),
                    config.telemetry_port,
                    secret_store::load_passphrase(),
                );
                watcher = LogWatcher::new();
                state.reset();
                downed_trigger.reset();
                active_process = None;
                was_remote_connected = false;
                discord.close();
                discord = DiscordClient::new(config.discord_app_id.clone());
                was_discord_active = config.rich_presence_enabled
                    && w_active.load(Ordering::SeqCst)
                    && !config::is_presence_paused();
                sync_handle.notify_config_reloaded();
                let _ = proxy.send_event(AppEvent::ConfigReloaded);
            }

            if sync_handle.take_overlay_toggle_request() || config::take_overlay_toggle_request() {
                let _ = proxy.send_event(AppEvent::ToggleOverlay);
            }

            if let Some(tab) = config::take_tray_open_main_window_request() {
                let _ = proxy.send_event(AppEvent::FocusOrOpenMainTab(tab));
            }

            let discord_enabled = config.rich_presence_enabled;
            let discord_active =
                discord_enabled && w_active.load(Ordering::SeqCst) && !config::is_presence_paused();
            if !discord_enabled {
                discord.close();
                if was_discord_active {
                    was_discord_active = false;
                    let _ = proxy.send_event(AppEvent::PresenceActiveChanged(true));
                }
            } else if discord_active != was_discord_active {
                if !discord_active {
                    discord.clear();
                }
                was_discord_active = discord_active;
                let _ = proxy.send_event(AppEvent::PresenceActiveChanged(discord_active));
            }

            let is_remote = config.is_remote_telemetry();
            let remote_connected =
                is_remote && cur_tel_state == TelemetryConnectionState::Connected;

            if is_remote {
                if remote_connected != was_remote_connected {
                    was_remote_connected = remote_connected;
                    watcher.reset();
                    state.reset();
                    downed_trigger.reset();
                    if remote_connected {
                        state.session_start = Some(chrono::Utc::now().timestamp());
                    } else if config.require_running_process {
                        discord.clear();
                    }
                }
            } else if config.require_running_process
                && last_process_check.elapsed() >= Duration::from_secs(2)
            {
                let now_proc = find_star_citizen_process();
                let prev_pid = active_process.map(|p| p.pid);
                let now_pid = now_proc.map(|p| p.pid);
                if now_pid != prev_pid {
                    active_process = now_proc;
                    watcher.reset();
                    state.reset();
                    downed_trigger.reset();
                    if let Some(proc_info) = active_process {
                        state.session_start = proc_info.start_timestamp();
                    } else {
                        discord.clear();
                    }
                }
                last_process_check = Instant::now();
            }

            let game_running = if is_remote {
                !config.require_running_process || remote_connected
            } else {
                !config.require_running_process || active_process.is_some()
            };
            if game_running != last_game_running_for_overlay {
                last_game_running_for_overlay = game_running;
                if game_running && config.overlay.enabled && config.overlay.auto_show_in_game {
                    let _ = proxy.send_event(AppEvent::EnsureOverlayOpen);
                }
            }
            if game_running {
                let min_log_time = if !is_remote && config.require_running_process {
                    active_process.and_then(|p| p.start_time)
                } else {
                    None
                };
                let (lines, reset) = watcher.poll_for_process(&config, min_log_time);
                if reset {
                    state.reset();
                    if is_remote {
                        state.session_start = Some(chrono::Utc::now().timestamp());
                    } else if config.require_running_process {
                        state.session_start = active_process.and_then(|p| p.start_timestamp());
                    }
                }
                let snap = if config.use_telemetry {
                    telemetry.latest()
                } else {
                    None
                };
                let balance_samples = telemetry.drain_balance_events();
                if !balance_samples.is_empty() {
                    let cur_mtime = std::fs::metadata(economy_store.path())
                        .and_then(|m| m.modified())
                        .ok();
                    if cur_mtime != economy_mtime {
                        economy_store = economy::EconomyStore::load_default();
                        economy_mtime = cur_mtime;
                    }
                    let current_env = state
                        .env
                        .as_deref()
                        .filter(|s| !s.trim().is_empty())
                        .or_else(|| {
                            (!config.preferred_env.trim().is_empty())
                                .then_some(config.preferred_env.as_str())
                        })
                        .unwrap_or("LIVE");
                    let proc_opt = if is_remote {
                        None
                    } else {
                        active_process.or_else(find_star_citizen_process)
                    };
                    let mut changed = false;
                    for sample in balance_samples {
                        if economy_store.record_sample(sample, proc_opt, current_env) {
                            changed = true;
                        }
                    }
                    if changed {
                        economy_mtime = std::fs::metadata(economy_store.path())
                            .and_then(|m| m.modified())
                            .ok();
                    }
                }
                let lang = Language::from_config_str(&config.language);
                let mut new_live_blueprints: Vec<BlueprintEvent> = Vec::new();
                for line in &lines {
                    apply_log_line(&mut state, line);
                    if config.blueprints.enabled {
                        if let Some(parsed) = parse_blueprint_line(line) {
                            let ev = BlueprintEvent::from_parsed(parsed, &state, snap.as_ref());
                            let mut store = BlueprintHistoryStore::load_default();
                            if store.record(ev.clone()) && !reset {
                                new_live_blueprints.push(ev);
                            }
                        }
                    }
                }
                if !new_live_blueprints.is_empty() && config.blueprints.api_enabled {
                    let bp_cfg = config.blueprints.clone();
                    thread::spawn(move || {
                        let secrets = secret_store::load_blueprint_secrets();
                        for ev in new_live_blueprints {
                            let results = blueprints::dispatch_event_to_enabled_endpoints(
                                &ev,
                                &bp_cfg,
                                &secrets,
                                lang,
                            );
                            if results.iter().any(|r| r.ok) {
                                let mut store = BlueprintHistoryStore::load_default();
                                store.mark_api_dispatched(&ev.event_key);
                            }
                        }
                    });
                }
                if watcher.current_path().is_some()
                    || snap.is_some()
                    || remote_connected
                    || (!is_remote && config.require_running_process && active_process.is_some())
                {
                    if discord_active {
                        let rendered = state.render_with_telemetry(lang, &config, snap.as_ref());
                        discord.update(&rendered);
                    }
                    sync_handle.push_telemetry(&state, snap.as_ref(), game_running);

                    // Passive Game.log trigger: foreign ship owner matched against 0-ms KoS watchlist
                    if config.lookup.log_trigger_enabled {
                        if let crate::state::GameMode::PersistentUniverse {
                            ship_owner: Some(ref owner),
                            ..
                        } = state.mode
                        {
                            let key = owner.trim().to_ascii_lowercase();
                            if !key.is_empty() && seen_ship_owners.insert(key) {
                                sync_handle.check_passive_handle(
                                    owner.clone(),
                                    lookup::LookupTrigger::GameLogShipOwner,
                                );
                            }
                        }
                    }

                    // Opt-in Win32 clipboard auto-check (only when explicitly enabled & game running)
                    if config.lookup.clipboard_auto_check {
                        if let Some(handle) = clipboard_watcher.poll_plausible_handle() {
                            sync_handle.check_passive_handle(
                                handle,
                                lookup::LookupTrigger::Clipboard,
                            );
                        }
                    }

                    if let Some(ref s) = snap {
                        if let Some(ev) = downed_trigger.update(&state, s, &config.downed_alerts) {
                            sync_handle.push_downed(ev.clone());
                            match ev {
                                DownedTriggerEvent::BecameIncapacitated(ctx) => {
                                    alerts::clear_dismiss_signal();
                                    let _ = proxy.send_event(AppEvent::PlayerDowned(ctx));
                                }
                                DownedTriggerEvent::Resolved(resolution) => {
                                    alerts::write_dismiss_signal(resolution);
                                    if config.downed_alerts.resolve_on_dead {
                                        if let Some(record) = alerts::take_active_alert() {
                                            thread::spawn(move || {
                                                let secrets = secret_store::load_alert_secrets();
                                                alerts::resolve_active_alert(
                                                    &record,
                                                    &secrets,
                                                    resolution,
                                                    lang,
                                                );
                                            });
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            } else {
                sync_handle.push_telemetry(&state, None, false);
            }

            let sleep_ms = config.poll_interval_ms.max(250);
            thread::sleep(Duration::from_millis(sleep_ms));
        }

        sync_handle.shutdown();
        discord.close();
    });

    WorkerState {
        active,
        reload,
        shutdown,
        handle: Some(handle),
    }
}

struct TrayApp {
    instance_guard: Option<single_instance::SingleInstanceGuard>,
    _tray: Option<TrayIcon>,
    status_item: MenuItem,
    show_hide_item: MenuItem,
    overlay_item: MenuItem,
    settings_item: MenuItem,
    update_item: MenuItem,
    quit_item: MenuItem,
    worker: Option<WorkerState>,
    updating: Arc<AtomicBool>,
    main_window_open: Arc<AtomicBool>,
    overlay_open: Arc<AtomicBool>,
    settings_open: Arc<AtomicBool>,
    downed_alert_open: Arc<AtomicBool>,
    hotkeys: hotkeys::GlobalHotkeyManager,
    open_app_on_start: bool,
    proxy: winit::event_loop::EventLoopProxy<AppEvent>,
    lang: Language,
}

#[derive(Debug, Clone)]
enum AppEvent {
    Menu(MenuEvent),
    ToggleMainWindow,
    ToggleOverlay,
    EnsureOverlayOpen,
    GlobalHotkey(hotkeys::GlobalHotkeyAction),
    FocusOrOpenMainTab(i32),
    MainWindowClosed,
    PresenceActiveChanged(bool),
    SettingsSaved,
    ConfigReloaded,
    TelemetryStateChanged(TelemetryConnectionState),
    PlayerDowned(DownedContext),
    RestartApp,
}

impl TrayApp {
    fn new(
        initial_config: &Config,
        proxy: winit::event_loop::EventLoopProxy<AppEvent>,
        open_app_on_start: bool,
        instance_guard: single_instance::SingleInstanceGuard,
    ) -> Self {
        let lang = Language::from_config_str(&initial_config.language);
        let tr = lang.strings();

        let status_item = MenuItem::new(
            format!(
                "CitizenLink v{} • {}",
                updater::normalized_version(),
                tr.tray_active
            ),
            false,
            None,
        );
        let show_hide_item = MenuItem::new(tr.tray_show, true, None);
        let overlay_item = MenuItem::new("Overlay umschalten", true, None);
        let settings_item = MenuItem::new(tr.tray_settings, true, None);
        let update_item = MenuItem::new(tr.tray_check_updates, true, None);
        let quit_item = MenuItem::new(tr.tray_quit, true, None);

        let menu = Menu::new();
        let _ = menu.append_items(&[
            &status_item,
            &PredefinedMenuItem::separator(),
            &show_hide_item,
            &overlay_item,
            &settings_item,
            &update_item,
            &PredefinedMenuItem::separator(),
            &quit_item,
        ]);

        let tray = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_tooltip("CitizenLink")
            .with_icon(load_tray_icon())
            .build()
            .expect("Tray-Icon konnte nicht erstellt werden");

        let worker = spawn_worker(proxy.clone());
        let hk_proxy = proxy.clone();
        let hotkeys = hotkeys::GlobalHotkeyManager::start(initial_config, move |action| {
            let _ = hk_proxy.send_event(AppEvent::GlobalHotkey(action));
        });

        Self {
            instance_guard: Some(instance_guard),
            _tray: Some(tray),
            status_item,
            show_hide_item,
            overlay_item,
            settings_item,
            update_item,
            quit_item,
            worker: Some(worker),
            updating: Arc::new(AtomicBool::new(false)),
            main_window_open: Arc::new(AtomicBool::new(false)),
            overlay_open: Arc::new(AtomicBool::new(false)),
            settings_open: Arc::new(AtomicBool::new(false)),
            downed_alert_open: Arc::new(AtomicBool::new(false)),
            hotkeys,
            open_app_on_start,
            proxy,
            lang,
        }
    }

    fn sync_show_hide_label(&self) {
        let tr = self.lang.strings();
        let open = self.main_window_open.load(Ordering::SeqCst);
        self.show_hide_item
            .set_text(if open { tr.tray_hide } else { tr.tray_show });
    }

    fn refresh_tray_from_config(&mut self) {
        let cfg = Config::load(&resolve_config_path());
        self.lang = Language::from_config_str(&cfg.language);
        let tr = self.lang.strings();

        let is_active = if !cfg.rich_presence_enabled {
            true
        } else {
            self.worker
                .as_ref()
                .map(|w| w.active.load(Ordering::SeqCst))
                .unwrap_or(true)
                && !config::is_presence_paused()
        };
        self.status_item.set_text(format!(
            "CitizenLink v{} • {}",
            updater::normalized_version(),
            if is_active { tr.tray_active } else { tr.tray_paused }
        ));
        self.sync_show_hide_label();
        self.hotkeys.reload(&cfg);
        self.settings_item.set_text(tr.tray_settings);
        self.update_item.set_text(tr.tray_check_updates);
        self.quit_item.set_text(tr.tray_quit);
    }

    fn toggle_main_window(&self) {
        if self.main_window_open.load(Ordering::SeqCst) {
            config::request_main_window_close();
            return;
        }
        if self.main_window_open.swap(true, Ordering::SeqCst) {
            return;
        }
        config::clear_main_window_close_request();
        self.sync_show_hide_label();

        let main_window_open = Arc::clone(&self.main_window_open);
        let proxy = self.proxy.clone();
        thread::spawn(move || {
            if let Ok(exe) = env::current_exe() {
                if let Ok(mut child) = Command::new(exe).arg("--app").spawn() {
                    let _ = child.wait();
                }
            }
            main_window_open.store(false, Ordering::SeqCst);
            let _ = proxy.send_event(AppEvent::MainWindowClosed);
        });
    }

    fn open_or_focus_main_window(&self, tab: i32) {
        self.open_or_focus_main_window_internal(tab, true);
    }

    fn open_or_focus_main_window_internal(&self, tab: i32, toggle_if_foreground: bool) {
        overlay_win32::allow_any_foreground_window();
        let clamped_tab = tab.clamp(0, 4);
        if self.main_window_open.load(Ordering::SeqCst) {
            if toggle_if_foreground {
                config::request_main_window_tab(clamped_tab);
            } else {
                config::request_main_window_focus_tab(clamped_tab);
            }
            return;
        }
        if self.main_window_open.swap(true, Ordering::SeqCst) {
            return;
        }
        config::clear_main_window_close_request();
        let _ = config::take_main_window_tab_request();
        self.sync_show_hide_label();

        let arg = match clamped_tab {
            1 => "--blueprints",
            2 => "--ledger",
            3 => "--groups",
            4 => "--lookup",
            _ => "--app",
        };

        let main_window_open = Arc::clone(&self.main_window_open);
        let proxy = self.proxy.clone();
        thread::spawn(move || {
            if let Ok(exe) = env::current_exe() {
                if let Ok(mut child) = Command::new(exe).arg(arg).spawn() {
                    let _ = child.wait();
                }
            }
            main_window_open.store(false, Ordering::SeqCst);
            let _ = proxy.send_event(AppEvent::MainWindowClosed);
        });
    }

    fn toggle_overlay(&self) {
        if self.overlay_open.load(Ordering::SeqCst) {
            config::request_overlay_close();
            return;
        }
        self.ensure_overlay_open();
    }

    fn ensure_overlay_open(&self) {
        if self.overlay_open.swap(true, Ordering::SeqCst) {
            return;
        }
        config::take_overlay_close_request();
        let overlay_open = Arc::clone(&self.overlay_open);
        thread::spawn(move || {
            if let Ok(exe) = env::current_exe() {
                if let Ok(mut child) = Command::new(exe).arg("--overlay").spawn() {
                    let _ = child.wait();
                }
            }
            overlay_open.store(false, Ordering::SeqCst);
        });
    }

    fn spawn_settings_window(&self, arg: &'static str) {
        overlay_win32::allow_any_foreground_window();
        if self.settings_open.swap(true, Ordering::SeqCst) {
            config::request_settings_focus();
            return;
        }
        let settings_open = Arc::clone(&self.settings_open);
        let proxy = self.proxy.clone();
        thread::spawn(move || {
            if let Ok(exe) = env::current_exe() {
                if let Ok(mut child) = Command::new(exe).arg(arg).spawn() {
                    if let Ok(status) = child.wait() {
                        if status.success() {
                            let _ = proxy.send_event(AppEvent::SettingsSaved);
                        }
                    }
                }
            }
            settings_open.store(false, Ordering::SeqCst);
        });
    }
}

impl ApplicationHandler<AppEvent> for TrayApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        event_loop.set_control_flow(ControlFlow::Wait);
        if self.open_app_on_start {
            self.open_app_on_start = false;
            self.toggle_main_window();
        }
    }

    fn window_event(&mut self, _event_loop: &ActiveEventLoop, _id: WindowId, _event: WindowEvent) {}

    fn user_event(&mut self, event_loop: &ActiveEventLoop, app_event: AppEvent) {
        let event = match app_event {
            AppEvent::Menu(ev) => ev,
            AppEvent::ToggleMainWindow => {
                self.toggle_main_window();
                return;
            }
            AppEvent::ToggleOverlay => {
                self.toggle_overlay();
                return;
            }
            AppEvent::EnsureOverlayOpen => {
                self.ensure_overlay_open();
                return;
            }
            AppEvent::GlobalHotkey(action) => {
                match action {
                    hotkeys::GlobalHotkeyAction::OverlayToggleVisible => {
                        self.toggle_overlay();
                    }
                    hotkeys::GlobalHotkeyAction::OverlayToggleInteractive => {
                        if !self.overlay_open.load(Ordering::SeqCst) {
                            self.ensure_overlay_open();
                        }
                        config::request_overlay_toggle_interactive();
                    }
                    hotkeys::GlobalHotkeyAction::OverlayQuickLookup => {
                        overlay_win32::allow_any_foreground_window();
                        if !self.overlay_open.load(Ordering::SeqCst) {
                            self.ensure_overlay_open();
                        }
                        config::request_overlay_quick_lookup();
                    }
                    hotkeys::GlobalHotkeyAction::OpenMainTab(tab) => {
                        self.open_or_focus_main_window(tab);
                    }
                    hotkeys::GlobalHotkeyAction::OpenSettings => {
                        self.spawn_settings_window("--settings");
                    }
                    hotkeys::GlobalHotkeyAction::TogglePresencePause => {
                        if Config::load(&resolve_config_path()).rich_presence_enabled {
                            config::set_presence_paused(!config::is_presence_paused());
                            self.refresh_tray_from_config();
                        }
                    }
                }
                return;
            }
            AppEvent::FocusOrOpenMainTab(tab) => {
                self.open_or_focus_main_window_internal(tab, false);
                return;
            }
            AppEvent::MainWindowClosed => {
                self.sync_show_hide_label();
                return;
            }
            AppEvent::PresenceActiveChanged(is_active) => {
                let tr = self.lang.strings();
                self.status_item.set_text(format!(
                    "CitizenLink v{} • {}",
                    updater::normalized_version(),
                    if is_active { tr.tray_active } else { tr.tray_paused }
                ));
                return;
            }
            AppEvent::SettingsSaved => {
                self.refresh_tray_from_config();
                if let Some(worker) = &self.worker {
                    worker.reload.store(true, Ordering::SeqCst);
                }
                return;
            }
            AppEvent::ConfigReloaded => {
                self.refresh_tray_from_config();
                return;
            }
            AppEvent::TelemetryStateChanged(_state) => {
                return;
            }
            AppEvent::PlayerDowned(ctx) => {
                if self.downed_alert_open.swap(true, Ordering::SeqCst) {
                    return;
                }
                let open_flag = Arc::clone(&self.downed_alert_open);
                thread::spawn(move || {
                    if let Ok(ctx_path) = alerts::write_context_temp_file(&ctx) {
                        if let Ok(exe) = env::current_exe() {
                            if let Ok(mut child) = Command::new(exe)
                                .arg("--downed-alert")
                                .arg(&ctx_path)
                                .spawn()
                            {
                                let _ = child.wait();
                            }
                        }
                        let _ = std::fs::remove_file(&ctx_path);
                    }
                    open_flag.store(false, Ordering::SeqCst);
                });
                return;
            }
            AppEvent::RestartApp => {
                let reopen_app = self.main_window_open.load(Ordering::SeqCst);
                self.hotkeys.shutdown();
                config::request_main_window_close();
                config::write_shutdown_all_signal();
                if let Some(mut worker) = self.worker.take() {
                    worker.shutdown.store(true, Ordering::SeqCst);
                    if let Some(handle) = worker.handle.take() {
                        let _ = handle.join();
                    }
                }
                self._tray = None;
                drop(self.instance_guard.take());
                thread::sleep(Duration::from_millis(600));
                if reopen_app {
                    updater::restart_self_with_args(&["--open-app"]);
                } else {
                    updater::restart_self();
                }
            }
        };

        if event.id == self.show_hide_item.id() {
            self.toggle_main_window();
        } else if event.id == self.overlay_item.id() {
            self.toggle_overlay();
        } else if event.id == self.settings_item.id() {
            self.spawn_settings_window("--settings");
        } else if event.id == self.update_item.id() {
            if self.updating.swap(true, Ordering::SeqCst) {
                return;
            }
            let updating = Arc::clone(&self.updating);
            let proxy = self.proxy.clone();
            let lang = self.lang;
            thread::spawn(move || {
                let tr = lang.strings();
                match updater::check_and_update() {
                    Ok(UpdateResult::UpToDate(v)) => {
                        updater::show_message(
                            "CitizenLink",
                            &tr.update_up_to_date(&v),
                        );
                    }
                    Ok(UpdateResult::Updated { from, to }) => {
                        updater::show_message(
                            tr.msg_update_installed_title,
                            &tr.update_installed(&from, &to, lang),
                        );
                        let _ = proxy.send_event(AppEvent::RestartApp);
                    }
                    Err(err) => {
                        updater::show_message(tr.msg_update_failed_title, &err);
                    }
                }
                updating.store(false, Ordering::SeqCst);
            });
        } else if event.id == self.quit_item.id() {
            self.hotkeys.shutdown();
            config::request_main_window_close();
            config::write_shutdown_all_signal();
            if let Some(mut worker) = self.worker.take() {
                worker.shutdown.store(true, Ordering::SeqCst);
                if let Some(handle) = worker.handle.take() {
                    let _ = handle.join();
                }
            }
            self._tray = None;
            event_loop.exit();
        }
    }
}

fn run_dry_run() {
    let config = Config::load(&resolve_config_path());
    let mut watcher = LogWatcher::new();
    let mut state = PresenceState::default();
    let (lines, _) = watcher.poll(&config);

    if let Some(p) = watcher.current_path() {
        println!("Log-Datei: {}", p.display());
    } else {
        println!("Keine Game.log gefunden.");
        return;
    }

    let mut detected_blueprints = Vec::new();
    for line in &lines {
        apply_log_line(&mut state, line);
        if let Some(parsed) = parse_blueprint_line(line) {
            detected_blueprints.push(BlueprintEvent::from_parsed(parsed, &state, None));
        }
    }
    let lang = Language::from_config_str(&config.language);
    let rendered = state.render(lang);
    println!(
        "Dry-Run Ergebnis:\n  Details: {}\n  State:   {}\n  Large:   {} ({})\n  Small:   {:?}\n  Blueprints gefunden: {}",
        rendered.details,
        rendered.state,
        rendered.large_image,
        rendered.large_text,
        rendered.small_image,
        detected_blueprints.len()
    );
    for bp in &detected_blueprints {
        println!("    - [{}] {}", bp.timestamp_utc, bp.name);
    }
}

fn main() {
    config::migrate_legacy_appdata();

    let args: Vec<String> = env::args().collect();

    if args.iter().any(|a| a == "--dry-run") {
        run_dry_run();
        return;
    }
    if args.iter().any(|a| a == "--app" || a == "--dashboard") {
        main_ui::run_main_window(0);
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--settings-tab") {
        let tab = args
            .get(pos + 1)
            .and_then(|s| s.parse::<i32>().ok())
            .unwrap_or(3);
        let saved = settings_ui::run_settings_window_on_tab(tab);
        if saved {
            config::request_config_reload();
        }
        std::process::exit(if saved { 0 } else { 2 });
    }
    if args.iter().any(|a| a == "--settings") {
        let saved = settings_ui::run_settings_window();
        if saved {
            config::request_config_reload();
        }
        std::process::exit(if saved { 0 } else { 2 });
    }
    if args.iter().any(|a| a == "--blueprints") {
        main_ui::run_main_window(1);
        return;
    }
    if args.iter().any(|a| a == "--overlay") {
        overlay_ui::run_overlay_window();
        return;
    }
    if args.iter().any(|a| a == "--ledger" || a == "--bilanz") {
        main_ui::run_main_window(2);
        return;
    }
    if args.iter().any(|a| a == "--groups") {
        main_ui::run_main_window(3);
        return;
    }
    if args.iter().any(|a| a == "--lookup") {
        main_ui::run_main_window(4);
        return;
    }
    if args.iter().any(|a| a == "--onboarding") {
        let saved = settings_ui::run_onboarding_window();
        if saved {
            config::request_config_reload();
        }
        std::process::exit(if saved { 0 } else { 2 });
    }
    if let Some(pos) = args.iter().position(|a| a == "--downed-alert") {
        if let Some(ctx_arg) = args.get(pos + 1) {
            let path = PathBuf::from(ctx_arg);
            if let Ok(ctx) = alerts::read_context_file(&path) {
                downed_ui::run_downed_alert_window(ctx);
            }
        }
        return;
    }
    if args.iter().any(|a| a == "--test-downed-alert") {
        downed_ui::run_downed_alert_window(DownedContext::sample_test_context());
        return;
    }
    if args.iter().any(|a| a == "--install-autostart") {
        if let Err(err) = autostart::set_enabled(true) {
            eprintln!("{err}");
            std::process::exit(1);
        }
        return;
    }
    if args.iter().any(|a| a == "--uninstall-autostart") {
        if let Err(err) = autostart::set_enabled(false) {
            eprintln!("{err}");
            std::process::exit(1);
        }
        return;
    }

    let Some(instance_guard) =
        single_instance::SingleInstanceGuard::try_acquire(single_instance::SingleInstanceSlot::TrayDaemon)
    else {
        overlay_win32::allow_any_foreground_window();
        config::request_tray_open_main_window(0);
        return;
    };

    autostart::migrate_legacy_entry();

    let force_setup = args.iter().any(|a| a == "--setup");
    let read_path = resolve_config_path();
    let mut initial_config = Config::load(&read_path);

    if force_setup || !initial_config.setup_completed {
        let _ = settings_ui::run_onboarding_window();
        initial_config = Config::load(&resolve_config_path());
    }

    config::set_presence_paused(false);
    config::clear_main_window_close_request();
    let _ = config::take_tray_open_main_window_request();
    config::clear_shutdown_all_signal();
    config::clear_app_restart_request();
    config::set_hotkey_recording_active(false);

    let open_app_on_start = args.iter().any(|a| a == "--open-app");

    let event_loop = EventLoop::<AppEvent>::with_user_event()
        .build()
        .expect("EventLoop konnte nicht erstellt werden");
    let proxy = event_loop.create_proxy();
    let menu_proxy = proxy.clone();
    MenuEvent::set_event_handler(Some(move |event| {
        let _ = menu_proxy.send_event(AppEvent::Menu(event));
    }));
    let tray_proxy = proxy.clone();
    TrayIconEvent::set_event_handler(Some(move |event| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = event
        {
            let _ = tray_proxy.send_event(AppEvent::ToggleMainWindow);
        }
    }));

    let mut app = TrayApp::new(&initial_config, proxy, open_app_on_start, instance_guard);
    let _ = event_loop.run_app(&mut app);
}
