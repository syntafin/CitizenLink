use crate::log_watcher::StarCitizenProcess;
use crate::state::normalize_env_name;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

const ECONOMY_FILE_NAME: &str = "economy.json";
const MAX_SESSIONS: usize = 200;
const MAX_TRANSACTIONS_PER_SESSION: usize = 500;
const HEARTBEAT_INTERVAL_SECS: i64 = 30;
const FALLBACK_SESSION_GAP_SECS: i64 = 15 * 60;
const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BalanceSample {
    pub timestamp_unix: i64,
    pub balance: i64,
    pub player_name: Option<String>,
    pub location: Option<String>,
    pub ship: Option<String>,
    pub contract: Option<String>,
    pub activity: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BalanceTransaction {
    pub timestamp_unix: i64,
    pub delta: i64,
    pub balance_after: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ship: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub activity: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct EconomySession {
    pub id: String,
    pub sc_pid: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sc_start_ts: Option<i64>,
    pub env: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub player_name: Option<String>,
    pub started_at_unix: i64,
    pub last_seen_at_unix: i64,
    pub start_balance: i64,
    pub end_balance: i64,
    pub total_income: i64,
    pub total_expense: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offline_delta: Option<i64>,
    #[serde(default)]
    pub transactions: Vec<BalanceTransaction>,
}

impl EconomySession {
    pub fn net_delta(&self) -> i64 {
        self.total_income - self.total_expense
    }

    pub fn duration_secs(&self) -> i64 {
        (self.last_seen_at_unix - self.started_at_unix).max(0)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct EconomyStoreData {
    #[serde(default = "default_schema_version")]
    schema_version: u32,
    #[serde(default)]
    sessions: Vec<EconomySession>,
}

fn default_schema_version() -> u32 {
    SCHEMA_VERSION
}

impl Default for EconomyStoreData {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            sessions: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LedgerTimeframe {
    CurrentSession,
    Days7,
    Days30,
    #[default]
    All,
}

impl LedgerTimeframe {
    pub fn from_index(idx: i32) -> Self {
        match idx {
            0 => Self::CurrentSession,
            1 => Self::Days7,
            2 => Self::Days30,
            _ => Self::All,
        }
    }

    pub fn to_index(self) -> i32 {
        match self {
            Self::CurrentSession => 0,
            Self::Days7 => 1,
            Self::Days30 => 2,
            Self::All => 3,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TxFilter {
    #[default]
    All,
    IncomeOnly,
    ExpenseOnly,
}

impl TxFilter {
    pub fn from_index(idx: i32) -> Self {
        match idx {
            1 => Self::IncomeOnly,
            2 => Self::ExpenseOnly,
            _ => Self::All,
        }
    }

    pub fn to_index(self) -> i32 {
        match self {
            Self::All => 0,
            Self::IncomeOnly => 1,
            Self::ExpenseOnly => 2,
        }
    }
}

pub fn economy_file_path() -> PathBuf {
    crate::config::appdata_dir()
        .map(|dir| dir.join(ECONOMY_FILE_NAME))
        .unwrap_or_else(|| PathBuf::from(ECONOMY_FILE_NAME))
}

#[derive(Debug, Clone)]
pub struct EconomyStore {
    path: PathBuf,
    data: EconomyStoreData,
}

impl EconomyStore {
    pub fn load_default() -> Self {
        Self::load_from(economy_file_path())
    }

    pub fn load_from(path: PathBuf) -> Self {
        let data = fs::read_to_string(&path)
            .ok()
            .and_then(|content| serde_json::from_str::<EconomyStoreData>(&content).ok())
            .unwrap_or_default();
        Self { path, data }
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    #[cfg(test)]
    pub fn sessions(&self) -> &[EconomySession] {
        &self.data.sessions
    }

    pub fn save(&self) -> Result<(), String> {
        if let Some(parent) = self.path.parent() {
            if !parent.as_os_str().is_empty() {
                fs::create_dir_all(parent).map_err(|e| {
                    format!("Ordner {} konnte nicht erstellt werden: {e}", parent.display())
                })?;
            }
        }
        let json = serde_json::to_string_pretty(&self.data)
            .map_err(|e| format!("Bilanzdaten konnten nicht serialisiert werden: {e}"))?;

        let tmp_path = self.path.with_extension("json.tmp");
        if fs::write(&tmp_path, &json).is_ok() {
            if fs::rename(&tmp_path, &self.path).is_ok() {
                return Ok(());
            }
            let _ = fs::remove_file(&tmp_path);
        }

        fs::write(&self.path, json)
            .map_err(|e| format!("Bilanzdaten konnten nicht gespeichert werden: {e}"))
    }

    /// Erfasst einen neuen Live-Kontostand. Gibt `true` zurück, wenn sich der gespeicherte Zustand geändert hat.
    pub fn record_sample(
        &mut self,
        sample: BalanceSample,
        proc_info: Option<StarCitizenProcess>,
        raw_env: &str,
    ) -> bool {
        if sample.balance <= 0 {
            return false;
        }

        let env = normalize_env_name(if raw_env.trim().is_empty() {
            "LIVE"
        } else {
            raw_env.trim()
        });

        let proc_pid = proc_info.map(|p| p.pid).unwrap_or(0);
        let proc_start_ts = proc_info.and_then(|p| p.start_timestamp());

        let match_idx = if proc_pid > 0 {
            self.data.sessions.iter().rposition(|s| {
                s.sc_pid == proc_pid && s.sc_start_ts == proc_start_ts && s.env == env
            })
        } else {
            self.data.sessions.iter().rposition(|s| {
                s.env == env
                    && s.sc_pid == 0
                    && (sample.timestamp_unix - s.last_seen_at_unix).abs()
                        <= FALLBACK_SESSION_GAP_SECS
            })
        };

        if let Some(idx) = match_idx {
            let session = &mut self.data.sessions[idx];
            if session.player_name.is_none() && sample.player_name.is_some() {
                session.player_name = sample.player_name.clone();
            }

            let delta = sample.balance - session.end_balance;
            if delta != 0 {
                session.transactions.push(BalanceTransaction {
                    timestamp_unix: sample.timestamp_unix,
                    delta,
                    balance_after: sample.balance,
                    location: sample.location,
                    ship: sample.ship,
                    contract: sample.contract,
                    activity: sample.activity,
                });
                if session.transactions.len() > MAX_TRANSACTIONS_PER_SESSION {
                    let excess = session.transactions.len() - MAX_TRANSACTIONS_PER_SESSION;
                    session.transactions.drain(0..excess);
                }
                if delta > 0 {
                    session.total_income = session.total_income.saturating_add(delta);
                } else {
                    session.total_expense = session.total_expense.saturating_add(-delta);
                }
                session.end_balance = sample.balance;
                session.last_seen_at_unix = sample.timestamp_unix.max(session.last_seen_at_unix);
                let _ = self.save();
                return true;
            }

            if sample.timestamp_unix - session.last_seen_at_unix >= HEARTBEAT_INTERVAL_SECS {
                session.last_seen_at_unix = sample.timestamp_unix;
                let _ = self.save();
                return true;
            }
            return false;
        }

        // Neue Session: Offline-Differenz gegen die letzte Session derselben Umgebung prüfen.
        let prev_end_balance = self.data.sessions.iter().rev().find_map(|s| {
            if s.env != env {
                return None;
            }
            let players_compatible = match (&s.player_name, &sample.player_name) {
                (Some(a), Some(b)) => a.eq_ignore_ascii_case(b),
                _ => true,
            };
            players_compatible.then_some(s.end_balance)
        });

        let offline_delta = prev_end_balance
            .map(|prev| sample.balance - prev)
            .filter(|&d| d != 0);

        let id = format!(
            "{env}-{proc_pid}-{}-{}",
            proc_start_ts.unwrap_or(sample.timestamp_unix),
            sample.timestamp_unix
        );
        self.data.sessions.push(EconomySession {
            id,
            sc_pid: proc_pid,
            sc_start_ts: proc_start_ts,
            env,
            player_name: sample.player_name,
            started_at_unix: sample.timestamp_unix,
            last_seen_at_unix: sample.timestamp_unix,
            start_balance: sample.balance,
            end_balance: sample.balance,
            total_income: 0,
            total_expense: 0,
            offline_delta,
            transactions: Vec::new(),
        });

        if self.data.sessions.len() > MAX_SESSIONS {
            let excess = self.data.sessions.len() - MAX_SESSIONS;
            self.data.sessions.drain(0..excess);
        }

        let _ = self.save();
        true
    }

    pub fn available_envs(&self, preferred_or_active: Option<&str>) -> Vec<String> {
        let mut envs: Vec<String> = vec!["LIVE".to_string()];

        if let Some(pref) = preferred_or_active
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let norm = normalize_env_name(pref);
            if !envs.iter().any(|e| e == &norm) {
                envs.push(norm);
            }
        }

        for s in &self.data.sessions {
            let norm = normalize_env_name(&s.env);
            if !envs.iter().any(|e| e == &norm) {
                envs.push(norm);
            }
        }

        envs.sort_by(|a, b| {
            let rank = |e: &str| match e {
                "LIVE" => 0,
                "PTU" => 1,
                "EPTU" => 2,
                "TECH PREVIEW" => 3,
                _ => 4,
            };
            rank(a).cmp(&rank(b)).then_with(|| a.cmp(b))
        });

        envs
    }

    pub fn filter_sessions(
        &self,
        env: &str,
        timeframe: LedgerTimeframe,
        now_unix: i64,
    ) -> Vec<&EconomySession> {
        let target_env = normalize_env_name(if env.trim().is_empty() {
            "LIVE"
        } else {
            env.trim()
        });

        let mut matched: Vec<&EconomySession> = self
            .data
            .sessions
            .iter()
            .filter(|s| normalize_env_name(&s.env) == target_env)
            .collect();

        matched.sort_by_key(|s| (s.started_at_unix, s.last_seen_at_unix));

        match timeframe {
            LedgerTimeframe::All => matched,
            LedgerTimeframe::Days7 => {
                let cutoff = now_unix - 7 * 86_400;
                matched
                    .into_iter()
                    .filter(|s| s.last_seen_at_unix >= cutoff)
                    .collect()
            }
            LedgerTimeframe::Days30 => {
                let cutoff = now_unix - 30 * 86_400;
                matched
                    .into_iter()
                    .filter(|s| s.last_seen_at_unix >= cutoff)
                    .collect()
            }
            LedgerTimeframe::CurrentSession => matched.into_iter().last().into_iter().collect(),
        }
    }

    pub fn clear_env(&mut self, env: &str) -> Result<(), String> {
        let target_env = normalize_env_name(if env.trim().is_empty() {
            "LIVE"
        } else {
            env.trim()
        });
        self.data
            .sessions
            .retain(|s| normalize_env_name(&s.env) != target_env);
        self.save()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, UNIX_EPOCH};

    fn temp_store_path(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "citizenlink_economy_test_{name}_{}.json",
            std::process::id()
        ))
    }

    fn make_sample(ts: i64, balance: i64, player: &str) -> BalanceSample {
        BalanceSample {
            timestamp_unix: ts,
            balance,
            player_name: Some(player.to_string()),
            location: Some("Stanton • Crusader • Orison".to_string()),
            ship: Some("Anvil Carrack".to_string()),
            contract: None,
            activity: None,
        }
    }

    fn make_proc(pid: u32, start_secs: u64) -> StarCitizenProcess {
        StarCitizenProcess {
            pid,
            start_time: Some(UNIX_EPOCH + Duration::from_secs(start_secs)),
        }
    }

    #[test]
    fn aggregates_income_expense_and_net_in_single_session() {
        let path = temp_store_path("single_session");
        let _ = fs::remove_file(&path);
        let mut store = EconomyStore::load_from(path.clone());
        let proc_a = Some(make_proc(1001, 1_700_000_000));

        assert!(store.record_sample(make_sample(1_700_000_010, 1_000_000, "Nova"), proc_a, "LIVE"));
        assert!(store.record_sample(make_sample(1_700_000_120, 1_065_000, "Nova"), proc_a, "PUB"));
        assert!(store.record_sample(make_sample(1_700_000_240, 1_050_000, "Nova"), proc_a, "LIVE"));
        assert!(store.record_sample(make_sample(1_700_000_360, 1_100_000, "Nova"), proc_a, "LIVE"));
        // Unveränderter Stand kurz danach -> kein Disk-Write
        assert!(!store.record_sample(make_sample(1_700_000_365, 1_100_000, "Nova"), proc_a, "LIVE"));
        // Unveränderter Stand nach >= 30s -> Heartbeat aktualisiert last_seen_at_unix
        assert!(store.record_sample(make_sample(1_700_000_400, 1_100_000, "Nova"), proc_a, "LIVE"));

        assert_eq!(store.sessions().len(), 1);
        let s = &store.sessions()[0];
        assert_eq!(s.env, "LIVE");
        assert_eq!(s.start_balance, 1_000_000);
        assert_eq!(s.end_balance, 1_100_000);
        assert_eq!(s.total_income, 115_000);
        assert_eq!(s.total_expense, 15_000);
        assert_eq!(s.net_delta(), 100_000);
        assert_eq!(s.duration_secs(), 390);
        assert_eq!(s.transactions.len(), 3);
        assert_eq!(s.offline_delta, None);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn separates_live_and_ptu_without_cross_offline_deltas() {
        let path = temp_store_path("env_separation");
        let _ = fs::remove_file(&path);
        let mut store = EconomyStore::load_from(path.clone());

        store.record_sample(
            make_sample(1_700_000_000, 2_000_000, "Nova"),
            Some(make_proc(100, 1_700_000_000)),
            "LIVE",
        );
        store.record_sample(
            make_sample(1_700_003_600, 15_000_000, "Nova"),
            Some(make_proc(200, 1_700_003_600)),
            "PTU",
        );
        store.record_sample(
            make_sample(1_700_007_200, 2_000_000, "Nova"),
            Some(make_proc(300, 1_700_007_200)),
            "LIVE",
        );

        let live_sessions = store.filter_sessions("LIVE", LedgerTimeframe::All, 1_700_010_000);
        assert_eq!(live_sessions.len(), 2);
        assert_eq!(live_sessions[0].offline_delta, None);
        assert_eq!(live_sessions[1].offline_delta, None);

        let ptu_sessions = store.filter_sessions("PTU", LedgerTimeframe::All, 1_700_010_000);
        assert_eq!(ptu_sessions.len(), 1);
        assert_eq!(ptu_sessions[0].start_balance, 15_000_000);
        assert_eq!(ptu_sessions[0].offline_delta, None);

        let envs = store.available_envs(None);
        assert_eq!(envs, vec!["LIVE".to_string(), "PTU".to_string()]);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn detects_offline_delta_without_polluting_income_or_expense() {
        let path = temp_store_path("offline_delta");
        let _ = fs::remove_file(&path);
        let mut store = EconomyStore::load_from(path.clone());

        let proc_1 = Some(make_proc(10, 1_700_000_000));
        store.record_sample(make_sample(1_700_000_010, 1_000_000, "Nova"), proc_1, "LIVE");
        store.record_sample(make_sample(1_700_000_100, 1_200_000, "Nova"), proc_1, "LIVE");

        // Spieler spielte zwischendurch ohne CitizenLink (+300k offline)
        let proc_2 = Some(make_proc(20, 1_700_050_000));
        store.record_sample(make_sample(1_700_050_010, 1_500_000, "Nova"), proc_2, "LIVE");
        store.record_sample(make_sample(1_700_050_200, 1_450_000, "Nova"), proc_2, "LIVE");

        assert_eq!(store.sessions().len(), 2);
        let s2 = &store.sessions()[1];
        assert_eq!(s2.offline_delta, Some(300_000));
        assert_eq!(s2.total_income, 0);
        assert_eq!(s2.total_expense, 50_000);
        assert_eq!(s2.net_delta(), -50_000);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn persists_roundtrip_and_clear_env_only_removes_target() {
        let path = temp_store_path("roundtrip_clear");
        let _ = fs::remove_file(&path);
        let mut store = EconomyStore::load_from(path.clone());

        store.record_sample(
            make_sample(1_700_000_010, 1_000_000, "Nova"),
            Some(make_proc(1, 1_700_000_000)),
            "LIVE",
        );
        store.record_sample(
            make_sample(1_700_000_020, 15_000_000, "Nova"),
            Some(make_proc(2, 1_700_000_015)),
            "PTU",
        );

        let mut reloaded = EconomyStore::load_from(path.clone());
        assert_eq!(reloaded.sessions().len(), 2);
        reloaded.clear_env("PTU").expect("clear_env should succeed");
        assert_eq!(reloaded.sessions().len(), 1);
        assert_eq!(reloaded.sessions()[0].env, "LIVE");

        let reloaded_again = EconomyStore::load_from(path.clone());
        assert_eq!(reloaded_again.sessions().len(), 1);
        assert_eq!(reloaded_again.sessions()[0].env, "LIVE");

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn filters_by_timeframe() {
        let path = temp_store_path("timeframe");
        let _ = fs::remove_file(&path);
        let mut store = EconomyStore::load_from(path.clone());
        let now = 1_705_000_000;

        // 45 Tage alt
        store.record_sample(
            make_sample(now - 45 * 86_400, 1_000_000, "Nova"),
            Some(make_proc(1, (now - 45 * 86_400) as u64)),
            "LIVE",
        );
        // 14 Tage alt
        store.record_sample(
            make_sample(now - 14 * 86_400, 1_500_000, "Nova"),
            Some(make_proc(2, (now - 14 * 86_400) as u64)),
            "LIVE",
        );
        // 2 Tage alt
        store.record_sample(
            make_sample(now - 2 * 86_400, 2_000_000, "Nova"),
            Some(make_proc(3, (now - 2 * 86_400) as u64)),
            "LIVE",
        );

        assert_eq!(store.filter_sessions("LIVE", LedgerTimeframe::All, now).len(), 3);
        assert_eq!(store.filter_sessions("LIVE", LedgerTimeframe::Days30, now).len(), 2);
        assert_eq!(store.filter_sessions("LIVE", LedgerTimeframe::Days7, now).len(), 1);
        assert_eq!(
            store.filter_sessions("LIVE", LedgerTimeframe::CurrentSession, now)[0].start_balance,
            2_000_000
        );

        let _ = fs::remove_file(&path);
    }
}
