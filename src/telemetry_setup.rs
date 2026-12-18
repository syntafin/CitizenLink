use std::fs;
use std::path::{Path, PathBuf};

const ENV_SUBDIRS: &[&str] = &["LIVE", "PTU", "EPTU", "TECH-PREVIEW"];
const KEY_TELEMETRY: &str = "server.game.telemetry.enabled";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelCfgStatus {
    pub label: String,
    pub user_cfg_path: PathBuf,
    pub configured: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TelemetrySetupStatus {
    pub channels: Vec<ChannelCfgStatus>,
}

impl TelemetrySetupStatus {
    pub fn is_fully_ready(&self) -> bool {
        !self.channels.is_empty() && self.channels.iter().all(|c| c.configured)
    }
}

pub fn inspect_telemetry_setup(sc_base_dirs: &[String]) -> TelemetrySetupStatus {
    let mut channels = Vec::new();
    let mut seen_paths = Vec::new();

    for base in sc_base_dirs {
        let base_path = Path::new(base);
        if !base_path.is_dir() {
            continue;
        }
        for env in ENV_SUBDIRS {
            let channel_dir = base_path.join(env);
            if !channel_dir.is_dir() {
                continue;
            }
            let cfg_path = channel_dir.join("user.cfg");
            if seen_paths.iter().any(|p: &PathBuf| p == &cfg_path) {
                continue;
            }
            seen_paths.push(cfg_path.clone());

            let configured = fs::read_to_string(&cfg_path)
                .map(|content| is_user_cfg_configured(&content))
                .unwrap_or(false);

            channels.push(ChannelCfgStatus {
                label: (*env).to_string(),
                user_cfg_path: cfg_path,
                configured,
            });
        }
    }

    TelemetrySetupStatus { channels }
}

pub fn apply_telemetry_setup(sc_base_dirs: &[String]) -> Result<TelemetrySetupStatus, String> {
    let status = inspect_telemetry_setup(sc_base_dirs);
    for ch in &status.channels {
        let existing = fs::read_to_string(&ch.user_cfg_path).unwrap_or_default();
        let updated = upsert_user_cfg_content(&existing);
        if existing != updated {
            fs::write(&ch.user_cfg_path, updated).map_err(|e| {
                format!(
                    "Konnte {} nicht schreiben: {e}",
                    ch.user_cfg_path.display()
                )
            })?;
        }
    }

    Ok(inspect_telemetry_setup(sc_base_dirs))
}

pub fn is_user_cfg_configured(content: &str) -> bool {
    for raw_line in content.lines() {
        let line = raw_line.split('#').next().unwrap_or("").trim();
        if let Some((k, v)) = line.split_once('=') {
            if k.trim().eq_ignore_ascii_case(KEY_TELEMETRY) && v.trim() == "1" {
                return true;
            }
        }
    }
    false
}

pub fn upsert_user_cfg_content(existing: &str) -> String {
    let mut lines: Vec<String> = Vec::new();
    let mut found_telemetry = false;

    for raw_line in existing.lines() {
        let code_part = raw_line.split('#').next().unwrap_or("").trim();
        if let Some((k, _)) = code_part.split_once('=') {
            if k.trim().eq_ignore_ascii_case(KEY_TELEMETRY) {
                if !found_telemetry {
                    lines.push(format!("{KEY_TELEMETRY} = 1"));
                    found_telemetry = true;
                }
                continue;
            }
        }
        lines.push(raw_line.to_string());
    }

    if !found_telemetry {
        lines.push(format!("{KEY_TELEMETRY} = 1"));
    }

    let mut out = lines.join("\r\n");
    if !out.is_empty() {
        out.push_str("\r\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upserts_user_cfg_without_clobbering_existing_settings() {
        let initial = "r_DisplayInfo = 3\r\nserver.game.telemetry.enabled = 0\r\n";
        let updated = upsert_user_cfg_content(initial);
        assert!(updated.contains("r_DisplayInfo = 3"));
        assert!(is_user_cfg_configured(&updated));
    }

    #[test]
    fn detects_configured_user_cfg() {
        assert!(!is_user_cfg_configured("r_DisplayInfo = 1\n"));
        assert!(is_user_cfg_configured("server.game.telemetry.enabled = 1\n"));
    }
}
