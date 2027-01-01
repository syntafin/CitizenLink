#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HotkeyAction {
    ToggleVisible,
    ToggleInteractive,
}

#[cfg(windows)]
pub fn find_hwnd_by_title(title: &str) -> Option<windows_sys::Win32::Foundation::HWND> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::UI::WindowsAndMessaging::FindWindowW;

    let wide: Vec<u16> = OsStr::new(title)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let hwnd = unsafe { FindWindowW(std::ptr::null(), wide.as_ptr()) };
    if hwnd.is_null() {
        None
    } else {
        Some(hwnd)
    }
}

/// Applies EAC-safe external overlay Win32 extended styles (`TOPMOST | LAYERED | TOOLWINDOW | NOACTIVATE`).
#[cfg(windows)]
pub fn apply_overlay_styles(
    hwnd: windows_sys::Win32::Foundation::HWND,
    click_through: bool,
    opacity: f32,
) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos,
        GWL_EXSTYLE, HWND_TOPMOST, LWA_ALPHA, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSIZE, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
        WS_EX_TRANSPARENT,
    };

    unsafe {
        let mut ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as isize;
        ex_style |= (WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE) as isize;
        if click_through {
            ex_style |= WS_EX_TRANSPARENT as isize;
        } else {
            ex_style &= !(WS_EX_TRANSPARENT as isize);
        }
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex_style);

        let alpha = (opacity.clamp(0.35, 1.0) * 255.0).round() as u8;
        SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA);

        SetWindowPos(
            hwnd,
            HWND_TOPMOST,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
}

/// Parses hotkey expressions like `"Alt+Shift+H"` or `"Ctrl+Alt+O"` into `(modifiers, vk_code)`.
pub fn parse_hotkey(spec: &str) -> Option<(u32, u32)> {
    const MOD_ALT: u32 = 0x0001;
    const MOD_CONTROL: u32 = 0x0002;
    const MOD_SHIFT: u32 = 0x0004;
    const MOD_WIN: u32 = 0x0008;

    let mut mods = 0u32;
    let mut vk: Option<u32> = None;

    for part in spec.split('+').map(|s| s.trim().to_ascii_uppercase()) {
        match part.as_str() {
            "ALT" => mods |= MOD_ALT,
            "CTRL" | "CONTROL" => mods |= MOD_CONTROL,
            "SHIFT" => mods |= MOD_SHIFT,
            "WIN" | "SUPER" => mods |= MOD_WIN,
            s if s.len() == 1 => {
                let ch = s.as_bytes()[0];
                if ch.is_ascii_alphanumeric() {
                    vk = Some(ch as u32);
                }
            }
            s if s.starts_with('F') => {
                if let Ok(num) = s[1..].parse::<u32>() {
                    if (1..=12).contains(&num) {
                        vk = Some(0x70 + num - 1);
                    }
                }
            }
            _ => {}
        }
    }

    vk.map(|k| (mods, k))
}

#[cfg(windows)]
pub fn spawn_hotkey_listener(
    visible_spec: String,
    interactive_spec: String,
    queue: std::sync::Arc<std::sync::Mutex<std::collections::VecDeque<HotkeyAction>>>,
    stop: std::sync::Arc<std::sync::atomic::AtomicBool>,
) {
    std::thread::spawn(move || {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey};
        use windows_sys::Win32::UI::WindowsAndMessaging::{
            PeekMessageW, MSG, PM_REMOVE, WM_HOTKEY,
        };

        const ID_VISIBLE: i32 = 1001;
        const ID_INTERACTIVE: i32 = 1002;

        unsafe {
            if let Some((mods, vk)) = parse_hotkey(&visible_spec) {
                let _ = RegisterHotKey(std::ptr::null_mut(), ID_VISIBLE, mods, vk);
            }
            if let Some((mods, vk)) = parse_hotkey(&interactive_spec) {
                let _ = RegisterHotKey(std::ptr::null_mut(), ID_INTERACTIVE, mods, vk);
            }

            let mut msg: MSG = std::mem::zeroed();
            while !stop.load(std::sync::atomic::Ordering::SeqCst) {
                while PeekMessageW(&mut msg, std::ptr::null_mut(), 0, 0, PM_REMOVE) != 0 {
                    if msg.message == WM_HOTKEY {
                        let action = match msg.wParam as i32 {
                            ID_VISIBLE => Some(HotkeyAction::ToggleVisible),
                            ID_INTERACTIVE => Some(HotkeyAction::ToggleInteractive),
                            _ => None,
                        };
                        if let Some(act) = action {
                            if let Ok(mut q) = queue.lock() {
                                q.push_back(act);
                            }
                        }
                    }
                }
                std::thread::sleep(std::time::Duration::from_millis(40));
            }

            let _ = UnregisterHotKey(std::ptr::null_mut(), ID_VISIBLE);
            let _ = UnregisterHotKey(std::ptr::null_mut(), ID_INTERACTIVE);
        }
    });
}

/// Plays a subtle non-blocking system alert cue unless muted or in DND mode.
pub fn play_alert_cue(enabled: bool, manual_status: &str) {
    if !enabled || manual_status == "dnd" {
        return;
    }
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn Beep(dw_freq: u32, dw_duration: u32) -> i32;
        }
        std::thread::spawn(|| unsafe {
            let _ = Beep(660, 90);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hotkey_parser_supports_standard_combos() {
        assert_eq!(parse_hotkey("Alt+Shift+H"), Some((0x0001 | 0x0004, b'H' as u32)));
        assert_eq!(parse_hotkey("Ctrl+Alt+O"), Some((0x0002 | 0x0001, b'O' as u32)));
        assert_eq!(parse_hotkey("Alt+F9"), Some((0x0001, 0x78)));
    }
}
