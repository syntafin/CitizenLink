use crate::alerts::{
    dispatch_to_endpoint, AlertEndpoint, DownedContext, EndpointKind, EndpointSecret, ThreatTag,
};
use crate::autostart;
use crate::blueprints::{
    self, BlueprintEndpoint, BlueprintEndpointKind, BlueprintEvent, BlueprintHistoryStore,
};
use crate::config::{
    current_unix_ms, detect_sc_envs, discover_sc_base_dirs, is_app_restart_pending,
    is_presence_paused, is_shutdown_all_requested_since, request_app_restart,
    request_config_reload, resolve_config_path, resolve_writable_config_path,
    sanitize_initial_sc_dirs, set_presence_paused, take_app_restart_request,
    write_shutdown_all_signal, Config, UnknownVehicleMode, WidgetId,
};
use crate::i18n::{Language, Strings};
use crate::layout::{
    BlockSlot, LargeImageMode, LargeTextMode, LayoutPreset, LocationDetail, PresenceBlock,
    SeparatorStyle, SmallImageMode, SmallTextMode, TimerMode, DISCORD_FIELD_MAX_CHARS,
};
use crate::log_watcher::LogWatcher;
use crate::parser::apply_log_line;
use crate::secret_store;
use crate::state::{
    build_preview_fixture, GameMode, PresenceState, PreviewScenario, RenderedPresence,
};
use crate::telemetry::{
    format_telemetry_addr, is_loopback_host, test_connection_blocking,
    validate_remote_telemetry_host, ActorVitalState, CrewRole, GameSessionState, LocomotionState,
    OperatorMode, QuantumState, TelemetryClient, TelemetryConnectionState, TelemetryTestOutcome,
    DEFAULT_TELEMETRY_HOST,
};
use crate::telemetry_setup::{self, TelemetrySetupStatus};
use crate::updater::{self, UpdateResult};
use crate::wizard;
use slint::{ComponentHandle, Image, ModelRc, Rgba8Pixel, SharedPixelBuffer, SharedString, Timer, TimerMode as SlintTimerMode, VecModel};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

slint::include_modules!();

const SC_LOGO_BYTES: &[u8] = include_bytes!("../images/STARCITIZEN_WHITE.png");
const MFR_ANVIL_BYTES: &[u8] = include_bytes!("../images/manufactures/anvil.png");
const MFR_AEGIS_BYTES: &[u8] = include_bytes!("../images/manufactures/aegis.png");
const MFR_CRUSADER_BYTES: &[u8] = include_bytes!("../images/manufactures/crusader.png");
const MFR_MISC_BYTES: &[u8] = include_bytes!("../images/manufactures/misc.png");

const ALL_SCENARIOS: [PreviewScenario; 6] = [
    PreviewScenario::QuantumFlight,
    PreviewScenario::Mining,
    PreviewScenario::ActiveContract,
    PreviewScenario::Combat,
    PreviewScenario::OnFootEva,
    PreviewScenario::Downed,
];

pub(crate) struct IconCache {
    large: HashMap<&'static str, Image>,
    small: HashMap<&'static str, Image>,
    fallback_large: Image,
}

fn decode_resampled(bytes: &[u8], target_px: u32) -> Option<Image> {
    let img = image::load_from_memory(bytes).ok()?;
    let resized = img.resize(target_px, target_px, image::imageops::FilterType::Lanczos3);
    let rgba = resized.to_rgba8();
    let (w, h) = rgba.dimensions();
    let buf = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(rgba.as_raw(), w, h);
    Some(Image::from_rgba8(buf))
}

impl IconCache {
    pub(crate) fn load() -> Self {
        let mut large = HashMap::new();
        let mut small = HashMap::new();
        let entries: [(&'static str, &[u8]); 5] = [
            ("starcitizen_white", SC_LOGO_BYTES),
            ("anvil", MFR_ANVIL_BYTES),
            ("aegis", MFR_AEGIS_BYTES),
            ("crusader", MFR_CRUSADER_BYTES),
            ("misc", MFR_MISC_BYTES),
        ];
        for (key, bytes) in entries {
            if let Some(img_l) = decode_resampled(bytes, 128) {
                large.insert(key, img_l);
            }
            if let Some(img_s) = decode_resampled(bytes, 48) {
                small.insert(key, img_s);
            }
        }
        let fallback_large = large.get("starcitizen_white").cloned().unwrap_or_default();
        Self {
            large,
            small,
            fallback_large,
        }
    }

    pub(crate) fn get_large(&self, key: &str) -> Image {
        self.large
            .get(key)
            .cloned()
            .unwrap_or_else(|| self.fallback_large.clone())
    }

    pub(crate) fn get_small(&self, key: &str) -> Image {
        self.small
            .get(key)
            .cloned()
            .unwrap_or_else(|| self.fallback_large.clone())
    }
}

struct SettingsState {
    config: Config,
    autostart_enabled: bool,
    write_path: PathBuf,
    saved: bool,
    error_msg: Option<String>,
    status_msg: Option<String>,
    telemetry_status: TelemetrySetupStatus,
    telemetry_setup_applied: bool,

    telemetry_is_remote: bool,
    host_input: String,
    last_remote_host: String,
    passphrase_input: String,
    passphrase_originally_set: bool,
    passphrase_dirty: bool,
    show_passphrase: bool,
    port_input: String,
    testing_connection: Arc<Mutex<bool>>,
    test_result: Arc<Mutex<Option<(TelemetryTestOutcome, String, bool)>>>,
    live_telemetry: TelemetryClient,

    preview_scenario: PreviewScenario,
    use_live_preview: bool,

    // Downed Alerts
    alert_secrets: HashMap<String, EndpointSecret>,
    alert_secrets_dirty: bool,
    selected_endpoint_idx: i32,
    ep_test_status: Arc<Mutex<Option<(String, bool)>>>,

    // Blueprints
    bp_history: Vec<BlueprintEvent>,
    bp_secrets: HashMap<String, EndpointSecret>,
    bp_secrets_dirty: bool,
    bp_selected_endpoint_idx: i32,
    bp_ep_test_status: Arc<Mutex<Option<(String, bool)>>>,
    bp_refresh_tick: u32,

    // Dashboard Live-Log-Fallback
    log_watcher: LogWatcher,
    log_state: PresenceState,

    // Updates
    checking_update: Arc<Mutex<bool>>,
    update_status: Arc<Mutex<Option<(String, i32)>>>,

    // CitizenLink Sync & Overlay (tab 8)
    sync_token_originally_set: bool,
    sync_test_result: Arc<Mutex<Option<(String, i32)>>>,

    // Global Hotkeys recorder (tab 9)
    recording_hotkey_slot: Option<i32>,
    recording_started_ms: u128,

    // Star Citizen folder picker & UI model sync cache
    picking_folder: Arc<AtomicBool>,
    picked_dir_result: Arc<Mutex<Option<Option<PathBuf>>>>,
    dir_feedback: Option<(String, bool)>,
    ui_last_lang: Cell<Option<Language>>,
    ui_sc_dirs_dirty: Cell<bool>,
}

impl SettingsState {
    fn new(config: Config, write_path: PathBuf, onboarding: bool) -> Self {
        let mut config = config;
        if onboarding {
            config.sc_base_dirs =
                sanitize_initial_sc_dirs(&config.sc_base_dirs, config.setup_completed);
        }
        let telemetry_status = telemetry_setup::inspect_telemetry_setup(&config.sc_base_dirs);
        let stored_pass = secret_store::load_passphrase();
        let passphrase_originally_set = stored_pass.is_some();
        let passphrase_input = stored_pass.clone().unwrap_or_default();
        let telemetry_is_remote = !is_loopback_host(&config.telemetry_host);
        let host_input = if telemetry_is_remote {
            config.telemetry_host.clone()
        } else {
            String::new()
        };
        let last_remote_host = host_input.clone();
        let port_input = config.telemetry_port.to_string();

        let live_telemetry = TelemetryClient::start(
            config.use_telemetry,
            config.telemetry_host.clone(),
            config.telemetry_port,
            stored_pass,
        );
        let alert_secrets = secret_store::load_alert_secrets();
        let selected_endpoint_idx = if config.downed_alerts.endpoints.is_empty() {
            -1
        } else {
            0
        };
        let bp_history = BlueprintHistoryStore::load_default().entries().to_vec();
        let bp_secrets = secret_store::load_blueprint_secrets();
        let bp_selected_endpoint_idx = if config.blueprints.endpoints.is_empty() {
            -1
        } else {
            0
        };
        let mut log_watcher = LogWatcher::new();
        let mut log_state = PresenceState::default();
        if !onboarding {
            let (lines, reset) = log_watcher.poll(&config);
            if reset {
                log_state.reset();
            }
            for line in &lines {
                apply_log_line(&mut log_state, line);
            }
        }

        Self {
            config,
            autostart_enabled: autostart::is_enabled(),
            write_path,
            saved: false,
            error_msg: None,
            status_msg: None,
            telemetry_status,
            telemetry_setup_applied: false,
            telemetry_is_remote,
            host_input,
            last_remote_host,
            passphrase_input,
            passphrase_originally_set,
            passphrase_dirty: false,
            show_passphrase: false,
            port_input,
            testing_connection: Arc::new(Mutex::new(false)),
            test_result: Arc::new(Mutex::new(None)),
            live_telemetry,
            preview_scenario: PreviewScenario::QuantumFlight,
            use_live_preview: true,
            alert_secrets,
            alert_secrets_dirty: false,
            selected_endpoint_idx,
            ep_test_status: Arc::new(Mutex::new(None)),
            bp_history,
            bp_secrets,
            bp_secrets_dirty: false,
            bp_selected_endpoint_idx,
            bp_ep_test_status: Arc::new(Mutex::new(None)),
            bp_refresh_tick: 0,
            log_watcher,
            log_state,
            checking_update: Arc::new(Mutex::new(false)),
            update_status: Arc::new(Mutex::new(None)),
            sync_token_originally_set: secret_store::has_client_token(),
            sync_test_result: Arc::new(Mutex::new(None)),
            recording_hotkey_slot: None,
            recording_started_ms: 0,
            picking_folder: Arc::new(AtomicBool::new(false)),
            picked_dir_result: Arc::new(Mutex::new(None)),
            dir_feedback: None,
            ui_last_lang: Cell::new(None),
            ui_sc_dirs_dirty: Cell::new(true),
        }
    }

    fn start_pick_sc_dir(&self) -> bool {
        if self.picking_folder.swap(true, Ordering::SeqCst) {
            return false;
        }
        let title = self
            .active_language()
            .strings()
            .wizard_folder_picker_title
            .to_string();
        let picking_flag = Arc::clone(&self.picking_folder);
        let result_slot = Arc::clone(&self.picked_dir_result);

        thread::spawn(move || {
            let picked = wizard::pick_folder(&title);
            if let Ok(mut guard) = result_slot.lock() {
                *guard = Some(picked);
            }
            picking_flag.store(false, Ordering::SeqCst);
            let _ = slint::invoke_from_event_loop(|| {});
        });
        true
    }

    fn drain_picked_sc_dir(&mut self) -> bool {
        let maybe_result = self
            .picked_dir_result
            .lock()
            .ok()
            .and_then(|mut guard| guard.take());
        let Some(maybe_picked) = maybe_result else {
            return false;
        };
        if let Some(picked) = maybe_picked {
            wizard::upsert_sc_base_dir(&mut self.config.sc_base_dirs, &picked);
            self.telemetry_status =
                telemetry_setup::inspect_telemetry_setup(&self.config.sc_base_dirs);
            self.dir_feedback = None;
            self.ui_sc_dirs_dirty.set(true);
        }
        true
    }

    fn remove_sc_dir_at(&mut self, idx: usize) {
        if idx < self.config.sc_base_dirs.len() {
            self.config.sc_base_dirs.remove(idx);
            self.telemetry_status =
                telemetry_setup::inspect_telemetry_setup(&self.config.sc_base_dirs);
            self.dir_feedback = None;
            self.ui_sc_dirs_dirty.set(true);
        }
    }

    fn auto_detect_sc_dirs(&mut self) {
        let discovered = discover_sc_base_dirs();
        let lang = self.active_language();
        if discovered.is_empty() {
            let msg = match lang {
                Language::De => "Keine Star Citizen-Installation automatisch gefunden – bitte Ordner manuell hinzufügen.",
                Language::Fr => "Aucune installation Star Citizen trouvée automatiquement – veuillez ajouter le dossier manuellement.",
                Language::En => "No Star Citizen installation found automatically — please add the folder manually.",
            };
            self.dir_feedback = Some((msg.to_string(), false));
            return;
        }

        let mut added = 0usize;
        for dir in &discovered {
            if !self
                .config
                .sc_base_dirs
                .iter()
                .any(|existing| existing.eq_ignore_ascii_case(dir))
            {
                self.config.sc_base_dirs.push(dir.clone());
                added += 1;
            }
        }
        self.telemetry_status =
            telemetry_setup::inspect_telemetry_setup(&self.config.sc_base_dirs);
        self.ui_sc_dirs_dirty.set(true);

        let total = discovered.len();
        let msg = match lang {
            Language::De => {
                if added > 0 {
                    if total == 1 {
                        "1 Installation automatisch gefunden und hinzugefügt.".to_string()
                    } else {
                        format!("{total} Installationen automatisch gefunden ({added} neu hinzugefügt).")
                    }
                } else if total == 1 {
                    "1 Installation gefunden (bereits in der Liste).".to_string()
                } else {
                    format!("{total} Installationen gefunden (alle bereits in der Liste).")
                }
            }
            Language::Fr => {
                if added > 0 {
                    if total == 1 {
                        "1 installation trouvée automatiquement et ajoutée.".to_string()
                    } else {
                        format!("{total} installations trouvées automatiquement ({added} ajoutée(s)).")
                    }
                } else if total == 1 {
                    "1 installation trouvée (déjà dans la liste).".to_string()
                } else {
                    format!("{total} installations trouvées (toutes déjà dans la liste).")
                }
            }
            Language::En => {
                if added > 0 {
                    if total == 1 {
                        "Found and added 1 installation automatically.".to_string()
                    } else {
                        format!("Found {total} installations automatically ({added} newly added).")
                    }
                } else if total == 1 {
                    "Found 1 installation (already listed).".to_string()
                } else {
                    format!("Found {total} installations (all already listed).")
                }
            }
        };
        self.dir_feedback = Some((msg, true));
    }

    fn trigger_update_check(&mut self) {
        if let Ok(mut busy) = self.checking_update.lock() {
            if *busy {
                return;
            }
            *busy = true;
        }
        if let Ok(mut st) = self.update_status.lock() {
            *st = None;
        }
        let lang = self.active_language();
        let busy_flag = Arc::clone(&self.checking_update);
        let status_slot = Arc::clone(&self.update_status);

        thread::spawn(move || {
            let tr = lang.strings();
            match updater::check_and_update() {
                Ok(UpdateResult::UpToDate(v)) => {
                    if let Ok(mut st) = status_slot.lock() {
                        *st = Some((tr.update_up_to_date(&v), 1));
                    }
                    if let Ok(mut busy) = busy_flag.lock() {
                        *busy = false;
                    }
                }
                Ok(UpdateResult::Updated { from, to }) => {
                    if let Ok(mut st) = status_slot.lock() {
                        *st = Some((tr.update_installed(&from, &to, lang), 1));
                    }
                    request_app_restart();
                    // Falls die Optionen ohne laufendes Tray gestartet wurden, nach kurzer Wartezeit selbst neu starten.
                    thread::sleep(Duration::from_millis(1800));
                    if is_app_restart_pending() {
                        let _ = take_app_restart_request();
                        write_shutdown_all_signal();
                        thread::sleep(Duration::from_millis(400));
                        updater::restart_self();
                    }
                }
                Err(err) => {
                    if let Ok(mut st) = status_slot.lock() {
                        *st = Some((err, 2));
                    }
                    if let Ok(mut busy) = busy_flag.lock() {
                        *busy = false;
                    }
                }
            }
        });
    }

    fn active_language(&self) -> Language {
        Language::from_config_str(&self.config.language)
    }

    fn poll_live_log(&mut self) {
        let (lines, reset) = self.log_watcher.poll(&self.config);
        if reset {
            self.log_state.reset();
        }
        for line in &lines {
            apply_log_line(&mut self.log_state, line);
        }
    }

    fn build_live_preview(&self, lang: Language) -> (RenderedPresence, bool) {
        if self.use_live_preview && self.config.use_telemetry {
            if let Some(live_snap) = self.live_telemetry.latest() {
                let mut state = self.log_state.clone();
                if state.env.is_none() {
                    if !self.config.preferred_env.trim().is_empty() {
                        state.env = Some(self.config.preferred_env.trim().to_string());
                    } else {
                        state.env = Some("LIVE".to_string());
                    }
                }
                let rendered = state.render_with_telemetry(lang, &self.config, Some(&live_snap));
                return (rendered, true);
            }
        }
        if self.use_live_preview
            && self.log_watcher.current_path().is_some()
            && !matches!(self.log_state.mode, GameMode::Startup)
        {
            let rendered = self.log_state.render_with_telemetry(lang, &self.config, None);
            return (rendered, true);
        }

        let (state, snap) = build_preview_fixture(self.preview_scenario, &self.config.preferred_env);
        let tel_opt = self.config.use_telemetry.then_some(&snap);
        let rendered = state.render_with_telemetry(lang, &self.config, tel_opt);
        (rendered, false)
    }

    fn reconfigure_live_telemetry(&self) {
        let pass =
            (!self.passphrase_input.trim().is_empty()).then(|| self.passphrase_input.clone());
        let host = if self.telemetry_is_remote {
            self.config.telemetry_host.clone()
        } else {
            DEFAULT_TELEMETRY_HOST.to_string()
        };
        self.live_telemetry
            .reconfigure(self.config.use_telemetry, host, self.config.telemetry_port, pass);
    }

    fn trigger_connection_test(&self) {
        if let Ok(mut busy) = self.testing_connection.lock() {
            if *busy {
                return;
            }
            *busy = true;
        }
        if let Ok(mut res) = self.test_result.lock() {
            *res = None;
        }

        let is_remote = self.telemetry_is_remote;
        let port = self
            .port_input
            .trim()
            .parse::<u16>()
            .ok()
            .filter(|&p| p >= 1024)
            .unwrap_or(self.config.telemetry_port);

        let host = if is_remote {
            match validate_remote_telemetry_host(&self.host_input) {
                Ok(valid) => valid,
                Err(_) => {
                    if let Ok(mut res) = self.test_result.lock() {
                        *res = Some((TelemetryTestOutcome::InvalidHost, String::new(), true));
                    }
                    if let Ok(mut busy) = self.testing_connection.lock() {
                        *busy = false;
                    }
                    return;
                }
            }
        } else {
            DEFAULT_TELEMETRY_HOST.to_string()
        };

        let target_addr = format_telemetry_addr(&host, port);
        let pass = self.passphrase_input.clone();
        let busy_flag = Arc::clone(&self.testing_connection);
        let res_slot = Arc::clone(&self.test_result);

        thread::spawn(move || {
            let outcome = test_connection_blocking(&host, port, &pass);
            if let Ok(mut res) = res_slot.lock() {
                *res = Some((outcome, target_addr, is_remote));
            }
            if let Ok(mut busy) = busy_flag.lock() {
                *busy = false;
            }
        });
    }

    fn save_all(&mut self) -> Result<(), String> {
        if self.telemetry_is_remote {
            let valid_host = validate_remote_telemetry_host(&self.host_input).map_err(|_| {
                self.active_language().strings().test_invalid_host.to_string()
            })?;
            self.config.telemetry_host = valid_host;
        } else {
            self.config.telemetry_host = DEFAULT_TELEMETRY_HOST.to_string();
        }
        if let Ok(p) = self.port_input.trim().parse::<u16>() {
            if p >= 1024 {
                self.config.telemetry_port = p;
            }
        }
        if self.passphrase_dirty {
            let trimmed = self.passphrase_input.trim();
            if trimmed.is_empty() {
                secret_store::clear_passphrase()?;
                self.passphrase_originally_set = false;
            } else {
                sc_telemetry_client::Passphrase::parse(trimmed).map_err(|_| {
                    "Ungültige Passphrase (max. 128 druckbare ASCII-Zeichen).".to_string()
                })?;
                secret_store::save_passphrase(trimmed)?;
                self.passphrase_originally_set = true;
            }
            self.passphrase_dirty = false;
        }

        if self.alert_secrets_dirty {
            // Nur Secrets für noch existierende Endpunkte behalten
            let valid_ids: std::collections::HashSet<&str> = self
                .config
                .downed_alerts
                .endpoints
                .iter()
                .map(|e| e.id.as_str())
                .collect();
            self.alert_secrets
                .retain(|k, _| valid_ids.contains(k.as_str()));
            secret_store::save_alert_secrets(&self.alert_secrets)?;
            self.alert_secrets_dirty = false;
        }

        if self.bp_secrets_dirty {
            let valid_ids: std::collections::HashSet<&str> = self
                .config
                .blueprints
                .endpoints
                .iter()
                .map(|e| e.id.as_str())
                .collect();
            self.bp_secrets
                .retain(|k, _| valid_ids.contains(k.as_str()));
            secret_store::save_blueprint_secrets(&self.bp_secrets)?;
            self.bp_secrets_dirty = false;
        }

        self.config.setup_completed = true;
        self.config.rich_presence_opt_out_notice_pending = false;
        self.config.save(&self.write_path)?;
        autostart::set_enabled(self.autostart_enabled)?;
        Ok(())
    }

    fn test_result_display(&self, tr: &Strings) -> (String, i32) {
        if let Ok(guard) = self.test_result.lock() {
            if let Some((outcome, target_addr, was_remote)) = guard.as_ref() {
                return match outcome {
                    TelemetryTestOutcome::Connected { .. } => {
                        if *was_remote {
                            (format!("{} ({target_addr})", tr.test_ok_prefix), 1)
                        } else {
                            (tr.test_ok_prefix.to_string(), 1)
                        }
                    }
                    TelemetryTestOutcome::InvalidHost => (tr.test_invalid_host.to_string(), 3),
                    TelemetryTestOutcome::MissingPassphrase => (tr.test_missing.to_string(), 2),
                    TelemetryTestOutcome::InvalidPassphraseFormat => {
                        (tr.test_invalid_format.to_string(), 3)
                    }
                    TelemetryTestOutcome::Unauthenticated => (tr.test_unauth.to_string(), 3),
                    TelemetryTestOutcome::Unreachable => {
                        if *was_remote {
                            (
                                tr.test_unreachable_remote.replacen("{}", target_addr, 1),
                                2,
                            )
                        } else {
                            (tr.test_unreachable.to_string(), 2)
                        }
                    }
                    TelemetryTestOutcome::OtherError(msg) => (msg.clone(), 3),
                };
            }
        }
        (String::new(), 0)
    }

    fn telemetry_status_display(&self, tr: &Strings) -> (String, i32, bool) {
        match self.live_telemetry.connection_state() {
            TelemetryConnectionState::Connected => (tr.conn_status_connected.to_string(), 1, true),
            TelemetryConnectionState::Connecting => {
                (tr.conn_status_connecting.to_string(), 2, false)
            }
            TelemetryConnectionState::Disabled => (tr.conn_status_disabled.to_string(), 0, false),
            TelemetryConnectionState::InvalidHost => {
                (tr.conn_status_invalid_host.to_string(), 3, false)
            }
            TelemetryConnectionState::MissingPassphrase => {
                (tr.conn_status_missing_pass.to_string(), 2, false)
            }
            TelemetryConnectionState::Unauthenticated => {
                (tr.conn_status_unauth.to_string(), 2, false)
            }
            TelemetryConnectionState::Disconnected => {
                (tr.conn_status_offline.to_string(), 0, false)
            }
        }
    }
}

fn block_id(block: PresenceBlock) -> i32 {
    PresenceBlock::ALL
        .iter()
        .position(|&b| b == block)
        .unwrap_or(0) as i32
}

fn block_from_id(id: i32) -> Option<PresenceBlock> {
    PresenceBlock::ALL.get(id as usize).copied()
}

fn block_label(block: PresenceBlock, lang: Language) -> &'static str {
    match (block, lang) {
        (PresenceBlock::ModeAndSystem, Language::De) => "Sternensystem (Stanton, Pyro, Nyx)",
        (PresenceBlock::ModeAndSystem, Language::En) => "Star System (Stanton, Pyro, Nyx)",
        (PresenceBlock::ModeAndSystem, Language::Fr) => "Système stellaire (Stanton, Pyro, Nyx)",

        (PresenceBlock::Location, Language::De) => "Aktueller Ort / Station",
        (PresenceBlock::Location, Language::En) => "Current Location / Station",
        (PresenceBlock::Location, Language::Fr) => "Lieu / Station actuel",

        (PresenceBlock::RegionOrShard, Language::De) => "Region / Shard",
        (PresenceBlock::RegionOrShard, Language::En) => "Region / Shard",
        (PresenceBlock::RegionOrShard, Language::Fr) => "Région / Shard",

        (PresenceBlock::DownedStatus, Language::De) => "Kampfunfähig (Downed)",
        (PresenceBlock::DownedStatus, Language::En) => "Incapacitated (Downed)",
        (PresenceBlock::DownedStatus, Language::Fr) => "À terre (Downed)",

        (PresenceBlock::ShipAndRole, Language::De) => "Schiff & Crew-Rolle / Zu Fuß / EVA",
        (PresenceBlock::ShipAndRole, Language::En) => "Ship & Crew Role / On Foot / EVA",
        (PresenceBlock::ShipAndRole, Language::Fr) => "Vaisseau & Rôle / À pied / EVA",

        (PresenceBlock::OperatorMode, Language::De) => "Tätigkeit (Mining, Salvage, Scan, ...)",
        (PresenceBlock::OperatorMode, Language::En) => "Activity (Mining, Salvage, Scan, ...)",
        (PresenceBlock::OperatorMode, Language::Fr) => "Activité (Minage, Récup., Scan, ...)",

        (PresenceBlock::FlightAndQuantum, Language::De) => "Flugstatus & Quantum-Ziel / ETA",
        (PresenceBlock::FlightAndQuantum, Language::En) => "Flight Status & Quantum Dest / ETA",
        (PresenceBlock::FlightAndQuantum, Language::Fr) => "État de vol & Quantum / ETA",

        (PresenceBlock::ActiveContract, Language::De) => "Aktiver Vertrag / Mission",
        (PresenceBlock::ActiveContract, Language::En) => "Tracked Contract / Mission",
        (PresenceBlock::ActiveContract, Language::Fr) => "Contrat / Mission suivi",

        (PresenceBlock::CombatStatus, Language::De) => "Gefechts-Warnungen (Beschuss/Raketen)",
        (PresenceBlock::CombatStatus, Language::En) => "Combat Alerts (Fire / Missiles)",
        (PresenceBlock::CombatStatus, Language::Fr) => "Alertes de combat (Tirs / Missiles)",

        (PresenceBlock::ShipHealth, Language::De) => "Schiffsstatus (Schilde / Hülle)",
        (PresenceBlock::ShipHealth, Language::En) => "Ship Status (Shields / Hull)",
        (PresenceBlock::ShipHealth, Language::Fr) => "État vaisseau (Boucliers / Coque)",

        (PresenceBlock::CrimeStat, Language::De) => "CrimeStat",
        (PresenceBlock::CrimeStat, Language::En) => "CrimeStat",
        (PresenceBlock::CrimeStat, Language::Fr) => "CrimeStat",

        (PresenceBlock::EnvironmentAndVitals, Language::De) => "Umgebung & Vitals-Warnungen",
        (PresenceBlock::EnvironmentAndVitals, Language::En) => "Environment & Vitals Warnings",
        (PresenceBlock::EnvironmentAndVitals, Language::Fr) => "Environnement & Signes vitaux",

        (PresenceBlock::BalanceAuec, Language::De) => "Kontostand (aUEC)",
        (PresenceBlock::BalanceAuec, Language::En) => "Balance (aUEC)",
        (PresenceBlock::BalanceAuec, Language::Fr) => "Solde (aUEC)",

        (PresenceBlock::DebugPerf, Language::De) => "Server-FPS & Ping (Debug Info)",
        (PresenceBlock::DebugPerf, Language::En) => "Server FPS & Ping (Debug Info)",
        (PresenceBlock::DebugPerf, Language::Fr) => "FPS Serveur & Ping (Debug Info)",
    }
}

fn scenario_label(s: PreviewScenario, lang: Language) -> &'static str {
    match (s, lang) {
        (PreviewScenario::QuantumFlight, Language::De) => "Quantum-Flug",
        (PreviewScenario::QuantumFlight, Language::En) => "Quantum Flight",
        (PreviewScenario::QuantumFlight, Language::Fr) => "Vol Quantum",
        (PreviewScenario::Mining, Language::De) => "Mining",
        (PreviewScenario::Mining, Language::En) => "Mining",
        (PreviewScenario::Mining, Language::Fr) => "Minage",
        (PreviewScenario::ActiveContract, Language::De) => "Vertrag",
        (PreviewScenario::ActiveContract, Language::En) => "Contract",
        (PreviewScenario::ActiveContract, Language::Fr) => "Contrat",
        (PreviewScenario::Combat, Language::De) => "Gefecht + CS",
        (PreviewScenario::Combat, Language::En) => "Combat + CS",
        (PreviewScenario::Combat, Language::Fr) => "Combat + CS",
        (PreviewScenario::OnFootEva, Language::De) => "EVA / Pyro",
        (PreviewScenario::OnFootEva, Language::En) => "EVA / Pyro",
        (PreviewScenario::OnFootEva, Language::Fr) => "EVA / Pyro",
        (PreviewScenario::Downed, Language::De) => "Kampfunfähig",
        (PreviewScenario::Downed, Language::En) => "Downed",
        (PreviewScenario::Downed, Language::Fr) => "À terre",
    }
}

pub(crate) fn build_ui_texts(lang: Language) -> UiTexts {
    let tr = lang.strings();
    let (
        blocks_hint,
        hidden_title,
        empty_slot_hint,
        btn_to_l1,
        btn_to_l2,
        btn_add_l1,
        btn_add_l2,
        gate_disabled_hint,
        preview_playing,
        preview_live_badge,
        preview_example_badge,
        preview_use_live,
        passphrase_placeholder,
        privacy_subtitle,
        about_title,
        about_license,
        btn_save,
        btn_close,
        saved_confirmation,
    ) = match lang {
        Language::De => (
            "Ordne Bausteine direkt Zeile 1 oder Zeile 2 zu und sortiere sie mit den Pfeilen.",
            "Ausgeblendet (Verfügbar)",
            "Keine Bausteine in diesem Bereich.",
            "→ Z1",
            "→ Z2",
            "+ Z1",
            "+ Z2",
            "In Privatsphäre deaktiviert",
            "Spielt Star Citizen",
            "LIVE",
            "BEISPIEL",
            "Live vom Spiel",
            "Passphrase aus dem Spiel eingeben...",
            "Steuere im Detail, welche Daten aus dem Spiel in Discord angezeigt werden dürfen.",
            "Über CitizenLink",
            "Open Source unter GNU GPLv3. Unabhängiges Community-Projekt, nicht verbunden mit CIG/RSI.",
            "Speichern",
            "Schließen",
            "Gespeichert",
        ),
        Language::En => (
            "Assign blocks directly to Line 1 or Line 2 and reorder them with the arrows.",
            "Hidden (Available)",
            "No blocks in this section.",
            "→ L1",
            "→ L2",
            "+ L1",
            "+ L2",
            "Disabled in Privacy",
            "Playing Star Citizen",
            "LIVE",
            "EXAMPLE",
            "Live from game",
            "Enter in-game passphrase...",
            "Fine-tune which in-game details are allowed to appear in Discord.",
            "About CitizenLink",
            "Open Source under GNU GPLv3. Independent community project, not affiliated with CIG/RSI.",
            "Save",
            "Close",
            "Saved",
        ),
        Language::Fr => (
            "Placez les blocs sur la Ligne 1 ou 2 et réorganisez-les avec les flèches.",
            "Masqué (Disponible)",
            "Aucun bloc dans cette section.",
            "→ L1",
            "→ L2",
            "+ L1",
            "+ L2",
            "Désactivé dans Confidentialité",
            "Joue à Star Citizen",
            "LIVE",
            "EXEMPLE",
            "En direct du jeu",
            "Saisir la phrase secrète du jeu...",
            "Choisissez précisément quelles données du jeu peuvent apparaître dans Discord.",
            "À propos de CitizenLink",
            "Open Source sous GNU GPLv3. Projet communautaire indépendant, non affilié à CIG/RSI.",
            "Enregistrer",
            "Fermer",
            "Enregistré",
        ),
    };

    UiTexts {
        window_title: "CitizenLink".into(),
        onboarding_title: tr.onboarding_title.into(),
        nav_section_main: match lang {
            Language::De => "ÜBERSICHT",
            Language::Fr => "APERÇU",
            Language::En => "OVERVIEW",
        }
        .into(),
        nav_section_settings: match lang {
            Language::De => "EINSTELLUNGEN",
            Language::Fr => "PARAMÈTRES",
            Language::En => "SETTINGS",
        }
        .into(),
        nav_dashboard: match lang {
            Language::De => "Dashboard",
            Language::Fr => "Tableau de bord",
            Language::En => "Dashboard",
        }
        .into(),
        nav_layout: tr.settings_tab_layout.into(),
        nav_telemetry: tr.settings_tab_telemetry.into(),
        nav_privacy: tr.settings_tab_privacy.into(),
        nav_alerts: match lang {
            Language::De => "Notrufe (SOS)",
            Language::Fr => "Alertes (SOS)",
            Language::En => "Alerts (SOS)",
        }
        .into(),
        nav_blueprints: match lang {
            Language::De => "Blueprints",
            Language::Fr => "Plans (BP)",
            Language::En => "Blueprints",
        }
        .into(),
        nav_ledger: match lang {
            Language::De => "Bilanz",
            Language::Fr => "Bilan",
            Language::En => "Ledger",
        }
        .into(),
        nav_general: tr.settings_tab_general.into(),
        nav_sync: match lang {
            Language::De => "Synchronisation",
            Language::Fr => "Synchronisation",
            Language::En => "Synchronization",
        }
        .into(),
        nav_hotkeys: match lang {
            Language::De => "Hotkeys",
            Language::Fr => "Raccourcis",
            Language::En => "Hotkeys",
        }
        .into(),
        nav_about: match lang {
            Language::De => "Über / Updates",
            Language::Fr => "À propos / Mises à jour",
            Language::En => "About / Updates",
        }
        .into(),
        hk_title: match lang {
            Language::De => "Globale Hotkeys",
            Language::Fr => "Raccourcis globaux",
            Language::En => "Global Hotkeys",
        }
        .into(),
        hk_desc: match lang {
            Language::De => "Lege systemweite Tastenkombinationen fest, um das Overlay und CitizenLink-Bereiche direkt aus dem Spiel heraus zu öffnen.",
            Language::Fr => "Définissez des raccourcis clavier globaux pour ouvrir l'overlay et les sections de CitizenLink directement depuis le jeu.",
            Language::En => "Assign system-wide keyboard shortcuts to toggle the overlay and open CitizenLink views directly from in-game.",
        }
        .into(),
        hk_hint: match lang {
            Language::De => "Tipp: Klicke auf «Aufnehmen» und drücke deine Kombination (Esc bricht ab). Normale Tasten benötigen Strg, Alt, Shift oder Win; F1–F24, Pause, Einfg, Druck und Rollen funktionieren auch allein. Leer lassen deaktiviert den Hotkey.",
            Language::Fr => "Astuce : cliquez sur «Enregistrer» puis appuyez sur votre combinaison (Échap annule). Les touches standards nécessitent Ctrl, Alt, Maj ou Win ; F1–F24, Pause, Inser, Impr. écran et Arrêt défil. fonctionnent seules. Laisser vide désactive le raccourci.",
            Language::En => "Tip: Click «Record» and press your combo (Esc cancels). Regular keys require Ctrl, Alt, Shift, or Win; F1–F24, Pause, Insert, PrintScreen, and ScrollLock also work standalone. Leave empty to disable.",
        }
        .into(),
        hk_borderless_hint: match lang {
            Language::De => "Hinweis: Für das externe, EAC-sichere Overlay muss Star Citizen im Modus «Rahmenlos» (Borderless Windowed) laufen. Die Hotkeys werden per GetAsyncKeyState rein extern abgefragt und funktionieren auch direkt im Spiel.",
            Language::Fr => "Remarque : pour l'overlay externe compatible EAC, Star Citizen doit être en mode «Sans bordure» (Borderless Windowed). Les raccourcis sont lus de manière externe via GetAsyncKeyState et fonctionnent directement en jeu.",
            Language::En => "Note: The external EAC-safe overlay requires Star Citizen to run in Borderless Windowed mode. Hotkeys are polled externally via GetAsyncKeyState and work directly in-game.",
        }
        .into(),
        hk_elevation_warning: match lang {
            Language::De => "⚠ StarCitizen.exe läuft als Administrator, CitizenLink jedoch mit normalen Rechten. Windows (UIPI) blockiert dadurch globale Hotkeys im Spiel. Starte beide Programme mit derselben Rechte-Stufe.",
            Language::Fr => "⚠ StarCitizen.exe s'exécute en tant qu'administrateur alors que CitizenLink ne l'est pas. Windows (UIPI) bloque alors les raccourcis globaux en jeu. Lancez les deux programmes avec les mêmes droits.",
            Language::En => "⚠ StarCitizen.exe is running as Administrator while CitizenLink is not. Windows UIPI blocks global hotkeys in-game in this state. Run both apps with the same privilege level.",
        }
        .into(),
        hk_btn_record: match lang {
            Language::De => "Aufnehmen",
            Language::Fr => "Enregistrer",
            Language::En => "Record",
        }
        .into(),
        hk_btn_recording: match lang {
            Language::De => "Drücken… (Esc)",
            Language::Fr => "Appuyez… (Échap)",
            Language::En => "Press… (Esc)",
        }
        .into(),
        hk_btn_clear: match lang {
            Language::De => "Leeren",
            Language::Fr => "Effacer",
            Language::En => "Clear",
        }
        .into(),
        hk_btn_fill_defaults: match lang {
            Language::De => "Standard-Vorschläge ausfüllen",
            Language::Fr => "Remplir les raccourcis par défaut",
            Language::En => "Fill Suggested Defaults",
        }
        .into(),
        hk_open_hotkeys_btn: match lang {
            Language::De => "Hotkeys konfigurieren →",
            Language::Fr => "Configurer les raccourcis →",
            Language::En => "Configure Hotkeys →",
        }
        .into(),
        hk_sec_overlay: "In-Game Overlay".into(),
        hk_sec_windows: match lang {
            Language::De => "Fenster & Direktzugriff",
            Language::Fr => "Fenêtres & Accès direct",
            Language::En => "Windows & Quick Access",
        }
        .into(),
        hk_sec_actions: match lang {
            Language::De => "Aktionen",
            Language::Fr => "Actions",
            Language::En => "Actions",
        }
        .into(),
        hk_overlay_visible_label: match lang {
            Language::De => "Overlay ein-/ausblenden",
            Language::Fr => "Afficher/masquer l'overlay",
            Language::En => "Toggle Overlay Visibility",
        }
        .into(),
        hk_overlay_visible_desc: match lang {
            Language::De => "Startet oder schließt das EAC-sichere Overlay-Fenster.",
            Language::Fr => "Ouvre ou ferme la fenêtre d'overlay compatible EAC.",
            Language::En => "Opens or closes the EAC-safe overlay window.",
        }
        .into(),
        hk_overlay_interactive_label: match lang {
            Language::De => "Overlay Interaktiv-Modus",
            Language::Fr => "Mode interactif de l'overlay",
            Language::En => "Toggle Overlay Interactive Mode",
        }
        .into(),
        hk_overlay_interactive_desc: match lang {
            Language::De => "Schaltet zwischen Durchklicken und bedienbarem Overlay um.",
            Language::Fr => "Bascule entre le mode transparent aux clics et le mode cliquable.",
        Language::En => "Switches between click-through and interactive overlay modes.",
        }
        .into(),
        hk_overlay_quick_lookup_label: match lang {
            Language::De => "Quick-Lookup (Overlay + Autofokus)",
            Language::Fr => "Recherche rapide (Overlay + focus)",
            Language::En => "Quick Lookup (Overlay + Autofocus)",
        }
        .into(),
        hk_overlay_quick_lookup_desc: match lang {
            Language::De => "Öffnet die RSI-Schnellsuche direkt im Overlay und fokussiert das Eingabefeld.",
            Language::Fr => "Ouvre la recherche RSI rapide dans l'overlay et active le champ de saisie.",
            Language::En => "Opens the quick RSI lookup inside the overlay and focuses the input field.",
        }
        .into(),
        hk_open_dashboard_label: match lang {
            Language::De => "Dashboard öffnen",
            Language::Fr => "Ouvrir le tableau de bord",
            Language::En => "Open Dashboard",
        }
        .into(),
        hk_open_dashboard_desc: match lang {
            Language::De => "Bringt das Hauptfenster auf dem Tab Dashboard nach vorn (oder blendet es wieder aus).",
            Language::Fr => "Affiche la fenêtre principale sur l'onglet Tableau de bord (ou la masque).",
            Language::En => "Brings the main window to front on Dashboard (or hides it if already focused).",
        }
        .into(),
        hk_open_blueprints_label: match lang {
            Language::De => "Blueprints öffnen",
            Language::Fr => "Ouvrir les plans (BP)",
            Language::En => "Open Blueprints",
        }
        .into(),
        hk_open_blueprints_desc: match lang {
            Language::De => "Öffnet direkt den Blueprint-Bereich im Hauptfenster.",
            Language::Fr => "Ouvre directement la section Plans dans la fenêtre principale.",
            Language::En => "Directly opens the Blueprints tab in the main window.",
        }
        .into(),
        hk_open_ledger_label: match lang {
            Language::De => "Bilanz öffnen",
            Language::Fr => "Ouvrir le bilan",
            Language::En => "Open Ledger",
        }
        .into(),
        hk_open_ledger_desc: match lang {
            Language::De => "Öffnet direkt die aUEC-Bilanz im Hauptfenster.",
            Language::Fr => "Ouvre directement le bilan aUEC dans la fenêtre principale.",
            Language::En => "Directly opens the aUEC Ledger tab in the main window.",
        }
        .into(),
        hk_open_groups_label: match lang {
            Language::De => "Gruppen & Freunde öffnen",
            Language::Fr => "Ouvrir Groupes & Amis",
            Language::En => "Open Groups & Friends",
        }
        .into(),
        hk_open_groups_desc: match lang {
            Language::De => "Öffnet direkt den Gruppen-/Sync-Tab im Hauptfenster.",
            Language::Fr => "Ouvre directement l'onglet Groupes / Synchro dans la fenêtre principale.",
            Language::En => "Directly opens the Groups / Sync tab in the main window.",
        }
        .into(),
        hk_open_lookup_label: match lang {
            Language::De => "RSI Lookup öffnen",
            Language::Fr => "Ouvrir la recherche RSI",
            Language::En => "Open RSI Lookup",
        }
        .into(),
        hk_open_lookup_desc: match lang {
            Language::De => "Öffnet direkt den RSI-Lookup- & KoS-Tab im Hauptfenster.",
            Language::Fr => "Ouvre directement l'onglet Recherche RSI & KoS dans la fenêtre principale.",
            Language::En => "Directly opens the RSI Lookup & KoS tab in the main window.",
        }
        .into(),
        hk_open_settings_label: match lang {
            Language::De => "Einstellungen öffnen",
            Language::Fr => "Ouvrir les paramètres",
            Language::En => "Open Settings",
        }
        .into(),
        hk_open_settings_desc: match lang {
            Language::De => "Öffnet das Einstellungsfenster oder holt es in den Vordergrund.",
            Language::Fr => "Ouvre la fenêtre des paramètres ou la met au premier plan.",
            Language::En => "Opens the Settings window or brings it to the front.",
        }
        .into(),
        hk_toggle_pause_label: match lang {
            Language::De => "Discord Presence pausieren / fortsetzen",
            Language::Fr => "Mettre en pause / reprendre Discord",
            Language::En => "Pause / Resume Discord Presence",
        }
        .into(),
        hk_toggle_pause_desc: match lang {
            Language::De => "Pausiert oder reaktiviert die Rich-Presence-Übertragung an Discord.",
            Language::Fr => "Met en pause ou reprend la mise à jour Rich Presence sur Discord.",
            Language::En => "Pauses or resumes Discord Rich Presence updates.",
        }
        .into(),
        sync_title: match lang {
            Language::De => "CitizenLink Synchronisation",
            Language::Fr => "Synchronisation CitizenLink",
            Language::En => "CitizenLink Synchronization",
        }
        .into(),
        sync_desc: match lang {
            Language::De => "Verbinde diesen Desktop-Client mit deinem CitizenLink-Konto, um Online-Status mit Freunden und Live-Telemetrie ausschließlich mit deiner aktiven Sync-Gruppe zu teilen.",
            Language::Fr => "Connectez ce client à votre compte CitizenLink pour partager votre statut en ligne avec vos amis et votre télémétrie uniquement avec votre groupe actif.",
            Language::En => "Connect this desktop client to your CitizenLink account to share online status with friends and live telemetry exclusively with your active sync group.",
        }
        .into(),
        sync_enable_label: match lang {
            Language::De => "Echtzeit-Synchronisation aktivieren",
            Language::Fr => "Activer la synchronisation en temps réel",
            Language::En => "Enable Real-time Synchronization",
        }
        .into(),
        sync_enable_desc: match lang {
            Language::De => "Hält eine sichere WebSocket-Verbindung zum CitizenLink-Server.",
            Language::Fr => "Maintient une connexion WebSocket sécurisée vers le serveur CitizenLink.",
            Language::En => "Maintains a secure WebSocket connection to the CitizenLink server.",
        }
        .into(),
        sync_webapp_url_label: match lang {
            Language::De => "WebApp-URL",
            Language::Fr => "URL de la WebApp",
            Language::En => "WebApp URL",
        }
        .into(),
        sync_ws_url_label: match lang {
            Language::De => "WebSocket-URL (optional, sonst automatisch aus WebApp-URL)",
            Language::Fr => "URL WebSocket (optionnel, sinon déduite de la WebApp)",
            Language::En => "WebSocket URL (optional, otherwise auto-detected from WebApp URL)",
        }
        .into(),
        sync_token_label: match lang {
            Language::De => "Client-Token (DPAPI-verschlüsselt gespeichert)",
            Language::Fr => "Jeton client (stocké chiffré via DPAPI)",
            Language::En => "Client Token (stored encrypted via DPAPI)",
        }
        .into(),
        sync_token_saved_placeholder: match lang {
            Language::De => "•••••••• (gespeichert)",
            Language::Fr => "•••••••• (enregistré)",
            Language::En => "•••••••• (saved)",
        }
        .into(),
        sync_btn_test: match lang {
            Language::De => "Testen",
            Language::Fr => "Tester",
            Language::En => "Test",
        }
        .into(),
        sync_btn_clear: match lang {
            Language::De => "Löschen",
            Language::Fr => "Supprimer",
            Language::En => "Clear",
        }
        .into(),
        sync_auto_away_label: match lang {
            Language::De => "Auto-Away nach (Minuten, 0 = aus)",
            Language::Fr => "Absent auto après (minutes, 0 = désactivé)",
            Language::En => "Auto-Away after (minutes, 0 = off)",
        }
        .into(),
        sync_sound_label: match lang {
            Language::De => "Sound-Hinweis bei Gruppen-SOS",
            Language::Fr => "Alerte sonore pour les SOS de groupe",
            Language::En => "Sound alert on group SOS",
        }
        .into(),
        sync_sound_desc: match lang {
            Language::De => "Akustischer Hinweis bei Gruppen-SOS, verletzten/downed Mitgliedern oder KoS-Treffern (nicht im DND-Modus).",
            Language::Fr => "Alerte sonore lors d'un SOS, d'un membre blessé/à terre ou d'un KoS (hors mode NPD).",
            Language::En => "Audio cue for group SOS, injured/downed members, or KoS hits (muted in DND).",
        }
        .into(),
        sync_sound_preset_label: match lang {
            Language::De => "Alarmton",
            Language::Fr => "Son d'alerte",
            Language::En => "Alert sound",
        }
        .into(),
        sync_sound_volume_label: match lang {
            Language::De => "Lautstärke",
            Language::Fr => "Volume",
            Language::En => "Volume",
        }
        .into(),
        sync_sound_test_btn: match lang {
            Language::De => "Testen",
            Language::Fr => "Tester",
            Language::En => "Test",
        }
        .into(),
        sync_sound_file_label: match lang {
            Language::De => "Pfad zur WAV-Datei...",
            Language::Fr => "Chemin du fichier WAV...",
            Language::En => "Path to WAV file...",
        }
        .into(),
        sync_sound_pick_btn: match lang {
            Language::De => "WAV wählen...",
            Language::Fr => "Choisir WAV...",
            Language::En => "Choose WAV...",
        }
        .into(),
        sync_sound_downed_label: match lang {
            Language::De => "Bei DOWNED / SOS",
            Language::Fr => "Sur À TERRE / SOS",
            Language::En => "On DOWNED / SOS",
        }
        .into(),
        sync_sound_injured_label: match lang {
            Language::De => "Bei verletzt / kritischen HP",
            Language::Fr => "Sur blessé / PV critiques",
            Language::En => "On injured / critical HP",
        }
        .into(),
        sync_privacy_title: match lang {
            Language::De => "Privatsphäre für aktive Sync-Gruppe",
            Language::Fr => "Confidentialité pour le groupe actif",
            Language::En => "Privacy for Active Sync Group",
        }
        .into(),
        sync_privacy_desc: match lang {
            Language::De => "Freunde außerhalb deiner aktiven Sync-Gruppe sehen immer nur deinen Online-Status. Diese Filter gelten nur für deine gewählte Gruppe.",
            Language::Fr => "Les amis hors de votre groupe actif ne voient que votre statut en ligne. Ces filtres s'appliquent uniquement au groupe sélectionné.",
            Language::En => "Friends outside your active sync group only ever see your online status. These filters apply solely to your selected group.",
        }
        .into(),
        sync_share_location: match lang {
            Language::De => "Standort & System teilen",
            Language::Fr => "Partager la position et le système",
            Language::En => "Share location & star system",
        }
        .into(),
        sync_share_shard: match lang {
            Language::De => "Shard & Region teilen (für Shard-Abgleich)",
            Language::Fr => "Partager shard et région (vérification de shard)",
            Language::En => "Share shard & region (for shard check)",
        }
        .into(),
        sync_share_ship: match lang {
            Language::De => "Aktuelles Schiff teilen",
            Language::Fr => "Partager le vaisseau actuel",
            Language::En => "Share current ship",
        }
        .into(),
        sync_share_ship_vitals: match lang {
            Language::De => "Schiffsstatus (Hülle, Schilde, Treibstoff)",
            Language::Fr => "État du vaisseau (coque, boucliers, carburant)",
            Language::En => "Ship status (hull, shields, fuel)",
        }
        .into(),
        sync_share_quantum: match lang {
            Language::De => "Quantum-Status, Ziel & ETA",
            Language::Fr => "État Quantum, destination et ETA",
            Language::En => "Quantum status, destination & ETA",
        }
        .into(),
        sync_share_contract: match lang {
            Language::De => "Aktiven Auftrag teilen",
            Language::Fr => "Partager la mission active",
            Language::En => "Share active contract",
        }
        .into(),
        sync_share_combat: match lang {
            Language::De => "Combat-Warnungen (Beschuss / Rakete)",
            Language::Fr => "Alertes de combat (tirs / missiles)",
            Language::En => "Combat alerts (under fire / missile)",
        }
        .into(),
        sync_share_downed_sos: match lang {
            Language::De => "Automatisches Gruppen-Downed-SOS",
            Language::Fr => "SOS de groupe automatique (à terre)",
            Language::En => "Automatic group downed SOS",
        }
        .into(),
        sync_share_crimestat: match lang {
            Language::De => "CrimeStat teilen",
            Language::Fr => "Partager le CrimeStat",
            Language::En => "Share CrimeStat",
        }
        .into(),
        overlay_title: match lang {
            Language::De => "In-Game Overlay (EAC-sicher)",
            Language::Fr => "Overlay en jeu (compatible EAC)",
            Language::En => "In-Game Overlay (EAC-safe)",
        }
        .into(),
        overlay_btn_toggle: match lang {
            Language::De => "Overlay umschalten",
            Language::Fr => "Basculer l'overlay",
            Language::En => "Toggle Overlay",
        }
        .into(),
        overlay_desc: match lang {
            Language::De => "Externes Always-on-Top-Fenster ohne DLL-Injection. Funktioniert im Modus Borderless Windowed oder auf dem Zweitmonitor.",
            Language::Fr => "Fenêtre externe toujours au premier plan sans injection de DLL. Fonctionne en mode fenêtré sans bordure ou sur un second écran.",
            Language::En => "External always-on-top window without DLL injection. Works in Borderless Windowed mode or on a second monitor.",
        }
        .into(),
        overlay_enable_label: match lang {
            Language::De => "Overlay aktiviert",
            Language::Fr => "Overlay activé",
            Language::En => "Overlay enabled",
        }
        .into(),
        overlay_auto_show_label: match lang {
            Language::De => "Automatisch starten, wenn Star Citizen läuft",
            Language::Fr => "Ouvrir automatiquement quand Star Citizen est lancé",
            Language::En => "Auto-show when Star Citizen is running",
        }
        .into(),
        overlay_hotkey_visible_label: match lang {
            Language::De => "Hotkey Ein-/Ausblenden",
            Language::Fr => "Raccourci afficher/masquer",
            Language::En => "Show/Hide hotkey",
        }
        .into(),
        overlay_hotkey_interactive_label: match lang {
            Language::De => "Hotkey Interaktiv-Modus",
            Language::Fr => "Raccourci mode interactif",
            Language::En => "Interactive mode hotkey",
        }
        .into(),
        overlay_opacity_label: match lang {
            Language::De => "Deckkraft (%)",
            Language::Fr => "Opacité (%)",
            Language::En => "Opacity (%)",
        }
        .into(),
        overlay_show_ships: match lang {
            Language::De => "Schiffs- & Crew-Karten anzeigen",
            Language::Fr => "Afficher les cartes vaisseau & équipage",
            Language::En => "Show ship & crew cards",
        }
        .into(),
        overlay_show_contracts: match lang {
            Language::De => "Offene Aufträge anzeigen",
            Language::Fr => "Afficher les contrats ouverts",
            Language::En => "Show open contracts",
        }
        .into(),
        overlay_show_sos: match lang {
            Language::De => "Downed-SOS-Banner anzeigen",
            Language::Fr => "Afficher la bannière SOS",
            Language::En => "Show downed SOS banner",
        }
        .into(),
        overlay_show_shard: match lang {
            Language::De => "Shard-Abgleich-Warnung anzeigen",
            Language::Fr => "Afficher l'alerte de shard différent",
            Language::En => "Show shard mismatch warning",
        }
        .into(),
        overlay_show_pings: match lang {
            Language::De => "Quick-Ping-Ticker anzeigen",
            Language::Fr => "Afficher le fil des pings rapides",
            Language::En => "Show quick ping ticker",
        }
        .into(),
        overlay_detached_tiles_label: match lang {
            Language::De => "Overlay in einzelne Kacheln zerlegen",
            Language::Fr => "Détacher l'overlay en tuiles séparées",
            Language::En => "Split overlay into separate tiles",
        }
        .into(),
        overlay_detached_tiles_desc: match lang {
            Language::De => "Crew, Aufträge, SOS und Quick-Pings werden als frei verschiebbare Einzelfenster angezeigt.",
            Language::Fr => "Équipage, contrats, SOS et pings deviennent des fenêtres indépendantes déplaçables.",
            Language::En => "Crew, contracts, SOS, and quick pings render as independently draggable windows.",
        }
        .into(),
        overlay_reset_tiles_btn: match lang {
            Language::De => "Kachel-Positionen zurücksetzen",
            Language::Fr => "Réinitialiser les positions",
            Language::En => "Reset tile positions",
        }
        .into(),
        btn_defaults: tr.settings_reset.into(),
        btn_close: btn_close.into(),
        btn_save: btn_save.into(),
        saved_confirmation: saved_confirmation.into(),
        preview_title: tr.settings_preview_title.into(),
        preview_playing: preview_playing.into(),
        preview_live_badge: preview_live_badge.into(),
        preview_example_badge: preview_example_badge.into(),
        preview_scenario_label: tr.preview_scenario_label.into(),
        preview_use_live: preview_use_live.into(),
        preview_tel_connected: tr.conn_status_connected.into(),
        preview_tel_connecting: tr.conn_status_connecting.into(),
        preview_tel_disabled: tr.conn_status_disabled.into(),
        preview_tel_no_pass: tr.conn_status_missing_pass.into(),
        rp_title: "Discord Rich Presence".into(),
        rp_enable_label: match lang {
            Language::De => "Discord Rich Presence aktivieren",
            Language::Fr => "Activer Discord Rich Presence",
            Language::En => "Enable Discord Rich Presence",
        }
        .into(),
        rp_enable_desc: match lang {
            Language::De => "Zeigt deinen aktuellen Star-Citizen-Status (System, Ort, Schiff, Aktivität) in deinem Discord-Profil an.",
            Language::Fr => "Affiche votre statut Star Citizen actuel (système, lieu, vaisseau, activité) sur votre profil Discord.",
            Language::En => "Displays your current Star Citizen status (system, location, ship, activity) on your Discord profile.",
        }
        .into(),
        rp_disabled_hint: match lang {
            Language::De => "Discord Rich Presence ist deaktiviert. Es wird keine Verbindung zu Discord hergestellt – alle anderen Funktionen (Dashboard, Telemetrie, Bilanz, Blueprints, Sync & Overlay) bleiben aktiv.",
            Language::Fr => "Discord Rich Presence est désactivée. Aucune connexion à Discord n'est établie — toutes les autres fonctions (Tableau de bord, Télémétrie, Bilan, Plans, Synchro & Overlay) restent actives.",
            Language::En => "Discord Rich Presence is disabled. No connection to Discord will be made — all other features (Dashboard, Telemetry, Ledger, Blueprints, Sync & Overlay) remain active.",
        }
        .into(),
        rp_optout_notice_text: match lang {
            Language::De => "Neu: Discord Rich Presence lässt sich jetzt deaktivieren, falls du es nicht benötigst (bleibt für deine bestehende Installation vorerst aktiv).",
            Language::Fr => "Nouveau : Discord Rich Presence peut désormais être désactivée si vous n'en avez pas besoin (conservée active pour votre installation existante).",
            Language::En => "New: Discord Rich Presence can now be disabled if you don't need it (kept active for your existing installation).",
        }
        .into(),
        rp_optout_btn_disable: match lang {
            Language::De => "Deaktivieren",
            Language::Fr => "Désactiver",
            Language::En => "Disable",
        }
        .into(),
        rp_optout_btn_dismiss: match lang {
            Language::De => "Verstanden",
            Language::Fr => "Compris",
            Language::En => "Got it",
        }
        .into(),
        presets_title: tr.layout_presets_title.into(),
        preset_standard: tr.preset_standard.into(),
        preset_compact: tr.preset_compact.into(),
        preset_detailed: tr.preset_detailed.into(),
        preset_streamer: tr.preset_streamer.into(),
        preset_custom: tr.preset_custom.into(),
        blocks_title: tr.layout_available_title.into(),
        blocks_hint: blocks_hint.into(),
        line1_title: tr.layout_line1_title.into(),
        line2_title: tr.layout_line2_title.into(),
        hidden_title: hidden_title.into(),
        empty_slot_hint: empty_slot_hint.into(),
        btn_to_l1: btn_to_l1.into(),
        btn_to_l2: btn_to_l2.into(),
        btn_add_l1: btn_add_l1.into(),
        btn_add_l2: btn_add_l2.into(),
        gate_disabled_hint: gate_disabled_hint.into(),
        style_title: tr.layout_style_title.into(),
        separator_label: tr.layout_separator_label.into(),
        loc_detail_label: tr.layout_loc_detail_label.into(),
        loc_short: tr.layout_loc_short.into(),
        loc_full: tr.layout_loc_full.into(),
        unknown_vehicle_label: tr.layout_unknown_vehicle_label.into(),
        unknown_vehicle_fallback: tr.layout_unknown_vehicle_fallback.into(),
        unknown_vehicle_hide: tr.layout_unknown_vehicle_hide.into(),
        large_img_label: tr.layout_large_img_label.into(),
        large_txt_label: tr.layout_large_txt_label.into(),
        small_img_label: tr.layout_small_img_label.into(),
        small_txt_label: tr.layout_small_txt_label.into(),
        timer_label: tr.layout_timer_label.into(),
        use_telemetry_label: tr.settings_use_telemetry_label.into(),
        use_telemetry_desc: tr.settings_use_telemetry_desc.into(),
        tel_source_label: tr.tel_source_label.into(),
        tel_source_local: tr.tel_source_local.into(),
        tel_source_remote: tr.tel_source_remote.into(),
        host_label: tr.tel_host_label.into(),
        host_placeholder: tr.tel_host_placeholder.into(),
        remote_guide_title: tr.tel_remote_guide_title.into(),
        remote_guide_step1: tr.tel_remote_guide_step1.into(),
        remote_guide_step2: tr.tel_remote_guide_step2.into(),
        remote_guide_step3: tr.tel_remote_guide_step3.into(),
        remote_guide_step4: tr.tel_remote_guide_step4.into(),
        remote_security_warning: tr.tel_remote_security_warning.into(),
        passphrase_title: tr.passphrase_card_title.into(),
        passphrase_guide: tr.passphrase_guide.into(),
        passphrase_label: tr.passphrase_label.into(),
        passphrase_placeholder: passphrase_placeholder.into(),
        passphrase_show: tr.passphrase_show.into(),
        passphrase_hide: tr.passphrase_hide.into(),
        passphrase_clear: tr.passphrase_clear.into(),
        passphrase_saved: tr.passphrase_saved_hint.into(),
        port_label: tr.passphrase_port_label.into(),
        test_btn: tr.passphrase_test_btn.into(),
        testing_btn: tr.passphrase_testing.into(),
        cfg_title: tr.tel_setup_title.into(),
        cfg_no_channels: tr.tel_setup_no_channels.into(),
        cfg_apply_btn: tr.tel_setup_apply_btn.into(),
        cfg_refresh_btn: tr.tel_setup_refresh_btn.into(),
        cfg_applied_hint: tr.tel_setup_applied_hint.into(),
        privacy_title: tr.settings_tab_privacy.into(),
        privacy_subtitle: privacy_subtitle.into(),
        privacy_rp_disabled_hint: match lang {
            Language::De => "Hinweis: Discord Rich Presence ist derzeit deaktiviert. Diese Filter greifen erst, sobald Rich Presence unter Einstellungen → Rich Presence aktiviert wird.",
            Language::Fr => "Remarque : Discord Rich Presence est actuellement désactivée. Ces filtres ne s'appliquent qu'une fois Rich Presence activée dans Paramètres → Rich Presence.",
            Language::En => "Note: Discord Rich Presence is currently disabled. These filters only take effect once Rich Presence is enabled in Settings → Rich Presence.",
        }
        .into(),
        general_title: tr.settings_tab_general.into(),
        lang_label: tr.settings_lang_label.into(),
        lang_desc: tr.settings_lang_desc.into(),
        env_label: tr.settings_env_label.into(),
        env_desc: tr.settings_env_desc.into(),
        dirs_title: tr.settings_dirs_label.into(),
        dirs_desc: tr.settings_dirs_desc.into(),
        dirs_example: tr.settings_dirs_example.into(),
        dirs_auto_detect: tr.settings_dirs_auto_detect.into(),
        dirs_add: tr.settings_dirs_add.into(),
        dirs_empty: tr.settings_dirs_empty.into(),
        require_process_label: tr.tray_require_process.into(),
        require_process_desc: tr.settings_require_process_desc.into(),
        autostart_label: tr.tray_autostart.into(),
        autostart_desc: tr.settings_autostart_desc.into(),
        about_title: about_title.into(),
        about_license: about_license.into(),
        update_check_btn: tr.tray_check_updates.into(),
        update_checking_btn: match lang {
            Language::De => "Suche nach Updates...",
            Language::Fr => "Recherche en cours...",
            Language::En => "Checking for updates...",
        }
        .into(),
        step1_label: tr.onboarding_step1.into(),
        step2_label: tr.onboarding_step2.into(),
        step3_label: tr.onboarding_step3.into(),
        btn_back: tr.onboarding_back.into(),
        btn_next: tr.onboarding_next.into(),
        btn_finish: tr.onboarding_finish.into(),
        skip_telemetry_hint: tr.onboarding_skip_telemetry.into(),
        ob_tel_guide_title: match lang {
            Language::De => "So aktivierst du Live-Telemetrie im Spiel",
            Language::Fr => "Activer la télémétrie en direct dans le jeu",
            Language::En => "How to enable Live Telemetry in-game",
        }
        .into(),
        ob_tel_guide_step1: match lang {
            Language::De => "Öffne in Star Citizen: Options → Comms, FOIP, VR & Head Tracking und scrolle ganz nach unten.",
            Language::Fr => "Dans Star Citizen, ouvrez Options → Comms, FOIP, VR & Head Tracking et descendez tout en bas.",
            Language::En => "In Star Citizen, open Options → Comms, FOIP, VR & Head Tracking and scroll to the bottom.",
        }
        .into(),
        ob_tel_guide_step2: match lang {
            Language::De => "Stelle «Game Telemetry» auf Yes (optional: «Game Telemetry Debug Info» für Server-FPS & Ping).",
            Language::Fr => "Réglez «Game Telemetry» sur Yes (optionnel : «Game Telemetry Debug Info» pour les FPS serveur & le ping).",
            Language::En => "Set «Game Telemetry» to Yes (optional: enable «Game Telemetry Debug Info» for Server FPS & Ping).",
        }
        .into(),
        ob_tel_guide_step3: match lang {
            Language::De => "Klicke auf «Game Telemetry Passphrase», um deine persönliche Passphrase zu kopieren.",
            Language::Fr => "Cliquez sur «Game Telemetry Passphrase» pour copier votre phrase secrète.",
            Language::En => "Click «Game Telemetry Passphrase» to copy your personal passphrase to the clipboard.",
        }
        .into(),
        ob_tel_guide_step4: match lang {
            Language::De => "Füge sie unten ein und klicke auf «Verbindung testen» (keine user.cfg erforderlich).",
            Language::Fr => "Collez-la ci-dessous et cliquez sur «Tester la connexion» (aucun fichier user.cfg requis).",
            Language::En => "Paste it below and click «Test Connection» (no user.cfg changes required).",
        }
        .into(),
        ob_alerts_tip_title: match lang {
            Language::De => "Tipp: Automatische Notrufe (Downed Alerts / SOS)",
            Language::Fr => "Astuce : Alertes automatiques (SOS)",
            Language::En => "Tip: Automatic Distress Alerts (Downed / SOS)",
        }
        .into(),
        ob_alerts_tip_body: match lang {
            Language::De => "Mit aktiver Live-Telemetrie kannst du unter Einstellungen → Notrufe (SOS) ein Popup bei Bewusstlosigkeit einrichten – inkl. Discord-Webhooks, Custom HTTP API oder Medrunners.",
            Language::Fr => "Avec la télémétrie active, configurez dans Paramètres → Alertes (SOS) une fenêtre d'urgence en cas d'inconscience (webhooks Discord, API HTTP ou Medrunners).",
            Language::En => "With Live Telemetry enabled, you can configure an incapacitated distress popup in Settings → Alerts (SOS) for Discord Webhooks, Custom HTTP APIs, or Medrunners.",
        }
        .into(),
        ob_rp_enable_label: match lang {
            Language::De => "Discord Rich Presence aktivieren?",
            Language::Fr => "Activer Discord Rich Presence ?",
            Language::En => "Enable Discord Rich Presence?",
        }
        .into(),
        ob_rp_enable_desc: match lang {
            Language::De => "Möchtest du deinen Star-Citizen-Status live in deinem Discord-Profil anzeigen? Standardmäßig aus – jederzeit unter Einstellungen → Rich Presence änderbar.",
            Language::Fr => "Souhaitez-vous afficher votre statut Star Citizen en direct sur votre profil Discord ? Désactivé par défaut — modifiable à tout moment dans Paramètres → Rich Presence.",
            Language::En => "Would you like to show your Star Citizen status live on your Discord profile? Off by default — can be changed anytime in Settings → Rich Presence.",
        }
        .into(),
        alerts_title: match lang {
            Language::De => "Automatische Notrufe (Downed Alerts)",
            Language::Fr => "Alertes automatiques (Inconscient)",
            Language::En => "Automatic Distress Alerts (Downed)",
        }
        .into(),
        alerts_desc: match lang {
            Language::De => "Öffnet ein eigenes Always-on-Top-Fenster, sobald du im Spiel bewusstlos wirst, um schnell einen Notruf zu senden. Für beste Darstellung Star Citizen im Borderless-Modus spielen.",
            Language::Fr => "Ouvre une fenêtre dédiée toujours au premier plan dès que vous êtes inconscient afin d'envoyer un SOS. Jouez en mode fenêtré sans bordure pour un affichage optimal.",
            Language::En => "Opens a dedicated always-on-top window when you become incapacitated to quickly send a distress beacon. Play Star Citizen in Borderless Windowed mode for best visibility.",
        }
        .into(),
        alerts_enable_label: match lang {
            Language::De => "Downed-Notruf-Popup aktivieren",
            Language::Fr => "Activer la fenêtre d'alerte SOS",
            Language::En => "Enable Downed Alert popup",
        }
        .into(),
        alerts_enable_desc: match lang {
            Language::De => "Erkennt über die Telemetrie, wenn du bewusstlos (incapacitated) wirst.",
            Language::Fr => "Détecte via la télémétrie lorsque vous devenez inconscient.",
            Language::En => "Detects via telemetry when you become incapacitated.",
        }
        .into(),
        alerts_pu_only_label: match lang {
            Language::De => "Nur im Persistent Universe auslösen",
            Language::Fr => "Uniquement dans l'Univers Persistant",
            Language::En => "Only trigger in Persistent Universe",
        }
        .into(),
        alerts_pu_only_desc: match lang {
            Language::De => "Ignoriert Arena Commander, damit dort keine ungewollten Popups erscheinen.",
            Language::Fr => "Ignore Arena Commander pour éviter les popups indésirables.",
            Language::En => "Ignores Arena Commander to avoid unwanted popups.",
        }
        .into(),
        alerts_resolve_label: match lang {
            Language::De => "Notruf bei Tod / Wiederbelebung aufheben",
            Language::Fr => "Annuler l'alerte si mort / réanimé",
            Language::En => "Resolve alert on death / revive",
        }
        .into(),
        alerts_resolve_desc: match lang {
            Language::De => "Entfernt das Discord-Embed (mit Hinweis) bzw. sendet ein Resolved-Event, wenn du stirbst oder geheilt wirst.",
            Language::Fr => "Supprime l'embed Discord (avec note) ou envoie un événement résolu si vous mourez ou êtes réanimé.",
            Language::En => "Replaces the Discord embed with a status notice and sends a resolved event when you die or are revived.",
        }
        .into(),
        alerts_data_title: match lang {
            Language::De => "Mitgesendete Telemetrie-Daten",
            Language::Fr => "Données de télémétrie incluses",
            Language::En => "Included Telemetry Data",
        }
        .into(),
        alerts_inc_shard: match lang {
            Language::De => "Region & Shard",
            Language::Fr => "Région & Shard",
            Language::En => "Region & Shard",
        }
        .into(),
        alerts_inc_cs: "CrimeStat".into(),
        alerts_inc_env: match lang {
            Language::De => "Umgebung / O2",
            Language::Fr => "Environnement / O2",
            Language::En => "Environment / O2",
        }
        .into(),
        alerts_inc_contract: match lang {
            Language::De => "Aktive Mission",
            Language::Fr => "Mission active",
            Language::En => "Active Contract",
        }
        .into(),
        alerts_endpoints_title: match lang {
            Language::De => "Konfigurierte Endpunkte",
            Language::Fr => "Destinations configurées",
            Language::En => "Configured Endpoints",
        }
        .into(),
        alerts_endpoints_empty: match lang {
            Language::De => "Noch keine Endpunkte angelegt. Füge unten einen Discord-Webhook, eine eigene Orga-API oder Medrunners hinzu.",
            Language::Fr => "Aucune destination configurée. Ajoutez un webhook Discord, une API personnalisée ou Medrunners ci-dessous.",
            Language::En => "No endpoints configured yet. Add a Discord webhook, custom org API, or Medrunners below.",
        }
        .into(),
        alerts_add_discord: "+ Discord Webhook".into(),
        alerts_add_http: "+ Custom HTTP API".into(),
        alerts_add_medrunners: "+ Medrunners (Portal)".into(),
        alerts_btn_preview_popup: match lang {
            Language::De => "Popup testen",
            Language::Fr => "Tester le popup",
            Language::En => "Test Popup",
        }
        .into(),
        alerts_ep_name: match lang {
            Language::De => "Name",
            Language::Fr => "Nom",
            Language::En => "Name",
        }
        .into(),
        alerts_ep_kind: match lang {
            Language::De => "Typ",
            Language::Fr => "Type",
            Language::En => "Type",
        }
        .into(),
        alerts_ep_url_webhook: match lang {
            Language::De => "Webhook / API URL (verschlüsselt gespeichert)",
            Language::Fr => "URL Webhook / API (stockée chiffrée)",
            Language::En => "Webhook / API URL (stored encrypted)",
        }
        .into(),
        alerts_ep_url_portal: match lang {
            Language::De => "Web-Portal URL (wird im Browser geöffnet)",
            Language::Fr => "URL du portail Web (ouvert dans le navigateur)",
            Language::En => "Web Portal URL (opened in browser)",
        }
        .into(),
        alerts_ep_mention: match lang {
            Language::De => "Discord Mention (optional)",
            Language::Fr => "Mention Discord (optionnel)",
            Language::En => "Discord Mention (optional)",
        }
        .into(),
        alerts_ep_auth: match lang {
            Language::De => "Authorization-Header (optional, verschlüsselt)",
            Language::Fr => "En-tête Authorization (optionnel, chiffré)",
            Language::En => "Authorization Header (optional, encrypted)",
        }
        .into(),
        alerts_ep_enabled: match lang {
            Language::De => "Aktiv",
            Language::Fr => "Actif",
            Language::En => "Enabled",
        }
        .into(),
        alerts_ep_default: match lang {
            Language::De => "Standardmäßig vorausgewählt",
            Language::Fr => "Sélectionné par défaut",
            Language::En => "Pre-selected by default",
        }
        .into(),
        alerts_ep_test: match lang {
            Language::De => "Test senden",
            Language::Fr => "Envoyer un test",
            Language::En => "Send Test",
        }
        .into(),
        alerts_ep_delete: match lang {
            Language::De => "Löschen",
            Language::Fr => "Supprimer",
            Language::En => "Delete",
        }
        .into(),
        alerts_secret_hint: match lang {
            Language::De => "Webhook-URLs und Auth-Tokens werden Windows-DPAPI-verschlüsselt gespeichert und landen niemals im Klartext in der config.toml. API-Payload-Doku: docs/ALERT_API.md.",
            Language::Fr => "Les URLs webhook et jetons sont chiffrés via Windows DPAPI et ne sont jamais enregistrés en clair dans config.toml. Doc API : docs/ALERT_API.md.",
            Language::En => "Webhook URLs and auth tokens are encrypted via Windows DPAPI and never stored in plain text in config.toml. API payload docs: docs/ALERT_API.md.",
        }
        .into(),
        bp_title: match lang {
            Language::De => "Blueprint-Erkennung & Externe API (Optional)",
            Language::Fr => "Détection de plans & API externe (Optionnel)",
            Language::En => "Blueprint Detection & External API (Optional)",
        }
        .into(),
        bp_desc: match lang {
            Language::De => "Erkennt erhaltene Blueprints automatisch aus dem Star Citizen Game.log und protokolliert sie lokal.",
            Language::Fr => "Détecte automatiquement les plans reçus depuis Game.log et les enregistre localement.",
            Language::En => "Automatically detects received blueprints from Star Citizen's Game.log and logs them locally.",
        }
        .into(),
        bp_history_title: match lang {
            Language::De => "Erhaltene Blueprints",
            Language::Fr => "Plans reçus",
            Language::En => "Received Blueprints",
        }
        .into(),
        bp_history_empty: match lang {
            Language::De => "Noch keine Blueprints erkannt. Sobald du im Spiel einen Blueprint erhältst, erscheint er automatisch hier.",
            Language::Fr => "Aucun plan détecté pour le moment. Dès que vous recevez un plan en jeu, il apparaîtra ici.",
            Language::En => "No blueprints detected yet. As soon as you receive a blueprint in-game, it will appear here automatically.",
        }
        .into(),
        bp_btn_refresh: match lang {
            Language::De => "Aktualisieren",
            Language::Fr => "Actualiser",
            Language::En => "Refresh",
        }
        .into(),
        bp_btn_clear: match lang {
            Language::De => "Verlauf leeren",
            Language::Fr => "Vider",
            Language::En => "Clear",
        }
        .into(),
        bp_sent_badge: match lang {
            Language::De => "API gesendet",
            Language::Fr => "API envoyée",
            Language::En => "API sent",
        }
        .into(),
        bp_enable_label: match lang {
            Language::De => "Blueprint-Erkennung aktivieren",
            Language::Fr => "Activer la détection de plans",
            Language::En => "Enable Blueprint Detection",
        }
        .into(),
        bp_enable_desc: match lang {
            Language::De => "Überwacht das Game.log auf neue Blueprint-Drops und speichert sie dauerhaft in der Nachrichten-Liste.",
            Language::Fr => "Surveille Game.log pour les nouveaux plans et les conserve dans la liste locale.",
            Language::En => "Watches Game.log for new blueprint drops and persists them in the local list.",
        }
        .into(),
        bp_api_enable_label: match lang {
            Language::De => "Automatisch an externe API senden (Freiwillig / Opt-in)",
            Language::Fr => "Envoyer automatiquement à une API externe (Opt-in)",
            Language::En => "Automatically send to external API (Optional / Opt-in)",
        }
        .into(),
        bp_api_enable_desc: match lang {
            Language::De => "Sendet nur neu erkannte Live-Blueprints an aktivierte Endpunkte. Historische Log-Einträge beim Start werden nicht erneut gesendet.",
            Language::Fr => "Envoie uniquement les nouveaux plans en direct aux destinations actives. L'historique au démarrage n'est jamais renvoyé.",
            Language::En => "Sends only newly detected live blueprints to enabled endpoints. Historical log entries on startup are never re-sent.",
        }
        .into(),
        bp_data_title: match lang {
            Language::De => "Optionale Zusatzdaten für API-Payloads",
            Language::Fr => "Données supplémentaires optionnelles pour l'API",
            Language::En => "Optional extra fields for API payloads",
        }
        .into(),
        bp_inc_player: match lang {
            Language::De => "Spielername",
            Language::Fr => "Nom du joueur",
            Language::En => "Player Name",
        }
        .into(),
        bp_inc_location: match lang {
            Language::De => "System / Ort",
            Language::Fr => "Système / Lieu",
            Language::En => "System / Location",
        }
        .into(),
        bp_inc_shard: match lang {
            Language::De => "Shard / Region",
            Language::Fr => "Shard / Région",
            Language::En => "Shard / Region",
        }
        .into(),
        bp_endpoints_title: match lang {
            Language::De => "Externe API-Endpunkte",
            Language::Fr => "Destinations API externes",
            Language::En => "External API Endpoints",
        }
        .into(),
        bp_endpoints_empty: match lang {
            Language::De => "Noch kein Endpunkt konfiguriert. Füge optional einen Discord-Webhook oder eine eigene HTTP-API hinzu.",
            Language::Fr => "Aucune destination configurée. Ajoutez un webhook Discord ou votre propre API HTTP si souhaité.",
            Language::En => "No endpoints configured yet. Optionally add a Discord webhook or your own custom HTTP API.",
        }
        .into(),
        bp_secret_hint: match lang {
            Language::De => "URLs und Auth-Header werden Windows-DPAPI-verschlüsselt in blueprint_secrets.cred gespeichert (niemals im Klartext in der config.toml). API-Payload-Doku: docs/BLUEPRINT_API.md.",
            Language::Fr => "Les URLs et en-têtes Auth sont chiffrés via Windows DPAPI dans blueprint_secrets.cred (jamais en clair dans config.toml). Doc API : docs/BLUEPRINT_API.md.",
            Language::En => "URLs and auth headers are encrypted via Windows DPAPI in blueprint_secrets.cred (never stored in plain text in config.toml). API payload docs: docs/BLUEPRINT_API.md.",
        }
        .into(),
        bp_add_discord: match lang {
            Language::De => "+ Discord Webhook",
            Language::Fr => "+ Webhook Discord",
            Language::En => "+ Discord Webhook",
        }
        .into(),
        bp_add_http: match lang {
            Language::De => "+ Custom HTTP API",
            Language::Fr => "+ API HTTP personnalisée",
            Language::En => "+ Custom HTTP API",
        }
        .into(),
        bp_ep_test: match lang {
            Language::De => "Test-Blueprint senden",
            Language::Fr => "Envoyer un test",
            Language::En => "Send Test Blueprint",
        }
        .into(),
        bp_btn_details: match lang {
            Language::De => "Zutaten & Infos",
            Language::Fr => "Recette & Infos",
            Language::En => "Recipe & Info",
        }
        .into(),
        bp_btn_hide_details: match lang {
            Language::De => "Ausblenden",
            Language::Fr => "Masquer",
            Language::En => "Hide",
        }
        .into(),
        bp_btn_copy: match lang {
            Language::De => "Kopieren",
            Language::Fr => "Copier",
            Language::En => "Copy",
        }
        .into(),
        bp_btn_retry: match lang {
            Language::De => "Erneut laden",
            Language::Fr => "Réessayer",
            Language::En => "Retry",
        }
        .into(),
        bp_lookup_loading: match lang {
            Language::De => "Lade Crafting-Daten von Star Citizen Wiki API...",
            Language::Fr => "Chargement des données depuis Star Citizen Wiki API...",
            Language::En => "Loading crafting data from Star Citizen Wiki API...",
        }
        .into(),
        bp_lookup_not_found: match lang {
            Language::De => "Kein Rezept in der Star Citizen Wiki DB gefunden. Nutze die Links unten für die manuelle Suche.",
            Language::Fr => "Aucune recette trouvée dans Star Citizen Wiki DB. Utilisez les liens ci-dessous pour chercher manuellement.",
            Language::En => "No recipe found in Star Citizen Wiki DB. Use the links below to search manually.",
        }
        .into(),
        bp_lookup_error_prefix: match lang {
            Language::De => "Abfrage fehlgeschlagen: ",
            Language::Fr => "Échec de la requête : ",
            Language::En => "Lookup failed: ",
        }
        .into(),
        bp_label_ingredients: match lang {
            Language::De => "Benötigte Materialien",
            Language::Fr => "Matériaux requis",
            Language::En => "Required Materials",
        }
        .into(),
        bp_label_craft_time: match lang {
            Language::De => "Herstellungszeit",
            Language::Fr => "Temps de fabrication",
            Language::En => "Craft Time",
        }
        .into(),
        bp_label_dismantle: match lang {
            Language::De => "Zerlegung",
            Language::Fr => "Démontage",
            Language::En => "Dismantle",
        }
        .into(),
        bp_label_links: match lang {
            Language::De => "Info-Seiten",
            Language::Fr => "Pages d'info",
            Language::En => "Info Pages",
        }
        .into(),
        bp_link_wiki_db: "SC Wiki DB".into(),
        bp_link_sc_tools: "Star Citizen Tools".into(),
        bp_link_scmdb: "SCMDB".into(),
        bp_btn_loading: match lang {
            Language::De => "Lädt...",
            Language::Fr => "Chargement...",
            Language::En => "Loading...",
        }
        .into(),
        bp_recipe_heading: match lang {
            Language::De => "CRAFTING-REZEPT & CHARGEN-RECHNER",
            Language::Fr => "RECETTE & CALCULATEUR DE LOT",
            Language::En => "CRAFTING RECIPE & BATCH CALCULATOR",
        }
        .into(),
        bp_batch_label: match lang {
            Language::De => "Menge:",
            Language::Fr => "Lot :",
            Language::En => "Batch:",
        }
        .into(),
        bp_total_time_label: match lang {
            Language::De => "Gesamtzeit",
            Language::Fr => "Temps total",
            Language::En => "Total Time",
        }
        .into(),
        bp_output_label: match lang {
            Language::De => "Ergebnis:",
            Language::Fr => "Résultat :",
            Language::En => "Output:",
        }
        .into(),
        bp_col_material: match lang {
            Language::De => "Material",
            Language::Fr => "Matériau",
            Language::En => "Material",
        }
        .into(),
        bp_col_slot: match lang {
            Language::De => "Baugruppen-Slot",
            Language::Fr => "Emplacement",
            Language::En => "Assembly Slot",
        }
        .into(),
        bp_col_locations: match lang {
            Language::De => "Fundorte",
            Language::Fr => "Lieux",
            Language::En => "Locations",
        }
        .into(),
        bp_col_single: "1×".into(),
        bp_col_total: match lang {
            Language::De => "Gesamt",
            Language::Fr => "Total",
            Language::En => "Total",
        }
        .into(),
        bp_locations_loading: match lang {
            Language::De => "Lade...",
            Language::Fr => "Chargement...",
            Language::En => "Loading...",
        }
        .into(),
        bp_quality_heading: match lang {
            Language::De => "QUALITÄTS-SIMULATOR (0-1000)",
            Language::Fr => "SIMULATEUR DE QUALITÉ (0-1000)",
            Language::En => "QUALITY SIMULATOR (0-1000)",
        }
        .into(),
        bp_preset_min: "Minimal (0)".into(),
        bp_preset_std: "Standard (500)".into(),
        bp_preset_max: match lang {
            Language::De => "Makellos (1000)",
            Language::Fr => "Parfait (1000)",
            Language::En => "Flawless (1000)",
        }
        .into(),
        bp_slot_fixed_hint: match lang {
            Language::De => "Fester Slot (keine Qualitäts-Skalierung)",
            Language::Fr => "Emplacement fixe (sans bonus de qualité)",
            Language::En => "Fixed slot (no quality scaling)",
        }
        .into(),
        bp_total_impact_label: match lang {
            Language::De => "Gesamt-Auswirkung auf Gegenstand",
            Language::Fr => "Impact total sur l'objet",
            Language::En => "Combined Item Impact",
        }
        .into(),
        dash_title: "Dashboard".into(),
        dash_subtitle: match lang {
            Language::De => "Live-Status, Telemetrie und aktuelle Nachrichten",
            Language::Fr => "Statut en direct, télémétrie et messages récents",
            Language::En => "Live status, telemetry, and recent messages",
        }
        .into(),
        dash_rpc_active: match lang {
            Language::De => "Discord aktiv",
            Language::Fr => "Discord actif",
            Language::En => "Discord Active",
        }
        .into(),
        dash_rpc_paused: match lang {
            Language::De => "Discord pausiert",
            Language::Fr => "Discord en pause",
            Language::En => "Discord Paused",
        }
        .into(),
        dash_rpc_disabled: match lang {
            Language::De => "Rich Presence aus",
            Language::Fr => "Rich Presence désactivée",
            Language::En => "Rich Presence Off",
        }
        .into(),
        dash_btn_pause: match lang {
            Language::De => "Pausieren",
            Language::Fr => "Mettre en pause",
            Language::En => "Pause",
        }
        .into(),
        dash_btn_resume: match lang {
            Language::De => "Fortsetzen",
            Language::Fr => "Reprendre",
            Language::En => "Resume",
        }
        .into(),
        dash_btn_rp_settings: match lang {
            Language::De => "Rich Presence…",
            Language::Fr => "Rich Presence…",
            Language::En => "Rich Presence…",
        }
        .into(),
        dash_card_loc_title: match lang {
            Language::De => "Ort & Sitzung",
            Language::Fr => "Position & Session",
            Language::En => "Location & Session",
        }
        .into(),
        dash_label_mode: match lang {
            Language::De => "Spielmodus",
            Language::Fr => "Mode de jeu",
            Language::En => "Game Mode",
        }
        .into(),
        dash_label_location: match lang {
            Language::De => "System & Ort",
            Language::Fr => "Système & Lieu",
            Language::En => "System & Location",
        }
        .into(),
        dash_label_server: match lang {
            Language::De => "Server / Region",
            Language::Fr => "Serveur / Région",
            Language::En => "Server / Region",
        }
        .into(),
        dash_card_ship_title: match lang {
            Language::De => "Schiff & Status",
            Language::Fr => "Vaisseau & Statut",
            Language::En => "Ship & Status",
        }
        .into(),
        dash_label_ship: match lang {
            Language::De => "Schiff / Fahrzeug",
            Language::Fr => "Vaisseau / Véhicule",
            Language::En => "Ship / Vehicle",
        }
        .into(),
        dash_label_activity: match lang {
            Language::De => "Aktivität / Rolle",
            Language::Fr => "Activité / Rôle",
            Language::En => "Activity / Role",
        }
        .into(),
        dash_label_status: match lang {
            Language::De => "Telemetrie-Details",
            Language::Fr => "Détails télémétrie",
            Language::En => "Telemetry Details",
        }
        .into(),
        dash_card_discord_title: match lang {
            Language::De => "Aktive Discord Rich Presence",
            Language::Fr => "Discord Rich Presence active",
            Language::En => "Active Discord Rich Presence",
        }
        .into(),
        dash_card_bp_title: match lang {
            Language::De => "Neueste Blueprints",
            Language::Fr => "Derniers plans reçus",
            Language::En => "Recent Blueprints",
        }
        .into(),
        dash_btn_all_bp: match lang {
            Language::De => "Alle anzeigen →",
            Language::Fr => "Tout voir →",
            Language::En => "View All →",
        }
        .into(),
        dash_bp_empty: match lang {
            Language::De => "Noch keine Blueprints empfangen. Neue Drops erscheinen automatisch hier.",
            Language::Fr => "Aucun plan reçu pour l'instant. Les nouveaux apparaîtront ici.",
            Language::En => "No blueprints received yet. New drops will appear here automatically.",
        }
        .into(),
        ledger_title: match lang {
            Language::De => "Bilanz",
            Language::Fr => "Bilan",
            Language::En => "Ledger",
        }
        .into(),
        ledger_subtitle: match lang {
            Language::De => "Einnahmen, Ausgaben und Vermögensentwicklung aus der Live-Telemetrie.",
            Language::Fr => "Revenus, dépenses et évolution du solde issus de la télémétrie en direct.",
            Language::En => "Income, expenses, and balance history tracked from live telemetry.",
        }
        .into(),
        ledger_tf_session: match lang {
            Language::De => "Session",
            Language::Fr => "Session",
            Language::En => "Session",
        }
        .into(),
        ledger_tf_7d: match lang {
            Language::De => "7 Tage",
            Language::Fr => "7 jours",
            Language::En => "7 Days",
        }
        .into(),
        ledger_tf_30d: match lang {
            Language::De => "30 Tage",
            Language::Fr => "30 jours",
            Language::En => "30 Days",
        }
        .into(),
        ledger_tf_all: match lang {
            Language::De => "Alle",
            Language::Fr => "Tout",
            Language::En => "All",
        }
        .into(),
        ledger_btn_refresh: match lang {
            Language::De => "Aktualisieren",
            Language::Fr => "Actualiser",
            Language::En => "Refresh",
        }
        .into(),
        ledger_btn_reset: match lang {
            Language::De => "Zurücksetzen",
            Language::Fr => "Réinitialiser",
            Language::En => "Reset",
        }
        .into(),
        ledger_btn_reset_confirm: match lang {
            Language::De => "Wirklich löschen?",
            Language::Fr => "Confirmer ?",
            Language::En => "Confirm reset?",
        }
        .into(),
        ledger_btn_setup_tel: match lang {
            Language::De => "Telemetrie einrichten",
            Language::Fr => "Configurer la télémétrie",
            Language::En => "Configure Telemetry",
        }
        .into(),
        ledger_empty_no_tel_title: match lang {
            Language::De => "Live-Telemetrie erforderlich",
            Language::Fr => "Télémétrie en direct requise",
            Language::En => "Live Telemetry Required",
        }
        .into(),
        ledger_empty_no_tel_body: match lang {
            Language::De => "Die Bilanz erfasst Kontostandsänderungen ausschließlich über die offizielle Star-Citizen-Telemetrie. Aktiviere sie in den Einstellungen und hinterlege deine Passphrase.",
            Language::Fr => "Le bilan suit les variations de solde uniquement via la télémétrie officielle de Star Citizen. Activez-la dans les paramètres avec votre phrase secrète.",
            Language::En => "The ledger tracks balance changes exclusively via official Star Citizen telemetry. Enable it in Settings and add your passphrase to start recording.",
        }
        .into(),
        ledger_empty_waiting_title: match lang {
            Language::De => "Noch keine Einträge in dieser Umgebung",
            Language::Fr => "Aucune donnée pour cet environnement",
            Language::En => "No Entries for This Environment Yet",
        }
        .into(),
        ledger_empty_waiting_body: match lang {
            Language::De => "Die Aufzeichnung startet automatisch, sobald du mit CitizenLink im Persistent Universe geladen bist und die Live-Telemetrie einen Kontostand sendet.",
            Language::Fr => "L'enregistrement démarre automatiquement dès que vous entrez dans l'Univers Persistant avec CitizenLink actif.",
            Language::En => "Recording starts automatically as soon as you load into the Persistent Universe with CitizenLink running and telemetry connected.",
        }
        .into(),
        ledger_current_balance: match lang {
            Language::De => "Aktueller Kontostand",
            Language::Fr => "Solde actuel",
            Language::En => "Current Balance",
        }
        .into(),
        ledger_net_period: match lang {
            Language::De => "Netto im Zeitraum",
            Language::Fr => "Net sur la période",
            Language::En => "Net in period",
        }
        .into(),
        ledger_income: match lang {
            Language::De => "Einnahmen",
            Language::Fr => "Revenus",
            Language::En => "Income",
        }
        .into(),
        ledger_expense: match lang {
            Language::De => "Ausgaben",
            Language::Fr => "Dépenses",
            Language::En => "Expenses",
        }
        .into(),
        ledger_offline_note: match lang {
            Language::De => "Offline-Änderung",
            Language::Fr => "Variation hors ligne",
            Language::En => "Offline change",
        }
        .into(),
        ledger_chart_offline_legend: match lang {
            Language::De => "Offline-Sprung",
            Language::Fr => "Saut hors ligne",
            Language::En => "Offline jump",
        }
        .into(),
        ledger_sessions_title: match lang {
            Language::De => "Einnahmen & Ausgaben pro Session",
            Language::Fr => "Revenus et dépenses par session",
            Language::En => "Income & Expenses per Session",
        }
        .into(),
        ledger_sessions_empty: match lang {
            Language::De => "Keine Sessions im gewählten Zeitraum.",
            Language::Fr => "Aucune session sur cette période.",
            Language::En => "No sessions in the selected timeframe.",
        }
        .into(),
        ledger_live_badge: "LIVE".into(),
        ledger_tx_title: match lang {
            Language::De => "Buchungen",
            Language::Fr => "Transactions",
            Language::En => "Transactions",
        }
        .into(),
        ledger_tx_all: match lang {
            Language::De => "Alle",
            Language::Fr => "Tout",
            Language::En => "All",
        }
        .into(),
        ledger_tx_income: match lang {
            Language::De => "Einnahmen",
            Language::Fr => "Revenus",
            Language::En => "Income",
        }
        .into(),
        ledger_tx_expense: match lang {
            Language::De => "Ausgaben",
            Language::Fr => "Dépenses",
            Language::En => "Expenses",
        }
        .into(),
        ledger_tx_empty: match lang {
            Language::De => "Noch keine einzelnen Kontostandsänderungen für diesen Filter erfasst.",
            Language::Fr => "Aucune variation individuelle enregistrée pour ce filtre.",
            Language::En => "No individual balance changes recorded for this filter yet.",
        }
        .into(),
        ledger_hero_diff_session: match lang {
            Language::De => "SITZUNGS-BILANZ (DIFFERENZ)",
            Language::Fr => "BILAN DE SESSION (DIFFÉRENCE)",
            Language::En => "SESSION BALANCE (DIFFERENCE)",
        }
        .into(),
        ledger_hero_diff_period: match lang {
            Language::De => "BILANZ (DIFFERENZ)",
            Language::Fr => "BILAN (DIFFÉRENCE)",
            Language::En => "BALANCE (DIFFERENCE)",
        }
        .into(),
        ledger_wallet_label: match lang {
            Language::De => "WALLET / KONTOSTAND",
            Language::Fr => "SOLDE DU COMPTE",
            Language::En => "WALLET",
        }
        .into(),
        ledger_recent_title: match lang {
            Language::De => "BUCHUNGEN",
            Language::Fr => "OPÉRATIONS",
            Language::En => "RECENT",
        }
        .into(),
        ledger_reset_short: match lang {
            Language::De => "RESET",
            Language::Fr => "RESET",
            Language::En => "RESET",
        }
        .into(),
        ledger_reset_confirm_short: match lang {
            Language::De => "LÖSCHEN?",
            Language::Fr => "EFFACER ?",
            Language::En => "CONFIRM?",
        }
        .into(),
        ledger_clear_selection: match lang {
            Language::De => "Alle anzeigen",
            Language::Fr => "Tout afficher",
            Language::En => "Show all",
        }
        .into(),
        ledger_sessions_hint: match lang {
            Language::De => "Klicke eine Sitzung an, um deren Bilanz, Buchungen und Verlauf zu fokussieren.",
            Language::Fr => "Cliquez sur une session pour afficher son bilan, ses transactions et son graphique.",
            Language::En => "Click a session to inspect its balance, transactions, and chart.",
        }
        .into(),
        nav_widgets: match lang {
            Language::De => "Dashboard & Widgets",
            Language::Fr => "Tableau de bord & Widgets",
            Language::En => "Dashboard & Widgets",
        }
        .into(),
        btn_open_settings: match lang {
            Language::De => "Einstellungen",
            Language::Fr => "Paramètres",
            Language::En => "Settings",
        }
        .into(),
        btn_configure_bp_api: match lang {
            Language::De => "API konfigurieren",
            Language::Fr => "Configurer l'API",
            Language::En => "Configure API",
        }
        .into(),
        tools_title: match lang {
            Language::De => "Erweitert & Werkzeuge",
            Language::Fr => "Avancé & Outils",
            Language::En => "Advanced & Tools",
        }
        .into(),
        tools_desc: match lang {
            Language::De => "Direktzugriff auf Konfigurationsdatei, Setup-Assistent und sofortiges Neuladen.",
            Language::Fr => "Accès direct au fichier de configuration, à l'assistant et au rechargement.",
            Language::En => "Direct access to the configuration file, setup wizard, and instant reload.",
        }
        .into(),
        tools_open_config: match lang {
            Language::De => "config.toml öffnen",
            Language::Fr => "Ouvrir config.toml",
            Language::En => "Open config.toml",
        }
        .into(),
        tools_run_wizard: match lang {
            Language::De => "Setup-Assistent starten",
            Language::Fr => "Lancer l'assistant",
            Language::En => "Run Setup Wizard",
        }
        .into(),
        tools_reload: match lang {
            Language::De => "Neu laden",
            Language::Fr => "Recharger",
            Language::En => "Reload",
        }
        .into(),
        widgets_settings_title: match lang {
            Language::De => "Dashboard-Widgets",
            Language::Fr => "Widgets du tableau de bord",
            Language::En => "Dashboard Widgets",
        }
        .into(),
        widgets_settings_desc: match lang {
            Language::De => "Wähle aus, welche Live-Telemetrie-Widgets im Dashboard angezeigt werden, und passe ihre Reihenfolge an.",
            Language::Fr => "Choisissez quels widgets de télémétrie en direct afficher et ajustez leur ordre.",
            Language::En => "Choose which live telemetry widgets appear on the Dashboard and adjust their order.",
        }
        .into(),
        widgets_session_delta_label: match lang {
            Language::De => "Session aUEC-Delta anzeigen",
            Language::Fr => "Afficher le delta aUEC de session",
            Language::En => "Show session aUEC delta",
        }
        .into(),
        widgets_session_delta_desc: match lang {
            Language::De => "Zeigt im Session-Widget den Gewinn oder Verlust seit Start der aktuellen Sitzung.",
            Language::Fr => "Affiche les gains ou pertes depuis le début de la session actuelle.",
            Language::En => "Displays net aUEC gain or loss since the start of the current session.",
        }
        .into(),
        dash_widgets_heading: match lang {
            Language::De => "LIVE-TELEMETRIE-WIDGETS",
            Language::Fr => "WIDGETS TÉLÉMÉTRIE EN DIRECT",
            Language::En => "LIVE TELEMETRY WIDGETS",
        }
        .into(),
        dash_widgets_empty: match lang {
            Language::De => "Keine Widgets aktiviert. Aktiviere Widgets unter Einstellungen → Dashboard & Widgets.",
            Language::Fr => "Aucun widget activé. Activez-les dans Paramètres → Tableau de bord & Widgets.",
            Language::En => "No widgets enabled. Enable widgets under Settings → Dashboard & Widgets.",
        }
        .into(),
    }
}

fn widget_meta(id: WidgetId, lang: Language) -> (&'static str, &'static str) {
    match (id, lang) {
        (WidgetId::Vitals, Language::De) => ("Vitalwerte", "HP, Sauerstoff, Hunger, Durst, Puls, Körpertemperatur & Intoxikation."),
        (WidgetId::Vitals, Language::Fr) => ("Signes vitaux", "Santé, oxygène, faim, soif, pouls, température & intoxication."),
        (WidgetId::Vitals, Language::En) => ("Vitals", "Health, oxygen, hunger, thirst, heart rate, body temp & intoxication."),

        (WidgetId::Ship, Language::De) => ("Schiffsinformationen", "Hülle, Schilde (inkl. Quadranten), Treibstoff, Boost, Speed, Höhe & Systeme."),
        (WidgetId::Ship, Language::Fr) => ("Infos vaisseau", "Coque, boucliers (quadrants), carburant, boost, vitesse, altitude & systèmes."),
        (WidgetId::Ship, Language::En) => ("Ship Info", "Hull, shields (quadrants), fuel, boost, speed, altitude & flight systems."),

        (WidgetId::Combat, Language::De) => ("Combat-Infos", "Raketen-/Trefferwarnung, Gegenmaßnahmen (Decoy/Noise), Waffen & Subsysteme."),
        (WidgetId::Combat, Language::Fr) => ("Infos combat", "Alertes missiles/tirs, contre-mesures (Decoy/Noise), armes & sous-systèmes."),
        (WidgetId::Combat, Language::En) => ("Combat Info", "Missile/hit warnings, countermeasures (Decoy/Noise), weapons & subsystems."),

        (WidgetId::Quantum, Language::De) => ("Quantum & Navigation", "Quantum-Ziel, Spool/Kalibrierung, ETA-Countdown, Distanz & Standort."),
        (WidgetId::Quantum, Language::Fr) => ("Quantum & Navigation", "Destination Quantum, spool/calibration, ETA, distance & position."),
        (WidgetId::Quantum, Language::En) => ("Quantum & Navigation", "Quantum destination, spool/calibration, ETA countdown, distance & location."),

        (WidgetId::Contract, Language::De) => ("Aktive Mission", "Verfolgter Vertrag, Auftraggeber, aktuelles Ziel, Fortschritt & Timer."),
        (WidgetId::Contract, Language::Fr) => ("Mission active", "Contrat suivi, commanditaire, objectif actuel, progression & chrono."),
        (WidgetId::Contract, Language::En) => ("Active Contract", "Tracked contract, giver, current objective, progress & expiry timer."),

        (WidgetId::Performance, Language::De) => ("Server & Performance", "Client-FPS, Server-FPS, Hitches, Ping, Packet Loss, VRAM & Shard."),
        (WidgetId::Performance, Language::Fr) => ("Serveur & Performances", "FPS client, FPS serveur, hitches, ping, perte de paquets, VRAM & shard."),
        (WidgetId::Performance, Language::En) => ("Server & Performance", "Client FPS, server FPS, hitches, ping, packet loss, VRAM & shard."),

        (WidgetId::Environment, Language::De) => ("Umgebung & Planet", "Außentemperatur, Atemluft, Strahlung, Schwerkraft, Druck & Kurs."),
        (WidgetId::Environment, Language::Fr) => ("Environnement & Planète", "Température externe, air respirable, radiation, gravité, pression & cap."),
        (WidgetId::Environment, Language::En) => ("Environment & Planet", "External temp, breathable air, radiation, gravity, pressure & heading."),

        (WidgetId::Session, Language::De) => ("Session & Wirtschaft", "aUEC-Kontostand, optionales Session-Delta, CrimeStat & letzte Blueprints."),
        (WidgetId::Session, Language::Fr) => ("Session & Économie", "Solde aUEC, delta de session optionnel, CrimeStat & derniers plans."),
        (WidgetId::Session, Language::En) => ("Session & Economy", "aUEC balance, optional session delta, CrimeStat & recent blueprints."),
    }
}

fn build_widget_config_items(config: &Config, lang: Language) -> ModelRc<WidgetConfigItem> {
    let enabled = &config.widgets.enabled;
    let mut items = Vec::with_capacity(WidgetId::ALL.len());
    // First enabled widgets in their configured order
    for (idx, &wid) in enabled.iter().enumerate() {
        let (label, desc) = widget_meta(wid, lang);
        items.push(WidgetConfigItem {
            id: wid.to_id(),
            label: label.into(),
            description: desc.into(),
            enabled: true,
            can_move_up: idx > 0,
            can_move_down: idx + 1 < enabled.len(),
        });
    }
    // Then disabled widgets
    for &wid in &WidgetId::ALL {
        if !enabled.contains(&wid) {
            let (label, desc) = widget_meta(wid, lang);
            items.push(WidgetConfigItem {
                id: wid.to_id(),
                label: label.into(),
                description: desc.into(),
                enabled: false,
                can_move_up: false,
                can_move_down: false,
            });
        }
    }
    ModelRc::new(VecModel::from(items))
}

fn to_string_model(items: impl IntoIterator<Item = impl Into<SharedString>>) -> ModelRc<SharedString> {
    let vec: Vec<SharedString> = items.into_iter().map(Into::into).collect();
    ModelRc::new(VecModel::from(vec))
}

fn build_sc_dir_items(dirs: &[String], lang: Language) -> ModelRc<ScDirItem> {
    let items: Vec<ScDirItem> = dirs
        .iter()
        .map(|dir| {
            let p = Path::new(dir);
            let envs = detect_sc_envs(p);
            let (status_text, found) = if !envs.is_empty() {
                let joined = envs.join(", ");
                let text = match lang {
                    Language::De => format!("Gefunden: {joined}"),
                    Language::Fr => format!("Trouvé : {joined}"),
                    Language::En => format!("Found: {joined}"),
                };
                (text, true)
            } else if p.is_dir() {
                let text = match lang {
                    Language::De => "Ordner vorhanden – noch kein LIVE/PTU-Unterordner gefunden",
                    Language::Fr => "Dossier présent – aucun sous-dossier LIVE/PTU trouvé",
                    Language::En => "Folder exists — no LIVE/PTU subfolder found yet",
                };
                (text.to_string(), false)
            } else {
                let text = match lang {
                    Language::De => "Ordner auf diesem PC nicht gefunden",
                    Language::Fr => "Dossier introuvable sur ce PC",
                    Language::En => "Folder not found on this PC",
                };
                (text.to_string(), false)
            };
            ScDirItem {
                path: dir.as_str().into(),
                status_text: status_text.into(),
                found,
            }
        })
        .collect();
    ModelRc::new(VecModel::from(items))
}

fn build_slot_items(
    blocks: &[PresenceBlock],
    config: &Config,
    lang: Language,
) -> ModelRc<BlockItem> {
    let len = blocks.len();
    let items: Vec<BlockItem> = blocks
        .iter()
        .enumerate()
        .map(|(idx, &b)| BlockItem {
            id: block_id(b),
            label: block_label(b, lang).into(),
            gate_disabled: !config.is_gate_enabled_for_block(b),
            can_move_up: idx > 0,
            can_move_down: idx + 1 < len,
        })
        .collect();
    ModelRc::new(VecModel::from(items))
}

fn build_hidden_items(config: &Config, lang: Language) -> ModelRc<BlockItem> {
    let items: Vec<BlockItem> = PresenceBlock::ALL
        .iter()
        .copied()
        .filter(|&b| config.layout.slot_of(b) == BlockSlot::Hidden)
        .map(|b| BlockItem {
            id: block_id(b),
            label: block_label(b, lang).into(),
            gate_disabled: false,
            can_move_up: false,
            can_move_down: false,
        })
        .collect();
    ModelRc::new(VecModel::from(items))
}

fn build_privacy_toggles(config: &Config, tr: &Strings) -> ModelRc<ToggleItem> {
    let rows = [
        (0, tr.settings_location_label, tr.settings_location_desc, config.show_location),
        (1, tr.settings_region_label, tr.settings_region_desc, config.show_region_or_shard),
        (2, tr.settings_eva_label, tr.settings_eva_desc, config.show_eva_and_on_foot),
        (3, tr.settings_crew_label, tr.settings_crew_desc, config.show_crew_role),
        (4, tr.settings_op_mode_label, tr.settings_op_mode_desc, config.show_operator_mode),
        (5, tr.settings_flight_label, tr.settings_flight_desc, config.show_flight_details),
        (6, tr.settings_contract_label, tr.settings_contract_desc, config.show_contract),
        (7, tr.settings_downed_label, tr.settings_downed_desc, config.show_downed_status),
        (8, tr.settings_combat_label, tr.settings_combat_desc, config.show_combat_status),
        (9, tr.settings_ship_health_label, tr.settings_ship_health_desc, config.show_ship_health),
        (10, tr.settings_crimestat_label, tr.settings_crimestat_desc, config.show_crime_stat),
        (11, tr.settings_environment_label, tr.settings_environment_desc, config.show_environment),
        (12, tr.settings_vitals_label, tr.settings_vitals_desc, config.show_vitals_warning),
        (13, tr.settings_balance_label, tr.settings_balance_desc, config.show_balance_auec),
        (14, tr.settings_debug_perf_label, tr.settings_debug_perf_desc, config.show_debug_perf),
    ];
    let items: Vec<ToggleItem> = rows
        .into_iter()
        .map(|(id, label, desc, checked)| ToggleItem {
            id,
            label: label.into(),
            description: desc.into(),
            checked,
        })
        .collect();
    ModelRc::new(VecModel::from(items))
}

fn apply_privacy_toggle(config: &mut Config, id: i32, checked: bool) {
    match id {
        0 => config.show_location = checked,
        1 => config.show_region_or_shard = checked,
        2 => config.show_eva_and_on_foot = checked,
        3 => config.show_crew_role = checked,
        4 => config.show_operator_mode = checked,
        5 => config.show_flight_details = checked,
        6 => config.show_contract = checked,
        7 => config.show_downed_status = checked,
        8 => config.show_combat_status = checked,
        9 => config.show_ship_health = checked,
        10 => config.show_crime_stat = checked,
        11 => config.show_environment = checked,
        12 => config.show_vitals_warning = checked,
        13 => config.show_balance_auec = checked,
        14 => config.show_debug_perf = checked,
        _ => {}
    }
}

fn preset_to_index(p: LayoutPreset) -> i32 {
    match p {
        LayoutPreset::Standard => 0,
        LayoutPreset::Compact => 1,
        LayoutPreset::DetailedPilot => 2,
        LayoutPreset::PrivacyStreamer => 3,
        LayoutPreset::Custom => 4,
    }
}

fn apply_preset_by_index(config: &mut Config, idx: i32) {
    let preset = match idx {
        0 => LayoutPreset::Standard,
        1 => LayoutPreset::Compact,
        2 => LayoutPreset::DetailedPilot,
        3 => LayoutPreset::PrivacyStreamer,
        _ => return,
    };
    config.layout.apply_preset(preset);
    if preset == LayoutPreset::DetailedPilot {
        config.show_contract = true;
        config.show_location = true;
        config.show_region_or_shard = true;
        config.show_operator_mode = true;
    } else if preset == LayoutPreset::PrivacyStreamer {
        config.show_location = false;
        config.show_region_or_shard = false;
        config.show_contract = false;
        config.show_crime_stat = false;
        config.show_balance_auec = false;
    }
}

fn sync_settings_ui(win: &SettingsWindow, st: &SettingsState, icons: &IconCache) {
    let lang = st.active_language();
    let tr = lang.strings();
    let lang_changed = st.ui_last_lang.get() != Some(lang);

    if lang_changed {
        win.set_tr(build_ui_texts(lang));
        win.set_scenario_names(to_string_model(
            ALL_SCENARIOS.iter().map(|&s| scenario_label(s, lang)),
        ));
        win.set_language_options(to_string_model([
            tr.settings_lang_auto,
            "Deutsch",
            "English",
            "Français",
        ]));
        win.set_env_options(to_string_model([
            tr.tray_env_auto,
            "LIVE",
            "PTU",
            "EPTU",
            "TECH-PREVIEW",
        ]));
        st.ui_last_lang.set(Some(lang));
        st.ui_sc_dirs_dirty.set(true);
    }
    win.set_app_version(updater::display_version().into());
    win.set_error_message(st.error_msg.as_deref().unwrap_or("").into());
    win.set_status_message(st.status_msg.as_deref().unwrap_or("").into());

    // Preview
    let (rendered, is_live) = st.build_live_preview(lang);
    let max_len = rendered
        .details
        .chars()
        .count()
        .max(rendered.state.chars().count());
    let timer_str = match st.config.layout.timer {
        TimerMode::Off => String::new(),
        TimerMode::ModeElapsed => "00:14:28".to_string(),
        TimerMode::SessionElapsed => "01:22:05".to_string(),
    };
    let (tel_status_text, tel_status_level, live_connected) = st.telemetry_status_display(tr);

    win.set_preview_details(rendered.details.into());
    win.set_preview_state(rendered.state.into());
    win.set_preview_hover(rendered.large_text.into());
    win.set_preview_timer(timer_str.into());
    win.set_preview_char_count(format!("{max_len} / {DISCORD_FIELD_MAX_CHARS}").into());
    win.set_preview_char_warn(max_len >= 110);
    win.set_preview_large_icon(icons.get_large(&rendered.large_image));
    if let Some(ref sm) = rendered.small_image {
        win.set_preview_has_small_icon(true);
        win.set_preview_small_icon(icons.get_small(sm));
    } else {
        win.set_preview_has_small_icon(false);
    }
    win.set_live_connected(live_connected);
    win.set_show_live_data(is_live);
    win.set_telemetry_status_text(tel_status_text.into());
    win.set_telemetry_status_level(tel_status_level);
    let sc_idx = ALL_SCENARIOS
        .iter()
        .position(|&s| s == st.preview_scenario)
        .unwrap_or(0) as i32;
    win.set_selected_scenario(sc_idx);
    win.set_use_live_preview(st.use_live_preview);

    // Layout
    win.set_active_preset(preset_to_index(st.config.layout.preset));
    win.set_line1_blocks(build_slot_items(
        &st.config.layout.details_blocks,
        &st.config,
        lang,
    ));
    win.set_line2_blocks(build_slot_items(
        &st.config.layout.state_blocks,
        &st.config,
        lang,
    ));
    win.set_hidden_blocks(build_hidden_items(&st.config, lang));

    win.set_separator_index(match st.config.layout.separator {
        SeparatorStyle::Bullet => 0,
        SeparatorStyle::Pipe => 1,
        SeparatorStyle::Dash => 2,
        SeparatorStyle::Slash => 3,
    });
    win.set_location_detail_index(match st.config.layout.location_detail {
        LocationDetail::Short => 0,
        LocationDetail::Full => 1,
    });
    win.set_unknown_vehicle_index(match st.config.unknown_vehicle_mode {
        UnknownVehicleMode::Fallback => 0,
        UnknownVehicleMode::Hide => 1,
    });

    win.set_large_img_options(to_string_model([
        tr.layout_large_img_sc,
        tr.layout_large_img_mfr,
    ]));
    win.set_large_img_index(match st.config.layout.large_image {
        LargeImageMode::StarCitizenLogo => 0,
        LargeImageMode::ManufacturerWhenSeated => 1,
    });

    win.set_large_txt_options(to_string_model([
        tr.layout_large_txt_mode,
        tr.layout_large_txt_player,
        tr.layout_large_txt_loc,
        tr.layout_large_txt_ship,
    ]));
    win.set_large_txt_index(match st.config.layout.large_text {
        LargeTextMode::ModeAndBuild => 0,
        LargeTextMode::PlayerAndLocation => 1,
        LargeTextMode::FullLocationPath => 2,
        LargeTextMode::ShipName => 3,
    });

    win.set_small_img_options(to_string_model([
        tr.layout_small_img_mfr,
        tr.layout_small_img_off,
    ]));
    win.set_small_img_index(match st.config.layout.small_image {
        SmallImageMode::ManufacturerWhenSeated => 0,
        SmallImageMode::Off => 1,
    });

    win.set_small_txt_options(to_string_model([
        tr.layout_small_txt_ship,
        tr.layout_small_txt_role,
        tr.layout_small_txt_op,
    ]));
    win.set_small_txt_index(match st.config.layout.small_text {
        SmallTextMode::ShipName => 0,
        SmallTextMode::RoleAndShip => 1,
        SmallTextMode::OperatorMode => 2,
    });

    win.set_timer_options(to_string_model([
        tr.layout_timer_mode,
        tr.layout_timer_session,
        tr.layout_timer_off,
    ]));
    win.set_timer_index(match st.config.layout.timer {
        TimerMode::ModeElapsed => 0,
        TimerMode::SessionElapsed => 1,
        TimerMode::Off => 2,
    });

    // Telemetry
    win.set_use_telemetry(st.config.use_telemetry);
    win.set_telemetry_is_remote(st.telemetry_is_remote);
    if win.get_host_text().as_str() != st.host_input {
        win.set_host_text(st.host_input.as_str().into());
    }
    if win.get_passphrase_text().as_str() != st.passphrase_input {
        win.set_passphrase_text(st.passphrase_input.as_str().into());
    }
    win.set_show_passphrase(st.show_passphrase);
    win.set_passphrase_saved_hint(st.passphrase_originally_set && !st.passphrase_dirty);
    if win.get_port_text().as_str() != st.port_input {
        win.set_port_text(st.port_input.as_str().into());
    }
    let is_testing = st.testing_connection.lock().map(|g| *g).unwrap_or(false);
    win.set_is_testing(is_testing);
    let (test_text, test_level) = st.test_result_display(tr);
    win.set_test_result_text(test_text.into());
    win.set_test_result_level(test_level);

    let channels: Vec<ChannelStatus> = st
        .telemetry_status
        .channels
        .iter()
        .map(|ch| ChannelStatus {
            label: ch.label.as_str().into(),
            configured: ch.configured,
            status_text: if ch.configured {
                tr.tel_setup_cfg_ok.into()
            } else {
                tr.tel_setup_cfg_missing.into()
            },
        })
        .collect();
    win.set_telemetry_channels(ModelRc::new(VecModel::from(channels)));
    win.set_can_apply_cfg(
        !st.telemetry_status.is_fully_ready() && !st.telemetry_status.channels.is_empty(),
    );
    win.set_cfg_applied(st.telemetry_setup_applied);

    // Privacy
    win.set_privacy_toggles(build_privacy_toggles(&st.config, tr));

    // Alerts
    let alerts_cfg = &st.config.downed_alerts;
    win.set_alerts_enabled(alerts_cfg.enabled);
    win.set_alerts_only_pu(alerts_cfg.only_in_pu);
    win.set_alerts_resolve_dead(alerts_cfg.resolve_on_dead);
    win.set_alerts_include_shard(alerts_cfg.include_shard);
    win.set_alerts_include_cs(alerts_cfg.include_crimestat);
    win.set_alerts_include_env(alerts_cfg.include_environment);
    win.set_alerts_include_contract(alerts_cfg.include_contract);

    win.set_ep_kind_options(to_string_model([
        "Discord Webhook",
        "Custom HTTP API",
        match lang {
            Language::De => "Web-Portal + Kopie",
            Language::Fr => "Portail Web + Copie",
            Language::En => "Web Portal + Copy",
        },
    ]));

    let ep_items: Vec<AlertEndpointItem> = alerts_cfg
        .endpoints
        .iter()
        .map(|ep| {
            let kind_label = match ep.kind {
                EndpointKind::DiscordWebhook => "Discord",
                EndpointKind::CustomHttp => "HTTP API",
                EndpointKind::WebPortal => "Web Portal",
            };
            let has_secret = match ep.kind {
                EndpointKind::WebPortal => !ep.portal_url.trim().is_empty(),
                _ => st
                    .alert_secrets
                    .get(&ep.id)
                    .is_some_and(|s| !s.webhook_url.trim().is_empty()),
            };
            AlertEndpointItem {
                name: ep.name.as_str().into(),
                kind_label: kind_label.into(),
                enabled: ep.enabled,
                has_secret,
            }
        })
        .collect();
    win.set_alert_endpoints(ModelRc::new(VecModel::from(ep_items)));
    win.set_selected_endpoint_index(st.selected_endpoint_idx);

    if st.selected_endpoint_idx >= 0 {
        if let Some(ep) = alerts_cfg.endpoints.get(st.selected_endpoint_idx as usize) {
            if win.get_ep_name().as_str() != ep.name {
                win.set_ep_name(ep.name.as_str().into());
            }
            win.set_ep_kind_index(ep.kind.as_index());
            win.set_ep_enabled(ep.enabled);
            win.set_ep_selected_default(ep.selected_by_default);
            let url_val = match ep.kind {
                EndpointKind::WebPortal => ep.portal_url.as_str(),
                _ => st
                    .alert_secrets
                    .get(&ep.id)
                    .map(|s| s.webhook_url.as_str())
                    .unwrap_or(""),
            };
            if win.get_ep_url().as_str() != url_val {
                win.set_ep_url(url_val.into());
            }
            if win.get_ep_mention().as_str() != ep.mention {
                win.set_ep_mention(ep.mention.as_str().into());
            }
            let auth_val = st
                .alert_secrets
                .get(&ep.id)
                .map(|s| s.auth_header.as_str())
                .unwrap_or("");
            if win.get_ep_auth_header().as_str() != auth_val {
                win.set_ep_auth_header(auth_val.into());
            }
        }
    }
    if let Ok(guard) = st.ep_test_status.lock() {
        if let Some((msg, is_err)) = guard.as_ref() {
            win.set_ep_test_status(msg.as_str().into());
            win.set_ep_test_is_error(*is_err);
        } else {
            win.set_ep_test_status("".into());
            win.set_ep_test_is_error(false);
        }
    }

    // Blueprints
    let bp_cfg = &st.config.blueprints;
    let bp_items: Vec<BlueprintHistoryItem> = st
        .bp_history
        .iter()
        .map(|ev| BlueprintHistoryItem {
            event_key: ev.event_key.as_str().into(),
            name: ev.name.as_str().into(),
            timestamp: ev.formatted_local_time_for(lang).into(),
            meta: ev.formatted_meta().into(),
            api_sent: ev.api_dispatched,
        })
        .collect();
    let bp_count = bp_items.len();
    let recent_bp_items: Vec<BlueprintHistoryItem> = bp_items.iter().take(3).cloned().collect();
    win.set_bp_history(ModelRc::new(VecModel::from(bp_items)));
    win.set_dash_recent_blueprints(ModelRc::new(VecModel::from(recent_bp_items)));
    win.set_bp_count_label(
        if bp_count == 0 {
            String::new()
        } else {
            format!("({bp_count})")
        }
        .into(),
    );
    win.set_bp_enabled(bp_cfg.enabled);
    win.set_sync_token_saved_hint(st.sync_token_originally_set);
    if let Ok(guard) = st.sync_test_result.lock() {
        if let Some((ref msg, level)) = *guard {
            win.set_sync_test_status(msg.as_str().into());
            win.set_sync_test_level(level);
        }
    }
    win.set_bp_api_enabled(bp_cfg.api_enabled);
    win.set_bp_include_player(bp_cfg.include_player);
    win.set_bp_include_location(bp_cfg.include_location);
    win.set_bp_include_shard(bp_cfg.include_shard);
    win.set_bp_ep_kind_options(to_string_model(["Discord Webhook", "Custom HTTP API"]));

    let bp_ep_items: Vec<AlertEndpointItem> = bp_cfg
        .endpoints
        .iter()
        .map(|ep| {
            let kind_label = match ep.kind {
                BlueprintEndpointKind::DiscordWebhook => "Discord",
                BlueprintEndpointKind::CustomHttp => "HTTP API",
            };
            let has_secret = st
                .bp_secrets
                .get(&ep.id)
                .is_some_and(|s| !s.webhook_url.trim().is_empty());
            AlertEndpointItem {
                name: ep.name.as_str().into(),
                kind_label: kind_label.into(),
                enabled: ep.enabled,
                has_secret,
            }
        })
        .collect();
    win.set_bp_endpoints(ModelRc::new(VecModel::from(bp_ep_items)));
    win.set_bp_selected_endpoint_index(st.bp_selected_endpoint_idx);

    if st.bp_selected_endpoint_idx >= 0 {
        if let Some(ep) = bp_cfg.endpoints.get(st.bp_selected_endpoint_idx as usize) {
            if win.get_bp_ep_name().as_str() != ep.name {
                win.set_bp_ep_name(ep.name.as_str().into());
            }
            win.set_bp_ep_kind_index(ep.kind.as_index());
            win.set_bp_ep_enabled(ep.enabled);
            let url_val = st
                .bp_secrets
                .get(&ep.id)
                .map(|s| s.webhook_url.as_str())
                .unwrap_or("");
            if win.get_bp_ep_url().as_str() != url_val {
                win.set_bp_ep_url(url_val.into());
            }
            if win.get_bp_ep_mention().as_str() != ep.mention {
                win.set_bp_ep_mention(ep.mention.as_str().into());
            }
            let auth_val = st
                .bp_secrets
                .get(&ep.id)
                .map(|s| s.auth_header.as_str())
                .unwrap_or("");
            if win.get_bp_ep_auth_header().as_str() != auth_val {
                win.set_bp_ep_auth_header(auth_val.into());
            }
        }
    }
    if let Ok(guard) = st.bp_ep_test_status.lock() {
        if let Some((msg, is_err)) = guard.as_ref() {
            win.set_bp_ep_test_status(msg.as_str().into());
            win.set_bp_ep_test_is_error(*is_err);
        } else {
            win.set_bp_ep_test_status("".into());
            win.set_bp_ep_test_is_error(false);
        }
    }

    // General
    win.set_language_index(match st.config.language.trim().to_ascii_lowercase().as_str() {
        "de" => 1,
        "en" => 2,
        "fr" => 3,
        _ => 0,
    });

    win.set_env_index(match st.config.preferred_env.trim() {
        "LIVE" => 1,
        "PTU" => 2,
        "EPTU" => 3,
        "TECH-PREVIEW" => 4,
        _ => 0,
    });

    if st.ui_sc_dirs_dirty.replace(false) {
        win.set_sc_dirs(build_sc_dir_items(&st.config.sc_base_dirs, lang));
    }
    win.set_is_picking_dir(st.picking_folder.load(Ordering::SeqCst));
    if let Some((ref msg, ok)) = st.dir_feedback {
        win.set_dir_feedback(msg.as_str().into());
        win.set_dir_feedback_ok(ok);
    } else {
        win.set_dir_feedback("".into());
        win.set_dir_feedback_ok(false);
    }
    win.set_require_running_process(st.config.require_running_process);
    win.set_autostart_enabled(st.autostart_enabled);
    win.set_rich_presence_enabled(st.config.rich_presence_enabled);
    win.set_rp_optout_notice_pending(st.config.rich_presence_opt_out_notice_pending);
    let is_checking_update = st.checking_update.lock().map(|g| *g).unwrap_or(false);
    win.set_is_checking_update(is_checking_update);
    if let Ok(guard) = st.update_status.lock() {
        if let Some((ref msg, level)) = *guard {
            win.set_update_status_text(msg.as_str().into());
            win.set_update_status_level(level);
        } else {
            win.set_update_status_text("".into());
            win.set_update_status_level(0);
        }
    }

    // Dashboard Live-Status
    let live_snap = if st.config.use_telemetry {
        st.live_telemetry.latest()
    } else {
        None
    };
    let pilot_name = live_snap
        .as_ref()
        .and_then(|s| s.player_name.as_deref())
        .or(st.log_state.player_name.as_deref());
    let env_label = st.log_state.env.as_deref().or_else(|| {
        let p = st.config.preferred_env.trim();
        if p.is_empty() { None } else { Some(p) }
    });
    let pilot_headline = match (pilot_name, env_label) {
        (Some(p), Some(e)) => format!("{p} • {e}"),
        (Some(p), None) => p.to_string(),
        (None, Some(e)) => format!("CitizenLink • {e}"),
        (None, None) => "CitizenLink Dashboard".to_string(),
    };
    win.set_dash_presence_active(st.config.rich_presence_enabled && !is_presence_paused());
    win.set_dash_pilot_headline(pilot_headline.into());

    let dash_mode = if let Some(ref snap) = live_snap {
        match snap.game_state {
            GameSessionState::FrontEnd => match lang {
                Language::De => "Hauptmenü".to_string(),
                Language::Fr => "Menu principal".to_string(),
                Language::En => "Main Menu".to_string(),
            },
            GameSessionState::Loading => match lang {
                Language::De => "Lädt...".to_string(),
                Language::Fr => "Chargement...".to_string(),
                Language::En => "Loading...".to_string(),
            },
            GameSessionState::InGame => {
                if snap.game_mode.as_deref().is_some_and(|m| m.starts_with("EA_")) {
                    "Arena Commander".to_string()
                } else {
                    "Persistent Universe".to_string()
                }
            }
            GameSessionState::Unknown => "Star Citizen".to_string(),
        }
    } else {
        match &st.log_state.mode {
            GameMode::Startup => match lang {
                Language::De => "Warte auf Star Citizen".to_string(),
                Language::Fr => "En attente de Star Citizen".to_string(),
                Language::En => "Waiting for Star Citizen".to_string(),
            },
            GameMode::MainMenu => match lang {
                Language::De => "Hauptmenü".to_string(),
                Language::Fr => "Menu principal".to_string(),
                Language::En => "Main Menu".to_string(),
            },
            GameMode::Loading { target } => format!("{} {target}", tr.loading_prefix.trim()),
            GameMode::PersistentUniverse { .. } => "Persistent Universe".to_string(),
            GameMode::ArenaCommander { mode, map, .. } => format!("Arena Commander ({mode} • {map})"),
        }
    };
    win.set_dash_mode_text(dash_mode.into());

    let dash_location = live_snap
        .as_ref()
        .and_then(|s| s.location.as_ref().map(|l| l.full_path()))
        .filter(|s| !s.is_empty())
        .or_else(|| match &st.log_state.mode {
            GameMode::PersistentUniverse {
                system,
                location,
                jurisdiction,
                ..
            } => {
                let mut parts = Vec::new();
                if let Some(sys) = system {
                    parts.push(sys.clone());
                }
                if let Some(loc) = location.as_ref().or(jurisdiction.as_ref()) {
                    if !parts.iter().any(|p| p.eq_ignore_ascii_case(loc)) {
                        parts.push(loc.clone());
                    }
                }
                if parts.is_empty() { None } else { Some(parts.join(" • ")) }
            }
            _ => None,
        })
        .unwrap_or_else(|| "–".to_string());
    win.set_dash_location_text(dash_location.into());

    let (log_region, log_shard) = match &st.log_state.mode {
        GameMode::PersistentUniverse { region, shard, .. } => (region.as_deref(), shard.as_deref()),
        _ => (
            st.log_state.pending_pu_region.as_deref(),
            st.log_state.pending_pu_shard.as_deref(),
        ),
    };
    let tel_shard = live_snap.as_ref().and_then(|s| {
        s.debug
            .as_ref()
            .and_then(|d| d.shard_name.as_deref().or(d.shard_id.as_deref()))
    });
    let eff_shard = tel_shard.or(log_shard);
    let dash_server = match (env_label, log_region, eff_shard) {
        (Some(e), Some(r), Some(s)) => format!("{e} • {r} ({s})"),
        (Some(e), Some(r), None) => format!("{e} • {r}"),
        (Some(e), None, Some(s)) => format!("{e} ({s})"),
        (None, Some(r), Some(s)) => format!("{r} ({s})"),
        (Some(e), None, None) => e.to_string(),
        (None, Some(r), None) => r.to_string(),
        (None, None, Some(s)) => s.to_string(),
        (None, None, None) => "–".to_string(),
    };
    win.set_dash_server_text(dash_server.into());

    let dash_ship = if let Some(ref snap) = live_snap {
        if let Some(ref v) = snap.vehicle {
            v.display_name.clone()
        } else {
            match snap.locomotion {
                LocomotionState::OnFoot => tr.tel_on_foot.to_string(),
                LocomotionState::Eva => tr.tel_eva.to_string(),
                _ => "–".to_string(),
            }
        }
    } else {
        match &st.log_state.mode {
            GameMode::PersistentUniverse { ship: Some(s), .. }
            | GameMode::ArenaCommander { ship: Some(s), .. } => s.clone(),
            _ => "–".to_string(),
        }
    };
    win.set_dash_ship_text(dash_ship.into());

    let dash_activity = if let Some(ref snap) = live_snap {
        let mut parts = Vec::new();
        match snap.crew_role {
            CrewRole::Pilot => parts.push(tr.tel_role_pilot.trim_end_matches(": ").to_string()),
            CrewRole::Gunner => parts.push(tr.tel_role_gunner.trim_end_matches(": ").to_string()),
            CrewRole::Crew => parts.push(tr.tel_role_crew.trim_end_matches(": ").to_string()),
            CrewRole::Unknown => {}
        }
        match snap.operator_mode {
            OperatorMode::Mining => parts.push(tr.tel_op_mining.to_string()),
            OperatorMode::Salvage => parts.push(tr.tel_op_salvage.to_string()),
            OperatorMode::Scanning => parts.push(tr.tel_op_scanning.to_string()),
            OperatorMode::Turret => parts.push(tr.tel_op_turret.to_string()),
            OperatorMode::Missile => parts.push(tr.tel_op_missile.to_string()),
            OperatorMode::Refuel => parts.push(tr.tel_op_refuel.to_string()),
            OperatorMode::Combat => parts.push(tr.tel_op_combat.to_string()),
            _ => {}
        }
        if let Some(ref v) = snap.vehicle {
            if let Some(ref q) = v.quantum {
                match q.state {
                    QuantumState::Traveling => parts.push(tr.tel_quantum_traveling.to_string()),
                    QuantumState::Aligning => parts.push(tr.tel_quantum_aligning.to_string()),
                    _ => {}
                }
            } else if v.is_landed {
                parts.push(tr.tel_landed.to_string());
            }
        }
        if parts.is_empty() {
            "–".to_string()
        } else {
            parts.join(" • ")
        }
    } else {
        match &st.log_state.mode {
            GameMode::PersistentUniverse {
                quantum_status: Some(q),
                ..
            } => q.clone(),
            GameMode::PersistentUniverse {
                hangar_state: Some(h),
                ..
            } => h.clone(),
            _ => "–".to_string(),
        }
    };
    win.set_dash_activity_text(dash_activity.into());

    let dash_extra = if let Some(ref snap) = live_snap {
        let mut extras = Vec::new();
        if snap.vital_state == ActorVitalState::Incapacitated || snap.is_downed {
            extras.push(tr.tel_downed.to_string());
        }
        if snap.crime_stat > 0 {
            extras.push(format!("{} {}", tr.tel_crimestat_prefix, snap.crime_stat));
        }
        if let Some(ref d) = snap.debug {
            if let Some(sfps) = d.server_fps {
                extras.push(format!("SFPS {sfps:.0}"));
            }
            if let Some(ping) = d.ping_ms {
                extras.push(format!("{ping:.0} ms"));
            }
        }
        if extras.is_empty() {
            "–".to_string()
        } else {
            extras.join(" • ")
        }
    } else {
        "–".to_string()
    };
    win.set_dash_status_extra(dash_extra.into());
    win.set_widget_config_items(build_widget_config_items(&st.config, lang));
    win.set_widgets_show_session_delta(st.config.widgets.show_session_auec_delta);
}

fn sync_onboarding_ui(win: &OnboardingWindow, st: &SettingsState, icons: &IconCache) {
    let lang = st.active_language();
    let tr = lang.strings();

    if st.ui_last_lang.get() != Some(lang) {
        win.set_tr(build_ui_texts(lang));
        win.set_language_options(to_string_model([
            tr.settings_lang_auto,
            "Deutsch",
            "English",
            "Français",
        ]));
        st.ui_last_lang.set(Some(lang));
        st.ui_sc_dirs_dirty.set(true);
    }
    win.set_error_message(st.error_msg.as_deref().unwrap_or("").into());
    win.set_language_index(match st.config.language.trim().to_ascii_lowercase().as_str() {
        "de" => 1,
        "en" => 2,
        "fr" => 3,
        _ => 0,
    });
    if st.ui_sc_dirs_dirty.replace(false) {
        win.set_sc_dirs(build_sc_dir_items(&st.config.sc_base_dirs, lang));
    }
    win.set_is_picking_dir(st.picking_folder.load(Ordering::SeqCst));
    if let Some((ref msg, ok)) = st.dir_feedback {
        win.set_dir_feedback(msg.as_str().into());
        win.set_dir_feedback_ok(ok);
    } else {
        win.set_dir_feedback("".into());
        win.set_dir_feedback_ok(false);
    }

    win.set_telemetry_is_remote(st.telemetry_is_remote);
    if win.get_host_text().as_str() != st.host_input {
        win.set_host_text(st.host_input.as_str().into());
    }
    if win.get_passphrase_text().as_str() != st.passphrase_input {
        win.set_passphrase_text(st.passphrase_input.as_str().into());
    }
    win.set_show_passphrase(st.show_passphrase);
    win.set_passphrase_saved_hint(st.passphrase_originally_set && !st.passphrase_dirty);
    if win.get_port_text().as_str() != st.port_input {
        win.set_port_text(st.port_input.as_str().into());
    }
    let is_testing = st.testing_connection.lock().map(|g| *g).unwrap_or(false);
    win.set_is_testing(is_testing);
    let (test_text, test_level) = st.test_result_display(tr);
    win.set_test_result_text(test_text.into());
    win.set_test_result_level(test_level);

    let (rendered, is_live) = st.build_live_preview(lang);
    let (tel_status_text, tel_status_level, live_connected) = st.telemetry_status_display(tr);
    let timer_str = match st.config.layout.timer {
        TimerMode::Off => String::new(),
        TimerMode::ModeElapsed => "00:14:28".to_string(),
        TimerMode::SessionElapsed => "01:22:05".to_string(),
    };

    win.set_preview_details(rendered.details.into());
    win.set_preview_state(rendered.state.into());
    win.set_preview_hover(rendered.large_text.into());
    win.set_preview_timer(timer_str.into());
    win.set_preview_large_icon(icons.get_large(&rendered.large_image));
    if let Some(ref sm) = rendered.small_image {
        win.set_preview_has_small_icon(true);
        win.set_preview_small_icon(icons.get_small(sm));
    } else {
        win.set_preview_has_small_icon(false);
    }
    win.set_live_connected(live_connected);
    win.set_show_live_data(is_live);
    win.set_telemetry_status_text(tel_status_text.into());
    win.set_telemetry_status_level(tel_status_level);

    win.set_active_preset(preset_to_index(st.config.layout.preset));
    win.set_rich_presence_enabled(st.config.rich_presence_enabled);
    win.set_autostart_enabled(st.autostart_enabled);
    win.set_require_running_process(st.config.require_running_process);
}

/// Öffnet das Einstellungsfenster. Gibt `true` zurück, wenn gespeichert wurde.
pub fn run_settings_window() -> bool {
    run_settings_window_on_tab(3)
}

fn populate_sync_tab(win: &SettingsWindow, st: &SettingsState) {
    win.set_sync_enabled(st.config.sync.enabled);
    win.set_sync_webapp_url(st.config.sync.webapp_url.as_str().into());
    win.set_sync_ws_url(st.config.sync.ws_url.as_str().into());
    win.set_sync_auto_away_text(st.config.sync.auto_away_minutes.to_string().into());
    win.set_sync_sound_alerts(st.config.sync.overlay_sound_alerts);
    win.set_sync_sound_preset_index(crate::alert_sound::preset_index_from_id(
        &st.config.sync.alert_sound_preset,
    ));
    win.set_sync_sound_volume(st.config.sync.alert_sound_volume.clamp(0.0, 1.0));
    win.set_sync_sound_custom_path(st.config.sync.alert_sound_custom_path.as_str().into());
    win.set_sync_sound_on_downed(st.config.sync.alert_sound_on_downed);
    win.set_sync_sound_on_injured(st.config.sync.alert_sound_on_injured);
    win.set_overlay_detached_tiles(st.config.overlay.detached_tiles);
    win.set_sync_share_location(st.config.sync.share_location);
    win.set_sync_share_shard(st.config.sync.share_shard);
    win.set_sync_share_ship(st.config.sync.share_ship);
    win.set_sync_share_ship_vitals(st.config.sync.share_ship_vitals);
    win.set_sync_share_quantum(st.config.sync.share_quantum);
    win.set_sync_share_contract(st.config.sync.share_contract);
    win.set_sync_share_combat(st.config.sync.share_combat);
    win.set_sync_share_downed_sos(st.config.sync.share_downed_sos);
    win.set_sync_share_crimestat(st.config.sync.share_crimestat);
    win.set_overlay_enabled(st.config.overlay.enabled);
    win.set_overlay_auto_show(st.config.overlay.auto_show_in_game);
    win.set_overlay_opacity_text(
        format!("{}", (st.config.overlay.opacity * 100.0).round() as i32).into(),
    );
    win.set_overlay_hotkey_visible(st.config.overlay.hotkey_toggle_visible.as_str().into());
    win.set_overlay_hotkey_interactive(
        st.config.overlay.hotkey_toggle_interactive.as_str().into(),
    );
    win.set_overlay_show_ships(st.config.overlay.show_ships);
    win.set_overlay_show_contracts(st.config.overlay.show_contracts);
    win.set_overlay_show_pings(st.config.overlay.show_pings);
    win.set_overlay_show_sos(st.config.overlay.show_sos);
    win.set_overlay_show_shard(st.config.overlay.show_shard_warning);
    win.set_lookup_clipboard_auto_check(st.config.lookup.clipboard_auto_check);
    win.set_lookup_log_trigger_enabled(st.config.lookup.log_trigger_enabled);
    win.set_lookup_kos_sound_alert(st.config.lookup.kos_sound_alert);
    win.set_lookup_overlay_show_kos_banner(st.config.lookup.overlay_show_kos_banner);
    win.set_lookup_hotkey_quick(st.config.lookup.hotkey_quick_lookup.as_str().into());
    win.set_hk_open_dashboard(st.config.hotkeys.open_dashboard.as_str().into());
    win.set_hk_open_blueprints(st.config.hotkeys.open_blueprints.as_str().into());
    win.set_hk_open_ledger(st.config.hotkeys.open_ledger.as_str().into());
    win.set_hk_open_groups(st.config.hotkeys.open_groups.as_str().into());
    win.set_hk_open_lookup(st.config.hotkeys.open_lookup.as_str().into());
    win.set_hk_open_settings(st.config.hotkeys.open_settings.as_str().into());
    win.set_hk_toggle_pause(st.config.hotkeys.toggle_presence_pause.as_str().into());
    win.set_hk_elevation_mismatch(crate::overlay_win32::is_star_citizen_elevation_mismatch());
}

/// Öffnet das Einstellungsfenster direkt auf einem bestimmten Tab.
pub fn run_settings_window_on_tab(initial_tab: i32) -> bool {
    let Some(_instance_guard) = crate::single_instance::SingleInstanceGuard::try_acquire(
        crate::single_instance::SingleInstanceSlot::SettingsWindow,
    ) else {
        crate::overlay_win32::allow_any_foreground_window();
        crate::config::request_settings_focus_tab(initial_tab);
        return false;
    };

    let process_started_ms = current_unix_ms();
    let read_path = resolve_config_path();
    let write_path = resolve_writable_config_path();
    let config = Config::load(&read_path);

    let Ok(win) = SettingsWindow::new() else {
        return false;
    };
    win.set_active_tab(initial_tab);
    let icons = Rc::new(IconCache::load());
    let state = Rc::new(RefCell::new(SettingsState::new(config, write_path, false)));

    sync_settings_ui(&win, &state.borrow(), &icons);
    populate_sync_tab(&win, &state.borrow());

    macro_rules! bind {
        ($method:ident, |$st:ident, $w:ident $(, $arg:ident)*| $body:block) => {{
            let st_rc = Rc::clone(&state);
            let icons_rc = Rc::clone(&icons);
            let weak = win.as_weak();
            win.$method(move |$($arg),*| {
                #[allow(unused_mut)]
                let mut $st = st_rc.borrow_mut();
                $st.status_msg = None;
                if let Some($w) = weak.upgrade() {
                    $body
                    sync_settings_ui(&$w, &$st, &icons_rc);
                }
            });
        }};
    }

    bind!(on_scenario_changed, |st, _w, idx| {
        if let Some(&sc) = ALL_SCENARIOS.get(idx as usize) {
            st.preview_scenario = sc;
        }
    });
    bind!(on_use_live_toggled, |st, _w, v| {
        st.use_live_preview = v;
    });
    bind!(on_toggle_rich_presence_enabled, |st, _w, v| {
        st.config.rich_presence_enabled = v;
    });
    bind!(on_select_preset, |st, _w, idx| {
        apply_preset_by_index(&mut st.config, idx);
    });
    bind!(on_move_block_up, |st, _w, id| {
        if let Some(b) = block_from_id(id) {
            st.config.layout.move_block(b, -1);
        }
    });
    bind!(on_move_block_down, |st, _w, id| {
        if let Some(b) = block_from_id(id) {
            st.config.layout.move_block(b, 1);
        }
    });
    bind!(on_move_block_slot, |st, _w, id, target| {
        if let Some(b) = block_from_id(id) {
            let slot = match target {
                0 => BlockSlot::Details,
                1 => BlockSlot::State,
                _ => BlockSlot::Hidden,
            };
            st.config.layout.set_block_slot(b, slot);
            if slot != BlockSlot::Hidden {
                st.config.enable_gate_for_block(b);
            }
        }
    });
    bind!(on_select_separator, |st, _w, idx| {
        st.config.layout.separator = match idx {
            1 => SeparatorStyle::Pipe,
            2 => SeparatorStyle::Dash,
            3 => SeparatorStyle::Slash,
            _ => SeparatorStyle::Bullet,
        };
        st.config.layout.mark_custom();
    });
    bind!(on_select_location_detail, |st, _w, idx| {
        st.config.layout.location_detail = if idx == 1 {
            LocationDetail::Full
        } else {
            LocationDetail::Short
        };
        st.config.layout.mark_custom();
    });
    bind!(on_select_unknown_vehicle_mode, |st, _w, idx| {
        st.config.unknown_vehicle_mode = if idx == 1 {
            UnknownVehicleMode::Hide
        } else {
            UnknownVehicleMode::Fallback
        };
    });
    bind!(on_select_large_img, |st, _w, idx| {
        st.config.layout.large_image = if idx == 1 {
            LargeImageMode::ManufacturerWhenSeated
        } else {
            LargeImageMode::StarCitizenLogo
        };
        st.config.layout.mark_custom();
    });
    bind!(on_select_large_txt, |st, _w, idx| {
        st.config.layout.large_text = match idx {
            1 => LargeTextMode::PlayerAndLocation,
            2 => LargeTextMode::FullLocationPath,
            3 => LargeTextMode::ShipName,
            _ => LargeTextMode::ModeAndBuild,
        };
        st.config.layout.mark_custom();
    });
    bind!(on_select_small_img, |st, _w, idx| {
        st.config.layout.small_image = if idx == 1 {
            SmallImageMode::Off
        } else {
            SmallImageMode::ManufacturerWhenSeated
        };
        st.config.layout.mark_custom();
    });
    bind!(on_select_small_txt, |st, _w, idx| {
        st.config.layout.small_text = match idx {
            1 => SmallTextMode::RoleAndShip,
            2 => SmallTextMode::OperatorMode,
            _ => SmallTextMode::ShipName,
        };
        st.config.layout.mark_custom();
    });
    bind!(on_select_timer, |st, _w, idx| {
        st.config.layout.timer = match idx {
            1 => TimerMode::SessionElapsed,
            2 => TimerMode::Off,
            _ => TimerMode::ModeElapsed,
        };
        st.config.layout.mark_custom();
    });

    bind!(on_toggle_use_telemetry, |st, _w, v| {
        st.config.use_telemetry = v;
        st.reconfigure_live_telemetry();
    });
    bind!(on_select_telemetry_mode, |st, _w, is_remote| {
        st.telemetry_is_remote = is_remote;
        if is_remote {
            if st.host_input.trim().is_empty() && !st.last_remote_host.trim().is_empty() {
                st.host_input = st.last_remote_host.clone();
            }
            if let Ok(valid) = validate_remote_telemetry_host(&st.host_input) {
                st.config.telemetry_host = valid;
            }
        } else {
            if !st.host_input.trim().is_empty() {
                st.last_remote_host = st.host_input.clone();
            }
            st.config.telemetry_host = DEFAULT_TELEMETRY_HOST.to_string();
        }
        if let Ok(mut res) = st.test_result.lock() {
            *res = None;
        }
        st.error_msg = None;
        st.reconfigure_live_telemetry();
    });
    bind!(on_host_edited, |st, _w, val| {
        st.host_input = val.to_string();
        st.last_remote_host = st.host_input.clone();
        if st.telemetry_is_remote {
            if let Ok(valid) = validate_remote_telemetry_host(&st.host_input) {
                st.config.telemetry_host = valid;
                st.reconfigure_live_telemetry();
            }
        }
    });
    bind!(on_passphrase_edited, |st, _w, val| {
        st.passphrase_input = val.to_string();
        st.passphrase_dirty = true;
    });
    bind!(on_toggle_show_passphrase, |st, _w| {
        st.show_passphrase = !st.show_passphrase;
    });
    bind!(on_clear_passphrase, |st, _w| {
        st.passphrase_input.clear();
        st.passphrase_dirty = true;
    });
    bind!(on_port_edited, |st, _w, val| {
        st.port_input = val.to_string();
        if let Ok(p) = st.port_input.trim().parse::<u16>() {
            if p >= 1024 {
                st.config.telemetry_port = p;
                st.reconfigure_live_telemetry();
            }
        }
    });
    bind!(on_test_connection, |st, _w| {
        st.trigger_connection_test();
    });
    bind!(on_apply_cfg, |st, _w| {
        match telemetry_setup::apply_telemetry_setup(&st.config.sc_base_dirs) {
            Ok(new_status) => {
                st.telemetry_status = new_status;
                st.telemetry_setup_applied = true;
                st.error_msg = None;
            }
            Err(err) => st.error_msg = Some(err),
        }
    });
    bind!(on_refresh_cfg, |st, _w| {
        st.telemetry_status = telemetry_setup::inspect_telemetry_setup(&st.config.sc_base_dirs);
        st.ui_sc_dirs_dirty.set(true);
    });

    bind!(on_toggle_privacy, |st, _w, id, checked| {
        apply_privacy_toggle(&mut st.config, id, checked);
    });

    // Alerts callbacks
    bind!(on_toggle_alerts_enabled, |st, _w, v| {
        st.config.downed_alerts.enabled = v;
    });
    bind!(on_toggle_alerts_only_pu, |st, _w, v| {
        st.config.downed_alerts.only_in_pu = v;
    });
    bind!(on_toggle_alerts_resolve_dead, |st, _w, v| {
        st.config.downed_alerts.resolve_on_dead = v;
    });
    bind!(on_toggle_alerts_include_shard, |st, _w, v| {
        st.config.downed_alerts.include_shard = v;
    });
    bind!(on_toggle_alerts_include_cs, |st, _w, v| {
        st.config.downed_alerts.include_crimestat = v;
    });
    bind!(on_toggle_alerts_include_env, |st, _w, v| {
        st.config.downed_alerts.include_environment = v;
    });
    bind!(on_toggle_alerts_include_contract, |st, _w, v| {
        st.config.downed_alerts.include_contract = v;
    });
    bind!(on_select_alert_endpoint, |st, _w, idx| {
        st.selected_endpoint_idx = idx;
        if let Ok(mut g) = st.ep_test_status.lock() {
            *g = None;
        }
    });
    bind!(on_add_alert_endpoint, |st, _w, kind_preset| {
        let ep = match kind_preset {
            1 => {
                let mut e = AlertEndpoint::new_discord("Orga API");
                e.kind = EndpointKind::CustomHttp;
                e
            }
            2 => AlertEndpoint::new_web_portal("Medrunners", "https://portal.medrunner.space"),
            _ => AlertEndpoint::new_discord("Orga Discord"),
        };
        st.config.downed_alerts.endpoints.push(ep);
        st.selected_endpoint_idx = (st.config.downed_alerts.endpoints.len() as i32) - 1;
        if let Ok(mut g) = st.ep_test_status.lock() {
            *g = None;
        }
    });
    bind!(on_remove_alert_endpoint, |st, _w, idx| {
        let i = idx as usize;
        if i < st.config.downed_alerts.endpoints.len() {
            let removed = st.config.downed_alerts.endpoints.remove(i);
            st.alert_secrets.remove(&removed.id);
            st.alert_secrets_dirty = true;
            let len = st.config.downed_alerts.endpoints.len() as i32;
            if len == 0 {
                st.selected_endpoint_idx = -1;
            } else if st.selected_endpoint_idx >= len {
                st.selected_endpoint_idx = len - 1;
            }
            if let Ok(mut g) = st.ep_test_status.lock() {
                *g = None;
            }
        }
    });
    bind!(on_ep_name_edited, |st, _w, val| {
        let idx = st.selected_endpoint_idx as usize;
        if let Some(ep) = st.config.downed_alerts.endpoints.get_mut(idx) {
            ep.name = val.to_string();
        }
    });
    bind!(on_ep_kind_selected, |st, _w, kind_idx| {
        let idx = st.selected_endpoint_idx as usize;
        if let Some(ep) = st.config.downed_alerts.endpoints.get_mut(idx) {
            ep.kind = EndpointKind::from_index(kind_idx);
        }
    });
    bind!(on_ep_enabled_toggled, |st, _w, v| {
        let idx = st.selected_endpoint_idx as usize;
        if let Some(ep) = st.config.downed_alerts.endpoints.get_mut(idx) {
            ep.enabled = v;
        }
    });
    bind!(on_ep_default_toggled, |st, _w, v| {
        let idx = st.selected_endpoint_idx as usize;
        if let Some(ep) = st.config.downed_alerts.endpoints.get_mut(idx) {
            ep.selected_by_default = v;
        }
    });
    bind!(on_ep_url_edited, |st, _w, val| {
        let idx = st.selected_endpoint_idx as usize;
        if let Some(ep) = st.config.downed_alerts.endpoints.get_mut(idx) {
            if ep.kind == EndpointKind::WebPortal {
                ep.portal_url = val.to_string();
            } else {
                let id = ep.id.clone();
                st.alert_secrets
                    .entry(id)
                    .or_default()
                    .webhook_url = val.to_string();
                st.alert_secrets_dirty = true;
            }
        }
    });
    bind!(on_ep_mention_edited, |st, _w, val| {
        let idx = st.selected_endpoint_idx as usize;
        if let Some(ep) = st.config.downed_alerts.endpoints.get_mut(idx) {
            ep.mention = val.to_string();
        }
    });
    bind!(on_ep_auth_edited, |st, _w, val| {
        let idx = st.selected_endpoint_idx as usize;
        if let Some(ep) = st.config.downed_alerts.endpoints.get(idx) {
            let id = ep.id.clone();
            st.alert_secrets
                .entry(id)
                .or_default()
                .auth_header = val.to_string();
            st.alert_secrets_dirty = true;
        }
    });
    bind!(on_test_alert_endpoint, |st, _w| {
        let idx = st.selected_endpoint_idx as usize;
        if let Some(ep) = st.config.downed_alerts.endpoints.get(idx).cloned() {
            let secret = st.alert_secrets.get(&ep.id).cloned();
            let lang = st.active_language();
            let slot = Arc::clone(&st.ep_test_status);
            if let Ok(mut g) = slot.lock() {
                let sending_msg = match lang {
                    Language::De => "Sende Test-Notruf...",
                    Language::Fr => "Envoi du test...",
                    Language::En => "Sending test alert...",
                };
                *g = Some((sending_msg.to_string(), false));
            }
            thread::spawn(move || {
                let ctx = DownedContext::sample_test_context();
                let tags = vec![ThreatTag::NpcHostiles];
                let res = dispatch_to_endpoint(&ep, secret.as_ref(), &ctx, &tags, "Test", lang);
                if let Ok(mut g) = slot.lock() {
                    let msg = if res.ok {
                        format!("✓ {}", res.message)
                    } else {
                        format!("✗ {}", res.message)
                    };
                    *g = Some((msg, !res.ok));
                }
            });
        }
    });
    bind!(on_preview_downed_popup, |st, _w| {
        // Vor dem Vorschau-Test kurz speichern, falls Änderungen vorhanden sind, damit das Test-Popup die aktuellen Endpunkte sieht
        let _ = st.save_all();
        if let Ok(exe) = std::env::current_exe() {
            let _ = std::process::Command::new(exe)
                .arg("--test-downed-alert")
                .spawn();
        }
    });

    // Blueprints-Callbacks
    bind!(on_refresh_blueprints, |st, _w| {
        st.bp_history = BlueprintHistoryStore::load_default().entries().to_vec();
    });
    bind!(on_clear_blueprints, |st, _w| {
        let mut store = BlueprintHistoryStore::load_default();
        if let Err(err) = store.clear() {
            st.error_msg = Some(err);
        } else {
            st.bp_history.clear();
            st.error_msg = None;
        }
    });
    bind!(on_toggle_bp_enabled, |st, _w, v| {
        st.config.blueprints.enabled = v;
    });
    bind!(on_toggle_bp_api_enabled, |st, _w, v| {
        st.config.blueprints.api_enabled = v;
    });
    bind!(on_toggle_bp_include_player, |st, _w, v| {
        st.config.blueprints.include_player = v;
    });
    bind!(on_toggle_bp_include_location, |st, _w, v| {
        st.config.blueprints.include_location = v;
    });
    bind!(on_toggle_bp_include_shard, |st, _w, v| {
        st.config.blueprints.include_shard = v;
    });
    bind!(on_select_bp_endpoint, |st, _w, idx| {
        st.bp_selected_endpoint_idx = idx;
        if let Ok(mut g) = st.bp_ep_test_status.lock() {
            *g = None;
        }
    });
    bind!(on_add_bp_endpoint, |st, _w, kind_idx| {
        let ep = match kind_idx {
            1 => BlueprintEndpoint::new_custom_http("Custom HTTP API"),
            _ => BlueprintEndpoint::new_discord("Discord Webhook"),
        };
        st.config.blueprints.endpoints.push(ep);
        st.bp_selected_endpoint_idx = (st.config.blueprints.endpoints.len() as i32) - 1;
        st.bp_secrets_dirty = true;
        if let Ok(mut g) = st.bp_ep_test_status.lock() {
            *g = None;
        }
    });
    bind!(on_remove_bp_endpoint, |st, _w, idx| {
        let idx_u = idx as usize;
        if idx_u < st.config.blueprints.endpoints.len() {
            let removed = st.config.blueprints.endpoints.remove(idx_u);
            st.bp_secrets.remove(&removed.id);
            st.bp_secrets_dirty = true;
            if st.config.blueprints.endpoints.is_empty() {
                st.bp_selected_endpoint_idx = -1;
            } else if st.bp_selected_endpoint_idx >= st.config.blueprints.endpoints.len() as i32 {
                st.bp_selected_endpoint_idx = (st.config.blueprints.endpoints.len() as i32) - 1;
            }
            if let Ok(mut g) = st.bp_ep_test_status.lock() {
                *g = None;
            }
        }
    });
    bind!(on_bp_ep_name_edited, |st, _w, val| {
        let idx = st.bp_selected_endpoint_idx as usize;
        if let Some(ep) = st.config.blueprints.endpoints.get_mut(idx) {
            ep.name = val.to_string();
        }
    });
    bind!(on_bp_ep_kind_selected, |st, _w, idx| {
        let sel = st.bp_selected_endpoint_idx as usize;
        if let Some(ep) = st.config.blueprints.endpoints.get_mut(sel) {
            ep.kind = BlueprintEndpointKind::from_index(idx);
            st.bp_secrets_dirty = true;
        }
    });
    bind!(on_bp_ep_enabled_toggled, |st, _w, v| {
        let idx = st.bp_selected_endpoint_idx as usize;
        if let Some(ep) = st.config.blueprints.endpoints.get_mut(idx) {
            ep.enabled = v;
        }
    });
    bind!(on_bp_ep_url_edited, |st, _w, val| {
        let idx = st.bp_selected_endpoint_idx as usize;
        if let Some(ep) = st.config.blueprints.endpoints.get(idx) {
            let id = ep.id.clone();
            st.bp_secrets.entry(id).or_default().webhook_url = val.to_string();
            st.bp_secrets_dirty = true;
        }
    });
    bind!(on_bp_ep_mention_edited, |st, _w, val| {
        let idx = st.bp_selected_endpoint_idx as usize;
        if let Some(ep) = st.config.blueprints.endpoints.get_mut(idx) {
            ep.mention = val.to_string();
        }
    });
    bind!(on_bp_ep_auth_edited, |st, _w, val| {
        if let Some(ep) = st
            .config
            .blueprints
            .endpoints
            .get(st.bp_selected_endpoint_idx as usize)
        {
            let id = ep.id.clone();
            st.bp_secrets.entry(id).or_default().auth_header = val.to_string();
            st.bp_secrets_dirty = true;
        }
    });
    bind!(on_test_bp_endpoint, |st, _w| {
        if let Some(ep) = st
            .config
            .blueprints
            .endpoints
            .get(st.bp_selected_endpoint_idx as usize)
            .cloned()
        {
            let secret = st.bp_secrets.get(&ep.id).cloned();
            let bp_cfg = st.config.blueprints.clone();
            let lang = st.active_language();
            let slot = Arc::clone(&st.bp_ep_test_status);
            if let Ok(mut g) = slot.lock() {
                let sending_msg = match lang {
                    Language::De => "Sende Test-Blueprint...",
                    Language::Fr => "Envoi du test...",
                    Language::En => "Sending test blueprint...",
                };
                *g = Some((sending_msg.to_string(), false));
            }
            thread::spawn(move || {
                let ev = BlueprintEvent::sample_test_event();
                let res = blueprints::dispatch_to_endpoint(
                    &ep,
                    secret.as_ref(),
                    &ev,
                    &bp_cfg,
                    lang,
                    true,
                );
                if let Ok(mut g) = slot.lock() {
                    let msg = if res.ok {
                        format!("✓ {}", res.detail)
                    } else {
                        format!("✗ {}", res.detail)
                    };
                    *g = Some((msg, !res.ok));
                }
            });
        }
    });
    bind!(on_toggle_presence_paused, |_st, _w| {
        let next_paused = !is_presence_paused();
        set_presence_paused(next_paused);
    });

    bind!(on_select_language, |st, _w, idx| {
        st.config.language = match idx {
            1 => "de",
            2 => "en",
            3 => "fr",
            _ => "auto",
        }
        .to_string();
        st.dir_feedback = None;
        st.ui_sc_dirs_dirty.set(true);
    });
    bind!(on_select_env, |st, _w, idx| {
        st.config.preferred_env = match idx {
            1 => "LIVE",
            2 => "PTU",
            3 => "EPTU",
            4 => "TECH-PREVIEW",
            _ => "",
        }
        .to_string();
    });
    {
        let st_rc = Rc::clone(&state);
        let weak = win.as_weak();
        win.on_add_sc_dir(move || {
            let started = match st_rc.try_borrow() {
                Ok(st) => st.start_pick_sc_dir(),
                Err(_) => false,
            };
            if started {
                if let Some(w) = weak.upgrade() {
                    w.set_is_picking_dir(true);
                }
            }
        });
    }
    bind!(on_auto_detect_dirs, |st, _w| {
        st.auto_detect_sc_dirs();
    });
    {
        let st_rc = Rc::clone(&state);
        let icons_rc = Rc::clone(&icons);
        let weak = win.as_weak();
        win.on_remove_sc_dir(move |idx| {
            let Ok(idx) = usize::try_from(idx) else {
                return;
            };
            let st_rc = Rc::clone(&st_rc);
            let icons_rc = Rc::clone(&icons_rc);
            let weak = weak.clone();
            Timer::single_shot(Duration::from_millis(0), move || {
                let Ok(mut st) = st_rc.try_borrow_mut() else {
                    return;
                };
                st.status_msg = None;
                st.remove_sc_dir_at(idx);
                if let Some(w) = weak.upgrade() {
                    sync_settings_ui(&w, &st, &icons_rc);
                }
            });
        });
    }
    bind!(on_toggle_require_process, |st, _w, v| {
        st.config.require_running_process = v;
    });
    bind!(on_toggle_autostart, |st, _w, v| {
        st.autostart_enabled = v;
    });

    bind!(on_reset_defaults, |st, w| {
        let preserved_dirs = st.config.sc_base_dirs.clone();
        let preserved_setup = st.config.setup_completed;
        st.config = Config::default();
        st.config.sc_base_dirs = preserved_dirs;
        st.config.setup_completed = preserved_setup;
        st.telemetry_is_remote = false;
        st.host_input.clear();
        st.last_remote_host.clear();
        st.port_input = st.config.telemetry_port.to_string();
        if let Ok(mut res) = st.test_result.lock() {
            *res = None;
        }
        st.reconfigure_live_telemetry();
        st.error_msg = None;
        st.dir_feedback = None;
        st.ui_sc_dirs_dirty.set(true);
        populate_sync_tab(&w, &st);
    });
    bind!(on_toggle_widget, |st, _w, id, enabled| {
        if let Some(wid) = WidgetId::from_id(id) {
            st.config.widgets.set_enabled(wid, enabled);
        }
    });
    bind!(on_move_widget_up, |st, _w, id| {
        if let Some(wid) = WidgetId::from_id(id) {
            st.config.widgets.move_up(wid);
        }
    });
    bind!(on_move_widget_down, |st, _w, id| {
        if let Some(wid) = WidgetId::from_id(id) {
            st.config.widgets.move_down(wid);
        }
    });
    bind!(on_toggle_session_delta, |st, _w, v| {
        st.config.widgets.show_session_auec_delta = v;
    });
    {
        let st_rc = Rc::clone(&state);
        win.on_open_config_file(move || {
            let st = st_rc.borrow();
            let path = st.write_path.clone();
            if !path.exists() {
                let mut cfg = st.config.clone();
                cfg.setup_completed = true;
                let _ = cfg.save(&path);
            }
            #[cfg(target_os = "windows")]
            {
                use std::os::windows::process::CommandExt;
                const CREATE_NO_WINDOW: u32 = 0x08000000;
                let _ = std::process::Command::new("cmd")
                    .args(["/C", "start", "", &path.to_string_lossy()])
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn();
            }
        });
    }
    {
        win.on_run_setup_wizard(move || {
            if let Ok(exe) = std::env::current_exe() {
                let _ = std::process::Command::new(exe).arg("--onboarding").spawn();
            }
        });
    }
    {
        let st_rc = Rc::clone(&state);
        let icons_rc = Rc::clone(&icons);
        let weak = win.as_weak();
        win.on_reload_config_now(move || {
            request_config_reload();
            let mut st = st_rc.borrow_mut();
            st.config = Config::load(&resolve_config_path());
            st.telemetry_is_remote = !is_loopback_host(&st.config.telemetry_host);
            st.host_input = if st.telemetry_is_remote {
                st.config.telemetry_host.clone()
            } else {
                String::new()
            };
            st.last_remote_host = st.host_input.clone();
            st.port_input = st.config.telemetry_port.to_string();
            st.reconfigure_live_telemetry();
            let msg = match st.active_language() {
                Language::De => "Neu geladen",
                Language::En => "Reloaded",
                Language::Fr => "Rechargé",
            };
            st.status_msg = Some(msg.to_string());
            if let Some(w) = weak.upgrade() {
                sync_settings_ui(&w, &st, &icons_rc);
                populate_sync_tab(&w, &st);
            }
        });
    }
    bind!(on_check_for_updates, |st, _w| {
        st.trigger_update_check();
    });
    {
        let weak = win.as_weak();
        win.on_cancel_clicked(move || {
            if let Some(w) = weak.upgrade() {
                let _ = w.hide();
            }
        });
    }
    {
        let st_rc = Rc::clone(&state);
        let weak = win.as_weak();
        win.on_sync_token_clear(move || {
            let _ = secret_store::clear_client_token();
            let lang = {
                let mut st = st_rc.borrow_mut();
                st.sync_token_originally_set = false;
                if let Ok(mut g) = st.sync_test_result.lock() {
                    *g = None;
                }
                st.active_language()
            };
            let msg = match lang {
                Language::De => "Token entfernt.",
                Language::En => "Token cleared.",
                Language::Fr => "Jeton supprimé.",
            };
            if let Some(w) = weak.upgrade() {
                w.set_sync_token_input("".into());
                w.set_sync_token_saved_hint(false);
                w.set_sync_test_status(msg.into());
                w.set_sync_test_level(0);
            }
        });
    }
    {
        let st_rc = Rc::clone(&state);
        let weak = win.as_weak();
        win.on_sync_test_connection(move || {
            let Some(w) = weak.upgrade() else { return };
            let url = w.get_sync_webapp_url().to_string();
            let input_tok = w.get_sync_token_input().to_string();
            let tok = if !input_tok.trim().is_empty() {
                input_tok
            } else {
                secret_store::load_client_token().unwrap_or_default()
            };
            let (slot, lang) = {
                let st = st_rc.borrow();
                if let Ok(mut g) = st.sync_test_result.lock() {
                    *g = None;
                }
                (Arc::clone(&st.sync_test_result), st.active_language())
            };
            let msg = match lang {
                Language::De => "Prüfe Verbindung...",
                Language::En => "Testing connection...",
                Language::Fr => "Test de connexion...",
            };
            w.set_sync_test_status(msg.into());
            w.set_sync_test_level(0);
            std::thread::spawn(move || {
                let res = crate::sync_client::test_client_connection(&url, &tok);
                if let Ok(mut g) = slot.lock() {
                    *g = Some(match res {
                        Ok(msg) => (msg, 1),
                        Err(err) => (err, 2),
                    });
                }
            });
        });
    }
    {
        win.on_sync_toggle_overlay(move || {
            crate::config::request_overlay_toggle();
        });
    }
    {
        let weak = win.as_weak();
        win.on_test_alert_sound(move || {
            if let Some(w) = weak.upgrade() {
                let preset = crate::alert_sound::preset_id_from_index(
                    w.get_sync_sound_preset_index(),
                );
                let vol = w.get_sync_sound_volume();
                let path = w.get_sync_sound_custom_path().to_string();
                crate::alert_sound::play_sound_direct(preset, vol, &path, true);
            }
        });
    }
    {
        let weak = win.as_weak();
        win.on_pick_alert_sound_file(move || {
            if let Some(path) = crate::alert_sound::pick_wav_file() {
                if let Some(w) = weak.upgrade() {
                    w.set_sync_sound_custom_path(path.into());
                }
            }
        });
    }
    {
        let st_rc = Rc::clone(&state);
        win.on_reset_overlay_tile_positions(move || {
            let mut st = st_rc.borrow_mut();
            st.config.overlay.tiles = crate::config::OverlayTilesConfig::default();
            let _ = st.config.save(&st.write_path);
            request_config_reload();
        });
    }
    {
        let st_rc = Rc::clone(&state);
        let weak = win.as_weak();
        win.on_hk_toggle_record(move |slot| {
            let mut st = st_rc.borrow_mut();
            if st.recording_hotkey_slot == Some(slot) {
                st.recording_hotkey_slot = None;
                crate::config::set_hotkey_recording_active(false);
                if let Some(w) = weak.upgrade() {
                    w.set_hk_recording_slot(-1);
                }
            } else {
                st.recording_hotkey_slot = Some(slot);
                st.recording_started_ms = current_unix_ms();
                crate::config::set_hotkey_recording_active(true);
                if let Some(w) = weak.upgrade() {
                    w.set_hk_recording_slot(slot);
                }
            }
        });
    }
    {
        let st_rc = Rc::clone(&state);
        let weak = win.as_weak();
        win.on_hk_clear(move |slot| {
            let mut st = st_rc.borrow_mut();
            if st.recording_hotkey_slot == Some(slot) {
                st.recording_hotkey_slot = None;
                crate::config::set_hotkey_recording_active(false);
                if let Some(w) = weak.upgrade() {
                    w.set_hk_recording_slot(-1);
                }
            }
            if let Some(w) = weak.upgrade() {
                set_hotkey_slot_value(&w, slot, "");
            }
        });
    }
    {
        let weak = win.as_weak();
        win.on_hk_fill_defaults(move || {
            let Some(w) = weak.upgrade() else { return };
            let defaults: [(i32, &str); 10] = [
                (0, "Alt+Shift+H"),
                (1, "Alt+Shift+O"),
                (2, "Alt+Shift+D"),
                (3, "Alt+Shift+B"),
                (4, "Alt+Shift+L"),
                (5, "Alt+Shift+G"),
                (6, "Alt+Shift+S"),
                (7, "Alt+Shift+P"),
                (8, "Ctrl+Alt+L"),
                (9, "Alt+Shift+K"),
            ];
            for (slot, val) in defaults {
                if get_hotkey_slot_value(&w, slot).trim().is_empty() {
                    set_hotkey_slot_value(&w, slot, val);
                }
            }
        });
    }
    {
        let st_rc = Rc::clone(&state);
        let icons_rc = Rc::clone(&icons);
        let weak = win.as_weak();
        win.on_save_clicked(move || {
            let mut st = st_rc.borrow_mut();
            if let Some(w) = weak.upgrade() {
                let lang = st.active_language();

                // Validate all 10 hotkey fields before saving
                let slot_labels: [&str; 10] = match lang {
                    Language::De => [
                        "Overlay ein-/ausblenden",
                        "Overlay Interaktiv-Modus",
                        "Dashboard öffnen",
                        "Blueprints öffnen",
                        "Bilanz öffnen",
                        "Gruppen & Freunde öffnen",
                        "Einstellungen öffnen",
                        "Discord Presence pausieren / fortsetzen",
                        "Quick-Lookup (Overlay + Autofokus)",
                        "RSI Lookup öffnen",
                    ],
                    Language::Fr => [
                        "Afficher/masquer l'overlay",
                        "Mode interactif de l'overlay",
                        "Ouvrir le tableau de bord",
                        "Ouvrir les plans (BP)",
                        "Ouvrir le bilan",
                        "Ouvrir Groupes & Amis",
                        "Ouvrir les paramètres",
                        "Mettre en pause / reprendre Discord",
                        "Recherche rapide (Overlay + focus)",
                        "Ouvrir la recherche RSI",
                    ],
                    Language::En => [
                        "Toggle Overlay Visibility",
                        "Toggle Overlay Interactive Mode",
                        "Open Dashboard",
                        "Open Blueprints",
                        "Open Ledger",
                        "Open Groups & Friends",
                        "Open Settings",
                        "Pause / Resume Discord Presence",
                        "Quick Lookup (Overlay + Autofocus)",
                        "Open RSI Lookup",
                    ],
                };
                let hk_values: [String; 10] = [
                    w.get_overlay_hotkey_visible().trim().to_string(),
                    w.get_overlay_hotkey_interactive().trim().to_string(),
                    w.get_hk_open_dashboard().trim().to_string(),
                    w.get_hk_open_blueprints().trim().to_string(),
                    w.get_hk_open_ledger().trim().to_string(),
                    w.get_hk_open_groups().trim().to_string(),
                    w.get_hk_open_settings().trim().to_string(),
                    w.get_hk_toggle_pause().trim().to_string(),
                    w.get_lookup_hotkey_quick().trim().to_string(),
                    w.get_hk_open_lookup().trim().to_string(),
                ];

                for (idx, val) in hk_values.iter().enumerate() {
                    if let Err(err) = crate::hotkeys::validate_hotkey_spec(val) {
                        let msg = match (err, lang) {
                            (crate::hotkeys::HotkeyValidationError::InvalidFormat, Language::De) => {
                                format!("Ungültiges Hotkey-Format bei «{}»: {val}", slot_labels[idx])
                            }
                            (crate::hotkeys::HotkeyValidationError::InvalidFormat, Language::Fr) => {
                                format!("Format de raccourci invalide pour «{}» : {val}", slot_labels[idx])
                            }
                            (crate::hotkeys::HotkeyValidationError::InvalidFormat, Language::En) => {
                                format!("Invalid hotkey format for «{}»: {val}", slot_labels[idx])
                            }
                            (crate::hotkeys::HotkeyValidationError::NeedsModifier, Language::De) => {
                                format!("Hotkey «{}» benötigt Strg, Alt, Shift oder Win (oder F1–F24).", slot_labels[idx])
                            }
                            (crate::hotkeys::HotkeyValidationError::NeedsModifier, Language::Fr) => {
                                format!("Le raccourci «{}» nécessite Ctrl, Alt, Maj ou Win (ou F1–F24).", slot_labels[idx])
                            }
                            (crate::hotkeys::HotkeyValidationError::NeedsModifier, Language::En) => {
                                format!("Hotkey «{}» requires Ctrl, Alt, Shift, or Win (or F1–F24).", slot_labels[idx])
                            }
                        };
                        st.status_msg = None;
                        st.error_msg = Some(msg);
                        sync_settings_ui(&w, &st, &icons_rc);
                        return;
                    }
                }

                let hk_refs: Vec<&str> = hk_values.iter().map(String::as_str).collect();
                if let Some((a, b)) = crate::hotkeys::check_duplicate_hotkeys(&hk_refs) {
                    let msg = match lang {
                        Language::De => format!(
                            "Doppelter Hotkey: «{}» und «{}» verwenden dieselbe Kombination.",
                            slot_labels[a], slot_labels[b]
                        ),
                        Language::Fr => format!(
                            "Raccourci en double : «{}» et «{}» utilisent la même combinaison.",
                            slot_labels[a], slot_labels[b]
                        ),
                        Language::En => format!(
                            "Duplicate hotkey: «{}» and «{}» use the same combination.",
                            slot_labels[a], slot_labels[b]
                        ),
                    };
                    st.status_msg = None;
                    st.error_msg = Some(msg);
                    sync_settings_ui(&w, &st, &icons_rc);
                    return;
                }

                // Capture Tab 8 Sync & Overlay fields before saving
                st.config.sync.enabled = w.get_sync_enabled();
                st.config.sync.webapp_url = w.get_sync_webapp_url().trim().to_string();
                st.config.sync.ws_url = w.get_sync_ws_url().trim().to_string();
                if let Ok(mins) = w.get_sync_auto_away_text().trim().parse::<u32>() {
                    st.config.sync.auto_away_minutes = mins.min(240);
                }
                st.config.sync.overlay_sound_alerts = w.get_sync_sound_alerts();
                st.config.sync.alert_sound_preset = crate::alert_sound::preset_id_from_index(
                    w.get_sync_sound_preset_index(),
                )
                .to_string();
                st.config.sync.alert_sound_volume = w.get_sync_sound_volume().clamp(0.0, 1.0);
                st.config.sync.alert_sound_custom_path =
                    w.get_sync_sound_custom_path().trim().to_string();
                st.config.sync.alert_sound_on_downed = w.get_sync_sound_on_downed();
                st.config.sync.alert_sound_on_injured = w.get_sync_sound_on_injured();
                st.config.overlay.detached_tiles = w.get_overlay_detached_tiles();
                st.config.sync.share_location = w.get_sync_share_location();
                st.config.sync.share_shard = w.get_sync_share_shard();
                st.config.sync.share_ship = w.get_sync_share_ship();
                st.config.sync.share_ship_vitals = w.get_sync_share_ship_vitals();
                st.config.sync.share_quantum = w.get_sync_share_quantum();
                st.config.sync.share_contract = w.get_sync_share_contract();
                st.config.sync.share_combat = w.get_sync_share_combat();
                st.config.sync.share_downed_sos = w.get_sync_share_downed_sos();
                st.config.sync.share_crimestat = w.get_sync_share_crimestat();

                st.config.overlay.enabled = w.get_overlay_enabled();
                st.config.overlay.auto_show_in_game = w.get_overlay_auto_show();
                if let Ok(pct) = w.get_overlay_opacity_text().trim().parse::<f32>() {
                    st.config.overlay.opacity = (pct / 100.0).clamp(0.35, 1.0);
                }
                st.config.overlay.hotkey_toggle_visible = hk_values[0].clone();
                st.config.overlay.hotkey_toggle_interactive = hk_values[1].clone();
                st.config.hotkeys.open_dashboard = hk_values[2].clone();
                st.config.hotkeys.open_blueprints = hk_values[3].clone();
                st.config.hotkeys.open_ledger = hk_values[4].clone();
                st.config.hotkeys.open_groups = hk_values[5].clone();
                st.config.hotkeys.open_settings = hk_values[6].clone();
                st.config.hotkeys.toggle_presence_pause = hk_values[7].clone();
                st.config.lookup.hotkey_quick_lookup = hk_values[8].clone();
                st.config.hotkeys.open_lookup = hk_values[9].clone();
                st.config.overlay.show_ships = w.get_overlay_show_ships();
                st.config.overlay.show_contracts = w.get_overlay_show_contracts();
                st.config.overlay.show_pings = w.get_overlay_show_pings();
                st.config.overlay.show_sos = w.get_overlay_show_sos();
                st.config.overlay.show_shard_warning = w.get_overlay_show_shard();
                st.config.lookup.clipboard_auto_check = w.get_lookup_clipboard_auto_check();
                st.config.lookup.log_trigger_enabled = w.get_lookup_log_trigger_enabled();
                st.config.lookup.kos_sound_alert = w.get_lookup_kos_sound_alert();
                st.config.lookup.overlay_show_kos_banner = w.get_lookup_overlay_show_kos_banner();

                let raw_tok = w.get_sync_token_input().trim().to_string();
                if !raw_tok.is_empty() {
                    if secret_store::save_client_token(&raw_tok).is_ok() {
                        st.sync_token_originally_set = true;
                        w.set_sync_token_input("".into());
                        w.set_sync_token_saved_hint(true);
                    }
                }

                match st.save_all() {
                    Ok(()) => {
                        st.saved = true;
                        st.error_msg = None;
                        request_config_reload();
                        let saved_text = match st.active_language() {
                            Language::De => "Gespeichert",
                            Language::En => "Saved",
                            Language::Fr => "Enregistré",
                        };
                        st.status_msg = Some(saved_text.to_string());
                        sync_settings_ui(&w, &st, &icons_rc);
                        populate_sync_tab(&w, &st);
                    }
                    Err(err) => {
                        st.status_msg = None;
                        st.error_msg = Some(err);
                        sync_settings_ui(&w, &st, &icons_rc);
                    }
                }
            }
        });
    }

    // Periodic timer to refresh live telemetry preview & async connection test status
    let timer = Timer::default();
    {
        let st_rc = Rc::clone(&state);
        let icons_rc = Rc::clone(&icons);
        let weak = win.as_weak();
        timer.start(SlintTimerMode::Repeated, Duration::from_millis(400), move || {
            if is_shutdown_all_requested_since(process_started_ms) {
                if let Some(w) = weak.upgrade() {
                    let _ = w.hide();
                }
                return;
            }
            if let Some(w) = weak.upgrade() {
                if let Ok(mut st_mut) = st_rc.try_borrow_mut() {
                    let _ = st_mut.drain_picked_sc_dir();
                    st_mut.bp_refresh_tick = st_mut.bp_refresh_tick.wrapping_add(1);
                    let tab = w.get_active_tab();
                    if (tab == 5 || tab == 6) && st_mut.bp_refresh_tick % 5 == 0 {
                        st_mut.bp_history = BlueprintHistoryStore::load_default().entries().to_vec();
                        if tab == 6 {
                            st_mut.poll_live_log();
                        }
                    }
                    if tab == 9 && st_mut.bp_refresh_tick % 5 == 0 {
                        w.set_hk_elevation_mismatch(
                            crate::overlay_win32::is_star_citizen_elevation_mismatch(),
                        );
                    }
                    sync_settings_ui(&w, &st_mut, &icons_rc);
                }
            }
        });
    }

    // Fast 40ms timer for live hotkey capture, async folder picker results & focus-to-front requests
    let hotkey_timer = Timer::default();
    {
        let st_rc = Rc::clone(&state);
        let icons_rc = Rc::clone(&icons);
        let weak = win.as_weak();
        hotkey_timer.start(SlintTimerMode::Repeated, Duration::from_millis(40), move || {
            let Some(w) = weak.upgrade() else { return };
            if let Some(maybe_tab) = crate::config::take_settings_focus_request() {
                if let Some(tab) = maybe_tab {
                    w.set_active_tab(tab.clamp(0, 9));
                }
                if let Some(hwnd) = crate::overlay_win32::find_current_process_hwnd() {
                    crate::overlay_win32::bring_hwnd_to_front(hwnd);
                }
            }
            if let Ok(mut st_mut) = st_rc.try_borrow_mut() {
                if st_mut.drain_picked_sc_dir() {
                    sync_settings_ui(&w, &st_mut, &icons_rc);
                }
            }
            let (slot, started_ms) = {
                let Ok(st) = st_rc.try_borrow() else { return };
                (st.recording_hotkey_slot, st.recording_started_ms)
            };
            let Some(slot) = slot else { return };
            if current_unix_ms().saturating_sub(started_ms) < 180 {
                return;
            }
            match crate::hotkeys::poll_captured_hotkey() {
                crate::hotkeys::CaptureResult::Captured(spec) => {
                    set_hotkey_slot_value(&w, slot, &spec);
                    if let Ok(mut st) = st_rc.try_borrow_mut() {
                        st.recording_hotkey_slot = None;
                    }
                    crate::config::set_hotkey_recording_active(false);
                    w.set_hk_recording_slot(-1);
                }
                crate::hotkeys::CaptureResult::Cancelled => {
                    if let Ok(mut st) = st_rc.try_borrow_mut() {
                        st.recording_hotkey_slot = None;
                    }
                    crate::config::set_hotkey_recording_active(false);
                    w.set_hk_recording_slot(-1);
                }
                crate::hotkeys::CaptureResult::None => {}
            }
        });
    }

    let _ = win.run();
    crate::config::set_hotkey_recording_active(false);
    drop(hotkey_timer);
    drop(timer);
    let saved = state.borrow().saved;
    saved
}

fn get_hotkey_slot_value(win: &SettingsWindow, slot: i32) -> String {
    match slot {
        0 => win.get_overlay_hotkey_visible().to_string(),
        1 => win.get_overlay_hotkey_interactive().to_string(),
        2 => win.get_hk_open_dashboard().to_string(),
        3 => win.get_hk_open_blueprints().to_string(),
        4 => win.get_hk_open_ledger().to_string(),
        5 => win.get_hk_open_groups().to_string(),
        6 => win.get_hk_open_settings().to_string(),
        7 => win.get_hk_toggle_pause().to_string(),
        8 => win.get_lookup_hotkey_quick().to_string(),
        9 => win.get_hk_open_lookup().to_string(),
        _ => String::new(),
    }
}

fn set_hotkey_slot_value(win: &SettingsWindow, slot: i32, val: &str) {
    match slot {
        0 => win.set_overlay_hotkey_visible(val.into()),
        1 => win.set_overlay_hotkey_interactive(val.into()),
        2 => win.set_hk_open_dashboard(val.into()),
        3 => win.set_hk_open_blueprints(val.into()),
        4 => win.set_hk_open_ledger(val.into()),
        5 => win.set_hk_open_groups(val.into()),
        6 => win.set_hk_open_settings(val.into()),
        7 => win.set_hk_toggle_pause(val.into()),
        8 => win.set_lookup_hotkey_quick(val.into()),
        9 => win.set_hk_open_lookup(val.into()),
        _ => {}
    }
}

/// Öffnet den integrierten 3-Schritt-Onboarding-Assistenten. Gibt `true` zurück, wenn abgeschlossen.
pub fn run_onboarding_window() -> bool {
    let Some(_instance_guard) = crate::single_instance::SingleInstanceGuard::try_acquire(
        crate::single_instance::SingleInstanceSlot::OnboardingWindow,
    ) else {
        crate::overlay_win32::allow_any_foreground_window();
        crate::config::request_onboarding_focus();
        return false;
    };

    let process_started_ms = current_unix_ms();
    let read_path = resolve_config_path();
    let write_path = resolve_writable_config_path();
    let config = Config::load(&read_path);

    let Ok(win) = OnboardingWindow::new() else {
        return false;
    };
    let icons = Rc::new(IconCache::load());
    let state = Rc::new(RefCell::new(SettingsState::new(config, write_path, true)));

    sync_onboarding_ui(&win, &state.borrow(), &icons);

    macro_rules! bind_ob {
        ($method:ident, |$st:ident, $w:ident $(, $arg:ident)*| $body:block) => {{
            let st_rc = Rc::clone(&state);
            let icons_rc = Rc::clone(&icons);
            let weak = win.as_weak();
            win.$method(move |$($arg),*| {
                #[allow(unused_mut)]
                let mut $st = st_rc.borrow_mut();
                if let Some($w) = weak.upgrade() {
                    $body
                    sync_onboarding_ui(&$w, &$st, &icons_rc);
                }
            });
        }};
    }

    bind_ob!(on_select_language, |st, _w, idx| {
        st.config.language = match idx {
            1 => "de",
            2 => "en",
            3 => "fr",
            _ => "auto",
        }
        .to_string();
        st.dir_feedback = None;
        st.ui_sc_dirs_dirty.set(true);
    });
    {
        let st_rc = Rc::clone(&state);
        let weak = win.as_weak();
        win.on_add_sc_dir(move || {
            let started = match st_rc.try_borrow() {
                Ok(st) => st.start_pick_sc_dir(),
                Err(_) => false,
            };
            if started {
                if let Some(w) = weak.upgrade() {
                    w.set_is_picking_dir(true);
                }
            }
        });
    }
    bind_ob!(on_auto_detect_dirs, |st, _w| {
        st.auto_detect_sc_dirs();
    });
    {
        let st_rc = Rc::clone(&state);
        let icons_rc = Rc::clone(&icons);
        let weak = win.as_weak();
        win.on_remove_sc_dir(move |idx| {
            let Ok(idx) = usize::try_from(idx) else {
                return;
            };
            let st_rc = Rc::clone(&st_rc);
            let icons_rc = Rc::clone(&icons_rc);
            let weak = weak.clone();
            Timer::single_shot(Duration::from_millis(0), move || {
                let Ok(mut st) = st_rc.try_borrow_mut() else {
                    return;
                };
                st.remove_sc_dir_at(idx);
                if let Some(w) = weak.upgrade() {
                    sync_onboarding_ui(&w, &st, &icons_rc);
                }
            });
        });
    }
    bind_ob!(on_select_telemetry_mode, |st, _w, is_remote| {
        st.telemetry_is_remote = is_remote;
        if is_remote {
            if st.host_input.trim().is_empty() && !st.last_remote_host.trim().is_empty() {
                st.host_input = st.last_remote_host.clone();
            }
            if let Ok(valid) = validate_remote_telemetry_host(&st.host_input) {
                st.config.telemetry_host = valid;
            }
        } else {
            if !st.host_input.trim().is_empty() {
                st.last_remote_host = st.host_input.clone();
            }
            st.config.telemetry_host = DEFAULT_TELEMETRY_HOST.to_string();
        }
        if let Ok(mut res) = st.test_result.lock() {
            *res = None;
        }
        st.error_msg = None;
        st.reconfigure_live_telemetry();
    });
    bind_ob!(on_host_edited, |st, _w, val| {
        st.host_input = val.to_string();
        st.last_remote_host = st.host_input.clone();
        if st.telemetry_is_remote {
            if let Ok(valid) = validate_remote_telemetry_host(&st.host_input) {
                st.config.telemetry_host = valid;
                st.reconfigure_live_telemetry();
            }
        }
    });
    bind_ob!(on_passphrase_edited, |st, _w, val| {
        st.passphrase_input = val.to_string();
        st.passphrase_dirty = true;
    });
    bind_ob!(on_toggle_show_passphrase, |st, _w| {
        st.show_passphrase = !st.show_passphrase;
    });
    bind_ob!(on_clear_passphrase, |st, _w| {
        st.passphrase_input.clear();
        st.passphrase_dirty = true;
    });
    bind_ob!(on_port_edited, |st, _w, val| {
        st.port_input = val.to_string();
        if let Ok(p) = st.port_input.trim().parse::<u16>() {
            if p >= 1024 {
                st.config.telemetry_port = p;
                st.reconfigure_live_telemetry();
            }
        }
    });
    bind_ob!(on_test_connection, |st, _w| {
        st.trigger_connection_test();
    });
    bind_ob!(on_toggle_rich_presence_enabled, |st, _w, v| {
        st.config.rich_presence_enabled = v;
    });
    bind_ob!(on_select_preset, |st, _w, idx| {
        apply_preset_by_index(&mut st.config, idx);
    });
    bind_ob!(on_toggle_autostart, |st, _w, v| {
        st.autostart_enabled = v;
    });
    bind_ob!(on_toggle_require_process, |st, _w, v| {
        st.config.require_running_process = v;
    });
    {
        let st_rc = Rc::clone(&state);
        let icons_rc = Rc::clone(&icons);
        let weak = win.as_weak();
        win.on_finish_clicked(move || {
            let mut st = st_rc.borrow_mut();
            if let Some(w) = weak.upgrade() {
                match st.save_all() {
                    Ok(()) => {
                        st.saved = true;
                        let _ = w.hide();
                    }
                    Err(err) => {
                        st.error_msg = Some(err);
                        sync_onboarding_ui(&w, &st, &icons_rc);
                    }
                }
            }
        });
    }

    let timer = Timer::default();
    {
        let st_rc = Rc::clone(&state);
        let icons_rc = Rc::clone(&icons);
        let weak = win.as_weak();
        timer.start(SlintTimerMode::Repeated, Duration::from_millis(150), move || {
            if is_shutdown_all_requested_since(process_started_ms) {
                if let Some(w) = weak.upgrade() {
                    let _ = w.hide();
                }
                return;
            }
            if crate::config::take_onboarding_focus_request() {
                if let Some(hwnd) = crate::overlay_win32::find_current_process_hwnd() {
                    crate::overlay_win32::bring_hwnd_to_front(hwnd);
                }
            }
            if let Some(w) = weak.upgrade() {
                if let Ok(mut st) = st_rc.try_borrow_mut() {
                    let _ = st.drain_picked_sc_dir();
                    sync_onboarding_ui(&w, &st, &icons_rc);
                }
            }
        });
    }

    let _ = win.run();
    drop(timer);
    let saved = state.borrow().saved;
    saved
}
