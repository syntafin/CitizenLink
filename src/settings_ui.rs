use crate::autostart;
use crate::config::{
    discover_sc_base_dirs, resolve_config_path, resolve_writable_config_path, Config,
};
use crate::i18n::{Language, Strings};
use crate::layout::{
    BlockSlot, LargeImageMode, LargeTextMode, LayoutPreset, LocationDetail, PresenceBlock,
    SeparatorStyle, SmallImageMode, SmallTextMode, TimerMode, DISCORD_FIELD_MAX_CHARS,
};
use crate::secret_store;
use crate::state::{build_preview_fixture, PresenceState, PreviewScenario, RenderedPresence};
use crate::telemetry::{
    test_connection_blocking, TelemetryClient, TelemetryConnectionState, TelemetryTestOutcome,
};
use crate::telemetry_setup::{self, TelemetrySetupStatus};
use crate::wizard;
use eframe::egui;
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;

const SC_LOGO_BYTES: &[u8] = include_bytes!("../images/STARCITIZEN_WHITE.png");
const MFR_ANVIL_BYTES: &[u8] = include_bytes!("../images/manufactures/anvil.png");
const MFR_AEGIS_BYTES: &[u8] = include_bytes!("../images/manufactures/aegis.png");
const MFR_CRUSADER_BYTES: &[u8] = include_bytes!("../images/manufactures/crusader.png");
const MFR_MISC_BYTES: &[u8] = include_bytes!("../images/manufactures/misc.png");

// Star Citizen Cockpit Dark Palette
const BG_CANVAS: egui::Color32 = egui::Color32::from_rgb(16, 20, 26);
const BG_SURFACE: egui::Color32 = egui::Color32::from_rgb(23, 28, 36);
const BG_DISCORD: egui::Color32 = egui::Color32::from_rgb(28, 31, 38);
const BORDER_SUBTLE: egui::Color32 = egui::Color32::from_rgb(42, 50, 64);
const TEXT_PRIMARY: egui::Color32 = egui::Color32::from_rgb(230, 236, 244);
const TEXT_MUTED: egui::Color32 = egui::Color32::from_rgb(154, 166, 184);
const ACCENT_BLUE: egui::Color32 = egui::Color32::from_rgb(56, 152, 216);
const STATUS_OK: egui::Color32 = egui::Color32::from_rgb(76, 217, 132);
const STATUS_WARN: egui::Color32 = egui::Color32::from_rgb(245, 178, 56);
const STATUS_ERR: egui::Color32 = egui::Color32::from_rgb(238, 96, 96);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SettingsTab {
    Layout,
    Telemetry,
    Privacy,
    General,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WindowMode {
    Settings,
    Onboarding { step: u8 },
}

struct SettingsApp {
    mode: WindowMode,
    config: Config,
    autostart_enabled: bool,
    write_path: PathBuf,
    tab: SettingsTab,
    saved: bool,
    error_msg: Option<String>,
    telemetry_status: TelemetrySetupStatus,
    telemetry_setup_applied: bool,

    // Passphrase & Live-Telemetrie-Vorschau
    passphrase_input: String,
    passphrase_originally_set: bool,
    passphrase_dirty: bool,
    show_passphrase: bool,
    port_input: String,
    testing_connection: Arc<Mutex<bool>>,
    test_result: Arc<Mutex<Option<TelemetryTestOutcome>>>,
    live_telemetry: TelemetryClient,

    // Vorschau-Steuerung & Texturen
    preview_scenario: PreviewScenario,
    use_live_preview: bool,
    textures: HashMap<&'static str, egui::TextureHandle>,
}

impl SettingsApp {
    fn new(config: Config, write_path: PathBuf, mode: WindowMode) -> Self {
        let mut config = config;
        if matches!(mode, WindowMode::Onboarding { .. }) {
            let discovered = discover_sc_base_dirs();
            if !discovered.is_empty() {
                config.sc_base_dirs = discovered;
            }
        }
        let telemetry_status = telemetry_setup::inspect_telemetry_setup(&config.sc_base_dirs);
        let stored_pass = secret_store::load_passphrase();
        let passphrase_originally_set = stored_pass.is_some();
        let passphrase_input = stored_pass.clone().unwrap_or_default();
        let port_input = config.telemetry_port.to_string();

        let live_telemetry =
            TelemetryClient::start(config.use_telemetry, config.telemetry_port, stored_pass);

        Self {
            mode,
            config,
            autostart_enabled: autostart::is_enabled(),
            write_path,
            tab: SettingsTab::Layout,
            saved: false,
            error_msg: None,
            telemetry_status,
            telemetry_setup_applied: false,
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
            textures: HashMap::new(),
        }
    }

    fn ensure_textures(&mut self, ctx: &egui::Context) {
        if !self.textures.is_empty() {
            return;
        }
        let entries: [(&'static str, &[u8]); 5] = [
            ("starcitizen_white", SC_LOGO_BYTES),
            ("anvil", MFR_ANVIL_BYTES),
            ("aegis", MFR_AEGIS_BYTES),
            ("crusader", MFR_CRUSADER_BYTES),
            ("misc", MFR_MISC_BYTES),
        ];
        for (key, bytes) in entries {
            if let Ok(img) = image::load_from_memory(bytes) {
                let rgba = img.to_rgba8();
                let size = [rgba.width() as usize, rgba.height() as usize];
                let color_image = egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw());
                let handle =
                    ctx.load_texture(format!("icon_{key}"), color_image, egui::TextureOptions::LINEAR);
                self.textures.insert(key, handle);
            }
        }
    }

    fn active_language(&self) -> Language {
        Language::from_config_str(&self.config.language)
    }

    fn build_live_preview(&self, lang: Language) -> (RenderedPresence, bool) {
        if self.use_live_preview && self.config.use_telemetry {
            if let Some(live_snap) = self.live_telemetry.latest() {
                let mut state = PresenceState::default();
                if !self.config.preferred_env.trim().is_empty() {
                    state.env = Some(self.config.preferred_env.trim().to_string());
                } else {
                    state.env = Some("LIVE".to_string());
                }
                let rendered = state.render_with_telemetry(lang, &self.config, Some(&live_snap));
                return (rendered, true);
            }
        }

        let (state, snap) = build_preview_fixture(self.preview_scenario, &self.config.preferred_env);
        let tel_opt = self.config.use_telemetry.then_some(&snap);
        let rendered = state.render_with_telemetry(lang, &self.config, tel_opt);
        (rendered, false)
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

        let port = self.config.telemetry_port;
        let pass = self.passphrase_input.clone();
        let busy_flag = Arc::clone(&self.testing_connection);
        let res_slot = Arc::clone(&self.test_result);

        thread::spawn(move || {
            let outcome = test_connection_blocking(port, &pass);
            if let Ok(mut res) = res_slot.lock() {
                *res = Some(outcome);
            }
            if let Ok(mut busy) = busy_flag.lock() {
                *busy = false;
            }
        });
    }

    fn save_all(&mut self) -> Result<(), String> {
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
                sc_telemetry_client::Passphrase::parse(trimmed)
                    .map_err(|_| "Ungültige Passphrase (max. 128 druckbare ASCII-Zeichen).".to_string())?;
                secret_store::save_passphrase(trimmed)?;
                self.passphrase_originally_set = true;
            }
            self.passphrase_dirty = false;
        }

        self.config.setup_completed = true;
        self.config.save(&self.write_path)?;
        autostart::set_enabled(self.autostart_enabled)?;
        Ok(())
    }
}

fn apply_cockpit_theme(ctx: &egui::Context) {
    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = BG_CANVAS;
    visuals.panel_fill = BG_CANVAS;
    visuals.faint_bg_color = BG_SURFACE;
    visuals.extreme_bg_color = egui::Color32::from_rgb(12, 15, 20);
    visuals.override_text_color = Some(TEXT_PRIMARY);
    visuals.selection.bg_fill = ACCENT_BLUE;
    visuals.selection.stroke = egui::Stroke::new(1.0_f32, egui::Color32::WHITE);
    visuals.widgets.noninteractive.bg_fill = BG_SURFACE;
    visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.inactive.bg_fill = egui::Color32::from_rgb(30, 37, 48);
    visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0_f32, BORDER_SUBTLE);
    visuals.widgets.inactive.rounding = egui::Rounding::same(5.0);
    visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(40, 49, 64);
    visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0_f32, ACCENT_BLUE);
    visuals.widgets.hovered.rounding = egui::Rounding::same(5.0);
    visuals.widgets.active.bg_fill = ACCENT_BLUE;
    visuals.widgets.active.rounding = egui::Rounding::same(5.0);
    ctx.set_visuals(visuals);

    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(8.0, 6.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    ctx.set_style(style);
}

fn card_frame() -> egui::Frame {
    egui::Frame::none()
        .fill(BG_SURFACE)
        .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
        .rounding(egui::Rounding::same(8.0))
        .inner_margin(egui::Margin::same(12.0))
}

fn option_toggle(ui: &mut egui::Ui, value: &mut bool, label: &str, description: &str) -> bool {
    let resp = ui.checkbox(value, egui::RichText::new(label).strong().color(TEXT_PRIMARY));
    ui.indent(label, |ui| {
        ui.label(egui::RichText::new(description).small().color(TEXT_MUTED));
    });
    ui.add_space(5.0);
    resp.changed()
}

fn block_label(block: PresenceBlock, lang: Language) -> &'static str {
    match (block, lang) {
        (PresenceBlock::ModeAndSystem, Language::De) => "Modus & System (PU: Stanton)",
        (PresenceBlock::ModeAndSystem, Language::En) => "Mode & System (PU: Stanton)",
        (PresenceBlock::ModeAndSystem, Language::Fr) => "Mode & Système (PU : Stanton)",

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

        (PresenceBlock::OperatorMode, Language::De) => "Tätigkeit (Mining, Salvage, Scan, …)",
        (PresenceBlock::OperatorMode, Language::En) => "Activity (Mining, Salvage, Scan, …)",
        (PresenceBlock::OperatorMode, Language::Fr) => "Activité (Minage, Récup., Scan, …)",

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

impl eframe::App for SettingsApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.ensure_textures(ctx);
        // Repaint regelmäßig für Live-Verbindungsstatus & Test-Ergebnis
        ctx.request_repaint_after(std::time::Duration::from_millis(350));

        let lang = self.active_language();
        let tr = lang.strings();

        let title = match self.mode {
            WindowMode::Settings => tr.settings_window_title,
            WindowMode::Onboarding { .. } => tr.onboarding_title,
        };
        ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.to_string()));

        match self.mode {
            WindowMode::Settings => self.render_settings_view(ctx, lang, tr),
            WindowMode::Onboarding { step } => self.render_onboarding_view(ctx, lang, tr, step),
        }
    }
}

impl SettingsApp {
    fn render_discord_preview_card(
        &mut self,
        ui: &mut egui::Ui,
        lang: Language,
        tr: &Strings,
        show_scenario_bar: bool,
    ) {
        let (rendered, is_live) = self.build_live_preview(lang);
        let conn_state = self.live_telemetry.connection_state();

        egui::Frame::none()
            .fill(BG_DISCORD)
            .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
            .rounding(egui::Rounding::same(10.0))
            .inner_margin(egui::Margin::same(12.0))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());

                // Kopfzeile: Titel + Live/Szenario-Steuerung
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(tr.settings_preview_title)
                            .small()
                            .strong()
                            .color(TEXT_MUTED),
                    );
                    if is_live {
                        ui.label(
                            egui::RichText::new(format!("• {}", tr.preview_live_badge))
                                .small()
                                .strong()
                                .color(STATUS_OK),
                        );
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let (status_color, status_text) = match conn_state {
                            TelemetryConnectionState::Connected => (STATUS_OK, tr.conn_status_connected),
                            TelemetryConnectionState::Connecting => (STATUS_WARN, tr.conn_status_connecting),
                            TelemetryConnectionState::Unauthenticated => (STATUS_ERR, tr.conn_status_unauth),
                            TelemetryConnectionState::MissingPassphrase => {
                                (STATUS_WARN, tr.conn_status_missing_pass)
                            }
                            TelemetryConnectionState::Disabled => (TEXT_MUTED, tr.conn_status_disabled),
                            TelemetryConnectionState::Disconnected => (TEXT_MUTED, tr.conn_status_offline),
                        };
                        ui.label(egui::RichText::new(status_text).small().color(status_color));
                    });
                });

                ui.add_space(8.0);

                // Discord Activity Layout: Icon links + Text rechts
                ui.horizontal(|ui| {
                    // Großes Bild + optional kleines Badge
                    let icon_size = egui::vec2(62.0, 62.0);
                    let (rect, response) = ui.allocate_exact_size(icon_size, egui::Sense::hover());
                    ui.painter()
                        .rect_filled(rect, egui::Rounding::same(8.0), egui::Color32::from_rgb(16, 18, 22));

                    let large_tex = self
                        .textures
                        .get(rendered.large_image.as_str())
                        .or_else(|| self.textures.get("starcitizen_white"));
                    if let Some(tex) = large_tex {
                        ui.painter().image(
                            tex.id(),
                            rect.shrink(4.0),
                            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                            egui::Color32::WHITE,
                        );
                    }
                    response.on_hover_text(&rendered.large_text);

                    if let Some(small_key) = &rendered.small_image {
                        let badge_rect = egui::Rect::from_min_size(
                            egui::pos2(rect.max.x - 22.0, rect.max.y - 22.0),
                            egui::vec2(24.0, 24.0),
                        );
                        ui.painter().circle_filled(
                            badge_rect.center(),
                            13.0,
                            BG_DISCORD,
                        );
                        ui.painter().circle_filled(
                            badge_rect.center(),
                            11.0,
                            egui::Color32::from_rgb(20, 24, 30),
                        );
                        if let Some(stex) = self.textures.get(small_key.as_str()) {
                            ui.painter().image(
                                stex.id(),
                                badge_rect.shrink(3.0),
                                egui::Rect::from_min_max(
                                    egui::pos2(0.0, 0.0),
                                    egui::pos2(1.0, 1.0),
                                ),
                                egui::Color32::WHITE,
                            );
                        }
                    }

                    ui.add_space(8.0);

                    ui.vertical(|ui| {
                        ui.label(
                            egui::RichText::new(tr.settings_preview_playing)
                                .strong()
                                .color(egui::Color32::WHITE),
                        );
                        ui.label(
                            egui::RichText::new(&rendered.details)
                                .color(egui::Color32::from_rgb(220, 224, 232)),
                        );
                        ui.label(
                            egui::RichText::new(&rendered.state)
                                .small()
                                .color(egui::Color32::from_rgb(184, 190, 200)),
                        );
                        if rendered.start_timestamp.is_some() {
                            ui.label(
                                egui::RichText::new(tr.preview_elapsed_sample)
                                    .small()
                                    .color(TEXT_MUTED),
                            );
                        }
                    });
                });

                if show_scenario_bar {
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(4.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            egui::RichText::new(format!("{}:", tr.preview_scenario_label))
                                .small()
                                .color(TEXT_MUTED),
                        );
                        for scenario in [
                            PreviewScenario::QuantumFlight,
                            PreviewScenario::Mining,
                            PreviewScenario::ActiveContract,
                            PreviewScenario::Combat,
                            PreviewScenario::OnFootEva,
                            PreviewScenario::Downed,
                        ] {
                            let selected = !is_live && self.preview_scenario == scenario;
                            if ui
                                .selectable_label(selected, scenario_label(scenario, lang))
                                .clicked()
                            {
                                self.preview_scenario = scenario;
                                self.use_live_preview = false;
                            }
                        }

                        // Zeichenlängen-Indikator (Discord Limit: 128)
                        let max_len = rendered
                            .details
                            .chars()
                            .count()
                            .max(rendered.state.chars().count());
                        let len_color = if max_len >= DISCORD_FIELD_MAX_CHARS {
                            STATUS_ERR
                        } else if max_len >= 100 {
                            STATUS_WARN
                        } else {
                            TEXT_MUTED
                        };
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            ui.label(
                                egui::RichText::new(format!("{max_len}/{DISCORD_FIELD_MAX_CHARS}"))
                                    .small()
                                    .color(len_color),
                            );
                        });
                    });
                }
            });
    }

    fn render_settings_view(&mut self, ctx: &egui::Context, lang: Language, tr: &Strings) {
        // Footer
        egui::TopBottomPanel::bottom("settings_footer")
            .frame(
                egui::Frame::none()
                    .fill(BG_SURFACE)
                    .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .inner_margin(egui::Margin::symmetric(14.0, 10.0)),
            )
            .show(ctx, |ui| {
                if let Some(err) = &self.error_msg {
                    ui.colored_label(STATUS_ERR, err);
                    ui.add_space(4.0);
                }
                ui.horizontal(|ui| {
                    if ui.button(tr.settings_reset).clicked() {
                        let setup_done = self.config.setup_completed;
                        let dirs = self.config.sc_base_dirs.clone();
                        self.config = Config::default();
                        self.config.setup_completed = setup_done;
                        self.config.sc_base_dirs = dirs;
                        self.port_input = self.config.telemetry_port.to_string();
                    }

                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new(tr.settings_save)
                                        .strong()
                                        .color(egui::Color32::WHITE),
                                )
                                .fill(ACCENT_BLUE),
                            )
                            .clicked()
                        {
                            match self.save_all() {
                                Ok(()) => {
                                    self.saved = true;
                                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                                }
                                Err(err) => self.error_msg = Some(err),
                            }
                        }

                        if ui.button(tr.settings_cancel).clicked() {
                            self.saved = false;
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    });
                });
            });

        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(BG_CANVAS).inner_margin(egui::Margin::same(14.0)))
            .show(ctx, |ui| {
                // Persistente Live-Vorschau
                self.render_discord_preview_card(ui, lang, tr, true);
                ui.add_space(10.0);

                // Tab-Navigation
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.tab, SettingsTab::Layout, tr.settings_tab_layout);
                    ui.selectable_value(
                        &mut self.tab,
                        SettingsTab::Telemetry,
                        tr.settings_tab_telemetry,
                    );
                    ui.selectable_value(
                        &mut self.tab,
                        SettingsTab::Privacy,
                        tr.settings_tab_privacy,
                    );
                    ui.selectable_value(
                        &mut self.tab,
                        SettingsTab::General,
                        tr.settings_tab_general,
                    );
                });
                ui.separator();
                ui.add_space(8.0);

                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| match self.tab {
                        SettingsTab::Layout => self.render_layout_tab(ui, lang, tr),
                        SettingsTab::Telemetry => self.render_telemetry_tab(ui, tr),
                        SettingsTab::Privacy => self.render_privacy_tab(ui, tr),
                        SettingsTab::General => self.render_general_tab(ui, tr),
                    });
            });
    }

    fn render_layout_tab(&mut self, ui: &mut egui::Ui, lang: Language, tr: &Strings) {
        // 1. Schnell-Presets
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new(tr.layout_presets_title).strong());
            ui.add_space(4.0);
            ui.horizontal_wrapped(|ui| {
                for (preset, label) in [
                    (LayoutPreset::Standard, tr.preset_standard),
                    (LayoutPreset::Compact, tr.preset_compact),
                    (LayoutPreset::DetailedPilot, tr.preset_detailed),
                    (LayoutPreset::PrivacyStreamer, tr.preset_streamer),
                ] {
                    let selected = self.config.layout.preset == preset;
                    if ui.selectable_label(selected, label).clicked() {
                        self.config.layout.apply_preset(preset);
                        if preset == LayoutPreset::DetailedPilot {
                            self.config.show_contract = true;
                            self.config.show_location = true;
                            self.config.show_region_or_shard = true;
                            self.config.show_operator_mode = true;
                        } else if preset == LayoutPreset::PrivacyStreamer {
                            self.config.show_location = false;
                            self.config.show_region_or_shard = false;
                            self.config.show_contract = false;
                            self.config.show_crime_stat = false;
                            self.config.show_balance_auec = false;
                        }
                    }
                }
                if self.config.layout.preset == LayoutPreset::Custom {
                    ui.label(
                        egui::RichText::new(format!("• {}", tr.preset_custom))
                            .small()
                            .color(ACCENT_BLUE),
                    );
                }
            });
        });

        ui.add_space(8.0);

        // 2. Bausteine zuordnen & sortieren
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new(tr.layout_available_title).strong());
            ui.add_space(6.0);

            // Aktive Reihenfolge Zeile 1 & Zeile 2
            ui.columns(2, |cols| {
                cols[0].label(egui::RichText::new(tr.layout_line1_title).small().strong().color(ACCENT_BLUE));
                cols[0].add_space(2.0);
                let l1 = self.config.layout.details_blocks.clone();
                if l1.is_empty() {
                    cols[0].label(egui::RichText::new("—").small().color(TEXT_MUTED));
                }
                for (idx, block) in l1.iter().enumerate() {
                    cols[0].horizontal(|ui| {
                        if ui.add_enabled(idx > 0, egui::Button::new("▲").small()).clicked() {
                            self.config.layout.move_block(*block, -1);
                        }
                        if ui
                            .add_enabled(idx + 1 < l1.len(), egui::Button::new("▼").small())
                            .clicked()
                        {
                            self.config.layout.move_block(*block, 1);
                        }
                        let mut text = egui::RichText::new(block_label(*block, lang)).small();
                        if !self.config.is_gate_enabled_for_block(*block) {
                            text = text.strikethrough().color(TEXT_MUTED);
                        }
                        ui.label(text);
                    });
                }

                cols[1].label(egui::RichText::new(tr.layout_line2_title).small().strong().color(ACCENT_BLUE));
                cols[1].add_space(2.0);
                let l2 = self.config.layout.state_blocks.clone();
                if l2.is_empty() {
                    cols[1].label(egui::RichText::new("—").small().color(TEXT_MUTED));
                }
                for (idx, block) in l2.iter().enumerate() {
                    cols[1].horizontal(|ui| {
                        if ui.add_enabled(idx > 0, egui::Button::new("▲").small()).clicked() {
                            self.config.layout.move_block(*block, -1);
                        }
                        if ui
                            .add_enabled(idx + 1 < l2.len(), egui::Button::new("▼").small())
                            .clicked()
                        {
                            self.config.layout.move_block(*block, 1);
                        }
                        let mut text = egui::RichText::new(block_label(*block, lang)).small();
                        if !self.config.is_gate_enabled_for_block(*block) {
                            text = text.strikethrough().color(TEXT_MUTED);
                        }
                        ui.label(text);
                    });
                }
            });

            ui.add_space(8.0);
            ui.separator();
            ui.add_space(6.0);

            // Alle verfügbaren Bausteine mit 3-Wege-Schalter (Zeile 1 / Zeile 2 / Aus)
            egui::Grid::new("blocks_assign_grid")
                .num_columns(2)
                .spacing([12.0, 4.0])
                .striped(true)
                .show(ui, |ui| {
                    for &block in PresenceBlock::ALL {
                        let current = self.config.layout.slot_of(block);
                        ui.label(block_label(block, lang));
                        ui.horizontal(|ui| {
                            if ui
                                .selectable_label(current == BlockSlot::Details, tr.layout_slot_line1)
                                .clicked()
                            {
                                self.config.layout.set_block_slot(block, BlockSlot::Details);
                                self.config.enable_gate_for_block(block);
                            }
                            if ui
                                .selectable_label(current == BlockSlot::State, tr.layout_slot_line2)
                                .clicked()
                            {
                                self.config.layout.set_block_slot(block, BlockSlot::State);
                                self.config.enable_gate_for_block(block);
                            }
                            if ui
                                .selectable_label(current == BlockSlot::Hidden, tr.layout_slot_off)
                                .clicked()
                            {
                                self.config.layout.set_block_slot(block, BlockSlot::Hidden);
                            }
                        });
                        ui.end_row();
                    }
                });
        });

        ui.add_space(8.0);

        // 3. Optik, Trennzeichen, Bilder & Timer
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new(tr.layout_style_title).strong());
            ui.add_space(6.0);

            egui::Grid::new("layout_style_grid")
                .num_columns(2)
                .spacing([16.0, 8.0])
                .show(ui, |ui| {
                    // Trennzeichen
                    ui.label(tr.layout_separator_label);
                    ui.horizontal(|ui| {
                        for sep in [
                            SeparatorStyle::Bullet,
                            SeparatorStyle::Pipe,
                            SeparatorStyle::Dash,
                            SeparatorStyle::Slash,
                        ] {
                            if ui
                                .selectable_label(
                                    self.config.layout.separator == sep,
                                    format!("  {}  ", sep.preview_symbol()),
                                )
                                .clicked()
                            {
                                self.config.layout.separator = sep;
                                self.config.layout.mark_custom();
                            }
                        }
                    });
                    ui.end_row();

                    // Orts-Detailgrad
                    ui.label(tr.layout_loc_detail_label);
                    ui.horizontal(|ui| {
                        if ui
                            .selectable_label(
                                self.config.layout.location_detail == LocationDetail::Short,
                                tr.layout_loc_short,
                            )
                            .clicked()
                        {
                            self.config.layout.location_detail = LocationDetail::Short;
                            self.config.layout.mark_custom();
                        }
                        if ui
                            .selectable_label(
                                self.config.layout.location_detail == LocationDetail::Full,
                                tr.layout_loc_full,
                            )
                            .clicked()
                        {
                            self.config.layout.location_detail = LocationDetail::Full;
                            self.config.layout.mark_custom();
                        }
                    });
                    ui.end_row();

                    // Großes Bild
                    ui.label(tr.layout_large_img_label);
                    egui::ComboBox::from_id_salt("large_img_combo")
                        .selected_text(match self.config.layout.large_image {
                            LargeImageMode::StarCitizenLogo => tr.layout_large_img_sc,
                            LargeImageMode::ManufacturerWhenSeated => tr.layout_large_img_mfr,
                        })
                        .show_ui(ui, |ui| {
                            if ui
                                .selectable_value(
                                    &mut self.config.layout.large_image,
                                    LargeImageMode::StarCitizenLogo,
                                    tr.layout_large_img_sc,
                                )
                                .changed()
                            {
                                self.config.layout.mark_custom();
                            }
                            if ui
                                .selectable_value(
                                    &mut self.config.layout.large_image,
                                    LargeImageMode::ManufacturerWhenSeated,
                                    tr.layout_large_img_mfr,
                                )
                                .changed()
                            {
                                self.config.layout.mark_custom();
                            }
                        });
                    ui.end_row();

                    // Hover-Text Großes Bild
                    ui.label(tr.layout_large_txt_label);
                    egui::ComboBox::from_id_salt("large_txt_combo")
                        .selected_text(match self.config.layout.large_text {
                            LargeTextMode::ModeAndBuild => tr.layout_large_txt_mode,
                            LargeTextMode::PlayerAndLocation => tr.layout_large_txt_player,
                            LargeTextMode::FullLocationPath => tr.layout_large_txt_loc,
                            LargeTextMode::ShipName => tr.layout_large_txt_ship,
                        })
                        .show_ui(ui, |ui| {
                            for (val, label) in [
                                (LargeTextMode::ModeAndBuild, tr.layout_large_txt_mode),
                                (LargeTextMode::PlayerAndLocation, tr.layout_large_txt_player),
                                (LargeTextMode::FullLocationPath, tr.layout_large_txt_loc),
                                (LargeTextMode::ShipName, tr.layout_large_txt_ship),
                            ] {
                                if ui
                                    .selectable_value(&mut self.config.layout.large_text, val, label)
                                    .changed()
                                {
                                    self.config.layout.mark_custom();
                                }
                            }
                        });
                    ui.end_row();

                    // Kleines Bild
                    ui.label(tr.layout_small_img_label);
                    egui::ComboBox::from_id_salt("small_img_combo")
                        .selected_text(match self.config.layout.small_image {
                            SmallImageMode::ManufacturerWhenSeated => tr.layout_small_img_mfr,
                            SmallImageMode::Off => tr.layout_small_img_off,
                        })
                        .show_ui(ui, |ui| {
                            for (val, label) in [
                                (SmallImageMode::ManufacturerWhenSeated, tr.layout_small_img_mfr),
                                (SmallImageMode::Off, tr.layout_small_img_off),
                            ] {
                                if ui
                                    .selectable_value(
                                        &mut self.config.layout.small_image,
                                        val,
                                        label,
                                    )
                                    .changed()
                                {
                                    self.config.layout.mark_custom();
                                }
                            }
                        });
                    ui.end_row();

                    // Kleiner Hover-Text
                    ui.label(tr.layout_small_txt_label);
                    egui::ComboBox::from_id_salt("small_txt_combo")
                        .selected_text(match self.config.layout.small_text {
                            SmallTextMode::ShipName => tr.layout_small_txt_ship,
                            SmallTextMode::RoleAndShip => tr.layout_small_txt_role,
                            SmallTextMode::OperatorMode => tr.layout_small_txt_op,
                        })
                        .show_ui(ui, |ui| {
                            for (val, label) in [
                                (SmallTextMode::ShipName, tr.layout_small_txt_ship),
                                (SmallTextMode::RoleAndShip, tr.layout_small_txt_role),
                                (SmallTextMode::OperatorMode, tr.layout_small_txt_op),
                            ] {
                                if ui
                                    .selectable_value(&mut self.config.layout.small_text, val, label)
                                    .changed()
                                {
                                    self.config.layout.mark_custom();
                                }
                            }
                        });
                    ui.end_row();

                    // Timer
                    ui.label(tr.layout_timer_label);
                    egui::ComboBox::from_id_salt("timer_combo")
                        .selected_text(match self.config.layout.timer {
                            TimerMode::ModeElapsed => tr.layout_timer_mode,
                            TimerMode::SessionElapsed => tr.layout_timer_session,
                            TimerMode::Off => tr.layout_timer_off,
                        })
                        .show_ui(ui, |ui| {
                            for (val, label) in [
                                (TimerMode::ModeElapsed, tr.layout_timer_mode),
                                (TimerMode::SessionElapsed, tr.layout_timer_session),
                                (TimerMode::Off, tr.layout_timer_off),
                            ] {
                                if ui
                                    .selectable_value(&mut self.config.layout.timer, val, label)
                                    .changed()
                                {
                                    self.config.layout.mark_custom();
                                }
                            }
                        });
                    ui.end_row();
                });
        });
    }

    fn render_passphrase_card(&mut self, ui: &mut egui::Ui, tr: &Strings) {
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.label(egui::RichText::new(tr.passphrase_card_title).strong());
            ui.add_space(4.0);
            ui.label(egui::RichText::new(tr.passphrase_guide).small().color(TEXT_MUTED));
            ui.add_space(8.0);

            ui.horizontal(|ui| {
                ui.label(format!("{}:", tr.passphrase_label));
                let edit = egui::TextEdit::singleline(&mut self.passphrase_input)
                    .password(!self.show_passphrase)
                    .desired_width(280.0);
                if ui.add(edit).changed() {
                    self.passphrase_dirty = true;
                }
                let toggle_label = if self.show_passphrase {
                    tr.passphrase_hide
                } else {
                    tr.passphrase_show
                };
                if ui.button(toggle_label).clicked() {
                    self.show_passphrase = !self.show_passphrase;
                }
                if !self.passphrase_input.is_empty() && ui.button(tr.passphrase_clear).clicked() {
                    self.passphrase_input.clear();
                    self.passphrase_dirty = true;
                }
            });

            if self.passphrase_originally_set && !self.passphrase_dirty {
                ui.label(egui::RichText::new(tr.passphrase_saved_hint).small().color(STATUS_OK));
            }

            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.label(format!("{}:", tr.passphrase_port_label));
                if ui
                    .add(egui::TextEdit::singleline(&mut self.port_input).desired_width(70.0))
                    .changed()
                {
                    if let Ok(p) = self.port_input.trim().parse::<u16>() {
                        if p >= 1024 {
                            self.config.telemetry_port = p;
                        }
                    }
                }

                ui.add_space(8.0);
                let is_testing = self.testing_connection.lock().map(|g| *g).unwrap_or(false);
                let btn_label = if is_testing {
                    tr.passphrase_testing
                } else {
                    tr.passphrase_test_btn
                };
                if ui
                    .add_enabled(!is_testing, egui::Button::new(btn_label))
                    .clicked()
                {
                    self.trigger_connection_test();
                }
            });

            if let Ok(guard) = self.test_result.lock() {
                if let Some(outcome) = guard.as_ref() {
                    ui.add_space(4.0);
                    match outcome {
                        TelemetryTestOutcome::Connected { .. } => {
                            ui.colored_label(STATUS_OK, tr.test_ok_prefix);
                        }
                        TelemetryTestOutcome::MissingPassphrase => {
                            ui.colored_label(STATUS_WARN, tr.test_missing);
                        }
                        TelemetryTestOutcome::InvalidPassphraseFormat => {
                            ui.colored_label(STATUS_ERR, tr.test_invalid_format);
                        }
                        TelemetryTestOutcome::Unauthenticated => {
                            ui.colored_label(STATUS_ERR, tr.test_unauth);
                        }
                        TelemetryTestOutcome::Unreachable => {
                            ui.colored_label(STATUS_WARN, tr.test_unreachable);
                        }
                        TelemetryTestOutcome::OtherError(msg) => {
                            ui.colored_label(STATUS_ERR, msg);
                        }
                    }
                }
            }
        });
    }

    fn render_telemetry_tab(&mut self, ui: &mut egui::Ui, tr: &Strings) {
        if option_toggle(
            ui,
            &mut self.config.use_telemetry,
            tr.settings_use_telemetry_label,
            tr.settings_use_telemetry_desc,
        ) {
            self.live_telemetry.reconfigure(
                self.config.use_telemetry,
                self.config.telemetry_port,
                (!self.passphrase_input.trim().is_empty()).then(|| self.passphrase_input.clone()),
            );
        }

        ui.add_enabled_ui(self.config.use_telemetry, |ui| {
            self.render_passphrase_card(ui, tr);
            ui.add_space(8.0);

            // user.cfg Helfer-Karte
            card_frame().show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.label(egui::RichText::new(tr.tel_setup_title).strong());
                ui.add_space(4.0);

                if self.telemetry_status.channels.is_empty() {
                    ui.label(
                        egui::RichText::new(tr.tel_setup_no_channels)
                            .small()
                            .color(TEXT_MUTED),
                    );
                } else {
                    for ch in &self.telemetry_status.channels {
                        if ch.configured {
                            ui.colored_label(
                                STATUS_OK,
                                format!("✓ {}: {}", ch.label, tr.tel_setup_cfg_ok),
                            );
                        } else {
                            ui.colored_label(
                                STATUS_WARN,
                                format!("✗ {}: {}", ch.label, tr.tel_setup_cfg_missing),
                            );
                        }
                    }
                }

                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if !self.telemetry_status.is_fully_ready()
                        && !self.telemetry_status.channels.is_empty()
                        && ui.button(tr.tel_setup_apply_btn).clicked()
                    {
                        match telemetry_setup::apply_telemetry_setup(&self.config.sc_base_dirs) {
                            Ok(new_status) => {
                                self.telemetry_status = new_status;
                                self.telemetry_setup_applied = true;
                                self.error_msg = None;
                            }
                            Err(err) => self.error_msg = Some(err),
                        }
                    }
                    if ui.button(tr.tel_setup_refresh_btn).clicked() {
                        self.telemetry_status =
                            telemetry_setup::inspect_telemetry_setup(&self.config.sc_base_dirs);
                    }
                });

                if self.telemetry_setup_applied {
                    ui.add_space(4.0);
                    ui.colored_label(
                        STATUS_OK,
                        egui::RichText::new(tr.tel_setup_applied_hint).small(),
                    );
                }
            });
        });
    }

    fn render_privacy_tab(&mut self, ui: &mut egui::Ui, tr: &Strings) {
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());
            option_toggle(
                ui,
                &mut self.config.show_location,
                tr.settings_location_label,
                tr.settings_location_desc,
            );
            option_toggle(
                ui,
                &mut self.config.show_region_or_shard,
                tr.settings_region_label,
                tr.settings_region_desc,
            );
            option_toggle(
                ui,
                &mut self.config.show_eva_and_on_foot,
                tr.settings_eva_label,
                tr.settings_eva_desc,
            );
            option_toggle(
                ui,
                &mut self.config.show_crew_role,
                tr.settings_crew_label,
                tr.settings_crew_desc,
            );
            option_toggle(
                ui,
                &mut self.config.show_operator_mode,
                tr.settings_op_mode_label,
                tr.settings_op_mode_desc,
            );
            option_toggle(
                ui,
                &mut self.config.show_flight_details,
                tr.settings_flight_label,
                tr.settings_flight_desc,
            );
            option_toggle(
                ui,
                &mut self.config.show_contract,
                tr.settings_contract_label,
                tr.settings_contract_desc,
            );
            option_toggle(
                ui,
                &mut self.config.show_downed_status,
                tr.settings_downed_label,
                tr.settings_downed_desc,
            );
            option_toggle(
                ui,
                &mut self.config.show_combat_status,
                tr.settings_combat_label,
                tr.settings_combat_desc,
            );
            option_toggle(
                ui,
                &mut self.config.show_ship_health,
                tr.settings_ship_health_label,
                tr.settings_ship_health_desc,
            );
            option_toggle(
                ui,
                &mut self.config.show_crime_stat,
                tr.settings_crimestat_label,
                tr.settings_crimestat_desc,
            );
            option_toggle(
                ui,
                &mut self.config.show_environment,
                tr.settings_environment_label,
                tr.settings_environment_desc,
            );
            option_toggle(
                ui,
                &mut self.config.show_vitals_warning,
                tr.settings_vitals_label,
                tr.settings_vitals_desc,
            );
            option_toggle(
                ui,
                &mut self.config.show_balance_auec,
                tr.settings_balance_label,
                tr.settings_balance_desc,
            );
            option_toggle(
                ui,
                &mut self.config.show_debug_perf,
                tr.settings_debug_perf_label,
                tr.settings_debug_perf_desc,
            );
        });
    }

    fn render_general_tab(&mut self, ui: &mut egui::Ui, tr: &Strings) {
        card_frame().show(ui, |ui| {
            ui.set_width(ui.available_width());

            // Sprache
            ui.label(egui::RichText::new(tr.settings_lang_label).strong());
            let selected_lang_text =
                match self.config.language.trim().to_ascii_lowercase().as_str() {
                    "de" => "Deutsch",
                    "en" => "English",
                    "fr" => "Français",
                    _ => tr.settings_lang_auto,
                };
            egui::ComboBox::from_id_salt("language_combo")
                .selected_text(selected_lang_text)
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut self.config.language,
                        "auto".to_string(),
                        tr.settings_lang_auto,
                    );
                    ui.selectable_value(&mut self.config.language, "de".to_string(), "Deutsch");
                    ui.selectable_value(&mut self.config.language, "en".to_string(), "English");
                    ui.selectable_value(&mut self.config.language, "fr".to_string(), "Français");
                });
            ui.label(egui::RichText::new(tr.settings_lang_desc).small().color(TEXT_MUTED));
            ui.add_space(10.0);

            // Environment
            ui.label(egui::RichText::new(tr.settings_env_label).strong());
            let env_display = if self.config.preferred_env.trim().is_empty() {
                tr.tray_env_auto
            } else {
                self.config.preferred_env.as_str()
            };
            egui::ComboBox::from_id_salt("env_combo")
                .selected_text(env_display)
                .show_ui(ui, |ui| {
                    ui.selectable_value(
                        &mut self.config.preferred_env,
                        String::new(),
                        tr.tray_env_auto,
                    );
                    for env_name in ["LIVE", "PTU", "EPTU", "TECH-PREVIEW"] {
                        ui.selectable_value(
                            &mut self.config.preferred_env,
                            env_name.to_string(),
                            env_name,
                        );
                    }
                });
            ui.label(egui::RichText::new(tr.settings_env_desc).small().color(TEXT_MUTED));
            ui.add_space(10.0);

            // Star Citizen Ordner
            self.render_sc_dirs_section(ui, tr);
            ui.add_space(10.0);

            option_toggle(
                ui,
                &mut self.config.require_running_process,
                tr.tray_require_process,
                tr.settings_require_process_desc,
            );
            option_toggle(
                ui,
                &mut self.autostart_enabled,
                tr.tray_autostart,
                tr.settings_autostart_desc,
            );
        });
    }

    fn render_sc_dirs_section(&mut self, ui: &mut egui::Ui, tr: &Strings) {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(tr.settings_dirs_label).strong());
            if ui.button(tr.settings_dirs_add).clicked() {
                if let Some(picked) = wizard::pick_folder(tr.wizard_folder_picker_title) {
                    wizard::upsert_sc_base_dir(&mut self.config.sc_base_dirs, &picked);
                    self.telemetry_status =
                        telemetry_setup::inspect_telemetry_setup(&self.config.sc_base_dirs);
                }
            }
        });
        ui.label(egui::RichText::new(tr.settings_dirs_desc).small().color(TEXT_MUTED));
        if self.config.sc_base_dirs.is_empty() {
            ui.label(
                egui::RichText::new(tr.settings_dirs_empty)
                    .italics()
                    .color(TEXT_MUTED),
            );
        } else {
            let mut remove_idx: Option<usize> = None;
            for (idx, dir) in self.config.sc_base_dirs.iter().enumerate() {
                ui.horizontal(|ui| {
                    if ui.small_button("✕").clicked() {
                        remove_idx = Some(idx);
                    }
                    ui.monospace(dir);
                });
            }
            if let Some(idx) = remove_idx {
                self.config.sc_base_dirs.remove(idx);
                self.telemetry_status =
                    telemetry_setup::inspect_telemetry_setup(&self.config.sc_base_dirs);
            }
        }
    }

    fn render_onboarding_view(
        &mut self,
        ctx: &egui::Context,
        lang: Language,
        tr: &Strings,
        step: u8,
    ) {
        egui::TopBottomPanel::bottom("onboarding_footer")
            .frame(
                egui::Frame::none()
                    .fill(BG_SURFACE)
                    .stroke(egui::Stroke::new(1.0_f32, BORDER_SUBTLE))
                    .inner_margin(egui::Margin::symmetric(14.0, 10.0)),
            )
            .show(ctx, |ui| {
                if let Some(err) = &self.error_msg {
                    ui.colored_label(STATUS_ERR, err);
                    ui.add_space(4.0);
                }
                ui.horizontal(|ui| {
                    if step > 0 && ui.button(tr.onboarding_back).clicked() {
                        self.mode = WindowMode::Onboarding { step: step - 1 };
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if step < 2 {
                            if ui
                                .add(
                                    egui::Button::new(
                                        egui::RichText::new(tr.onboarding_next)
                                            .strong()
                                            .color(egui::Color32::WHITE),
                                    )
                                    .fill(ACCENT_BLUE),
                                )
                                .clicked()
                            {
                                self.mode = WindowMode::Onboarding { step: step + 1 };
                            }
                        } else if ui
                            .add(
                                egui::Button::new(
                                    egui::RichText::new(tr.onboarding_finish)
                                        .strong()
                                        .color(egui::Color32::WHITE),
                                )
                                .fill(ACCENT_BLUE),
                            )
                            .clicked()
                        {
                            match self.save_all() {
                                Ok(()) => {
                                    self.saved = true;
                                    ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                                }
                                Err(err) => self.error_msg = Some(err),
                            }
                        }
                    });
                });
            });

        egui::CentralPanel::default()
            .frame(egui::Frame::none().fill(BG_CANVAS).inner_margin(egui::Margin::same(16.0)))
            .show(ctx, |ui| {
                // Schritt-Indikator
                ui.horizontal(|ui| {
                    for (idx, label) in [
                        (0u8, tr.onboarding_step1),
                        (1u8, tr.onboarding_step2),
                        (2u8, tr.onboarding_step3),
                    ] {
                        let color = if idx == step {
                            ACCENT_BLUE
                        } else if idx < step {
                            STATUS_OK
                        } else {
                            TEXT_MUTED
                        };
                        ui.label(egui::RichText::new(label).strong().color(color));
                        if idx < 2 {
                            ui.label(egui::RichText::new("/").color(BORDER_SUBTLE));
                        }
                    }
                });
                ui.add_space(10.0);

                egui::ScrollArea::vertical().show(ui, |ui| match step {
                    0 => {
                        card_frame().show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            self.render_sc_dirs_section(ui, tr);
                        });
                    }
                    1 => {
                        self.render_passphrase_card(ui, tr);
                        ui.add_space(8.0);
                        ui.label(
                            egui::RichText::new(tr.onboarding_skip_telemetry)
                                .small()
                                .color(TEXT_MUTED),
                        );
                    }
                    _ => {
                        self.render_discord_preview_card(ui, lang, tr, true);
                        ui.add_space(10.0);
                        card_frame().show(ui, |ui| {
                            ui.set_width(ui.available_width());
                            ui.label(egui::RichText::new(tr.layout_presets_title).strong());
                            ui.add_space(4.0);
                            ui.horizontal_wrapped(|ui| {
                                for (preset, label) in [
                                    (LayoutPreset::Standard, tr.preset_standard),
                                    (LayoutPreset::Compact, tr.preset_compact),
                                    (LayoutPreset::DetailedPilot, tr.preset_detailed),
                                    (LayoutPreset::PrivacyStreamer, tr.preset_streamer),
                                ] {
                                    if ui
                                        .selectable_label(self.config.layout.preset == preset, label)
                                        .clicked()
                                    {
                                        self.config.layout.apply_preset(preset);
                                    }
                                }
                            });
                            ui.add_space(8.0);
                            option_toggle(
                                ui,
                                &mut self.autostart_enabled,
                                tr.tray_autostart,
                                tr.settings_autostart_desc,
                            );
                            option_toggle(
                                ui,
                                &mut self.config.require_running_process,
                                tr.tray_require_process,
                                tr.settings_require_process_desc,
                            );
                        });
                    }
                });
            });
    }
}

fn run_window(mode: WindowMode) -> bool {
    let read_path = resolve_config_path();
    let write_path = resolve_writable_config_path();
    let config = Config::load(&read_path);
    let tr = Language::from_config_str(&config.language).strings();
    let initial_title = match mode {
        WindowMode::Settings => tr.settings_window_title,
        WindowMode::Onboarding { .. } => tr.onboarding_title,
    }
    .to_string();

    let saved_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let saved_flag_clone = Arc::clone(&saved_flag);

    let (init_size, min_size) = match mode {
        WindowMode::Settings => ([780.0, 680.0], [640.0, 520.0]),
        WindowMode::Onboarding { .. } => ([680.0, 540.0], [580.0, 460.0]),
    };

    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size(init_size)
            .with_min_inner_size(min_size),
        ..Default::default()
    };

    let _ = eframe::run_native(
        &initial_title,
        options,
        Box::new(move |cc| {
            apply_cockpit_theme(&cc.egui_ctx);
            let app = SettingsApp::new(config, write_path, mode);
            Ok(Box::new(SavedTrackingApp {
                inner: app,
                saved_flag: saved_flag_clone,
            }))
        }),
    );

    saved_flag.load(std::sync::atomic::Ordering::SeqCst)
}

/// Öffnet das Einstellungsfenster. Gibt `true` zurück, wenn gespeichert wurde.
pub fn run_settings_window() -> bool {
    run_window(WindowMode::Settings)
}

/// Öffnet den integrierten 3-Schritt-Onboarding-Assistenten. Gibt `true` zurück, wenn abgeschlossen.
pub fn run_onboarding_window() -> bool {
    run_window(WindowMode::Onboarding { step: 0 })
}

struct SavedTrackingApp {
    inner: SettingsApp,
    saved_flag: Arc<std::sync::atomic::AtomicBool>,
}

impl eframe::App for SavedTrackingApp {
    fn update(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        self.inner.update(ctx, frame);
        if self.inner.saved {
            self.saved_flag
                .store(true, std::sync::atomic::Ordering::SeqCst);
        }
    }
}
