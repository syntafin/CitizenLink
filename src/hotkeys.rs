use crate::config::Config;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

pub const MOD_ALT: u32 = 0x0001;
pub const MOD_CONTROL: u32 = 0x0002;
pub const MOD_SHIFT: u32 = 0x0004;
pub const MOD_WIN: u32 = 0x0008;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GlobalHotkeyAction {
    OverlayToggleVisible,
    OverlayToggleInteractive,
    OverlayQuickLookup,
    OpenMainTab(i32),
    OpenSettings,
    TogglePresencePause,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyValidationError {
    InvalidFormat,
    NeedsModifier,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureResult {
    None,
    Cancelled,
    Captured(String),
}

pub fn is_standalone_allowed_vk(vk: u32) -> bool {
    // F1..=F24, Pause, ScrollLock, PrintScreen, Insert
    (0x70..=0x87).contains(&vk) || matches!(vk, 0x13 | 0x91 | 0x2C | 0x2D)
}

/// Parses hotkey expressions like `"Alt+Shift+H"`, `"Ctrl+Alt+O"`, `"Ctrl+Shift+Numpad5"`, or `"F9"` into `(modifiers, vk_code)`.
pub fn parse_hotkey(spec: &str) -> Option<(u32, u32)> {
    let trimmed = spec.trim();
    if trimmed.is_empty() {
        return None;
    }

    let mut mods = 0u32;
    let mut vk: Option<u32> = None;

    for raw_part in trimmed.split('+') {
        let part = raw_part.trim().to_ascii_uppercase();
        if part.is_empty() {
            return None;
        }
        match part.as_str() {
            "ALT" => mods |= MOD_ALT,
            "CTRL" | "CONTROL" => mods |= MOD_CONTROL,
            "SHIFT" => mods |= MOD_SHIFT,
            "WIN" | "SUPER" => mods |= MOD_WIN,
            s if s.len() == 1 => {
                let ch = s.as_bytes()[0];
                if ch.is_ascii_alphanumeric() && vk.is_none() {
                    vk = Some(ch as u32);
                } else {
                    return None;
                }
            }
            s if s.starts_with('F') && s.len() <= 3 => {
                let num: u32 = s[1..].parse().ok()?;
                if (1..=24).contains(&num) && vk.is_none() {
                    vk = Some(0x70 + num - 1);
                } else {
                    return None;
                }
            }
            s if s.starts_with("NUMPAD") || s.starts_with("NUM") => {
                let digits = s
                    .strip_prefix("NUMPAD")
                    .or_else(|| s.strip_prefix("NUM"))?;
                let num: u32 = digits.parse().ok()?;
                if num <= 9 && vk.is_none() {
                    vk = Some(0x60 + num);
                } else {
                    return None;
                }
            }
            "INSERT" | "INS" if vk.is_none() => vk = Some(0x2D),
            "DELETE" | "DEL" if vk.is_none() => vk = Some(0x2E),
            "HOME" if vk.is_none() => vk = Some(0x24),
            "END" if vk.is_none() => vk = Some(0x23),
            "PAGEUP" | "PGUP" if vk.is_none() => vk = Some(0x21),
            "PAGEDOWN" | "PGDN" if vk.is_none() => vk = Some(0x22),
            "SPACE" if vk.is_none() => vk = Some(0x20),
            "TAB" if vk.is_none() => vk = Some(0x09),
            "PAUSE" if vk.is_none() => vk = Some(0x13),
            "SCROLLLOCK" | "SCROLL" if vk.is_none() => vk = Some(0x91),
            "PRINTSCREEN" | "PRTSC" if vk.is_none() => vk = Some(0x2C),
            "UP" if vk.is_none() => vk = Some(0x26),
            "DOWN" if vk.is_none() => vk = Some(0x28),
            "LEFT" if vk.is_none() => vk = Some(0x25),
            "RIGHT" if vk.is_none() => vk = Some(0x27),
            "PLUS" if vk.is_none() => vk = Some(0xBB),
            "MINUS" if vk.is_none() => vk = Some(0xBD),
            "COMMA" if vk.is_none() => vk = Some(0xBC),
            "PERIOD" if vk.is_none() => vk = Some(0xBE),
            _ => return None,
        }
    }

    vk.map(|k| (mods, k))
}

/// Formats `(modifiers, vk_code)` into canonical `"Ctrl+Alt+Shift+Win+Key"` form.
pub fn format_hotkey(mods: u32, vk: u32) -> String {
    let mut parts: Vec<String> = Vec::with_capacity(5);
    if mods & MOD_CONTROL != 0 {
        parts.push("Ctrl".to_string());
    }
    if mods & MOD_ALT != 0 {
        parts.push("Alt".to_string());
    }
    if mods & MOD_SHIFT != 0 {
        parts.push("Shift".to_string());
    }
    if mods & MOD_WIN != 0 {
        parts.push("Win".to_string());
    }

    let key = match vk {
        0x30..=0x39 | 0x41..=0x5A => ((vk as u8) as char).to_string(),
        0x70..=0x87 => format!("F{}", vk - 0x70 + 1),
        0x60..=0x69 => format!("Numpad{}", vk - 0x60),
        0x2D => "Insert".to_string(),
        0x2E => "Delete".to_string(),
        0x24 => "Home".to_string(),
        0x23 => "End".to_string(),
        0x21 => "PageUp".to_string(),
        0x22 => "PageDown".to_string(),
        0x20 => "Space".to_string(),
        0x09 => "Tab".to_string(),
        0x13 => "Pause".to_string(),
        0x91 => "ScrollLock".to_string(),
        0x2C => "PrintScreen".to_string(),
        0x26 => "Up".to_string(),
        0x28 => "Down".to_string(),
        0x25 => "Left".to_string(),
        0x27 => "Right".to_string(),
        0xBB => "Plus".to_string(),
        0xBD => "Minus".to_string(),
        0xBC => "Comma".to_string(),
        0xBE => "Period".to_string(),
        _ => format!("0x{vk:02X}"),
    };
    parts.push(key);
    parts.join("+")
}

/// Validates a hotkey specification string. Empty/whitespace returns `Ok(None)`.
pub fn validate_hotkey_spec(spec: &str) -> Result<Option<(u32, u32)>, HotkeyValidationError> {
    if spec.trim().is_empty() {
        return Ok(None);
    }
    let Some((mods, vk)) = parse_hotkey(spec) else {
        return Err(HotkeyValidationError::InvalidFormat);
    };
    if mods == 0 && !is_standalone_allowed_vk(vk) {
        return Err(HotkeyValidationError::NeedsModifier);
    }
    Ok(Some((mods, vk)))
}

/// Checks for duplicate normalized `(mods, vk)` bindings among non-empty specs.
pub fn check_duplicate_hotkeys(specs: &[&str]) -> Option<(usize, usize)> {
    let mut seen: Vec<(usize, (u32, u32))> = Vec::new();
    for (idx, spec) in specs.iter().enumerate() {
        if spec.trim().is_empty() {
            continue;
        }
        if let Some(parsed) = parse_hotkey(spec) {
            if let Some((prev_idx, _)) = seen.iter().find(|(_, p)| *p == parsed) {
                return Some((*prev_idx, idx));
            }
            seen.push((idx, parsed));
        }
    }
    None
}

#[cfg(windows)]
fn is_vk_currently_down(vk: u32) -> bool {
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::GetAsyncKeyState;
    unsafe { (GetAsyncKeyState(vk as i32) as u16 & 0x8000) != 0 }
}

#[cfg(windows)]
fn current_modifier_mask() -> u32 {
    let mut mods = 0u32;
    if is_vk_currently_down(0x11) || is_vk_currently_down(0xA2) || is_vk_currently_down(0xA3) {
        mods |= MOD_CONTROL;
    }
    if is_vk_currently_down(0x12) || is_vk_currently_down(0xA4) || is_vk_currently_down(0xA5) {
        mods |= MOD_ALT;
    }
    if is_vk_currently_down(0x10) || is_vk_currently_down(0xA0) || is_vk_currently_down(0xA1) {
        mods |= MOD_SHIFT;
    }
    if is_vk_currently_down(0x5B) || is_vk_currently_down(0x5C) {
        mods |= MOD_WIN;
    }
    mods
}

#[cfg(windows)]
pub fn poll_captured_hotkey() -> CaptureResult {
    if is_vk_currently_down(0x1B) {
        return CaptureResult::Cancelled;
    }

    let mods = current_modifier_mask();

    let mut candidates: Vec<u32> = Vec::with_capacity(88);
    candidates.extend(0x41..=0x5A); // A-Z
    candidates.extend(0x30..=0x39); // 0-9
    candidates.extend(0x70..=0x87); // F1-F24
    candidates.extend(0x60..=0x69); // Numpad0-9
    candidates.extend([
        0x2D, 0x2E, 0x24, 0x23, 0x21, 0x22, // Ins, Del, Home, End, PgUp, PgDn
        0x13, 0x91, 0x2C, // Pause, ScrollLock, PrintScreen
        0x20, 0x09, // Space, Tab
        0x26, 0x28, 0x25, 0x27, // Up, Down, Left, Right
        0xBB, 0xBD, 0xBC, 0xBE, // Plus, Minus, Comma, Period
    ]);

    for vk in candidates {
        if is_vk_currently_down(vk) && (mods != 0 || is_standalone_allowed_vk(vk)) {
            return CaptureResult::Captured(format_hotkey(mods, vk));
        }
    }

    CaptureResult::None
}

#[cfg(not(windows))]
pub fn poll_captured_hotkey() -> CaptureResult {
    CaptureResult::None
}

const BINDING_COUNT: usize = 10;

fn hotkey_bindings(config: &Config) -> [(GlobalHotkeyAction, &str); BINDING_COUNT] {
    [
        (
            GlobalHotkeyAction::OverlayToggleVisible,
            config.overlay.hotkey_toggle_visible.as_str(),
        ),
        (
            GlobalHotkeyAction::OverlayToggleInteractive,
            config.overlay.hotkey_toggle_interactive.as_str(),
        ),
        (
            GlobalHotkeyAction::OpenMainTab(0),
            config.hotkeys.open_dashboard.as_str(),
        ),
        (
            GlobalHotkeyAction::OpenMainTab(1),
            config.hotkeys.open_blueprints.as_str(),
        ),
        (
            GlobalHotkeyAction::OpenMainTab(2),
            config.hotkeys.open_ledger.as_str(),
        ),
        (
            GlobalHotkeyAction::OpenMainTab(3),
            config.hotkeys.open_groups.as_str(),
        ),
        (
            GlobalHotkeyAction::OpenSettings,
            config.hotkeys.open_settings.as_str(),
        ),
        (
            GlobalHotkeyAction::TogglePresencePause,
            config.hotkeys.toggle_presence_pause.as_str(),
        ),
        (
            GlobalHotkeyAction::OverlayQuickLookup,
            config.lookup.hotkey_quick_lookup.as_str(),
        ),
        (
            GlobalHotkeyAction::OpenMainTab(4),
            config.hotkeys.open_lookup.as_str(),
        ),
    ]
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PolledBinding {
    action: GlobalHotkeyAction,
    mods: u32,
    vk: u32,
    prev_vk_down: bool,
}

#[derive(Debug, Default)]
struct HotkeyPoller {
    bindings: Vec<PolledBinding>,
}

impl HotkeyPoller {
    fn from_config<F>(cfg: &Config, mut is_vk_down: F) -> Self
    where
        F: FnMut(u32) -> bool,
    {
        let mut bindings = Vec::with_capacity(BINDING_COUNT);
        for (action, spec) in hotkey_bindings(cfg) {
            if let Ok(Some((mods, vk))) = validate_hotkey_spec(spec) {
                let prev_vk_down = is_vk_down(vk);
                bindings.push(PolledBinding {
                    action,
                    mods,
                    vk,
                    prev_vk_down,
                });
            }
        }
        Self { bindings }
    }

    fn is_empty(&self) -> bool {
        self.bindings.is_empty()
    }

    fn poll_step<F>(
        &mut self,
        current_mods: u32,
        mut is_vk_down: F,
        suppressed: bool,
    ) -> Vec<GlobalHotkeyAction>
    where
        F: FnMut(u32) -> bool,
    {
        let mut triggered = Vec::new();
        for binding in &mut self.bindings {
            let cur_down = is_vk_down(binding.vk);
            let was_down = binding.prev_vk_down;
            binding.prev_vk_down = cur_down;
            if !suppressed && cur_down && !was_down && current_mods == binding.mods {
                triggered.push(binding.action);
            }
        }
        triggered
    }
}

pub struct GlobalHotkeyManager {
    reload_cfg: Arc<Mutex<Option<Config>>>,
    stop: Arc<AtomicBool>,
    handle: Option<JoinHandle<()>>,
}

impl GlobalHotkeyManager {
    pub fn start<F>(initial: &Config, on_action: F) -> Self
    where
        F: Fn(GlobalHotkeyAction) + Send + 'static,
    {
        let reload_cfg: Arc<Mutex<Option<Config>>> = Arc::new(Mutex::new(None));
        let stop = Arc::new(AtomicBool::new(false));

        #[cfg(windows)]
        let handle = {
            let init_cfg = initial.clone();
            let reload_slot = Arc::clone(&reload_cfg);
            let stop_flag = Arc::clone(&stop);
            Some(thread::spawn(move || {
                run_win32_hotkey_loop(init_cfg, reload_slot, stop_flag, on_action);
            }))
        };

        #[cfg(not(windows))]
        let handle = {
            let _ = (initial, on_action);
            None
        };

        Self {
            reload_cfg,
            stop,
            handle,
        }
    }

    pub fn reload(&self, config: &Config) {
        if let Ok(mut slot) = self.reload_cfg.lock() {
            *slot = Some(config.clone());
        }
    }

    pub fn shutdown(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }
}

impl Drop for GlobalHotkeyManager {
    fn drop(&mut self) {
        self.shutdown();
    }
}

#[cfg(windows)]
fn run_win32_hotkey_loop<F>(
    initial: Config,
    reload_cfg: Arc<Mutex<Option<Config>>>,
    stop: Arc<AtomicBool>,
    on_action: F,
) where
    F: Fn(GlobalHotkeyAction) + Send + 'static,
{
    let mut poller = HotkeyPoller::from_config(&initial, is_vk_currently_down);

    while !stop.load(Ordering::SeqCst) {
        let next_cfg = reload_cfg.lock().ok().and_then(|mut g| g.take());
        if let Some(cfg) = next_cfg {
            poller = HotkeyPoller::from_config(&cfg, is_vk_currently_down);
        }

        if !poller.is_empty() {
            let suppressed = crate::config::is_hotkey_recording_active();
            let mods = current_modifier_mask();
            for action in poller.poll_step(mods, is_vk_currently_down, suppressed) {
                on_action(action);
            }
            thread::sleep(std::time::Duration::from_millis(15));
        } else {
            thread::sleep(std::time::Duration::from_millis(100));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_config() -> Config {
        let mut cfg = Config::default();
        cfg.overlay.hotkey_toggle_visible = "Alt+Shift+H".to_string();
        cfg.overlay.hotkey_toggle_interactive = "Alt+Shift+O".to_string();
        cfg.hotkeys.open_dashboard = "Alt+Shift+D".to_string();
        cfg.hotkeys.open_blueprints = "Alt+Shift+B".to_string();
        cfg.hotkeys.open_ledger = "Alt+Shift+L".to_string();
        cfg.hotkeys.open_groups = "Alt+Shift+G".to_string();
        cfg.hotkeys.open_settings = "Alt+Shift+S".to_string();
        cfg.hotkeys.toggle_presence_pause = "Alt+Shift+P".to_string();
        cfg.lookup.hotkey_quick_lookup = "Ctrl+Alt+L".to_string();
        cfg.hotkeys.open_lookup = "Alt+Shift+K".to_string();
        cfg
    }

    #[test]
    fn parse_hotkey_supports_standard_and_extended_combos() {
        assert_eq!(parse_hotkey("Alt+Shift+H"), Some((MOD_ALT | MOD_SHIFT, b'H' as u32)));
        assert_eq!(parse_hotkey("Ctrl+Alt+O"), Some((MOD_CONTROL | MOD_ALT, b'O' as u32)));
        assert_eq!(parse_hotkey("Alt+F9"), Some((MOD_ALT, 0x78)));
        assert_eq!(
            parse_hotkey("Ctrl+Shift+Numpad5"),
            Some((MOD_CONTROL | MOD_SHIFT, 0x65))
        );
        assert_eq!(parse_hotkey("F12"), Some((0, 0x7B)));
        assert_eq!(parse_hotkey("Insert"), Some((0, 0x2D)));
        assert_eq!(parse_hotkey(""), None);
        assert_eq!(parse_hotkey("Alt+"), None);
        assert_eq!(parse_hotkey("Ctrl+FooBar"), None);
        assert_eq!(parse_hotkey("Ctrl+A+B"), None);
    }

    #[test]
    fn format_hotkey_round_trips_with_parse() {
        let cases = [
            "Ctrl+Alt+O",
            "Alt+Shift+H",
            "Ctrl+Shift+Numpad5",
            "F12",
            "Insert",
            "Shift+Win+PageUp",
            "Alt+Pause",
        ];
        for spec in cases {
            let (mods, vk) = parse_hotkey(spec).expect("valid spec");
            assert_eq!(format_hotkey(mods, vk), spec);
        }
    }

    #[test]
    fn validate_hotkey_enforces_modifiers_for_regular_keys() {
        assert_eq!(validate_hotkey_spec(""), Ok(None));
        assert_eq!(validate_hotkey_spec("   "), Ok(None));
        assert_eq!(
            validate_hotkey_spec("A"),
            Err(HotkeyValidationError::NeedsModifier)
        );
        assert_eq!(validate_hotkey_spec("F9"), Ok(Some((0, 0x78))));
        assert_eq!(
            validate_hotkey_spec("Ctrl+Shift+B"),
            Ok(Some((MOD_CONTROL | MOD_SHIFT, b'B' as u32)))
        );
        assert_eq!(
            validate_hotkey_spec("Ctrl+Alt+L"),
            Ok(Some((MOD_CONTROL | MOD_ALT, b'L' as u32)))
        );
        assert_eq!(
            validate_hotkey_spec("Ctrl+InvalidKey"),
            Err(HotkeyValidationError::InvalidFormat)
        );
    }

    #[test]
    fn check_duplicate_hotkeys_normalizes_order_and_case() {
        assert_eq!(
            check_duplicate_hotkeys(&["", "Alt+Shift+B", "   ", "shift+alt+b"]),
            Some((1, 3))
        );
        assert_eq!(
            check_duplicate_hotkeys(&["Alt+Shift+H", "Alt+Shift+O", "", "F9"]),
            None
        );
    }

    #[test]
    fn poller_triggers_on_rising_edge_without_repeat_and_retriggers_on_repressed_key() {
        let mut cfg = Config::default();
        cfg.overlay.hotkey_toggle_visible = "Alt+Shift+H".to_string();
        cfg.overlay.hotkey_toggle_interactive.clear();
        cfg.lookup.hotkey_quick_lookup.clear();

        let vk_h = b'H' as u32;
        let mods = MOD_ALT | MOD_SHIFT;
        let mut poller = HotkeyPoller::from_config(&cfg, |_| false);

        assert_eq!(
            poller.poll_step(mods, |vk| vk == vk_h, false),
            vec![GlobalHotkeyAction::OverlayToggleVisible]
        );
        // Held key must not auto-repeat
        assert!(poller.poll_step(mods, |vk| vk == vk_h, false).is_empty());
        // Release main key while modifiers stay held
        assert!(poller.poll_step(mods, |_| false, false).is_empty());
        // Press main key again while modifiers remain held -> re-trigger
        assert_eq!(
            poller.poll_step(mods, |vk| vk == vk_h, false),
            vec![GlobalHotkeyAction::OverlayToggleVisible]
        );
    }

    #[test]
    fn poller_requires_exact_modifiers_and_does_not_fire_when_key_held_before_modifiers() {
        let mut cfg = Config::default();
        cfg.overlay.hotkey_toggle_visible = "Alt+Shift+H".to_string();
        cfg.overlay.hotkey_toggle_interactive.clear();
        cfg.lookup.hotkey_quick_lookup.clear();

        let vk_h = b'H' as u32;
        let mut poller = HotkeyPoller::from_config(&cfg, |_| false);

        // Extra modifier (Ctrl+Alt+Shift+H) must not match Alt+Shift+H
        assert!(poller
            .poll_step(MOD_CONTROL | MOD_ALT | MOD_SHIFT, |vk| vk == vk_h, false)
            .is_empty());
        // Main key still held while releasing Ctrl -> not a rising edge, must not fire
        assert!(poller
            .poll_step(MOD_ALT | MOD_SHIFT, |vk| vk == vk_h, false)
            .is_empty());

        // Release and test pressing H before modifiers
        assert!(poller.poll_step(0, |_| false, false).is_empty());
        assert!(poller.poll_step(0, |vk| vk == vk_h, false).is_empty());
        assert!(poller
            .poll_step(MOD_ALT | MOD_SHIFT, |vk| vk == vk_h, false)
            .is_empty());
    }

    #[test]
    fn poller_seeds_initial_down_state_and_suppresses_while_recording() {
        let mut cfg = Config::default();
        cfg.overlay.hotkey_toggle_visible = "Alt+Shift+H".to_string();
        cfg.overlay.hotkey_toggle_interactive.clear();
        cfg.lookup.hotkey_quick_lookup.clear();

        let vk_h = b'H' as u32;
        let mods = MOD_ALT | MOD_SHIFT;

        // Key already held at startup/reload -> must not fire immediately
        let mut poller = HotkeyPoller::from_config(&cfg, |vk| vk == vk_h);
        assert!(poller.poll_step(mods, |vk| vk == vk_h, false).is_empty());

        // Release, then press while suppressed (recording active)
        assert!(poller.poll_step(0, |_| false, false).is_empty());
        assert!(poller.poll_step(mods, |vk| vk == vk_h, true).is_empty());
        // Recording ends while key is still held -> must not spuriously fire
        assert!(poller.poll_step(mods, |vk| vk == vk_h, false).is_empty());
    }

    #[test]
    fn poller_loads_and_reloads_all_ten_bindings_including_lookup() {
        let cfg = test_config();
        let mut poller = HotkeyPoller::from_config(&cfg, |_| false);
        assert_eq!(poller.bindings.len(), BINDING_COUNT);

        // Reload simulates saving settings (regression check for old 2001..=2008 unregister bug)
        poller = HotkeyPoller::from_config(&cfg, |_| false);
        assert_eq!(poller.bindings.len(), BINDING_COUNT);

        let vk_l = b'L' as u32;
        let vk_k = b'K' as u32;
        assert_eq!(
            poller.poll_step(MOD_CONTROL | MOD_ALT, |vk| vk == vk_l, false),
            vec![GlobalHotkeyAction::OverlayQuickLookup]
        );
        assert!(poller.poll_step(0, |_| false, false).is_empty());
        assert_eq!(
            poller.poll_step(MOD_ALT | MOD_SHIFT, |vk| vk == vk_k, false),
            vec![GlobalHotkeyAction::OpenMainTab(4)]
        );
    }
}
