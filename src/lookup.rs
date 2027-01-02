use crate::config::resolve_config_path;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const WATCHLIST_FILE_NAME: &str = "kos_watchlist_cache.json";
const CLIPBOARD_DEDUP_SECS: u64 = 30;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LookupTrigger {
    Manual,
    OverlayQuick,
    Clipboard,
    GameLogShipOwner,
    /// Reserved hook for future Star Citizen Telemetry SDK target-lock support.
    #[allow(dead_code)]
    FutureTelemetryTarget,
}

impl LookupTrigger {
    #[allow(dead_code)]
    pub fn as_source(self) -> &'static str {
        match self {
            Self::Manual => "desktop",
            Self::OverlayQuick => "overlay",
            Self::Clipboard => "clipboard",
            Self::GameLogShipOwner => "log",
            Self::FutureTelemetryTarget => "desktop",
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WatchlistEntry {
    pub ulid: String,
    pub organization_ulid: String,
    pub organization_name: String,
    pub organization_tag: String,
    pub target_type: String,
    #[serde(default)]
    pub uee_record_id: Option<u64>,
    #[serde(default)]
    pub handles: Vec<String>,
    #[serde(default)]
    pub target_rsi_org_sid: Option<String>,
    #[serde(default)]
    pub target_rsi_org_name: Option<String>,
    #[serde(default)]
    pub severity: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub evidence_url: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub expires_at: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct KosWatchlistPayload {
    #[serde(default)]
    pub generated_at: String,
    #[serde(default)]
    pub entries: Vec<WatchlistEntry>,
}

#[derive(Debug, Clone, Default)]
pub struct KosWatchlistCache {
    pub generated_at: String,
    pub entries: Vec<WatchlistEntry>,
    by_handle_lower: HashMap<String, Vec<usize>>,
    by_org_sid_upper: HashMap<String, Vec<usize>>,
}

impl KosWatchlistCache {
    pub fn from_payload(payload: KosWatchlistPayload) -> Self {
        let mut cache = Self {
            generated_at: payload.generated_at,
            entries: payload.entries,
            by_handle_lower: HashMap::new(),
            by_org_sid_upper: HashMap::new(),
        };
        cache.rebuild_indexes();
        cache
    }

    fn rebuild_indexes(&mut self) {
        self.by_handle_lower.clear();
        self.by_org_sid_upper.clear();
        for (idx, entry) in self.entries.iter().enumerate() {
            for h in &entry.handles {
                let key = h.trim().to_ascii_lowercase();
                if !key.is_empty() {
                    self.by_handle_lower.entry(key).or_default().push(idx);
                }
            }
            if let Some(ref sid) = entry.target_rsi_org_sid {
                let key = sid.trim().to_ascii_uppercase();
                if !key.is_empty() {
                    self.by_org_sid_upper.entry(key).or_default().push(idx);
                }
            }
        }
    }

    pub fn match_handle(&self, handle: &str) -> Vec<&WatchlistEntry> {
        let key = handle.trim().to_ascii_lowercase();
        if key.is_empty() {
            return Vec::new();
        }
        let mut hits: Vec<&WatchlistEntry> = self
            .by_handle_lower
            .get(&key)
            .map(|idxs| idxs.iter().filter_map(|&i| self.entries.get(i)).collect())
            .unwrap_or_default();
        hits.sort_by_key(|e| std::cmp::Reverse(severity_weight(&e.severity)));
        hits
    }

    #[allow(dead_code)]
    pub fn match_org_sid(&self, sid: &str) -> Vec<&WatchlistEntry> {
        let key = sid.trim().to_ascii_uppercase();
        if key.is_empty() {
            return Vec::new();
        }
        let mut hits: Vec<&WatchlistEntry> = self
            .by_org_sid_upper
            .get(&key)
            .map(|idxs| idxs.iter().filter_map(|&i| self.entries.get(i)).collect())
            .unwrap_or_default();
        hits.sort_by_key(|e| std::cmp::Reverse(severity_weight(&e.severity)));
        hits
    }

    pub fn default_path() -> PathBuf {
        resolve_config_path()
            .parent()
            .map(|p| p.join(WATCHLIST_FILE_NAME))
            .unwrap_or_else(|| PathBuf::from(WATCHLIST_FILE_NAME))
    }

    pub fn load(path: &Path) -> Self {
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        let Ok(payload) = serde_json::from_str::<KosWatchlistPayload>(&raw) else {
            return Self::default();
        };
        Self::from_payload(payload)
    }

    pub fn save(&self, path: &Path) {
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = fs::create_dir_all(parent);
            }
        }
        let payload = KosWatchlistPayload {
            generated_at: self.generated_at.clone(),
            entries: self.entries.clone(),
        };
        if let Ok(json) = serde_json::to_string(&payload) {
            let _ = fs::write(path, json);
        }
    }
}

pub fn severity_weight(sev: &str) -> u8 {
    match sev.trim().to_ascii_lowercase().as_str() {
        "critical" => 3,
        "high" => 2,
        "warning" => 1,
        _ => 0,
    }
}

pub fn severity_label_de(sev: &str) -> &'static str {
    match sev.trim().to_ascii_lowercase().as_str() {
        "critical" => "Kritisch",
        "high" => "Hoch",
        "warning" => "Warnung",
        _ => "KoS",
    }
}

/// Strict filter so opt-in clipboard auto-check only accepts plausible RSI handles.
pub fn is_plausible_rsi_handle(text: &str) -> bool {
    let trimmed = text.trim();
    if trimmed.len() < 3 || trimmed.len() > 64 {
        return false;
    }
    // Reject pure numbers (ports, prices, IDs)
    if trimmed.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    if !trimmed
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return false;
    }
    true
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LookupAliasDto {
    pub handle: String,
    #[serde(default)]
    pub last_seen_at: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LookupOrgDto {
    #[serde(default)]
    pub sid: Option<String>,
    pub name: String,
    #[serde(default)]
    pub rank: Option<String>,
    #[serde(default)]
    pub is_main: bool,
    #[serde(default)]
    pub is_redacted: bool,
    #[serde(default)]
    pub is_kos: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LookupTagDto {
    pub value: String,
    pub label: String,
    #[serde(default)]
    pub tone: String,
    #[serde(default)]
    pub count: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LookupCitizenDto {
    pub ulid: String,
    pub uee_record_id: u64,
    pub handle: String,
    pub moniker: String,
    #[serde(default)]
    pub badge_title: Option<String>,
    #[serde(default)]
    pub enlisted_label: Option<String>,
    #[serde(default)]
    pub location: Option<String>,
    #[serde(default)]
    pub fluency: Vec<String>,
    #[serde(default)]
    pub bio: Option<String>,
    #[serde(default)]
    pub organizations: Vec<LookupOrgDto>,
    #[serde(default)]
    pub aliases: Vec<LookupAliasDto>,
    #[serde(default)]
    pub rsi_profile_url: String,
    #[serde(default)]
    pub fetched_at: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LookupIdentityDto {
    #[serde(default)]
    pub matched: bool,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub is_friend: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LookupMyRatingDto {
    #[serde(default)]
    pub score: i32,
    #[serde(default = "default_true")]
    pub share_with_friends: bool,
    #[serde(default)]
    pub organization_ulids: Vec<String>,
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LookupStandingDto {
    #[serde(default)]
    pub average: Option<f32>,
    #[serde(default)]
    pub count: u32,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub my_rating: Option<LookupMyRatingDto>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LookupNoteDto {
    pub ulid: String,
    pub body: String,
    #[serde(default)]
    pub tags: Vec<LookupTagDto>,
    #[serde(default)]
    pub is_mine: bool,
    #[serde(default)]
    pub author_name: String,
    #[serde(default)]
    pub scope_labels: Vec<String>,
    #[serde(default)]
    pub created_at: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LookupKosMatchDto {
    pub ulid: String,
    pub organization_ulid: String,
    pub organization_name: String,
    pub organization_tag: String,
    pub match_type: String,
    #[serde(default)]
    pub target_rsi_org_sid: Option<String>,
    pub severity: String,
    #[serde(default)]
    pub severity_label: String,
    pub reason: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LookupViewerOrgDto {
    pub ulid: String,
    pub name: String,
    pub tag: String,
    #[serde(default)]
    pub can_manage_kos: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LookupDossierDto {
    pub citizen: LookupCitizenDto,
    #[serde(default)]
    pub citizenlink_identity: LookupIdentityDto,
    #[serde(default)]
    pub standing: LookupStandingDto,
    #[serde(default)]
    pub notes: Vec<LookupNoteDto>,
    #[serde(default)]
    pub tags: Vec<LookupTagDto>,
    #[serde(default)]
    pub kos_matches: Vec<LookupKosMatchDto>,
    #[serde(default)]
    pub viewer_organizations: Vec<LookupViewerOrgDto>,
    #[serde(default)]
    pub my_lookups_count: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct RsiOrgDetailDto {
    pub ulid: String,
    pub sid: String,
    pub name: String,
    #[serde(default)]
    pub logo_url: Option<String>,
    #[serde(default)]
    pub banner_url: Option<String>,
    #[serde(default)]
    pub member_count: Option<u32>,
    #[serde(default)]
    pub archetype: Option<String>,
    #[serde(default)]
    pub commitment: Option<String>,
    #[serde(default)]
    pub language: Option<String>,
    #[serde(default)]
    pub recruiting: Option<bool>,
    #[serde(default)]
    pub roleplay: bool,
    #[serde(default)]
    pub primary_focus: Option<String>,
    #[serde(default)]
    pub secondary_focus: Option<String>,
    #[serde(default)]
    pub headline: Option<String>,
    #[serde(default)]
    pub history: Option<String>,
    #[serde(default)]
    pub manifesto: Option<String>,
    #[serde(default)]
    pub charter: Option<String>,
    #[serde(default)]
    pub rsi_url: String,
    #[serde(default)]
    pub rsi_members_url: String,
    #[serde(default)]
    pub fetched_at: String,
    #[serde(default)]
    pub refresh_cooldown_seconds: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OrgKnownCitizenDto {
    pub handle: String,
    #[serde(default)]
    pub moniker: String,
    pub uee_record_id: u64,
    #[serde(default)]
    pub rank: Option<String>,
    #[serde(default)]
    pub is_main: bool,
    #[serde(default)]
    pub is_kos: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LookupOrgDossierDto {
    pub organization: RsiOrgDetailDto,
    #[serde(default)]
    pub kos_matches: Vec<LookupKosMatchDto>,
    #[serde(default)]
    pub known_citizens: Vec<OrgKnownCitizenDto>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LookupHistoryEntryDto {
    pub citizen_ulid: String,
    pub uee_record_id: u64,
    pub handle: String,
    pub moniker: String,
    #[serde(default)]
    pub lookup_count: u32,
    #[serde(default)]
    pub standing_average: Option<f32>,
    #[serde(default)]
    pub note_count: u32,
    #[serde(default)]
    pub is_kos: bool,
    #[serde(default)]
    pub kos_severity: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LookupHistoryResponseDto {
    #[serde(default)]
    pub total_count: u32,
    #[serde(default)]
    pub items: Vec<LookupHistoryEntryDto>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LookupSuggestionDto {
    #[serde(default)]
    pub source: String,
    pub handle: String,
    #[serde(default)]
    pub moniker: String,
    #[serde(default)]
    pub avatar_url: Option<String>,
    #[serde(default)]
    pub uee_record_id: Option<u64>,
    #[serde(default)]
    pub matched_alias: Option<String>,
    #[serde(default)]
    pub org_sid: Option<String>,
    #[serde(default)]
    pub standing_average: Option<f32>,
    #[serde(default)]
    pub standing_label: Option<String>,
    #[serde(default)]
    pub note_count: u32,
    #[serde(default)]
    pub is_kos: bool,
    #[serde(default)]
    pub kos_severity: Option<String>,
    #[serde(default)]
    pub lookup_count: u32,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LookupSuggestionsResponseDto {
    #[serde(default)]
    pub query: String,
    #[serde(default)]
    pub items: Vec<LookupSuggestionDto>,
    #[serde(default)]
    pub rsi_degraded: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct OverlayKosAlert {
    pub handle: String,
    #[serde(default)]
    pub uee_record_id: Option<u64>,
    pub org_tag: String,
    pub severity: String,
    pub reason: String,
    pub source_label: String,
    pub triggered_at_ms: i64,
}

// --- Win32 opt-in clipboard watcher ---

pub struct ClipboardWatcher {
    last_seq: u32,
    last_seen: HashMap<String, Instant>,
}

impl Default for ClipboardWatcher {
    fn default() -> Self {
        Self {
            last_seq: current_clipboard_seq(),
            last_seen: HashMap::new(),
        }
    }
}

impl ClipboardWatcher {
    /// Returns a plausible RSI handle if the clipboard changed since the last poll
    /// and the handle wasn't already checked within the dedup cooldown window.
    pub fn poll_plausible_handle(&mut self) -> Option<String> {
        let seq = current_clipboard_seq();
        if seq == 0 || seq == self.last_seq {
            return None;
        }
        self.last_seq = seq;

        let text = read_clipboard_unicode_text()?;
        let trimmed = text.trim();
        if !is_plausible_rsi_handle(trimmed) {
            return None;
        }

        let key = trimmed.to_ascii_lowercase();
        if let Some(prev) = self.last_seen.get(&key) {
            if prev.elapsed() < Duration::from_secs(CLIPBOARD_DEDUP_SECS) {
                return None;
            }
        }
        self.last_seen.insert(key, Instant::now());
        Some(trimmed.to_string())
    }
}

#[cfg(windows)]
fn current_clipboard_seq() -> u32 {
    use windows_sys::Win32::System::DataExchange::GetClipboardSequenceNumber;
    unsafe { GetClipboardSequenceNumber() }
}

#[cfg(not(windows))]
fn current_clipboard_seq() -> u32 {
    0
}

#[cfg(windows)]
fn read_clipboard_unicode_text() -> Option<String> {
    use windows_sys::Win32::System::DataExchange::{
        CloseClipboard, GetClipboardData, OpenClipboard,
    };
    use windows_sys::Win32::System::Memory::{GlobalLock, GlobalUnlock};

    const CF_UNICODETEXT: u32 = 13;

    unsafe {
        if OpenClipboard(std::ptr::null_mut()) == 0 {
            return None;
        }
        let result = (|| {
            let handle = GetClipboardData(CF_UNICODETEXT);
            if handle.is_null() {
                return None;
            }
            let ptr = GlobalLock(handle as _) as *const u16;
            if ptr.is_null() {
                return None;
            }
            let mut len = 0usize;
            while len < 128 && *ptr.add(len) != 0 {
                len += 1;
            }
            let slice = std::slice::from_raw_parts(ptr, len);
            let s = String::from_utf16_lossy(slice);
            let _ = GlobalUnlock(handle as _);
            Some(s)
        })();
        let _ = CloseClipboard();
        result
    }
}

#[cfg(not(windows))]
fn read_clipboard_unicode_text() -> Option<String> {
    None
}

// --- REST client helpers ---

fn auth_header(token: &str) -> String {
    format!("Bearer {}", token.trim())
}

fn urlencode_component(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => out.push(b as char),
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

pub fn fetch_kos_watchlist(base: &str, token: &str) -> Result<KosWatchlistPayload, String> {
    let url = format!("{base}/api/v1/client/kos/watchlist");
    ureq::get(&url)
        .set("Authorization", &auth_header(token))
        .set("Accept", "application/json")
        .timeout(Duration::from_secs(10))
        .call()
        .map_err(|e| format!("Watchlist-Abruf fehlgeschlagen: {e}"))?
        .into_json()
        .map_err(|e| format!("Watchlist JSON ungültig: {e}"))
}

pub fn fetch_lookup(
    base: &str,
    token: &str,
    query: &str,
    force_refresh: bool,
    source: &str,
) -> Result<LookupDossierDto, String> {
    let refresh = if force_refresh { "1" } else { "0" };
    let q_enc = urlencode_component(query.trim());
    let s_enc = urlencode_component(source);
    let url = format!("{base}/api/v1/client/lookup?q={q_enc}&refresh={refresh}&source={s_enc}");

    match ureq::get(&url)
        .set("Authorization", &auth_header(token))
        .set("Accept", "application/json")
        .timeout(Duration::from_secs(15))
        .call()
    {
        Ok(resp) => resp
            .into_json()
            .map_err(|e| format!("Lookup-Antwort ungültig: {e}")),
        Err(ureq::Error::Status(_, resp)) => {
            let msg = resp
                .into_json::<Value>()
                .ok()
                .and_then(|v| v.get("message").and_then(|m| m.as_str()).map(ToString::to_string))
                .unwrap_or_else(|| "Spieler konnte nicht abgerufen werden.".to_string());
            Err(msg)
        }
        Err(e) => Err(format!("Verbindungsfehler: {e}")),
    }
}

pub fn fetch_org_lookup(
    base: &str,
    token: &str,
    sid: &str,
    force_refresh: bool,
) -> Result<LookupOrgDossierDto, String> {
    let refresh = if force_refresh { "1" } else { "0" };
    let sid_enc = urlencode_component(sid.trim());
    let url = format!("{base}/api/v1/client/lookup/orgs/{sid_enc}?refresh={refresh}");

    match ureq::get(&url)
        .set("Authorization", &auth_header(token))
        .set("Accept", "application/json")
        .timeout(Duration::from_secs(15))
        .call()
    {
        Ok(resp) => resp
            .into_json()
            .map_err(|e| format!("Org-Antwort ungültig: {e}")),
        Err(ureq::Error::Status(_, resp)) => {
            let msg = resp
                .into_json::<Value>()
                .ok()
                .and_then(|v| v.get("message").and_then(|m| m.as_str()).map(ToString::to_string))
                .unwrap_or_else(|| "Organisation konnte nicht abgerufen werden.".to_string());
            Err(msg)
        }
        Err(e) => Err(format!("Verbindungsfehler: {e}")),
    }
}

pub fn fetch_history(base: &str, token: &str) -> Result<LookupHistoryResponseDto, String> {
    let url = format!("{base}/api/v1/client/lookup/history?limit=100");
    ureq::get(&url)
        .set("Authorization", &auth_header(token))
        .set("Accept", "application/json")
        .timeout(Duration::from_secs(10))
        .call()
        .map_err(|e| format!("Verlauf konnte nicht geladen werden: {e}"))?
        .into_json()
        .map_err(|e| format!("Verlauf JSON ungültig: {e}"))
}

pub fn fetch_suggestions(
    base: &str,
    token: &str,
    query: &str,
) -> Result<LookupSuggestionsResponseDto, String> {
    let q_enc = urlencode_component(query.trim());
    let url = format!("{base}/api/v1/client/lookup/suggest?q={q_enc}");
    match ureq::get(&url)
        .set("Authorization", &auth_header(token))
        .set("Accept", "application/json")
        .timeout(Duration::from_secs(6))
        .call()
    {
        Ok(resp) => resp
            .into_json()
            .map_err(|e| format!("Vorschläge JSON ungültig: {e}")),
        Err(ureq::Error::Status(_, resp)) => {
            let msg = resp
                .into_json::<Value>()
                .ok()
                .and_then(|v| v.get("message").and_then(|m| m.as_str()).map(ToString::to_string))
                .unwrap_or_else(|| "Vorschläge konnten nicht geladen werden.".to_string());
            Err(msg)
        }
        Err(e) => Err(format!("Verbindungsfehler: {e}")),
    }
}

pub fn upsert_rating(
    base: &str,
    token: &str,
    citizen_ulid: &str,
    score: i32,
    share_with_friends: bool,
    organization_ulids: &[String],
) -> Result<LookupDossierDto, String> {
    let url = format!("{base}/api/v1/client/lookup/citizens/{citizen_ulid}/rating");
    ureq::put(&url)
        .set("Authorization", &auth_header(token))
        .set("Accept", "application/json")
        .timeout(Duration::from_secs(10))
        .send_json(json!({
            "score": score,
            "share_with_friends": share_with_friends,
            "organization_ulids": organization_ulids,
        }))
        .map_err(|e| format!("Bewertung fehlgeschlagen: {e}"))?
        .into_json()
        .map_err(|e| format!("Bewertung JSON ungültig: {e}"))
}

pub fn delete_rating(
    base: &str,
    token: &str,
    citizen_ulid: &str,
) -> Result<LookupDossierDto, String> {
    let url = format!("{base}/api/v1/client/lookup/citizens/{citizen_ulid}/rating");
    ureq::delete(&url)
        .set("Authorization", &auth_header(token))
        .set("Accept", "application/json")
        .timeout(Duration::from_secs(10))
        .call()
        .map_err(|e| format!("Bewertung entfernen fehlgeschlagen: {e}"))?
        .into_json()
        .map_err(|e| format!("Antwort JSON ungültig: {e}"))
}

pub fn add_note(
    base: &str,
    token: &str,
    citizen_ulid: &str,
    body: &str,
    tags: &[String],
    share_with_friends: bool,
    organization_ulids: &[String],
) -> Result<LookupDossierDto, String> {
    let url = format!("{base}/api/v1/client/lookup/citizens/{citizen_ulid}/notes");
    ureq::post(&url)
        .set("Authorization", &auth_header(token))
        .set("Accept", "application/json")
        .timeout(Duration::from_secs(10))
        .send_json(json!({
            "body": body,
            "tags": tags,
            "share_with_friends": share_with_friends,
            "organization_ulids": organization_ulids,
        }))
        .map_err(|e| format!("Notiz speichern fehlgeschlagen: {e}"))?
        .into_json()
        .map_err(|e| format!("Notiz JSON ungültig: {e}"))
}

pub fn delete_note(base: &str, token: &str, note_ulid: &str) -> Result<LookupDossierDto, String> {
    let url = format!("{base}/api/v1/client/lookup/notes/{note_ulid}");
    ureq::delete(&url)
        .set("Authorization", &auth_header(token))
        .set("Accept", "application/json")
        .timeout(Duration::from_secs(10))
        .call()
        .map_err(|e| format!("Notiz löschen fehlgeschlagen: {e}"))?
        .into_json()
        .map_err(|e| format!("Notiz JSON ungültig: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plausible_rsi_handle_filter_accepts_valid_and_rejects_noise() {
        assert!(is_plausible_rsi_handle("Kallary"));
        assert!(is_plausible_rsi_handle("Cmdr_Wolf-99"));
        assert!(is_plausible_rsi_handle("ABC"));

        assert!(!is_plausible_rsi_handle("ab"));
        assert!(!is_plausible_rsi_handle("123456"));
        assert!(!is_plausible_rsi_handle("Hello World"));
        assert!(!is_plausible_rsi_handle("https://example.com"));
        assert!(!is_plausible_rsi_handle("P@ssword!"));
        assert!(!is_plausible_rsi_handle(&"a".repeat(65)));
    }

    #[test]
    fn watchlist_cache_matches_current_handle_alias_and_org_sid_case_insensitively() {
        let payload = KosWatchlistPayload {
            generated_at: "2027-01-01T00:00:00Z".into(),
            entries: vec![
                WatchlistEntry {
                    ulid: "01KOS1".into(),
                    organization_ulid: "01ORG1".into(),
                    organization_name: "Alpha".into(),
                    organization_tag: "ALP".into(),
                    target_type: "citizen".into(),
                    uee_record_id: Some(999),
                    handles: vec!["NewRaider".into(), "OldRaider".into()],
                    severity: "critical".into(),
                    reason: "Pad ramming".into(),
                    ..Default::default()
                },
                WatchlistEntry {
                    ulid: "01KOS2".into(),
                    organization_ulid: "01ORG1".into(),
                    organization_name: "Alpha".into(),
                    organization_tag: "ALP".into(),
                    target_type: "rsi_org".into(),
                    target_rsi_org_sid: Some("EVILORG".into()),
                    severity: "high".into(),
                    reason: "Hostile org".into(),
                    ..Default::default()
                },
            ],
        };

        let cache = KosWatchlistCache::from_payload(payload);
        assert_eq!(cache.match_handle("newraider").len(), 1);
        assert_eq!(cache.match_handle("OLDRAIDER").len(), 1);
        assert_eq!(cache.match_handle("innocent").len(), 0);
        assert_eq!(cache.match_org_sid("evilorg").len(), 1);
        assert_eq!(cache.match_org_sid("other").len(), 0);
    }

    #[test]
    fn deserializes_lookup_suggestions_response_with_local_and_rsi_entries() {
        let json = r#"{
            "query": "Exorcis",
            "rsi_degraded": false,
            "items": [
                {
                    "source": "local",
                    "handle": "ExorcistAlpha",
                    "moniker": "Arkus",
                    "avatar_url": "https://robertsspaceindustries.com/media/a.png",
                    "uee_record_id": 123456,
                    "matched_alias": null,
                    "org_sid": "VNG",
                    "standing_average": 1.5,
                    "standing_label": "Freundlich",
                    "note_count": 2,
                    "is_kos": true,
                    "kos_severity": "high",
                    "lookup_count": 3
                },
                {
                    "source": "rsi",
                    "handle": "Exorcisers",
                    "moniker": "Exorcisers"
                }
            ]
        }"#;

        let parsed: LookupSuggestionsResponseDto = serde_json::from_str(json).expect("valid JSON");
        assert_eq!(parsed.query, "Exorcis");
        assert!(!parsed.rsi_degraded);
        assert_eq!(parsed.items.len(), 2);
        assert_eq!(parsed.items[0].source, "local");
        assert_eq!(parsed.items[0].uee_record_id, Some(123456));
        assert_eq!(parsed.items[0].org_sid.as_deref(), Some("VNG"));
        assert_eq!(parsed.items[0].standing_average, Some(1.5));
        assert_eq!(parsed.items[0].note_count, 2);
        assert!(parsed.items[0].is_kos);
        assert_eq!(parsed.items[1].source, "rsi");
        assert_eq!(parsed.items[1].handle, "Exorcisers");
        assert_eq!(parsed.items[1].uee_record_id, None);
        assert!(!parsed.items[1].is_kos);
    }

    #[test]
    fn deserializes_lookup_org_dossier_with_optional_fields() {
        let json = r#"{
            "organization": {
                "ulid": "01ORG000000000000000000001",
                "sid": "VDN",
                "name": "Venden",
                "member_count": 4380,
                "archetype": "Organization",
                "commitment": "Casual",
                "language": "Russian",
                "recruiting": true,
                "roleplay": true,
                "primary_focus": "Freelancing",
                "secondary_focus": "Social",
                "headline": "City community",
                "history": "Long history text",
                "manifesto": null,
                "charter": null,
                "rsi_url": "https://robertsspaceindustries.com/orgs/VDN",
                "rsi_members_url": "https://robertsspaceindustries.com/orgs/VDN/members",
                "fetched_at": "2027-01-02T20:00:00Z",
                "refresh_cooldown_seconds": 120
            },
            "kos_matches": [],
            "known_citizens": [
                {
                    "handle": "Meguy97",
                    "moniker": "Meguy",
                    "uee_record_id": 1930588,
                    "rank": "Recruit",
                    "is_main": true,
                    "is_kos": false
                }
            ]
        }"#;

        let parsed: LookupOrgDossierDto = serde_json::from_str(json).expect("valid org JSON");
        assert_eq!(parsed.organization.sid, "VDN");
        assert_eq!(parsed.organization.member_count, Some(4380));
        assert_eq!(parsed.organization.primary_focus.as_deref(), Some("Freelancing"));
        assert_eq!(parsed.organization.secondary_focus.as_deref(), Some("Social"));
        assert_eq!(parsed.organization.recruiting, Some(true));
        assert!(parsed.organization.roleplay);
        assert_eq!(parsed.organization.manifesto, None);
        assert_eq!(parsed.known_citizens.len(), 1);
        assert_eq!(parsed.known_citizens[0].handle, "Meguy97");
        assert!(parsed.known_citizens[0].is_main);
    }
}
