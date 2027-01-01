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

/// Allows spawned child processes to claim foreground focus when triggered by a global hotkey.
#[cfg(windows)]
pub fn allow_any_foreground_window() {
    use windows_sys::Win32::UI::WindowsAndMessaging::{AllowSetForegroundWindow, ASFW_ANY};
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
    }
}

#[cfg(not(windows))]
pub fn allow_any_foreground_window() {}

/// Locates the first visible unowned top-level window belonging to the current process.
#[cfg(windows)]
pub fn find_current_process_hwnd() -> Option<isize> {
    use windows_sys::Win32::Foundation::{BOOL, HWND, LPARAM};
    use windows_sys::Win32::System::Threading::GetCurrentProcessId;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GetWindow, GetWindowThreadProcessId, IsWindowVisible, GW_OWNER,
    };

    struct SearchCtx {
        pid: u32,
        found: isize,
    }

    unsafe extern "system" fn enum_cb(hwnd: HWND, lparam: LPARAM) -> BOOL {
        let ctx = &mut *(lparam as *mut SearchCtx);
        let mut win_pid: u32 = 0;
        GetWindowThreadProcessId(hwnd, &mut win_pid);
        if win_pid == ctx.pid
            && IsWindowVisible(hwnd) != 0
            && GetWindow(hwnd, GW_OWNER).is_null()
        {
            ctx.found = hwnd as isize;
            return 0;
        }
        1
    }

    let mut ctx = SearchCtx {
        pid: unsafe { GetCurrentProcessId() },
        found: 0,
    };
    unsafe {
        let _ = EnumWindows(Some(enum_cb), &mut ctx as *mut SearchCtx as LPARAM);
    }
    (ctx.found != 0).then_some(ctx.found)
}

#[cfg(not(windows))]
pub fn find_current_process_hwnd() -> Option<isize> {
    None
}

#[cfg(windows)]
pub fn is_hwnd_foreground(hwnd: isize) -> bool {
    use windows_sys::Win32::UI::WindowsAndMessaging::GetForegroundWindow;
    unsafe { GetForegroundWindow() as isize == hwnd }
}

#[cfg(not(windows))]
pub fn is_hwnd_foreground(_hwnd: isize) -> bool {
    false
}

#[cfg(windows)]
pub fn bring_hwnd_to_front(hwnd: isize) {
    use windows_sys::Win32::Foundation::HWND;
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        BringWindowToTop, IsIconic, SetForegroundWindow, ShowWindow, SW_RESTORE, SW_SHOW,
    };
    let h = hwnd as HWND;
    unsafe {
        if IsIconic(h) != 0 {
            let _ = ShowWindow(h, SW_RESTORE);
        } else {
            let _ = ShowWindow(h, SW_SHOW);
        }
        let _ = BringWindowToTop(h);
        let _ = SetForegroundWindow(h);
    }
}

#[cfg(not(windows))]
pub fn bring_hwnd_to_front(_hwnd: isize) {}

/// Applies EAC-safe external overlay Win32 extended styles (`TOPMOST | LAYERED | TOOLWINDOW`).
/// Clears `WS_EX_NOACTIVATE` only when `allow_activate` is true (e.g. Quick-Lookup autofocus).
#[cfg(windows)]
pub fn apply_overlay_styles_with_focus(
    hwnd: windows_sys::Win32::Foundation::HWND,
    click_through: bool,
    opacity: f32,
    allow_activate: bool,
) {
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        GetWindowLongPtrW, SetLayeredWindowAttributes, SetWindowLongPtrW, SetWindowPos,
        GWL_EXSTYLE, HWND_TOPMOST, LWA_ALPHA, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE,
        SWP_NOSIZE, WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST,
        WS_EX_TRANSPARENT,
    };

    unsafe {
        let mut ex_style = GetWindowLongPtrW(hwnd, GWL_EXSTYLE) as isize;
        ex_style |= (WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TOOLWINDOW) as isize;
        if allow_activate {
            ex_style &= !(WS_EX_NOACTIVATE as isize);
        } else {
            ex_style |= WS_EX_NOACTIVATE as isize;
        }
        if click_through {
            ex_style |= WS_EX_TRANSPARENT as isize;
        } else {
            ex_style &= !(WS_EX_TRANSPARENT as isize);
        }
        SetWindowLongPtrW(hwnd, GWL_EXSTYLE, ex_style);

        let alpha = (opacity.clamp(0.35, 1.0) * 255.0).round() as u8;
        SetLayeredWindowAttributes(hwnd, 0, alpha, LWA_ALPHA);

        let swp_flags = if allow_activate {
            SWP_NOMOVE | SWP_NOSIZE | SWP_FRAMECHANGED
        } else {
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED
        };

        SetWindowPos(hwnd, HWND_TOPMOST, 0, 0, 0, 0, swp_flags);
    }
}

/// Applies EAC-safe external overlay Win32 extended styles (`TOPMOST | LAYERED | TOOLWINDOW | NOACTIVATE`).
#[cfg(windows)]
pub fn apply_overlay_styles(
    hwnd: windows_sys::Win32::Foundation::HWND,
    click_through: bool,
    opacity: f32,
) {
    apply_overlay_styles_with_focus(hwnd, click_through, opacity, false);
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
