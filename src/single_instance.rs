#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SingleInstanceSlot {
    TrayDaemon,
    MainWindow,
    SettingsWindow,
    OverlayWindow,
    OnboardingWindow,
    DownedAlertWindow,
}

impl SingleInstanceSlot {
    pub const fn mutex_name(self) -> &'static str {
        match self {
            Self::TrayDaemon => "Local\\CitizenLink.TrayDaemon.v1",
            Self::MainWindow => "Local\\CitizenLink.MainWindow.v1",
            Self::SettingsWindow => "Local\\CitizenLink.SettingsWindow.v1",
            Self::OverlayWindow => "Local\\CitizenLink.OverlayWindow.v1",
            Self::OnboardingWindow => "Local\\CitizenLink.OnboardingWindow.v1",
            Self::DownedAlertWindow => "Local\\CitizenLink.DownedAlertWindow.v1",
        }
    }
}

/// Holds an OS-level named mutex for the lifetime of a daemon or window process.
pub struct SingleInstanceGuard {
    #[cfg(target_os = "windows")]
    handle: isize,
}

impl SingleInstanceGuard {
    pub fn try_acquire(slot: SingleInstanceSlot) -> Option<Self> {
        Self::try_acquire_named(slot.mutex_name())
    }

    pub fn try_acquire_named(name: &str) -> Option<Self> {
        #[cfg(target_os = "windows")]
        {
            use windows_sys::Win32::Foundation::{CloseHandle, GetLastError, ERROR_ALREADY_EXISTS};
            use windows_sys::Win32::System::Threading::CreateMutexW;

            let wide: Vec<u16> = name.encode_utf16().chain(std::iter::once(0)).collect();
            let handle = unsafe { CreateMutexW(std::ptr::null(), 0, wide.as_ptr()) };
            if handle.is_null() {
                return Some(Self { handle: 0 });
            }
            if unsafe { GetLastError() } == ERROR_ALREADY_EXISTS {
                unsafe {
                    let _ = CloseHandle(handle);
                }
                return None;
            }
            Some(Self {
                handle: handle as isize,
            })
        }

        #[cfg(not(target_os = "windows"))]
        {
            let _ = name;
            Some(Self {})
        }
    }
}

#[cfg(target_os = "windows")]
impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        if self.handle != 0 {
            use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
            unsafe {
                let _ = CloseHandle(self.handle as HANDLE);
            }
            self.handle = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn duplicate_acquire_is_rejected_until_guard_is_dropped() {
        let unique_name = format!(
            "Local\\CitizenLink.SingleInstanceTest.{}.{}",
            std::process::id(),
            ulid::Ulid::new()
        );
        let first = SingleInstanceGuard::try_acquire_named(&unique_name);
        assert!(first.is_some(), "first acquire should succeed");

        #[cfg(target_os = "windows")]
        {
            let second = SingleInstanceGuard::try_acquire_named(&unique_name);
            assert!(second.is_none(), "second acquire while held must fail");
        }

        drop(first);

        let third = SingleInstanceGuard::try_acquire_named(&unique_name);
        assert!(third.is_some(), "acquire after drop should succeed");
    }
}
