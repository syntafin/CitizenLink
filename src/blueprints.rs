use crate::alerts::{generate_id, EndpointSecret};
use crate::i18n::Language;
use crate::state::{GameMode, PresenceState};
use crate::telemetry::TelemetrySnapshot;
use chrono::{DateTime, Local, SecondsFormat, Utc};
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

const HISTORY_FILE_NAME: &str = "blueprints.json";
const INFO_CACHE_FILE_NAME: &str = "blueprint_info_cache.json";
const INFO_CACHE_FOUND_TTL_SECS: i64 = 7 * 24 * 60 * 60;
const INFO_CACHE_NOT_FOUND_TTL_SECS: i64 = 24 * 60 * 60;
const MAX_HISTORY_ENTRIES: usize = 500;
const DISCORD_WEBHOOK_AVATAR_URL: &str =
    "https://raw.githubusercontent.com/syntafin/CitizenLink/main/images/app_icon.png";

// --- Konfiguration & Endpunkt-Typen ---

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BlueprintEndpointKind {
    #[default]
    DiscordWebhook,
    CustomHttp,
}

impl BlueprintEndpointKind {
    pub fn as_index(self) -> i32 {
        match self {
            Self::DiscordWebhook => 0,
            Self::CustomHttp => 1,
        }
    }

    pub fn from_index(idx: i32) -> Self {
        match idx {
            1 => Self::CustomHttp,
            _ => Self::DiscordWebhook,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct BlueprintEndpoint {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub kind: BlueprintEndpointKind,
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Optionaler Mention-Text für Discord (z. B. `<@&ROLE_ID>`).
    #[serde(default)]
    pub mention: String,
}

impl BlueprintEndpoint {
    pub fn new_discord(name: impl Into<String>) -> Self {
        Self {
            id: generate_id("bpep"),
            name: name.into(),
            kind: BlueprintEndpointKind::DiscordWebhook,
            enabled: true,
            mention: String::new(),
        }
    }

    pub fn new_custom_http(name: impl Into<String>) -> Self {
        Self {
            id: generate_id("bpep"),
            name: name.into(),
            kind: BlueprintEndpointKind::CustomHttp,
            enabled: true,
            mention: String::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct BlueprintConfig {
    /// Lokale Blueprint-Erkennung und Nachrichten-Liste aktivieren.
    #[serde(default = "default_true")]
    pub enabled: bool,
    /// Freiwilliges Opt-in für den automatischen Versand an externe APIs/Webhooks.
    #[serde(default)]
    pub api_enabled: bool,
    #[serde(default = "default_true")]
    pub include_player: bool,
    #[serde(default = "default_true")]
    pub include_location: bool,
    #[serde(default)]
    pub include_shard: bool,
    #[serde(default)]
    pub endpoints: Vec<BlueprintEndpoint>,
}

fn default_true() -> bool {
    true
}

impl Default for BlueprintConfig {
    fn default() -> Self {
        Self {
            enabled: true,
            api_enabled: false,
            include_player: true,
            include_location: true,
            include_shard: false,
            endpoints: Vec::new(),
        }
    }
}

// --- Erkanntes Blueprint-Ereignis ---

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedBlueprintNotification {
    pub timestamp_utc: String,
    pub timestamp_unix: i64,
    pub name: String,
    pub notification_id: Option<u64>,
    pub raw_notification: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize, Serialize)]
pub struct BlueprintEvent {
    /// Deterministischer Schlüssel zur Deduplizierung über Log-Neustarts/Reloads hinweg.
    pub event_key: String,
    pub name: String,
    pub timestamp_utc: String,
    pub timestamp_unix: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notification_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub player_name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub build: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub system: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub location: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub region: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub shard: Option<String>,
    #[serde(default)]
    pub raw_notification: String,
    #[serde(default)]
    pub api_dispatched: bool,
}

impl BlueprintEvent {
    pub fn from_parsed(
        parsed: ParsedBlueprintNotification,
        state: &PresenceState,
        telemetry: Option<&TelemetrySnapshot>,
    ) -> Self {
        let player_name = telemetry
            .and_then(|t| t.player_name.clone())
            .or_else(|| state.player_name.clone());

        let (log_system, log_location, log_region, log_shard) = match &state.mode {
            GameMode::PersistentUniverse {
                system,
                location,
                region,
                shard,
                ..
            } => (
                system.clone(),
                location.clone(),
                region.clone(),
                shard.clone(),
            ),
            _ => (None, None, state.pending_pu_region.clone(), state.pending_pu_shard.clone()),
        };

        let system = telemetry
            .and_then(|t| t.location.as_ref().and_then(|l| l.system()).map(ToString::to_string))
            .or(log_system);
        let location = telemetry
            .and_then(|t| {
                t.location
                    .as_ref()
                    .and_then(|l| l.sub_location().or_else(|| l.leaf().map(ToString::to_string)))
            })
            .or(log_location);
        let shard = telemetry
            .and_then(|t| {
                t.debug
                    .as_ref()
                    .and_then(|d| d.shard_name.clone().or_else(|| d.shard_id.clone()))
            })
            .or(log_shard);

        let id_part = parsed
            .notification_id
            .map(|id| id.to_string())
            .unwrap_or_else(|| "none".to_string());
        let event_key = format!("{}|{}|{}", parsed.timestamp_utc, id_part, parsed.name);

        Self {
            event_key,
            name: parsed.name,
            timestamp_utc: parsed.timestamp_utc,
            timestamp_unix: parsed.timestamp_unix,
            notification_id: parsed.notification_id,
            player_name,
            env: state.env.clone(),
            build: state.build.clone(),
            system,
            location,
            region: log_region,
            shard,
            raw_notification: parsed.raw_notification,
            api_dispatched: false,
        }
    }

    pub fn sample_test_event() -> Self {
        let now = Utc::now();
        let ts = now.to_rfc3339_opts(SecondsFormat::Millis, true);
        Self {
            event_key: format!("{ts}|test|Strata Helmet Levski Edition"),
            name: "Strata Helmet Levski Edition".to_string(),
            timestamp_utc: ts,
            timestamp_unix: now.timestamp(),
            notification_id: Some(235),
            player_name: Some("CitizenLink-Test".to_string()),
            env: Some("LIVE".to_string()),
            build: Some("13459838".to_string()),
            system: Some("Nyx".to_string()),
            location: Some("Levski".to_string()),
            region: Some("EU".to_string()),
            shard: Some("pub_euw1b_13459838_042".to_string()),
            raw_notification: "Received Blueprint: Strata Helmet Levski Edition: ".to_string(),
            api_dispatched: false,
        }
    }

    pub fn formatted_local_time_for(&self, lang: Language) -> String {
        let parsed = DateTime::parse_from_rfc3339(&self.timestamp_utc)
            .map(|dt| dt.with_timezone(&Local))
            .or_else(|_| {
                if self.timestamp_unix > 0 {
                    DateTime::from_timestamp(self.timestamp_unix, 0)
                        .map(|dt| dt.with_timezone(&Local))
                        .ok_or(())
                } else {
                    Err(())
                }
            });
        if let Ok(local) = parsed {
            return if matches!(lang, Language::En) {
                local.format("%Y-%m-%d %H:%M").to_string()
            } else {
                local.format("%d.%m.%Y %H:%M").to_string()
            };
        }
        self.timestamp_utc.clone()
    }

    pub fn formatted_meta(&self) -> String {
        let mut parts = Vec::new();
        if let Some(player) = self.player_name.as_deref().filter(|s| !s.trim().is_empty()) {
            parts.push(player.to_string());
        }
        if let Some(env) = self.env.as_deref().filter(|s| !s.trim().is_empty()) {
            parts.push(env.to_string());
        }
        match (
            self.system.as_deref().filter(|s| !s.trim().is_empty()),
            self.location.as_deref().filter(|s| !s.trim().is_empty()),
        ) {
            (Some(sys), Some(loc)) if !loc.eq_ignore_ascii_case(sys) => {
                parts.push(format!("{sys} • {loc}"));
            }
            (Some(sys), _) => parts.push(sys.to_string()),
            (None, Some(loc)) => parts.push(loc.to_string()),
            (None, None) => {}
        }
        parts.join(" • ")
    }
}

// --- Log-Parser ---

struct BlueprintPatterns {
    added_notification: Regex,
}

fn blueprint_patterns() -> &'static BlueprintPatterns {
    static PATTERNS: OnceLock<BlueprintPatterns> = OnceLock::new();
    PATTERNS.get_or_init(|| BlueprintPatterns {
        // Matcht ausschließlich `<SHUDEvent_OnNotification> Added notification "..." [ID] to queue.`
        // Dadurch werden Queue-Dumps und `<UpdateNotificationItem>`-Einträge zuverlässig ignoriert.
        added_notification: Regex::new(
            r#"^<(\d{4}-\d{2}-\d{2}T\d{2}:\d{2}:\d{2}(?:\.\d+)?Z)>\s+\[[^\]]+\]\s+<SHUDEvent_OnNotification>\s+Added notification\s+"([^"]+)"(?:\s+\[(\d+)\])?"#,
        )
        .unwrap(),
    })
}

/// Erkennt Blueprint-Receive-Benachrichtigungen in einer `Game.log`-Zeile.
pub fn parse_blueprint_line(line: &str) -> Option<ParsedBlueprintNotification> {
    if !line.contains("<SHUDEvent_OnNotification>") || !line.contains("Added notification") {
        return None;
    }

    let cap = blueprint_patterns().added_notification.captures(line)?;
    let ts_raw = cap.get(1)?.as_str();
    let notif_raw = cap.get(2)?.as_str();
    let notif_id = cap.get(3).and_then(|m| m.as_str().parse::<u64>().ok());

    let name = extract_blueprint_name(notif_raw)?;
    let ts_unix = DateTime::parse_from_rfc3339(ts_raw)
        .ok()
        .map(|dt| dt.timestamp())
        .unwrap_or(0);

    Some(ParsedBlueprintNotification {
        timestamp_utc: ts_raw.to_string(),
        timestamp_unix: ts_unix,
        name,
        notification_id: notif_id,
        raw_notification: notif_raw.to_string(),
    })
}

fn extract_blueprint_name(notification_text: &str) -> Option<String> {
    let trimmed = notification_text.trim();
    const PREFIXES: &[&str] = &[
        "Received Blueprint:",
        "Blueprint Received:",
        "Blueprint Unlocked:",
    ];

    for prefix in PREFIXES {
        if let Some(rest) = strip_prefix_ignore_ascii_case(trimmed, prefix) {
            let cleaned = rest.trim().trim_end_matches(':').trim();
            if !cleaned.is_empty() {
                return Some(cleaned.to_string());
            }
        }
    }
    None
}

fn strip_prefix_ignore_ascii_case<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    if text.len() < prefix.len() {
        return None;
    }
    if text.is_char_boundary(prefix.len()) && text[..prefix.len()].eq_ignore_ascii_case(prefix) {
        Some(&text[prefix.len()..])
    } else {
        None
    }
}

// --- Persistente Nachrichten-Liste (%APPDATA%\CitizenLink\blueprints.json) ---

pub fn history_file_path() -> PathBuf {
    crate::config::appdata_dir()
        .map(|dir| dir.join(HISTORY_FILE_NAME))
        .unwrap_or_else(|| PathBuf::from(HISTORY_FILE_NAME))
}

#[derive(Debug, Clone, Default)]
pub struct BlueprintHistoryStore {
    path: PathBuf,
    entries: Vec<BlueprintEvent>,
}

impl BlueprintHistoryStore {
    pub fn load_default() -> Self {
        Self::load_from(history_file_path())
    }

    pub fn load_from(path: PathBuf) -> Self {
        let entries = fs::read_to_string(&path)
            .ok()
            .and_then(|content| serde_json::from_str::<Vec<BlueprintEvent>>(&content).ok())
            .unwrap_or_default();
        Self { path, entries }
    }

    pub fn entries(&self) -> &[BlueprintEvent] {
        &self.entries
    }

    pub fn contains_key(&self, event_key: &str) -> bool {
        self.entries.iter().any(|e| e.event_key == event_key)
    }

    /// Speichert ein neues Blueprint-Event, falls der `event_key` noch nicht existiert.
    /// Gibt `true` zurück, wenn es neu hinzugefügt wurde.
    pub fn record(&mut self, event: BlueprintEvent) -> bool {
        if self.contains_key(&event.event_key) {
            return false;
        }
        self.entries.insert(0, event);
        self.entries
            .sort_by(|a, b| b.timestamp_unix.cmp(&a.timestamp_unix).then_with(|| b.timestamp_utc.cmp(&a.timestamp_utc)));
        if self.entries.len() > MAX_HISTORY_ENTRIES {
            self.entries.truncate(MAX_HISTORY_ENTRIES);
        }
        let _ = self.save();
        true
    }

    pub fn mark_api_dispatched(&mut self, event_key: &str) {
        if let Some(entry) = self.entries.iter_mut().find(|e| e.event_key == event_key) {
            if !entry.api_dispatched {
                entry.api_dispatched = true;
                let _ = self.save();
            }
        }
    }

    pub fn clear(&mut self) -> Result<(), String> {
        self.entries.clear();
        self.save()
    }

    pub fn save(&self) -> Result<(), String> {
        save_entries_to(&self.path, &self.entries)
    }
}

fn save_entries_to(path: &Path, entries: &[BlueprintEvent]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        if !parent.as_os_str().is_empty() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Ordner {} konnte nicht erstellt werden: {e}", parent.display()))?;
        }
    }
    let json = serde_json::to_string_pretty(entries)
        .map_err(|e| format!("Blueprint-Verlauf konnte nicht serialisiert werden: {e}"))?;
    fs::write(path, json)
        .map_err(|e| format!("Blueprint-Verlauf konnte nicht gespeichert werden: {e}"))
}

// --- Externe API / Webhook Dispatch ---

#[derive(Debug, Clone)]
#[allow(dead_code)]
pub struct BlueprintDispatchResult {
    pub endpoint_id: String,
    pub endpoint_name: String,
    pub ok: bool,
    pub detail: String,
}

fn validate_endpoint_url(url: &str, kind: BlueprintEndpointKind) -> Result<(), String> {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return Err("Keine URL konfiguriert.".to_string());
    }
    let lower = trimmed.to_ascii_lowercase();
    let is_https = lower.starts_with("https://");
    let is_local_http = matches!(kind, BlueprintEndpointKind::CustomHttp)
        && (lower.starts_with("http://localhost")
            || lower.starts_with("http://127.0.0.1")
            || lower.starts_with("http://[::1]"));

    if !is_https && !is_local_http {
        return Err(match kind {
            BlueprintEndpointKind::DiscordWebhook => {
                "Discord-Webhook-URL muss mit https:// beginnen.".to_string()
            }
            BlueprintEndpointKind::CustomHttp => {
                "URL muss mit https:// (oder http://localhost für lokale Tests) beginnen."
                    .to_string()
            }
        });
    }
    Ok(())
}

pub fn build_custom_http_payload(
    event: &BlueprintEvent,
    cfg: &BlueprintConfig,
    is_test: bool,
) -> serde_json::Value {
    let mut obj = serde_json::Map::new();
    obj.insert(
        "event".to_string(),
        serde_json::Value::String("blueprint_received".to_string()),
    );
    obj.insert("schema_version".to_string(), serde_json::json!(1));
    obj.insert(
        "source".to_string(),
        serde_json::Value::String("CitizenLink".to_string()),
    );
    obj.insert("is_test".to_string(), serde_json::Value::Bool(is_test));
    obj.insert(
        "timestamp_utc".to_string(),
        serde_json::Value::String(event.timestamp_utc.clone()),
    );
    obj.insert(
        "blueprint_name".to_string(),
        serde_json::Value::String(event.name.clone()),
    );
    if let Some(id) = event.notification_id {
        obj.insert("notification_id".to_string(), serde_json::json!(id));
    }
    if cfg.include_player {
        if let Some(player) = &event.player_name {
            obj.insert(
                "player_name".to_string(),
                serde_json::Value::String(player.clone()),
            );
        }
    }
    if let Some(env) = &event.env {
        obj.insert("env".to_string(), serde_json::Value::String(env.clone()));
    }
    if let Some(build) = &event.build {
        obj.insert(
            "build".to_string(),
            serde_json::Value::String(build.clone()),
        );
    }
    if cfg.include_location {
        if let Some(system) = &event.system {
            obj.insert(
                "system".to_string(),
                serde_json::Value::String(system.clone()),
            );
        }
        if let Some(location) = &event.location {
            obj.insert(
                "location".to_string(),
                serde_json::Value::String(location.clone()),
            );
        }
    }
    if cfg.include_shard {
        if let Some(region) = &event.region {
            obj.insert(
                "region".to_string(),
                serde_json::Value::String(region.clone()),
            );
        }
        if let Some(shard) = &event.shard {
            obj.insert(
                "shard".to_string(),
                serde_json::Value::String(shard.clone()),
            );
        }
    }
    serde_json::Value::Object(obj)
}

pub fn build_discord_payload(
    event: &BlueprintEvent,
    cfg: &BlueprintConfig,
    mention: &str,
    lang: Language,
    is_test: bool,
) -> serde_json::Value {
    let base_title = match lang {
        Language::De => "Blueprint erhalten",
        Language::Fr => "Plan reçu",
        Language::En => "Blueprint Received",
    };
    let title = if is_test {
        format!("[TEST] {base_title}")
    } else {
        base_title.to_string()
    };

    let mut fields = vec![serde_json::json!({
        "name": "Blueprint",
        "value": event.name,
        "inline": false,
    })];

    if cfg.include_player {
        if let Some(player) = &event.player_name {
            let lbl = match lang {
                Language::De => "Spieler",
                Language::Fr => "Joueur",
                Language::En => "Player",
            };
            fields.push(serde_json::json!({
                "name": lbl,
                "value": player,
                "inline": true,
            }));
        }
    }

    if let Some(env) = &event.env {
        let lbl = match lang {
            Language::De => "Umgebung",
            Language::Fr => "Environnement",
            Language::En => "Environment",
        };
        fields.push(serde_json::json!({
            "name": lbl,
            "value": env,
            "inline": true,
        }));
    }

    if cfg.include_location {
        let loc_str = match (&event.system, &event.location) {
            (Some(sys), Some(loc)) if !loc.eq_ignore_ascii_case(sys) => Some(format!("{sys} • {loc}")),
            (Some(sys), _) => Some(sys.clone()),
            (None, Some(loc)) => Some(loc.clone()),
            (None, None) => None,
        };
        if let Some(loc) = loc_str {
            let lbl = match lang {
                Language::De => "Ort",
                Language::Fr => "Position",
                Language::En => "Location",
            };
            fields.push(serde_json::json!({
                "name": lbl,
                "value": loc,
                "inline": false,
            }));
        }
    }

    if cfg.include_shard {
        let shard_val = match (&event.region, &event.shard) {
            (Some(r), Some(s)) => Some(format!("{r} ({s})")),
            (Some(r), None) => Some(r.clone()),
            (None, Some(s)) => Some(s.clone()),
            (None, None) => None,
        };
        if let Some(sv) = shard_val {
            fields.push(serde_json::json!({
                "name": "Server / Shard",
                "value": sv,
                "inline": true,
            }));
        }
    }

    let mut body = serde_json::json!({
        "username": "CitizenLink",
        "avatar_url": DISCORD_WEBHOOK_AVATAR_URL,
        "embeds": [{
            "title": title,
            "color": 0x4CC2FF,
            "fields": fields,
            "timestamp": event.timestamp_utc,
            "footer": {
                "text": "CitizenLink Blueprint Tracker"
            }
        }]
    });

    let trimmed_mention = mention.trim();
    if !trimmed_mention.is_empty() {
        body["content"] = serde_json::Value::String(trimmed_mention.to_string());
    }
    body
}

pub fn dispatch_to_endpoint(
    endpoint: &BlueprintEndpoint,
    secret: Option<&EndpointSecret>,
    event: &BlueprintEvent,
    cfg: &BlueprintConfig,
    lang: Language,
    is_test: bool,
) -> BlueprintDispatchResult {
    let url = secret
        .map(|s| s.webhook_url.trim())
        .unwrap_or_default();

    if let Err(err) = validate_endpoint_url(url, endpoint.kind) {
        return BlueprintDispatchResult {
            endpoint_id: endpoint.id.clone(),
            endpoint_name: endpoint.name.clone(),
            ok: false,
            detail: err,
        };
    }

    let payload = match endpoint.kind {
        BlueprintEndpointKind::DiscordWebhook => {
            build_discord_payload(event, cfg, &endpoint.mention, lang, is_test)
        }
        BlueprintEndpointKind::CustomHttp => build_custom_http_payload(event, cfg, is_test),
    };

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(6))
        .timeout_read(Duration::from_secs(10))
        .timeout_write(Duration::from_secs(10))
        .build();

    let mut req = agent
        .post(url)
        .set("Content-Type", "application/json")
        .set("User-Agent", "CitizenLink");

    if matches!(endpoint.kind, BlueprintEndpointKind::CustomHttp) {
        if let Some(auth) = secret
            .map(|s| s.auth_header.trim())
            .filter(|a| !a.is_empty())
        {
            req = req.set("Authorization", auth);
        }
    }

    match req.send_json(payload) {
        Ok(resp) => BlueprintDispatchResult {
            endpoint_id: endpoint.id.clone(),
            endpoint_name: endpoint.name.clone(),
            ok: true,
            detail: format!("HTTP {}", resp.status()),
        },
        Err(ureq::Error::Status(code, resp)) => {
            let body = resp.into_string().unwrap_or_default();
            let snippet: String = body.chars().take(120).collect();
            let detail = if snippet.trim().is_empty() {
                format!("HTTP {code}")
            } else {
                format!("HTTP {code}: {}", snippet.trim())
            };
            BlueprintDispatchResult {
                endpoint_id: endpoint.id.clone(),
                endpoint_name: endpoint.name.clone(),
                ok: false,
                detail,
            }
        }
        Err(ureq::Error::Transport(err)) => BlueprintDispatchResult {
            endpoint_id: endpoint.id.clone(),
            endpoint_name: endpoint.name.clone(),
            ok: false,
            detail: err.to_string(),
        },
    }
}

pub fn dispatch_event_to_enabled_endpoints(
    event: &BlueprintEvent,
    cfg: &BlueprintConfig,
    secrets: &HashMap<String, EndpointSecret>,
    lang: Language,
) -> Vec<BlueprintDispatchResult> {
    if !cfg.api_enabled {
        return Vec::new();
    }
    cfg.endpoints
        .iter()
        .filter(|ep| ep.enabled)
        .map(|ep| {
            let secret = secrets.get(&ep.id);
            dispatch_to_endpoint(ep, secret, event, cfg, lang, false)
        })
        .collect()
}

// --- Info-Seiten-Links & Rezept-Lookup (api.star-citizen.wiki) ---

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlueprintInfoSite {
    ScWikiDb,
    StarCitizenTools,
    Scmdb,
}

impl BlueprintInfoSite {
    pub fn from_index(idx: i32) -> Option<Self> {
        match idx {
            0 => Some(Self::ScWikiDb),
            1 => Some(Self::StarCitizenTools),
            2 => Some(Self::Scmdb),
            _ => None,
        }
    }
}

pub fn encode_url_component(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push('%');
            const HEX: &[u8; 16] = b"0123456789ABCDEF";
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0F) as usize] as char);
        }
    }
    out
}

pub fn build_info_site_url(
    site: BlueprintInfoSite,
    blueprint_name: &str,
    direct_wiki_db_url: Option<&str>,
) -> String {
    let trimmed = blueprint_name.trim();
    match site {
        BlueprintInfoSite::ScWikiDb => {
            if let Some(url) = direct_wiki_db_url
                .map(str::trim)
                .filter(|u| u.starts_with("https://"))
            {
                return url.to_string();
            }
            format!(
                "https://api.star-citizen.wiki/blueprints?filter[query]={}",
                encode_url_component(trimmed)
            )
        }
        BlueprintInfoSite::StarCitizenTools => format!(
            "https://starcitizen.tools/index.php?search={}",
            encode_url_component(trimmed)
        ),
        BlueprintInfoSite::Scmdb => "https://scmdb.net/".to_string(),
    }
}

pub fn site_needs_clipboard_copy(site: BlueprintInfoSite) -> bool {
    matches!(site, BlueprintInfoSite::Scmdb)
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BlueprintIngredient {
    pub name: String,
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub quantity_scu: Option<f64>,
    #[serde(default)]
    pub quantity: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BlueprintRecipeInfo {
    pub output_name: String,
    #[serde(default)]
    pub category_label: Option<String>,
    #[serde(default)]
    pub craft_time_seconds: Option<u64>,
    #[serde(default)]
    pub craft_time_label: Option<String>,
    #[serde(default)]
    pub web_url: Option<String>,
    #[serde(default)]
    pub game_version: Option<String>,
    #[serde(default)]
    pub ingredients: Vec<BlueprintIngredient>,
    #[serde(default)]
    pub dismantle_returns: Vec<BlueprintIngredient>,
}

fn format_scu(value: f64) -> String {
    let formatted = format!("{value:.4}");
    let trimmed = formatted.trim_end_matches('0').trim_end_matches('.');
    if trimmed.is_empty() {
        "0".to_string()
    } else {
        trimmed.to_string()
    }
}

fn format_ingredient_list(items: &[BlueprintIngredient]) -> String {
    items
        .iter()
        .filter(|item| !item.name.trim().is_empty())
        .map(|item| {
            let name = item.name.trim();
            if let Some(scu) = item.quantity_scu.filter(|&v| v > 0.0) {
                format!("{} SCU {name}", format_scu(scu))
            } else if let Some(qty) = item.quantity.filter(|&v| v > 0) {
                format!("{qty}× {name}")
            } else {
                name.to_string()
            }
        })
        .collect::<Vec<_>>()
        .join(" • ")
}

impl BlueprintRecipeInfo {
    pub fn format_ingredients(&self) -> String {
        format_ingredient_list(&self.ingredients)
    }

    pub fn format_dismantle(&self) -> String {
        format_ingredient_list(&self.dismantle_returns)
    }

    pub fn format_craft_time(&self, _lang: Language) -> String {
        if let Some(secs) = self.craft_time_seconds.filter(|&s| s > 0) {
            let hours = secs / 3600;
            let mins = (secs % 3600) / 60;
            let rem_secs = secs % 60;
            let mut parts = Vec::new();
            if hours > 0 {
                parts.push(format!("{hours} h"));
            }
            if mins > 0 {
                parts.push(format!("{mins} min"));
            }
            if rem_secs > 0 || parts.is_empty() {
                parts.push(format!("{rem_secs} s"));
            }
            return parts.join(" ");
        }
        self.craft_time_label
            .as_deref()
            .map(str::trim)
            .unwrap_or_default()
            .to_string()
    }
}

pub fn normalize_blueprint_lookup_key(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn normalize_alnum_key(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut prev_space = true;
    for ch in name.chars() {
        if ch.is_alphanumeric() {
            for lc in ch.to_lowercase() {
                out.push(lc);
            }
            prev_space = false;
        } else if !prev_space {
            out.push(' ');
            prev_space = true;
        }
    }
    out.trim_end().to_string()
}

#[derive(Debug, Deserialize)]
struct WikiBlueprintsResponse {
    #[serde(default)]
    data: Vec<WikiBlueprintItem>,
}

#[derive(Debug, Deserialize)]
struct WikiBlueprintItem {
    #[serde(default)]
    output_name: String,
    #[serde(default)]
    craft_time_seconds: Option<u64>,
    #[serde(default)]
    craft_time_label: Option<String>,
    #[serde(default)]
    web_url: Option<String>,
    #[serde(default)]
    game_version: Option<String>,
    #[serde(default)]
    output: Option<WikiBlueprintOutput>,
    #[serde(default)]
    ingredients: Vec<BlueprintIngredient>,
    #[serde(default)]
    dismantle_returns: Vec<BlueprintIngredient>,
}

#[derive(Debug, Deserialize)]
struct WikiBlueprintOutput {
    #[serde(default)]
    type_label: Option<String>,
}

impl From<WikiBlueprintItem> for BlueprintRecipeInfo {
    fn from(item: WikiBlueprintItem) -> Self {
        Self {
            output_name: item.output_name,
            category_label: item.output.and_then(|o| o.type_label),
            craft_time_seconds: item.craft_time_seconds,
            craft_time_label: item.craft_time_label,
            web_url: item.web_url,
            game_version: item.game_version,
            ingredients: item.ingredients,
            dismantle_returns: item.dismantle_returns,
        }
    }
}

pub fn parse_wiki_api_blueprints_response(
    json_str: &str,
    query_name: &str,
) -> Result<Option<BlueprintRecipeInfo>, String> {
    let parsed: WikiBlueprintsResponse = serde_json::from_str(json_str)
        .map_err(|e| format!("Ungültige Wiki-API-Antwort: {e}"))?;

    if parsed.data.is_empty() {
        return Ok(None);
    }

    let query_trimmed = query_name.trim();
    let query_alnum = normalize_alnum_key(query_trimmed);

    let best_idx = parsed
        .data
        .iter()
        .position(|item| item.output_name.trim().eq_ignore_ascii_case(query_trimmed))
        .or_else(|| {
            if query_alnum.is_empty() {
                None
            } else {
                parsed
                    .data
                    .iter()
                    .position(|item| normalize_alnum_key(&item.output_name) == query_alnum)
            }
        })
        .or_else(|| (parsed.data.len() == 1).then_some(0))
        .or_else(|| {
            if query_alnum.is_empty() {
                return None;
            }
            parsed
                .data
                .iter()
                .enumerate()
                .filter_map(|(idx, item)| {
                    let cand = normalize_alnum_key(&item.output_name);
                    if cand.contains(&query_alnum) || query_alnum.contains(&cand) {
                        Some((idx, cand.len().abs_diff(query_alnum.len())))
                    } else {
                        None
                    }
                })
                .min_by_key(|&(_, diff)| diff)
                .map(|(idx, _)| idx)
        });

    Ok(best_idx.map(|idx| {
        let item = parsed.data.into_iter().nth(idx).unwrap();
        BlueprintRecipeInfo::from(item)
    }))
}

pub fn fetch_blueprint_recipe(name: &str) -> Result<Option<BlueprintRecipeInfo>, String> {
    let trimmed = name.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let url = format!(
        "https://api.star-citizen.wiki/api/blueprints?filter[query]={}&page[size]=10",
        encode_url_component(trimmed)
    );
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(6))
        .timeout_read(Duration::from_secs(10))
        .build();

    let resp = agent
        .get(&url)
        .set("Accept", "application/json")
        .set("User-Agent", "CitizenLink")
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(code, _) => format!("HTTP {code}"),
            ureq::Error::Transport(t) => t.to_string(),
        })?;

    let body = resp
        .into_string()
        .map_err(|e| format!("Antwort konnte nicht gelesen werden: {e}"))?;

    parse_wiki_api_blueprints_response(&body, trimmed)
}

pub fn info_cache_file_path() -> PathBuf {
    crate::config::appdata_dir()
        .map(|dir| dir.join(INFO_CACHE_FILE_NAME))
        .unwrap_or_else(|| PathBuf::from(INFO_CACHE_FILE_NAME))
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct CachedBlueprintEntry {
    fetched_at_unix: i64,
    #[serde(default)]
    recipe: Option<BlueprintRecipeInfo>,
}

#[derive(Debug, Clone, Default)]
pub struct BlueprintInfoCache {
    path: PathBuf,
    entries: HashMap<String, CachedBlueprintEntry>,
}

impl BlueprintInfoCache {
    pub fn load_default() -> Self {
        Self::load_from(info_cache_file_path())
    }

    pub fn load_from(path: PathBuf) -> Self {
        let entries = fs::read_to_string(&path)
            .ok()
            .and_then(|content| serde_json::from_str::<HashMap<String, CachedBlueprintEntry>>(&content).ok())
            .unwrap_or_default();
        Self { path, entries }
    }

    pub fn get_fresh(&self, name: &str, now_unix: i64) -> Option<&Option<BlueprintRecipeInfo>> {
        let key = normalize_blueprint_lookup_key(name);
        let entry = self.entries.get(&key)?;
        let ttl = if entry.recipe.is_some() {
            INFO_CACHE_FOUND_TTL_SECS
        } else {
            INFO_CACHE_NOT_FOUND_TTL_SECS
        };
        if now_unix.saturating_sub(entry.fetched_at_unix) < ttl {
            Some(&entry.recipe)
        } else {
            None
        }
    }

    pub fn insert_and_save(&mut self, name: &str, recipe: Option<BlueprintRecipeInfo>, now_unix: i64) {
        let key = normalize_blueprint_lookup_key(name);
        if key.is_empty() {
            return;
        }
        self.entries.insert(
            key,
            CachedBlueprintEntry {
                fetched_at_unix: now_unix,
                recipe,
            },
        );
        if let Some(parent) = self.path.parent() {
            if !parent.as_os_str().is_empty() {
                let _ = fs::create_dir_all(parent);
            }
        }
        if let Ok(json) = serde_json::to_string_pretty(&self.entries) {
            let _ = fs::write(&self.path, json);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_real_game_log_blueprint_lines() {
        let line1 = r#"<2026-12-19T16:12:14.131Z> [Notice] <SHUDEvent_OnNotification> Added notification "Received Blueprint: Strata Helmet Levski Edition: " [235] to queue. New queue size: 3, MissionId: [00000000-0000-0000-0000-000000000000], ObjectiveId: [] [Team_CoreGameplayFeatures][Missions][Comms]"#;
        let parsed1 = parse_blueprint_line(line1).expect("should parse helmet blueprint");
        assert_eq!(parsed1.name, "Strata Helmet Levski Edition");
        assert_eq!(parsed1.notification_id, Some(235));
        assert_eq!(parsed1.timestamp_utc, "2026-12-19T16:12:14.131Z");

        let line2 = r#"<2026-12-19T16:20:42.370Z> [Notice] <SHUDEvent_OnNotification> Added notification "Received Blueprint: Strata Core Levski Edition: " [240] to queue. New queue size: 3, MissionId: [00000000-0000-0000-0000-000000000000], ObjectiveId: [] [Team_CoreGameplayFeatures][Missions][Comms]"#;
        let parsed2 = parse_blueprint_line(line2).expect("should parse core blueprint");
        assert_eq!(parsed2.name, "Strata Core Levski Edition");
        assert_eq!(parsed2.notification_id, Some(240));
        assert_eq!(parsed2.timestamp_utc, "2026-12-19T16:20:42.370Z");
    }

    #[test]
    fn ignores_duplicate_queue_dumps_and_update_notifications() {
        let queue_dump =
            r#"<2026-12-19T16:12:14.131Z>    "Received Blueprint: Strata Helmet Levski Edition: " [235]"#;
        let update_next = r#"<2026-12-19T16:12:25.733Z> [Notice] <UpdateNotificationItem> Notification "Received Blueprint: Strata Helmet Levski Edition: " [235], Action: Next [Team_CoreGameplayFeatures][Missions][Comms]"#;
        let other_notif = r#"<2026-12-19T16:12:13.647Z> [Notice] <SHUDEvent_OnNotification> Added notification "Entered Monitored Space: " [0] to queue."#;

        assert!(parse_blueprint_line(queue_dump).is_none());
        assert!(parse_blueprint_line(update_next).is_none());
        assert!(parse_blueprint_line(other_notif).is_none());
    }

    #[test]
    fn deduplicates_in_history_store() {
        let temp_path = std::env::temp_dir().join(format!(
            "citizenlink_bp_test_{}.json",
            generate_id("t")
        ));
        let mut store = BlueprintHistoryStore::load_from(temp_path.clone());
        let ev = BlueprintEvent::sample_test_event();

        assert!(store.record(ev.clone()));
        assert!(!store.record(ev.clone()));
        assert_eq!(store.entries().len(), 1);

        let reloaded = BlueprintHistoryStore::load_from(temp_path.clone());
        assert_eq!(reloaded.entries().len(), 1);
        assert_eq!(reloaded.entries()[0].name, "Strata Helmet Levski Edition");

        let _ = fs::remove_file(temp_path);
    }

    #[test]
    fn respects_privacy_flags_in_custom_http_payload() {
        let ev = BlueprintEvent::sample_test_event();
        let cfg = BlueprintConfig {
            enabled: true,
            api_enabled: true,
            include_player: false,
            include_location: false,
            include_shard: false,
            endpoints: vec![],
        };
        let payload = build_custom_http_payload(&ev, &cfg, false);
        assert_eq!(payload["event"], "blueprint_received");
        assert_eq!(payload["blueprint_name"], "Strata Helmet Levski Edition");
        assert!(payload.get("player_name").is_none());
        assert!(payload.get("system").is_none());
        assert!(payload.get("location").is_none());
        assert!(payload.get("shard").is_none());
    }

    #[test]
    fn formats_blueprint_local_time_by_language() {
        let ev = BlueprintEvent {
            event_key: "k".to_string(),
            name: "Strata Helmet Levski Edition".to_string(),
            timestamp_utc: "2026-12-19T16:12:14.131Z".to_string(),
            timestamp_unix: 1797696734,
            notification_id: Some(235),
            player_name: None,
            env: None,
            build: None,
            system: None,
            location: None,
            region: None,
            shard: None,
            raw_notification: String::new(),
            api_dispatched: false,
        };
        let de = ev.formatted_local_time_for(Language::De);
        let fr = ev.formatted_local_time_for(Language::Fr);
        let en = ev.formatted_local_time_for(Language::En);
        assert!(!de.contains('T') && !de.contains('Z'));
        assert!(de.contains('.') && de.contains(':'));
        assert_eq!(de, fr);
        assert!(!en.contains('T') && !en.contains('Z'));
        assert!(en.contains('-') && en.contains(':'));
    }

    #[test]
    fn builds_info_site_urls_and_encodes_query() {
        assert_eq!(
            encode_url_component("Strata Helmet (Levski)"),
            "Strata%20Helmet%20%28Levski%29"
        );
        assert_eq!(
            build_info_site_url(BlueprintInfoSite::ScWikiDb, "Strata Helmet", None),
            "https://api.star-citizen.wiki/blueprints?filter[query]=Strata%20Helmet"
        );
        assert_eq!(
            build_info_site_url(
                BlueprintInfoSite::ScWikiDb,
                "Strata Helmet",
                Some("https://api.star-citizen.wiki/blueprints/strata-helmet-levski-edition")
            ),
            "https://api.star-citizen.wiki/blueprints/strata-helmet-levski-edition"
        );
        assert_eq!(
            build_info_site_url(BlueprintInfoSite::StarCitizenTools, "Strata Helmet", None),
            "https://starcitizen.tools/index.php?search=Strata%20Helmet"
        );
        assert_eq!(
            build_info_site_url(BlueprintInfoSite::Scmdb, "Strata Helmet", None),
            "https://scmdb.net/"
        );
        assert!(!site_needs_clipboard_copy(BlueprintInfoSite::ScWikiDb));
        assert!(!site_needs_clipboard_copy(BlueprintInfoSite::StarCitizenTools));
        assert!(site_needs_clipboard_copy(BlueprintInfoSite::Scmdb));
    }

    #[test]
    fn parses_wiki_api_recipe_response_and_selects_best_match() {
        let json = r#"{
            "data": [
                {
                    "output_name": "Omnisky III Cannon",
                    "craft_time_seconds": 540,
                    "craft_time_label": "9 minutes",
                    "game_version": "5.0.0-LIVE.13486822",
                    "web_url": "https://api.star-citizen.wiki/blueprints/omnisky-iii-cannon",
                    "output": { "type_label": "Weapon Gun" },
                    "ingredients": [
                        { "name": "Agricium", "kind": "resource", "quantity_scu": 0.36, "quantity": null },
                        { "name": "Hadanite", "kind": "item", "quantity_scu": null, "quantity": 7 }
                    ],
                    "dismantle_returns": [
                        { "name": "Agricium", "kind": "resource", "quantity_scu": 0.18, "quantity": null }
                    ]
                },
                {
                    "output_name": "Strata Helmet Levski Edition",
                    "craft_time_seconds": 200,
                    "craft_time_label": "3 minutes 20 seconds",
                    "game_version": "5.0.0-LIVE.13486822",
                    "web_url": "https://api.star-citizen.wiki/blueprints/strata-helmet-levski-edition",
                    "output": { "type_label": "Helmet (Armor)" },
                    "ingredients": [
                        { "name": "Corundum", "kind": "resource", "quantity_scu": 0.03, "quantity": null },
                        { "name": "Aslarite", "kind": "resource", "quantity_scu": 0.02, "quantity": null },
                        { "name": "Riccite", "kind": "resource", "quantity_scu": 0.03, "quantity": null }
                    ],
                    "dismantle_returns": []
                }
            ]
        }"#;

        let recipe = parse_wiki_api_blueprints_response(json, "Strata Helmet Levski Edition")
            .expect("valid json")
            .expect("should match");
        assert_eq!(recipe.output_name, "Strata Helmet Levski Edition");
        assert_eq!(recipe.category_label.as_deref(), Some("Helmet (Armor)"));
        assert_eq!(recipe.format_craft_time(Language::De), "3 min 20 s");
        assert_eq!(
            recipe.format_ingredients(),
            "0.03 SCU Corundum • 0.02 SCU Aslarite • 0.03 SCU Riccite"
        );
        assert_eq!(
            recipe.web_url.as_deref(),
            Some("https://api.star-citizen.wiki/blueprints/strata-helmet-levski-edition")
        );

        let cannon = parse_wiki_api_blueprints_response(json, "omnisky iii cannon")
            .expect("valid json")
            .expect("should match cannon");
        assert_eq!(cannon.format_craft_time(Language::En), "9 min");
        assert_eq!(cannon.format_ingredients(), "0.36 SCU Agricium • 7× Hadanite");
        assert_eq!(cannon.format_dismantle(), "0.18 SCU Agricium");

        let empty = parse_wiki_api_blueprints_response(r#"{"data":[]}"#, "Unknown Blueprint")
            .expect("valid empty json");
        assert!(empty.is_none());
    }
}
