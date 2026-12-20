use crate::config::Config;
use chrono::DateTime;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const ENV_DIRS: &[&str] = &["LIVE", "PTU", "EPTU", "TECH-PREVIEW"];
const LOG_TIME_TOLERANCE: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StarCitizenProcess {
    pub pid: u32,
    pub start_time: Option<SystemTime>,
}

impl StarCitizenProcess {
    pub fn start_timestamp(&self) -> Option<i64> {
        self.start_time
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
    }
}

pub struct LogWatcher {
    current_path: Option<PathBuf>,
    offset: u64,
    first_line_fingerprint: Option<String>,
}

impl LogWatcher {
    pub fn new() -> Self {
        Self {
            current_path: None,
            offset: 0,
            first_line_fingerprint: None,
        }
    }

    pub fn reset(&mut self) {
        self.current_path = None;
        self.offset = 0;
        self.first_line_fingerprint = None;
    }

    pub fn current_path(&self) -> Option<&Path> {
        self.current_path.as_deref()
    }

    /// Sucht die aktivste `Game.log` und gibt `(neue_zeilen, wurde_neu_gestartet)` zurück.
    pub fn poll(&mut self, config: &Config) -> (Vec<String>, bool) {
        self.poll_for_process(config, None)
    }

    /// Wie [`Self::poll`], ignoriert aber veraltete `Game.log`-Dateien aus einer früheren
    /// Spielsession, solange sie älter sind als `min_log_time` (Startzeit von `StarCitizen.exe`).
    pub fn poll_for_process(
        &mut self,
        config: &Config,
        min_log_time: Option<SystemTime>,
    ) -> (Vec<String>, bool) {
        let latest = find_latest_log(config);
        let Some(path) = latest else {
            return (Vec::new(), false);
        };

        let Ok(meta) = fs::metadata(&path) else {
            return (Vec::new(), false);
        };

        if let Some(min_time) = min_log_time {
            let cutoff = min_time
                .checked_sub(LOG_TIME_TOLERANCE)
                .unwrap_or(UNIX_EPOCH);
            if meta.modified().ok().is_some_and(|m| m < cutoff) {
                let had_path = self.current_path.is_some();
                self.reset();
                return (Vec::new(), had_path);
            }
        }

        let mut reset = false;
        if self.current_path.as_ref() != Some(&path) {
            self.current_path = Some(path.clone());
            self.offset = 0;
            self.first_line_fingerprint = None;
            reset = true;
        }

        let len = meta.len();

        // Spiel wurde neu gestartet -> Game.log wurde gekürzt/neu angelegt
        if len < self.offset {
            self.offset = 0;
            self.first_line_fingerprint = None;
            reset = true;
        }

        if len == self.offset {
            return (Vec::new(), reset);
        }

        let Ok(file) = File::open(&path) else {
            return (Vec::new(), reset);
        };
        let mut reader = BufReader::new(file);

        // Auch wenn eine neue Game.log bereits größer als das alte Offset ist,
        // erkennt ein Vergleich der ersten Zeile zuverlässig eine neue Session.
        if self.offset > 0 {
            if let Some(expected_first) = &self.first_line_fingerprint {
                if let Some(actual_first) = read_first_line(&mut reader) {
                    if &actual_first != expected_first {
                        self.offset = 0;
                        self.first_line_fingerprint = None;
                        reset = true;
                    }
                }
            }
        }

        if self.offset == 0 {
            if let Some(min_time) = min_log_time {
                if let Some(first_line) = read_first_line(&mut reader) {
                    if is_log_line_older_than(&first_line, min_time) {
                        self.reset();
                        return (Vec::new(), false);
                    }
                }
            }
        }

        if reader.seek(SeekFrom::Start(self.offset)).is_err() {
            return (Vec::new(), reset);
        }

        let mut lines = Vec::new();
        let mut buf = Vec::new();
        loop {
            buf.clear();
            match reader.read_until(b'\n', &mut buf) {
                Ok(0) => break,
                Ok(n) => {
                    // Nur vollständige Zeilen verarbeiten (falls SC gerade mitten in einer Zeile schreibt)
                    if buf.ends_with(b"\n") {
                        self.offset += n as u64;
                        let line = String::from_utf8_lossy(&buf);
                        let trimmed = line.trim_end_matches(&['\r', '\n'][..]).to_string();
                        if !trimmed.is_empty() {
                            if self.first_line_fingerprint.is_none() {
                                self.first_line_fingerprint = Some(trimmed.clone());
                            }
                            lines.push(trimmed);
                        }
                    } else {
                        break;
                    }
                }
                Err(_) => break,
            }
        }

        (lines, reset)
    }
}

fn read_first_line(reader: &mut BufReader<File>) -> Option<String> {
    reader.seek(SeekFrom::Start(0)).ok()?;
    let mut buf = Vec::new();
    let n = reader.read_until(b'\n', &mut buf).ok()?;
    if n == 0 || !buf.ends_with(b"\n") {
        return None;
    }
    let line = String::from_utf8_lossy(&buf);
    let trimmed = line.trim_end_matches(&['\r', '\n'][..]).to_string();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed)
    }
}

fn parse_leading_log_timestamp(line: &str) -> Option<i64> {
    let rest = line.strip_prefix('<')?;
    let end = rest.find('>')?;
    DateTime::parse_from_rfc3339(&rest[..end])
        .ok()
        .map(|dt| dt.timestamp())
}

fn is_log_line_older_than(line: &str, min_time: SystemTime) -> bool {
    let Some(line_ts) = parse_leading_log_timestamp(line) else {
        return false;
    };
    let Some(cutoff_secs) = min_time
        .checked_sub(LOG_TIME_TOLERANCE)
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
    else {
        return false;
    };
    line_ts < cutoff_secs
}

pub fn find_latest_log(config: &Config) -> Option<PathBuf> {
    let mut best: Option<(SystemTime, PathBuf)> = None;

    for base in &config.sc_base_dirs {
        let base_path = Path::new(base);
        if !base_path.exists() {
            continue;
        }

        let envs: Vec<&str> = if !config.preferred_env.trim().is_empty() {
            vec![config.preferred_env.trim()]
        } else {
            ENV_DIRS.to_vec()
        };

        for env in envs {
            let candidate = base_path.join(env).join("Game.log");
            if let Ok(meta) = fs::metadata(&candidate) {
                if let Ok(modified) = meta.modified() {
                    let is_newer = best
                        .as_ref()
                        .is_none_or(|(best_time, _)| modified > *best_time);
                    if is_newer {
                        best = Some((modified, candidate));
                    }
                }
            }
        }
    }

    best.map(|(_, path)| path)
}

#[cfg(target_os = "windows")]
pub fn find_star_citizen_process() -> Option<StarCitizenProcess> {
    use windows_sys::Win32::Foundation::{CloseHandle, FILETIME, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W,
        TH32CS_SNAPPROCESS,
    };
    use windows_sys::Win32::System::Threading::{
        GetProcessTimes, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    };

    const WINDOWS_TO_UNIX_EPOCH_100NS: u64 = 116_444_736_000_000_000;

    fn filetime_to_system_time(ft: FILETIME) -> Option<SystemTime> {
        let ticks = ((ft.dwHighDateTime as u64) << 32) | (ft.dwLowDateTime as u64);
        let unix_100ns = ticks.checked_sub(WINDOWS_TO_UNIX_EPOCH_100NS)?;
        let secs = unix_100ns / 10_000_000;
        let nanos = ((unix_100ns % 10_000_000) * 100) as u32;
        Some(UNIX_EPOCH + Duration::new(secs, nanos))
    }

    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snapshot == INVALID_HANDLE_VALUE || snapshot.is_null() {
            return None;
        }

        let mut entry: PROCESSENTRY32W = std::mem::zeroed();
        entry.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;

        let mut best: Option<StarCitizenProcess> = None;

        if Process32FirstW(snapshot, &mut entry) != 0 {
            loop {
                let nul_pos = entry
                    .szExeFile
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(entry.szExeFile.len());
                let exe_name = String::from_utf16_lossy(&entry.szExeFile[..nul_pos]);

                if exe_name.eq_ignore_ascii_case("StarCitizen.exe") {
                    let pid = entry.th32ProcessID;
                    let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid);
                    let start_time = if !handle.is_null() {
                        let mut creation: FILETIME = std::mem::zeroed();
                        let mut exit: FILETIME = std::mem::zeroed();
                        let mut kernel: FILETIME = std::mem::zeroed();
                        let mut user: FILETIME = std::mem::zeroed();
                        let ok = GetProcessTimes(
                            handle,
                            &mut creation,
                            &mut exit,
                            &mut kernel,
                            &mut user,
                        );
                        CloseHandle(handle);
                        if ok != 0 {
                            filetime_to_system_time(creation)
                        } else {
                            None
                        }
                    } else {
                        None
                    };

                    let candidate = StarCitizenProcess { pid, start_time };
                    let replace = match (best, candidate.start_time) {
                        (None, _) => true,
                        (Some(prev), Some(cand_t)) => {
                            prev.start_time.is_none_or(|prev_t| cand_t > prev_t)
                        }
                        _ => false,
                    };
                    if replace {
                        best = Some(candidate);
                    }
                }

                if Process32NextW(snapshot, &mut entry) == 0 {
                    break;
                }
            }
        }

        CloseHandle(snapshot);
        best
    }
}

#[cfg(not(target_os = "windows"))]
pub fn find_star_citizen_process() -> Option<StarCitizenProcess> {
    Some(StarCitizenProcess {
        pid: 0,
        start_time: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn temp_sc_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "citizenlink_logwatcher_test_{name}_{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("LIVE")).unwrap();
        dir
    }

    #[test]
    fn ignores_stale_log_from_previous_session() {
        let dir = temp_sc_dir("stale");
        let log_path = dir.join("LIVE").join("Game.log");
        {
            let mut f = File::create(&log_path).unwrap();
            writeln!(
                f,
                "<2026-12-19T22:58:19.016Z> Loading screen for Frontend_Main : SC_Frontend closed after 3.90 seconds"
            )
            .unwrap();
        }

        let mut cfg = Config::default();
        cfg.sc_base_dirs = vec![dir.to_string_lossy().to_string()];
        cfg.preferred_env = "LIVE".to_string();

        let mut watcher = LogWatcher::new();
        // Prozess startete heute (viel neuer als 2026-12-19T22:58:19Z)
        let proc_start = UNIX_EPOCH + Duration::from_secs(1_797_760_140);
        let (lines, reset) = watcher.poll_for_process(&cfg, Some(proc_start));
        assert!(lines.is_empty());
        assert!(!reset);
        assert!(watcher.current_path().is_none());

        // Jetzt schreibt Star Citizen eine frische Game.log mit aktuellem Timestamp
        {
            let mut f = File::create(&log_path).unwrap();
            writeln!(
                f,
                "<2026-12-20T09:49:10.335Z> Log started on Sun Dec 20 09:49:10 2026"
            )
            .unwrap();
        }

        let (lines2, reset2) = watcher.poll_for_process(&cfg, Some(proc_start));
        assert_eq!(lines2.len(), 1);
        assert!(reset2);
        assert!(watcher.current_path().is_some());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn detects_log_rotation_even_when_new_log_is_larger() {
        let dir = temp_sc_dir("rotation_larger");
        let log_path = dir.join("LIVE").join("Game.log");
        {
            let mut f = File::create(&log_path).unwrap();
            writeln!(f, "<2026-12-19T22:00:00.000Z> Old session start").unwrap();
        }

        let mut cfg = Config::default();
        cfg.sc_base_dirs = vec![dir.to_string_lossy().to_string()];
        cfg.preferred_env = "LIVE".to_string();

        let mut watcher = LogWatcher::new();
        let (lines1, reset1) = watcher.poll(&cfg);
        assert_eq!(lines1.len(), 1);
        assert!(reset1);

        // Neue Session schreibt direkt eine größere Datei als die alte
        {
            let mut f = File::create(&log_path).unwrap();
            writeln!(f, "<2026-12-20T09:49:10.335Z> New session start").unwrap();
            writeln!(f, "<2026-12-20T09:49:11.000Z> Second line making file larger").unwrap();
        }

        let (lines2, reset2) = watcher.poll(&cfg);
        assert!(reset2);
        assert_eq!(lines2.len(), 2);
        assert!(lines2[0].contains("New session start"));

        let _ = fs::remove_dir_all(&dir);
    }
}
