use crate::alerts::{DownedContext, DownedTriggerEvent};
use crate::config::{current_unix_ms, resolve_config_path, CitizenLinkSyncConfig, Config};
use crate::ipc;
use crate::lookup::{self, KosWatchlistCache, LookupTrigger, OverlayKosAlert};
use crate::overlay_win32;
use crate::secret_store;
use crate::state::PresenceState;
use crate::sync_protocol::{
    build_telemetry_payload, EffectiveStatus, FriendSummary, GroupBoardState, GroupOption,
    IpcCommand, PendingInboxItem, QuickPingItem, ReadyCheckState, ShardConsensus, SosAlertItem,
    SyncUiState, TelemetryPayload,
};
use crate::telemetry::TelemetrySnapshot;
use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};
use tokio::sync::{mpsc, watch};
use tokio_tungstenite::{connect_async, tungstenite::Message};

#[derive(Clone)]
pub enum SyncFeedEvent {
    Telemetry {
        state: PresenceState,
        snap: Box<Option<TelemetrySnapshot>>,
        game_running: bool,
    },
    Downed(DownedTriggerEvent),
    PassiveHandle {
        handle: String,
        trigger: LookupTrigger,
    },
    ConfigReloaded,
}

#[derive(Clone)]
pub struct SyncHandle {
    feed_tx: mpsc::UnboundedSender<SyncFeedEvent>,
    overlay_toggle_flag: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
}

impl SyncHandle {
    pub fn push_telemetry(
        &self,
        state: &PresenceState,
        snap: Option<&TelemetrySnapshot>,
        game_running: bool,
    ) {
        let _ = self.feed_tx.send(SyncFeedEvent::Telemetry {
            state: state.clone(),
            snap: Box::new(snap.cloned()),
            game_running,
        });
    }

    pub fn push_downed(&self, event: DownedTriggerEvent) {
        let _ = self.feed_tx.send(SyncFeedEvent::Downed(event));
    }

    pub fn check_passive_handle(&self, handle: String, trigger: LookupTrigger) {
        let _ = self
            .feed_tx
            .send(SyncFeedEvent::PassiveHandle { handle, trigger });
    }

    pub fn notify_config_reloaded(&self) {
        let _ = self.feed_tx.send(SyncFeedEvent::ConfigReloaded);
    }

    pub fn take_overlay_toggle_request(&self) -> bool {
        self.overlay_toggle_flag.swap(false, Ordering::SeqCst)
    }

    pub fn shutdown(&self) {
        self.shutdown.store(true, Ordering::SeqCst);
        ipc::clear_endpoint_info();
    }
}

pub fn start_sync_service() -> SyncHandle {
    let (feed_tx, feed_rx) = mpsc::unbounded_channel::<SyncFeedEvent>();
    let overlay_toggle_flag = Arc::new(AtomicBool::new(false));
    let shutdown = Arc::new(AtomicBool::new(false));

    let ui_state = SyncUiState::default();
    let (state_tx, state_rx) = watch::channel(ui_state);
    let (cmd_tx, cmd_rx) = mpsc::unbounded_channel::<IpcCommand>();

    let _ = ipc::spawn_ipc_hub(state_rx, cmd_tx.clone());

    let bg_toggle = Arc::clone(&overlay_toggle_flag);
    let bg_shutdown = Arc::clone(&shutdown);
    thread::spawn(move || {
        let Ok(rt) = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
        else {
            return;
        };

        rt.block_on(run_sync_loop(
            state_tx,
            feed_rx,
            cmd_rx,
            cmd_tx,
            bg_toggle,
            bg_shutdown,
        ));
    });

    SyncHandle {
        feed_tx,
        overlay_toggle_flag,
        shutdown,
    }
}

struct SessionCredentials {
    jwt: String,
    ws_url: String,
    ttl_seconds: u64,
    user_ulid: String,
    user_name: String,
    rsi_handle: Option<String>,
}

pub fn normalize_ws_url(raw: &str) -> String {
    let trimmed = raw.trim().trim_end_matches('/');
    if trimmed.is_empty() {
        return String::new();
    }
    if trimmed.ends_with("/ws/v1") {
        return trimmed.to_string();
    }
    if let Some(after_scheme) = trimmed
        .strip_prefix("wss://")
        .or_else(|| trimmed.strip_prefix("ws://"))
    {
        if !after_scheme.contains('/') {
            return format!("{trimmed}/ws/v1");
        }
    }
    trimmed.to_string()
}

fn parse_friends_json(val: &Value) -> Vec<FriendSummary> {
    val.get("friends")
        .and_then(|v| v.as_array())
        .map(|arr| {
            arr.iter()
                .filter_map(|item| {
                    Some(FriendSummary {
                        ulid: item.get("ulid")?.as_str()?.to_string(),
                        name: item.get("name")?.as_str()?.to_string(),
                        rsi_handle: item
                            .get("rsi_handle")
                            .and_then(|v| v.as_str())
                            .map(ToString::to_string),
                        status: EffectiveStatus::Offline,
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

fn parse_groups_json(val: &Value) -> Vec<GroupOption> {
    let mut groups = Vec::new();
    if let Some(arr) = val.get("groups").and_then(|v| v.as_array()) {
        for g in arr {
            if let (Some(ulid), Some(name)) = (
                g.get("ulid").and_then(|v| v.as_str()),
                g.get("name").and_then(|v| v.as_str()),
            ) {
                groups.push(GroupOption {
                    ulid: ulid.to_string(),
                    name: name.to_string(),
                    r#type: g
                        .get("type")
                        .and_then(|v| v.as_str())
                        .unwrap_or("friends")
                        .to_string(),
                    organization_tag: g
                        .pointer("/organization/tag")
                        .and_then(|v| v.as_str())
                        .map(ToString::to_string),
                    joinable: false,
                    members_count: g
                        .get("members")
                        .and_then(|v| v.as_array())
                        .map(|a| a.len() as u32)
                        .unwrap_or(0),
                });
            }
        }
    }
    if let Some(arr) = val.get("joinable_org_groups").and_then(|v| v.as_array()) {
        for g in arr {
            if let (Some(ulid), Some(name)) = (
                g.get("ulid").and_then(|v| v.as_str()),
                g.get("name").and_then(|v| v.as_str()),
            ) {
                groups.push(GroupOption {
                    ulid: ulid.to_string(),
                    name: name.to_string(),
                    r#type: "organization".to_string(),
                    organization_tag: g
                        .get("organization_tag")
                        .and_then(|v| v.as_str())
                        .map(ToString::to_string),
                    joinable: true,
                    members_count: g
                        .get("members_count")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0) as u32,
                });
            }
        }
    }
    groups
}

fn parse_inbox_json(val: &Value) -> Vec<PendingInboxItem> {
    let mut items = Vec::new();
    if let Some(arr) = val.get("friend_requests").and_then(|v| v.as_array()) {
        for req in arr {
            let id = req
                .get("id")
                .and_then(|v| {
                    v.as_i64()
                        .map(|n| n.to_string())
                        .or_else(|| v.as_str().map(ToString::to_string))
                })
                .unwrap_or_default();
            let name = req.get("name").and_then(|v| v.as_str()).unwrap_or("");
            if !id.is_empty() && !name.is_empty() {
                let subtitle = req
                    .get("rsi_handle")
                    .and_then(|v| v.as_str())
                    .filter(|h| !h.is_empty())
                    .map(|h| format!("Freundesanfrage · RSI: {h}"))
                    .unwrap_or_else(|| "Freundesanfrage".to_string());
                items.push(PendingInboxItem {
                    kind: "friend_request".to_string(),
                    id,
                    title: name.to_string(),
                    subtitle,
                });
            }
        }
    }
    if let Some(arr) = val.get("group_invitations").and_then(|v| v.as_array()) {
        for inv in arr {
            if let (Some(id), Some(name)) = (
                inv.get("ulid").and_then(|v| v.as_str()),
                inv.get("group_name").and_then(|v| v.as_str()),
            ) {
                let inviter = inv
                    .get("inviter_name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Unbekannt");
                items.push(PendingInboxItem {
                    kind: "group_invitation".to_string(),
                    id: id.to_string(),
                    title: name.to_string(),
                    subtitle: format!("Eingeladen von {inviter}"),
                });
            }
        }
    }
    if let Some(arr) = val
        .get("organization_invitations")
        .and_then(|v| v.as_array())
    {
        for inv in arr {
            if let (Some(id), Some(name)) = (
                inv.get("ulid").and_then(|v| v.as_str()),
                inv.get("organization_name").and_then(|v| v.as_str()),
            ) {
                let tag = inv
                    .get("organization_tag")
                    .and_then(|v| v.as_str())
                    .unwrap_or("");
                let inviter = inv
                    .get("inviter_name")
                    .and_then(|v| v.as_str())
                    .unwrap_or("Unbekannt");
                let title = if tag.is_empty() {
                    name.to_string()
                } else {
                    format!("[{tag}] {name}")
                };
                items.push(PendingInboxItem {
                    kind: "organization_invitation".to_string(),
                    id: id.to_string(),
                    title,
                    subtitle: format!("Eingeladen von {inviter}"),
                });
            }
        }
    }
    items
}

type MetadataRefreshResult = (
    Result<Vec<FriendSummary>, String>,
    Result<Vec<GroupOption>, String>,
    Result<Vec<PendingInboxItem>, String>,
);

fn fetch_friends_groups_and_inbox(base: &str, token: &str) -> MetadataRefreshResult {
    let auth = format!("Bearer {}", token.trim());

    let friends = ureq::get(&format!("{base}/api/v1/client/friends"))
        .set("Authorization", &auth)
        .set("Accept", "application/json")
        .timeout(Duration::from_secs(10))
        .call()
        .map_err(|e| format!("Freunde: {e}"))
        .and_then(|r| {
            r.into_json::<Value>()
                .map_err(|e| format!("Freunde-JSON: {e}"))
        })
        .map(|v| parse_friends_json(&v));

    let groups = ureq::get(&format!("{base}/api/v1/client/groups"))
        .set("Authorization", &auth)
        .set("Accept", "application/json")
        .timeout(Duration::from_secs(10))
        .call()
        .map_err(|e| format!("Gruppen: {e}"))
        .and_then(|r| {
            r.into_json::<Value>()
                .map_err(|e| format!("Gruppen-JSON: {e}"))
        })
        .map(|v| parse_groups_json(&v));

    let inbox = ureq::get(&format!("{base}/api/v1/client/inbox"))
        .set("Authorization", &auth)
        .set("Accept", "application/json")
        .timeout(Duration::from_secs(10))
        .call()
        .map_err(|e| format!("Anfragen: {e}"))
        .and_then(|r| {
            r.into_json::<Value>()
                .map_err(|e| format!("Anfragen-JSON: {e}"))
        })
        .map(|v| parse_inbox_json(&v));

    (friends, groups, inbox)
}

fn spawn_metadata_refresh(
    base: String,
    token: String,
    meta_tx: mpsc::UnboundedSender<MetadataRefreshResult>,
) {
    tokio::task::spawn_blocking(move || {
        let res = fetch_friends_groups_and_inbox(&base, &token);
        let _ = meta_tx.send(res);
    });
}

fn apply_metadata_to_state(
    g: &mut SyncUiState,
    res: MetadataRefreshResult,
    presence_cache: &HashMap<String, EffectiveStatus>,
) -> Vec<String> {
    let mut errors = Vec::new();
    match res.0 {
        Ok(mut friends) => {
            for f in &mut friends {
                if let Some(s) = presence_cache.get(&f.ulid) {
                    f.status = *s;
                }
            }
            g.friends = friends;
        }
        Err(e) => errors.push(e),
    }
    match res.1 {
        Ok(groups) => {
            g.groups = groups;
            g.active_group_name = g.active_group_ulid.as_ref().and_then(|gid| {
                g.groups
                    .iter()
                    .find(|x| &x.ulid == gid)
                    .map(|x| x.name.clone())
            });
        }
        Err(e) => errors.push(e),
    }
    match res.2 {
        Ok(inbox) => {
            g.pending_inbox = inbox;
        }
        Err(e) => errors.push(e),
    }
    errors
}

/// Tests a CitizenLink client token against `/api/v1/client/me` (used by Settings UI).
pub fn test_client_connection(webapp_url: &str, token: &str) -> Result<String, String> {
    let base = webapp_url.trim().trim_end_matches('/');
    if base.is_empty() || token.trim().is_empty() {
        return Err("WebApp-URL und Client-Token werden benötigt.".to_string());
    }
    let url = format!("{base}/api/v1/client/me");
    let resp = ureq::get(&url)
        .set("Authorization", &format!("Bearer {}", token.trim()))
        .set("Accept", "application/json")
        .timeout(Duration::from_secs(8))
        .call()
        .map_err(|e| format!("Verbindung fehlgeschlagen: {e}"))?;
    let val: Value = resp
        .into_json()
        .map_err(|e| format!("Ungültige Antwort: {e}"))?;
    let name = val
        .pointer("/user/name")
        .and_then(|v| v.as_str())
        .unwrap_or("Unbekannt");
    let rsi = val
        .pointer("/user/rsi_handle")
        .and_then(|v| v.as_str())
        .map(|h| format!(" (RSI: {h})"))
        .unwrap_or_default();
    let friends_count = val
        .get("friend_ulids")
        .and_then(|v| v.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    let groups_count = val
        .get("groups")
        .and_then(|v| v.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    Ok(format!(
        "Verbunden als {name}{rsi} · {friends_count} Freund(e) · {groups_count} Gruppe(n)"
    ))
}

fn fetch_session_and_bootstrap(
    cfg: &CitizenLinkSyncConfig,
    token: &str,
) -> Result<(SessionCredentials, MetadataRefreshResult), String> {
    let base = cfg.webapp_url.trim().trim_end_matches('/');
    if base.is_empty() {
        return Err("Keine WebApp-URL konfiguriert".to_string());
    }

    let auth = format!("Bearer {}", token.trim());

    let jwt_resp: Value = ureq::post(&format!("{base}/api/v1/client/session-token"))
        .set("Authorization", &auth)
        .set("Accept", "application/json")
        .timeout(Duration::from_secs(10))
        .call()
        .map_err(|e| format!("JWT-Abruf fehlgeschlagen: {e}"))?
        .into_json()
        .map_err(|e| format!("JWT JSON ungültig: {e}"))?;

    let jwt = jwt_resp
        .get("token")
        .and_then(|v| v.as_str())
        .ok_or_else(|| "JWT fehlt in Antwort".to_string())?
        .to_string();
    let ttl_seconds = jwt_resp
        .get("ttl_seconds")
        .and_then(|v| v.as_u64())
        .unwrap_or(900);

    let ws_url = if !cfg.ws_url.trim().is_empty() {
        normalize_ws_url(&cfg.ws_url)
    } else if let Some(u) = jwt_resp
        .get("ws_url")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        normalize_ws_url(u)
    } else {
        "wss://srv.citizenlink.space/ws/v1".to_string()
    };

    let me_resp: Value = ureq::get(&format!("{base}/api/v1/client/me"))
        .set("Authorization", &auth)
        .set("Accept", "application/json")
        .timeout(Duration::from_secs(10))
        .call()
        .map_err(|e| format!("/me fehlgeschlagen: {e}"))?
        .into_json()
        .map_err(|e| format!("/me JSON ungültig: {e}"))?;

    let user_ulid = me_resp
        .pointer("/user/ulid")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let user_name = me_resp
        .pointer("/user/name")
        .and_then(|v| v.as_str())
        .unwrap_or_default()
        .to_string();
    let rsi_handle = me_resp
        .pointer("/user/rsi_handle")
        .and_then(|v| v.as_str())
        .map(ToString::to_string);

    let meta = fetch_friends_groups_and_inbox(base, token);

    Ok((
        SessionCredentials {
            jwt,
            ws_url,
            ttl_seconds,
            user_ulid,
            user_name,
            rsi_handle,
        },
        meta,
    ))
}

async fn run_sync_loop(
    state_tx: watch::Sender<SyncUiState>,
    mut feed_rx: mpsc::UnboundedReceiver<SyncFeedEvent>,
    mut cmd_rx: mpsc::UnboundedReceiver<IpcCommand>,
    _cmd_tx: mpsc::UnboundedSender<IpcCommand>,
    overlay_toggle_flag: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
) {
    let shared_state = Arc::new(Mutex::new(SyncUiState::default()));
    let watchlist_path = KosWatchlistCache::default_path();
    let watchlist_cache = Arc::new(Mutex::new(KosWatchlistCache::load(&watchlist_path)));
    let mut cfg = Config::load(&resolve_config_path()).sync;
    let session_ulid = ulid::Ulid::new().to_string();
    let mut last_game_running = false;
    let mut last_active_sos_id: Option<String> = None;
    let mut last_location_label: Option<String> = None;
    let mut last_shard_label: Option<String> = None;

    if let (Ok(wl), Ok(mut g)) = (watchlist_cache.lock(), shared_state.lock()) {
        g.kos_watchlist_count = wl.entries.len() as u32;
        g.kos_watchlist = wl.entries.clone();
    }

    let publish = |st: &Arc<Mutex<SyncUiState>>, tx: &watch::Sender<SyncUiState>| {
        if let Ok(mut g) = st.lock() {
            g.revision += 1;
            let _ = tx.send(g.clone());
        }
    };

    let handle_passive = |handle: &str,
                          trigger: LookupTrigger,
                          wl_arc: &Arc<Mutex<KosWatchlistCache>>,
                          st_arc: &Arc<Mutex<SyncUiState>>,
                          tx: &watch::Sender<SyncUiState>| {
        let hit_opt = wl_arc.lock().ok().and_then(|wl| {
            wl.match_handle(handle).into_iter().next().cloned()
        });
        if let Some(hit) = hit_opt {
            let full_cfg = Config::load(&resolve_config_path());
            let source_label = match trigger {
                LookupTrigger::Clipboard => "Clipboard",
                LookupTrigger::GameLogShipOwner => "Game.log",
                LookupTrigger::OverlayQuick => "Overlay",
                LookupTrigger::Manual => "Lookup",
                LookupTrigger::FutureTelemetryTarget => "Telemetrie",
            };
            let manual_status = if let Ok(mut g) = st_arc.lock() {
                g.overlay_kos_alert = Some(OverlayKosAlert {
                    handle: handle.to_string(),
                    uee_record_id: hit.uee_record_id,
                    org_tag: hit.organization_tag,
                    severity: hit.severity,
                    reason: hit.reason,
                    source_label: source_label.to_string(),
                    triggered_at_ms: current_unix_ms() as i64,
                });
                g.manual_status.clone()
            } else {
                "auto".to_string()
            };
            publish(st_arc, tx);
            overlay_win32::play_alert_cue(full_cfg.lookup.kos_sound_alert, &manual_status);
        }
    };

    let mut backoff_secs = 2u64;

    while !shutdown.load(Ordering::SeqCst) {
        let token = secret_store::load_client_token();
        if !cfg.enabled || token.is_none() {
            if let Ok(mut g) = shared_state.lock() {
                g.configured = token.is_some();
                g.connected = false;
                g.manual_status = cfg.manual_status.clone();
                g.active_group_ulid = cfg.active_group_ulid.clone();
                g.status_message = if !cfg.enabled {
                    "Sync deaktiviert".to_string()
                } else {
                    "Kein Client-Token hinterlegt".to_string()
                };
            }
            publish(&shared_state, &state_tx);

            tokio::select! {
                ev = feed_rx.recv() => {
                    if let Some(SyncFeedEvent::ConfigReloaded) = ev {
                        cfg = Config::load(&resolve_config_path()).sync;
                    }
                }
                cmd = cmd_rx.recv() => {
                    if let Some(IpcCommand::ToggleOverlay) = cmd {
                        overlay_toggle_flag.store(true, Ordering::SeqCst);
                    }
                }
                _ = tokio::time::sleep(Duration::from_secs(2)) => {}
            }
            continue;
        }

        let token_str = token.unwrap();
        let cfg_clone = cfg.clone();
        let tok_clone = token_str.clone();
        let boot = tokio::task::spawn_blocking(move || {
            fetch_session_and_bootstrap(&cfg_clone, &tok_clone)
        })
        .await;

        let (creds, meta) = match boot {
            Ok(Ok(res)) => {
                backoff_secs = 2;
                res
            }
            Ok(Err(err)) => {
                if let Ok(mut g) = shared_state.lock() {
                    g.configured = true;
                    g.connected = false;
                    g.status_message = err;
                }
                publish(&shared_state, &state_tx);
                tokio::select! {
                    ev = feed_rx.recv() => {
                        if let Some(SyncFeedEvent::ConfigReloaded) = ev {
                            cfg = Config::load(&resolve_config_path()).sync;
                            backoff_secs = 2;
                        }
                    }
                    cmd = cmd_rx.recv() => {
                        match cmd {
                            Some(IpcCommand::ToggleOverlay) => {
                                overlay_toggle_flag.store(true, Ordering::SeqCst);
                            }
                            Some(IpcCommand::RefreshAll) => {
                                cfg = Config::load(&resolve_config_path()).sync;
                                backoff_secs = 2;
                            }
                            _ => {}
                        }
                    }
                    _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {
                        backoff_secs = (backoff_secs * 2).min(30);
                        cfg = Config::load(&resolve_config_path()).sync;
                    }
                }
                continue;
            }
            Err(_) => {
                tokio::time::sleep(Duration::from_secs(3)).await;
                continue;
            }
        };

        let mut presence_cache: HashMap<String, EffectiveStatus> = HashMap::new();
        let meta_errors = if let Ok(mut g) = shared_state.lock() {
            g.configured = true;
            g.user_ulid = Some(creds.user_ulid.clone());
            g.user_name = Some(creds.user_name.clone());
            g.rsi_handle = creds.rsi_handle.clone();
            g.manual_status = cfg.manual_status.clone();
            g.active_group_ulid = cfg.active_group_ulid.clone();
            let errs = apply_metadata_to_state(&mut g, meta, &presence_cache);
            g.status_message = if errs.is_empty() {
                "Verbinde mit Echtzeit-Server...".to_string()
            } else {
                format!("Verbinde... (Abruf-Warnung: {})", errs.join(" · "))
            };
            errs
        } else {
            Vec::new()
        };
        publish(&shared_state, &state_tx);

        let ws_stream = match connect_async(&creds.ws_url).await {
            Ok((stream, _)) => stream,
            Err(err) => {
                if let Ok(mut g) = shared_state.lock() {
                    g.connected = false;
                    g.status_message = format!("WebSocket-Fehler ({}): {err}", creds.ws_url);
                }
                publish(&shared_state, &state_tx);
                tokio::select! {
                    ev = feed_rx.recv() => {
                        if let Some(SyncFeedEvent::ConfigReloaded) = ev {
                            cfg = Config::load(&resolve_config_path()).sync;
                            backoff_secs = 2;
                        }
                    }
                    cmd = cmd_rx.recv() => {
                        match cmd {
                            Some(IpcCommand::ToggleOverlay) => {
                                overlay_toggle_flag.store(true, Ordering::SeqCst);
                            }
                            Some(IpcCommand::RefreshAll) => {
                                cfg = Config::load(&resolve_config_path()).sync;
                                backoff_secs = 2;
                            }
                            _ => {}
                        }
                    }
                    _ = tokio::time::sleep(Duration::from_secs(backoff_secs)) => {
                        backoff_secs = (backoff_secs * 2).min(30);
                        cfg = Config::load(&resolve_config_path()).sync;
                    }
                }
                continue;
            }
        };

        let (mut ws_tx, mut ws_rx) = ws_stream.split();
        let auth_frame = json!({
            "type": "auth",
            "token": creds.jwt,
            "client_kind": "desktop",
            "client_version": env!("EFFECTIVE_APP_VERSION"),
        });
        if ws_tx
            .send(Message::Text(auth_frame.to_string().into()))
            .await
            .is_err()
        {
            tokio::time::sleep(Duration::from_secs(2)).await;
            continue;
        }

        let (meta_tx, mut meta_rx) = mpsc::unbounded_channel::<MetadataRefreshResult>();
        let (lookup_tx, mut lookup_rx) = mpsc::unbounded_channel::<LookupTaskEvent>();
        let mut suggest_request_id: u64 = 0;
        let mut last_tel_sent = Instant::now() - Duration::from_secs(5);
        let mut last_tel_sig = String::new();
        let mut ping_interval = tokio::time::interval(Duration::from_secs(20));
        let mut status_interval = tokio::time::interval(Duration::from_secs(10));
        let mut meta_interval = tokio::time::interval(Duration::from_secs(60));
        meta_interval.tick().await;
        let refresh_at =
            Instant::now() + Duration::from_secs(creds.ttl_seconds.saturating_sub(60).max(60));
        let mut should_reconnect = false;
        let webapp_base = cfg.webapp_url.trim().trim_end_matches('/').to_string();

        // Initial watchlist & lookup history sync on connect
        spawn_watchlist_refresh(webapp_base.clone(), token_str.clone(), lookup_tx.clone());
        spawn_history_refresh(webapp_base.clone(), token_str.clone(), lookup_tx.clone());

        while !shutdown.load(Ordering::SeqCst) && !should_reconnect {
            if Instant::now() >= refresh_at {
                break;
            }

            tokio::select! {
                incoming = ws_rx.next() => {
                    match incoming {
                        Some(Ok(Message::Text(text))) => {
                            if let Ok(msg) = serde_json::from_str::<Value>(&text) {
                                let t = msg.get("type").and_then(|v| v.as_str()).unwrap_or("");
                                match t {
                                    "auth.ok" => {
                                        if let Some(items) = msg.get("presence").and_then(|v| v.as_array()) {
                                            for item in items {
                                                if let (Some(u), Some(s)) = (
                                                    item.get("user_ulid").and_then(|v| v.as_str()),
                                                    item.get("status").and_then(|v| serde_json::from_value::<EffectiveStatus>(v.clone()).ok()),
                                                ) {
                                                    presence_cache.insert(u.to_string(), s);
                                                }
                                            }
                                        }
                                        if let Ok(mut g) = shared_state.lock() {
                                            g.connected = true;
                                            g.status_message = if meta_errors.is_empty() {
                                                "Verbunden".to_string()
                                            } else {
                                                format!("Verbunden (Warnung: {})", meta_errors.join(" · "))
                                            };
                                            for f in &mut g.friends {
                                                if let Some(s) = presence_cache.get(&f.ulid) {
                                                    f.status = *s;
                                                }
                                            }
                                        }
                                        publish(&shared_state, &state_tx);

                                        let status_frame = json!({
                                            "type": "presence.set_status",
                                            "manual_status": cfg.manual_status,
                                            "game_running": last_game_running,
                                            "is_idle": is_windows_idle(cfg.auto_away_minutes),
                                        });
                                        let _ = ws_tx.send(Message::Text(status_frame.to_string().into())).await;

                                        if let Some(ref gid) = cfg.active_group_ulid {
                                            let frame = json!({
                                                "type": "group.set_active",
                                                "group_ulid": gid,
                                            });
                                            let _ = ws_tx.send(Message::Text(frame.to_string().into())).await;
                                        }
                                    }
                                    "presence.batch" => {
                                        if let Some(items) = msg.get("items").and_then(|v| v.as_array()) {
                                            for item in items {
                                                if let (Some(u), Some(s)) = (
                                                    item.get("user_ulid").and_then(|v| v.as_str()),
                                                    item.get("status").and_then(|v| serde_json::from_value::<EffectiveStatus>(v.clone()).ok()),
                                                ) {
                                                    presence_cache.insert(u.to_string(), s);
                                                }
                                            }
                                            if let Ok(mut g) = shared_state.lock() {
                                                for f in &mut g.friends {
                                                    if let Some(s) = presence_cache.get(&f.ulid) {
                                                        f.status = *s;
                                                    }
                                                }
                                                for m in &mut g.live_members {
                                                    if let Some(s) = presence_cache.get(&m.user_ulid) {
                                                        m.status = *s;
                                                    }
                                                }
                                            }
                                            publish(&shared_state, &state_tx);
                                        }
                                    }
                                    "friendships.changed" | "group.membership_changed" | "inbox.updated" => {
                                        spawn_metadata_refresh(
                                            webapp_base.clone(),
                                            token_str.clone(),
                                            meta_tx.clone(),
                                        );
                                    }
                                    "org.kos_updated" => {
                                        spawn_watchlist_refresh(
                                            webapp_base.clone(),
                                            token_str.clone(),
                                            lookup_tx.clone(),
                                        );
                                    }
                                    "presence.updated" => {
                                        if let (Some(u), Some(s)) = (
                                            msg.get("user_ulid").and_then(|v| v.as_str()),
                                            msg.get("status").and_then(|v| serde_json::from_value::<EffectiveStatus>(v.clone()).ok()),
                                        ) {
                                            presence_cache.insert(u.to_string(), s);
                                            if let Ok(mut g) = shared_state.lock() {
                                                for f in &mut g.friends {
                                                    if f.ulid == u {
                                                        f.status = s;
                                                    }
                                                }
                                                for m in &mut g.live_members {
                                                    if m.user_ulid == u {
                                                        m.status = s;
                                                    }
                                                }
                                            }
                                            publish(&shared_state, &state_tx);
                                        }
                                    }
                                    "group.snapshot" => {
                                        if let Ok(mut g) = shared_state.lock() {
                                            if let Some(v) = msg.get("members") {
                                                g.live_members = serde_json::from_value(v.clone()).unwrap_or_default();
                                            }
                                            if let Some(v) = msg.get("board") {
                                                g.board = serde_json::from_value(v.clone()).unwrap_or_default();
                                            }
                                            if let Some(v) = msg.get("shard_consensus") {
                                                g.shard_consensus = serde_json::from_value(v.clone()).unwrap_or_default();
                                            }
                                            if let Some(v) = msg.get("active_sos") {
                                                g.active_sos = serde_json::from_value(v.clone()).unwrap_or_default();
                                            }
                                            if let Some(v) = msg.get("ready_check") {
                                                g.ready_check = serde_json::from_value::<Option<ReadyCheckState>>(v.clone()).unwrap_or(None);
                                            }
                                            if let Some(v) = msg.get("recent_pings") {
                                                g.recent_pings = serde_json::from_value(v.clone()).unwrap_or_default();
                                            }
                                        }
                                        publish(&shared_state, &state_tx);
                                    }
                                    "group.member_telemetry" => {
                                        if let (Some(u), Some(tel)) = (
                                            msg.get("user_ulid").and_then(|v| v.as_str()),
                                            msg.get("telemetry").and_then(|v| serde_json::from_value::<TelemetryPayload>(v.clone()).ok()),
                                        ) {
                                            if let Ok(mut g) = shared_state.lock() {
                                                if let Some(m) = g.live_members.iter_mut().find(|m| m.user_ulid == u) {
                                                    m.syncing = true;
                                                    m.telemetry = Some(tel);
                                                }
                                            }
                                            publish(&shared_state, &state_tx);
                                        }
                                    }
                                    "group.member_telemetry_cleared" => {
                                        if let Some(u) = msg.get("user_ulid").and_then(|v| v.as_str()) {
                                            if let Ok(mut g) = shared_state.lock() {
                                                if let Some(m) = g.live_members.iter_mut().find(|m| m.user_ulid == u) {
                                                    m.syncing = false;
                                                    m.telemetry = None;
                                                }
                                            }
                                            publish(&shared_state, &state_tx);
                                        }
                                    }
                                    "group.board_updated" => {
                                        if let Some(v) = msg.get("board") {
                                            if let Ok(board) = serde_json::from_value::<GroupBoardState>(v.clone()) {
                                                if let Ok(mut g) = shared_state.lock() {
                                                    g.board = board;
                                                }
                                                publish(&shared_state, &state_tx);
                                            }
                                        }
                                    }
                                    "group.shard_alert" => {
                                        if let Ok(mut g) = shared_state.lock() {
                                            g.shard_consensus = ShardConsensus {
                                                majority_shard: msg.get("majority_shard").and_then(|v| v.as_str()).map(ToString::to_string),
                                                mismatched_user_ulids: msg
                                                    .get("mismatched_user_ulids")
                                                    .and_then(|v| serde_json::from_value(v.clone()).ok())
                                                    .unwrap_or_default(),
                                            };
                                        }
                                        publish(&shared_state, &state_tx);
                                    }
                                    "group.sos.updated" => {
                                        if let Some(v) = msg.get("active_sos") {
                                            if let Ok(list) = serde_json::from_value::<Vec<SosAlertItem>>(v.clone()) {
                                                if let Ok(mut g) = shared_state.lock() {
                                                    g.active_sos = list;
                                                }
                                                publish(&shared_state, &state_tx);
                                            }
                                        }
                                    }
                                    "group.ready_check.updated" => {
                                        let rc = msg
                                            .get("ready_check")
                                            .and_then(|v| serde_json::from_value::<Option<ReadyCheckState>>(v.clone()).ok())
                                            .flatten();
                                        if let Ok(mut g) = shared_state.lock() {
                                            g.ready_check = rc;
                                        }
                                        publish(&shared_state, &state_tx);
                                    }
                                    "group.ping.received" => {
                                        if let Some(v) = msg.get("ping") {
                                            if let Ok(ping) = serde_json::from_value::<QuickPingItem>(v.clone()) {
                                                let is_kos = ping.kind.eq_ignore_ascii_case("kos_spotted");
                                                let manual_status = if let Ok(mut g) = shared_state.lock() {
                                                    g.recent_pings.insert(0, ping);
                                                    g.recent_pings.truncate(12);
                                                    g.manual_status.clone()
                                                } else {
                                                    "auto".to_string()
                                                };
                                                publish(&shared_state, &state_tx);
                                                if is_kos {
                                                    let full_cfg = Config::load(&resolve_config_path());
                                                    overlay_win32::play_alert_cue(full_cfg.lookup.kos_sound_alert, &manual_status);
                                                }
                                            }
                                        }
                                    }
                                    "token.revoked" => {
                                        should_reconnect = true;
                                    }
                                    "auth.error" => {
                                        let err = msg.get("message").and_then(|v| v.as_str()).unwrap_or("Auth failed");
                                        if let Ok(mut g) = shared_state.lock() {
                                            g.status_message = err.to_string();
                                        }
                                        should_reconnect = true;
                                    }
                                    _ => {}
                                }
                            }
                        }
                        Some(Ok(Message::Close(_))) | Some(Err(_)) | None => {
                            should_reconnect = true;
                        }
                        _ => {}
                    }
                }
                ev = feed_rx.recv() => {
                    match ev {
                        Some(SyncFeedEvent::ConfigReloaded) => {
                            cfg = Config::load(&resolve_config_path()).sync;
                            should_reconnect = true;
                        }
                        Some(SyncFeedEvent::Telemetry { state, snap, game_running }) => {
                            let tel_payload = build_telemetry_payload(&state, snap.as_ref().as_ref(), &cfg, &session_ulid);
                            if tel_payload.location_leaf.is_some() {
                                last_location_label = tel_payload.location_leaf.clone();
                            }
                            if tel_payload.shard_name.is_some() {
                                last_shard_label = tel_payload.shard_name.clone();
                            }
                            if game_running != last_game_running {
                                last_game_running = game_running;
                                let status_frame = json!({
                                    "type": "presence.set_status",
                                    "manual_status": cfg.manual_status,
                                    "game_running": last_game_running,
                                    "is_idle": is_windows_idle(cfg.auto_away_minutes),
                                });
                                let _ = ws_tx.send(Message::Text(status_frame.to_string().into())).await;
                            }
                            if cfg.active_group_ulid.is_some() {
                                let payload = tel_payload;
                                let critical_sig = format!(
                                    "{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}|{:?}",
                                    payload.shard_name,
                                    payload.location_leaf,
                                    payload.locomotion.as_deref(),
                                    payload.ship.as_ref().and_then(|s| s.name.as_deref()),
                                    payload.ship.as_ref().and_then(|s| s.master_mode.as_deref()),
                                    payload.ship.as_ref().map(|s| (s.under_fire, s.missile_warning, s.qt_state.as_deref())),
                                    payload.contract.as_ref().map(|c| (c.title.as_str(), c.completed)),
                                    payload.vitals.as_ref().map(|v| v.state.as_str())
                                );
                                let changed = critical_sig != last_tel_sig;
                                if changed || last_tel_sent.elapsed() >= Duration::from_secs(1) {
                                    last_tel_sig = critical_sig;
                                    last_tel_sent = Instant::now();
                                    let frame = json!({
                                        "type": "telemetry.update",
                                        "payload": payload,
                                    });
                                    let _ = ws_tx.send(Message::Text(frame.to_string().into())).await;
                                }
                            }
                        }
                        Some(SyncFeedEvent::Downed(downed_ev)) => {
                            if cfg.share_downed_sos {
                                if let Some(ref gid) = cfg.active_group_ulid {
                                    match downed_ev {
                                        DownedTriggerEvent::BecameIncapacitated(ctx) => {
                                            last_active_sos_id = Some(ctx.alert_id.clone());
                                            send_group_sos_frame(&mut ws_tx, gid, &ctx).await;
                                        }
                                        DownedTriggerEvent::Resolved(_) => {
                                            if let Some(alert_id) = last_active_sos_id.take() {
                                                let frame = json!({
                                                    "type": "group.sos.resolve",
                                                    "group_ulid": gid,
                                                    "alert_id": alert_id,
                                                    "reason": "revived",
                                                });
                                                let _ = ws_tx.send(Message::Text(frame.to_string().into())).await;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        Some(SyncFeedEvent::PassiveHandle { handle, trigger }) => {
                            handle_passive(&handle, trigger, &watchlist_cache, &shared_state, &state_tx);
                        }
                        None => break,
                    }
                }
                cmd = cmd_rx.recv() => {
                    if let Some(cmd) = cmd {
                        match cmd {
                            IpcCommand::ToggleOverlay => {
                                overlay_toggle_flag.store(true, Ordering::SeqCst);
                            }
                            IpcCommand::RefreshAll => {
                                should_reconnect = true;
                            }
                            IpcCommand::SetStatus { manual_status } => {
                                cfg.manual_status = manual_status.clone();
                                persist_sync_config(&cfg);
                                if let Ok(mut g) = shared_state.lock() {
                                    g.manual_status = manual_status.clone();
                                }
                                publish(&shared_state, &state_tx);
                                let frame = json!({
                                    "type": "presence.set_status",
                                    "manual_status": manual_status,
                                    "game_running": last_game_running,
                                    "is_idle": is_windows_idle(cfg.auto_away_minutes),
                                });
                                let _ = ws_tx.send(Message::Text(frame.to_string().into())).await;
                            }
                            IpcCommand::SetActiveGroup { group_ulid } => {
                                cfg.active_group_ulid = group_ulid.clone();
                                persist_sync_config(&cfg);
                                if let Ok(mut g) = shared_state.lock() {
                                    g.active_group_ulid = group_ulid.clone();
                                    g.active_group_name = group_ulid.as_ref().and_then(|gid| {
                                        g.groups.iter().find(|x| &x.ulid == gid).map(|x| x.name.clone())
                                    });
                                    if group_ulid.is_none() {
                                        g.live_members.clear();
                                        g.board = GroupBoardState::default();
                                        g.active_sos.clear();
                                        g.ready_check = None;
                                        g.recent_pings.clear();
                                    }
                                }
                                publish(&shared_state, &state_tx);
                                let frame = json!({
                                    "type": "group.set_active",
                                    "group_ulid": group_ulid,
                                });
                                let _ = ws_tx.send(Message::Text(frame.to_string().into())).await;
                            }
                            IpcCommand::StartReadyCheck { label } => {
                                if let Some(ref gid) = cfg.active_group_ulid {
                                    let frame = json!({
                                        "type": "group.ready_check.start",
                                        "group_ulid": gid,
                                        "label": label,
                                        "timeout_secs": 60,
                                    });
                                    let _ = ws_tx.send(Message::Text(frame.to_string().into())).await;
                                }
                            }
                            IpcCommand::RespondReadyCheck { check_id, ready } => {
                                if let Some(ref gid) = cfg.active_group_ulid {
                                    let frame = json!({
                                        "type": "group.ready_check.respond",
                                        "group_ulid": gid,
                                        "check_id": check_id,
                                        "response": if ready { "ready" } else { "not_ready" },
                                    });
                                    let _ = ws_tx.send(Message::Text(frame.to_string().into())).await;
                                }
                            }
                            IpcCommand::SendQuickPing { kind, message } => {
                                if let Some(ref gid) = cfg.active_group_ulid {
                                    let frame = json!({
                                        "type": "group.ping.send",
                                        "group_ulid": gid,
                                        "kind": kind,
                                        "message": message,
                                    });
                                    let _ = ws_tx.send(Message::Text(frame.to_string().into())).await;
                                }
                            }
                            IpcCommand::ClaimSos { alert_id, claiming } => {
                                if let Some(ref gid) = cfg.active_group_ulid {
                                    let frame = json!({
                                        "type": "group.sos.claim",
                                        "group_ulid": gid,
                                        "alert_id": alert_id,
                                        "claiming": claiming,
                                    });
                                    let _ = ws_tx.send(Message::Text(frame.to_string().into())).await;
                                }
                            }
                            IpcCommand::JoinOrgGroup { group_ulid } => {
                                let base = cfg.webapp_url.trim().trim_end_matches('/').to_string();
                                let tok = token_str.clone();
                                let tx_refresh = meta_tx.clone();
                                tokio::task::spawn_blocking(move || {
                                    let auth = format!("Bearer {}", tok.trim());
                                    let res = ureq::post(&format!(
                                        "{base}/api/v1/client/groups/{group_ulid}/join-org"
                                    ))
                                    .set("Authorization", &auth)
                                    .set("Accept", "application/json")
                                    .timeout(Duration::from_secs(8))
                                    .call();
                                    if res.is_ok() {
                                        let _ = tx_refresh.send(fetch_friends_groups_and_inbox(&base, &tok));
                                    }
                                });
                            }
                            IpcCommand::RespondInboxItem { kind, id, accept } => {
                                let base = cfg.webapp_url.trim().trim_end_matches('/').to_string();
                                let tok = token_str.clone();
                                let tx_refresh = meta_tx.clone();
                                tokio::task::spawn_blocking(move || {
                                    let auth = format!("Bearer {}", tok.trim());
                                    let _ = match (kind.as_str(), accept) {
                                        ("friend_request", true) => ureq::post(&format!(
                                            "{base}/api/v1/client/friends/requests/{id}/accept"
                                        ))
                                        .set("Authorization", &auth)
                                        .set("Accept", "application/json")
                                        .timeout(Duration::from_secs(8))
                                        .call(),
                                        ("friend_request", false) => ureq::delete(&format!(
                                            "{base}/api/v1/client/friends/requests/{id}"
                                        ))
                                        .set("Authorization", &auth)
                                        .set("Accept", "application/json")
                                        .timeout(Duration::from_secs(8))
                                        .call(),
                                        ("group_invitation", true) => ureq::post(&format!(
                                            "{base}/api/v1/client/groups/invitations/{id}/accept"
                                        ))
                                        .set("Authorization", &auth)
                                        .set("Accept", "application/json")
                                        .timeout(Duration::from_secs(8))
                                        .call(),
                                        ("group_invitation", false) => ureq::post(&format!(
                                            "{base}/api/v1/client/groups/invitations/{id}/decline"
                                        ))
                                        .set("Authorization", &auth)
                                        .set("Accept", "application/json")
                                        .timeout(Duration::from_secs(8))
                                        .call(),
                                        ("organization_invitation", true) => ureq::post(&format!(
                                            "{base}/api/v1/client/organizations/invitations/{id}/accept"
                                        ))
                                        .set("Authorization", &auth)
                                        .set("Accept", "application/json")
                                        .timeout(Duration::from_secs(8))
                                        .call(),
                                        ("organization_invitation", false) => ureq::post(&format!(
                                            "{base}/api/v1/client/organizations/invitations/{id}/decline"
                                        ))
                                        .set("Authorization", &auth)
                                        .set("Accept", "application/json")
                                        .timeout(Duration::from_secs(8))
                                        .call(),
                                        _ => return,
                                    };
                                    let _ = tx_refresh.send(fetch_friends_groups_and_inbox(&base, &tok));
                                });
                            }
                            IpcCommand::DismissOverlayKosAlert => {
                                if let Ok(mut g) = shared_state.lock() {
                                    g.overlay_kos_alert = None;
                                }
                                publish(&shared_state, &state_tx);
                            }
                            IpcCommand::ReportKosToGroup {
                                handle,
                                reason,
                                org_tag,
                                severity,
                            } => {
                                if let Some(ref gid) = cfg.active_group_ulid {
                                    let loc = last_location_label.as_deref().unwrap_or("Unbekannt");
                                    let shard = last_shard_label.as_deref().unwrap_or("—");
                                    let msg = if org_tag.trim().is_empty() {
                                        format!("{handle} ({severity}) · {reason} @ {loc} ({shard})")
                                    } else {
                                        format!("{handle} [{org_tag}] ({severity}) · {reason} @ {loc} ({shard})")
                                    };
                                    let frame = json!({
                                        "type": "group.ping.send",
                                        "group_ulid": gid,
                                        "kind": "kos_spotted",
                                        "message": msg,
                                    });
                                    let _ = ws_tx.send(Message::Text(frame.to_string().into())).await;
                                }
                            }
                            IpcCommand::RefreshKosWatchlist => {
                                spawn_watchlist_refresh(webapp_base.clone(), token_str.clone(), lookup_tx.clone());
                            }
                            IpcCommand::RefreshLookupHistory => {
                                spawn_history_refresh(webapp_base.clone(), token_str.clone(), lookup_tx.clone());
                            }
                            IpcCommand::LookupCitizen {
                                query,
                                force_refresh,
                                source,
                            } => {
                                suggest_request_id = suggest_request_id.wrapping_add(1);
                                if let Ok(mut g) = shared_state.lock() {
                                    g.lookup_loading = true;
                                    g.lookup_error = None;
                                    g.lookup_suggest_loading = false;
                                    g.lookup_suggest_degraded = false;
                                    g.lookup_suggest_error = None;
                                    g.lookup_suggestions.clear();
                                }
                                publish(&shared_state, &state_tx);
                                let base = webapp_base.clone();
                                let tok = token_str.clone();
                                let tx = lookup_tx.clone();
                                let src = if source.trim().is_empty() {
                                    "desktop".to_string()
                                } else {
                                    source
                                };
                                tokio::task::spawn_blocking(move || {
                                    let res = lookup::fetch_lookup(&base, &tok, &query, force_refresh, &src);
                                    let _ = tx.send(LookupTaskEvent::Dossier {
                                        result: Box::new(res),
                                        source: src,
                                    });
                                });
                            }
                            IpcCommand::LookupOrganization { sid, force_refresh } => {
                                if let Ok(mut g) = shared_state.lock() {
                                    g.lookup_org_loading = true;
                                    g.lookup_org_error = None;
                                }
                                publish(&shared_state, &state_tx);
                                let base = webapp_base.clone();
                                let tok = token_str.clone();
                                let tx = lookup_tx.clone();
                                tokio::task::spawn_blocking(move || {
                                    let res = lookup::fetch_org_lookup(&base, &tok, &sid, force_refresh);
                                    let _ = tx.send(LookupTaskEvent::Organization(Box::new(res)));
                                });
                            }
                            IpcCommand::ClearOrganizationLookup => {
                                if let Ok(mut g) = shared_state.lock() {
                                    g.lookup_org_loading = false;
                                    g.lookup_org_error = None;
                                    g.lookup_org_dossier = None;
                                }
                                publish(&shared_state, &state_tx);
                            }
                            IpcCommand::SuggestCitizens { query } => {
                                let trimmed = query.trim().to_string();
                                suggest_request_id = suggest_request_id.wrapping_add(1);
                                if trimmed.chars().count() < 2 {
                                    if let Ok(mut g) = shared_state.lock() {
                                        g.lookup_suggest_query.clear();
                                        g.lookup_suggest_loading = false;
                                        g.lookup_suggest_degraded = false;
                                        g.lookup_suggest_error = None;
                                        g.lookup_suggestions.clear();
                                    }
                                    publish(&shared_state, &state_tx);
                                } else {
                                    let req_id = suggest_request_id;
                                    if let Ok(mut g) = shared_state.lock() {
                                        g.lookup_suggest_query = trimmed.clone();
                                        g.lookup_suggest_loading = true;
                                        g.lookup_suggest_error = None;
                                    }
                                    publish(&shared_state, &state_tx);
                                    let base = webapp_base.clone();
                                    let tok = token_str.clone();
                                    let tx = lookup_tx.clone();
                                    tokio::task::spawn_blocking(move || {
                                        let res = lookup::fetch_suggestions(&base, &tok, &trimmed);
                                        let _ = tx.send(LookupTaskEvent::Suggestions {
                                            request_id: req_id,
                                            query: trimmed,
                                            result: res,
                                        });
                                    });
                                }
                            }
                            IpcCommand::ClearCitizenSuggestions => {
                                suggest_request_id = suggest_request_id.wrapping_add(1);
                                if let Ok(mut g) = shared_state.lock() {
                                    g.lookup_suggest_query.clear();
                                    g.lookup_suggest_loading = false;
                                    g.lookup_suggest_degraded = false;
                                    g.lookup_suggest_error = None;
                                    g.lookup_suggestions.clear();
                                }
                                publish(&shared_state, &state_tx);
                            }
                            IpcCommand::SaveCitizenRating {
                                citizen_ulid,
                                score,
                                share_with_friends,
                                organization_ulids,
                            } => {
                                let base = webapp_base.clone();
                                let tok = token_str.clone();
                                let tx = lookup_tx.clone();
                                tokio::task::spawn_blocking(move || {
                                    let res = lookup::upsert_rating(
                                        &base,
                                        &tok,
                                        &citizen_ulid,
                                        score,
                                        share_with_friends,
                                        &organization_ulids,
                                    );
                                    let _ = tx.send(LookupTaskEvent::Dossier {
                                        result: Box::new(res),
                                        source: "desktop".to_string(),
                                    });
                                });
                            }
                            IpcCommand::DeleteCitizenRating { citizen_ulid } => {
                                let base = webapp_base.clone();
                                let tok = token_str.clone();
                                let tx = lookup_tx.clone();
                                tokio::task::spawn_blocking(move || {
                                    let res = lookup::delete_rating(&base, &tok, &citizen_ulid);
                                    let _ = tx.send(LookupTaskEvent::Dossier {
                                        result: Box::new(res),
                                        source: "desktop".to_string(),
                                    });
                                });
                            }
                            IpcCommand::AddCitizenNote {
                                citizen_ulid,
                                body,
                                tags,
                                share_with_friends,
                                organization_ulids,
                            } => {
                                let base = webapp_base.clone();
                                let tok = token_str.clone();
                                let tx = lookup_tx.clone();
                                tokio::task::spawn_blocking(move || {
                                    let res = lookup::add_note(
                                        &base,
                                        &tok,
                                        &citizen_ulid,
                                        &body,
                                        &tags,
                                        share_with_friends,
                                        &organization_ulids,
                                    );
                                    let _ = tx.send(LookupTaskEvent::Dossier {
                                        result: Box::new(res),
                                        source: "desktop".to_string(),
                                    });
                                });
                            }
                            IpcCommand::DeleteCitizenNote { note_ulid } => {
                                let base = webapp_base.clone();
                                let tok = token_str.clone();
                                let tx = lookup_tx.clone();
                                tokio::task::spawn_blocking(move || {
                                    let res = lookup::delete_note(&base, &tok, &note_ulid);
                                    let _ = tx.send(LookupTaskEvent::Dossier {
                                        result: Box::new(res),
                                        source: "desktop".to_string(),
                                    });
                                });
                            }
                            rest_cmd => {
                                let base = cfg.webapp_url.trim().trim_end_matches('/').to_string();
                                let tok = token_str.clone();
                                let active_gid = cfg.active_group_ulid.clone();
                                tokio::task::spawn_blocking(move || {
                                    dispatch_rest_command(&base, &tok, active_gid.as_deref(), rest_cmd);
                                });
                            }
                        }
                    }
                }
                Some(lookup_ev) = lookup_rx.recv() => {
                    match lookup_ev {
                        LookupTaskEvent::Dossier { result, source } => {
                            let mut kos_sound_manual: Option<String> = None;
                            if let Ok(mut g) = shared_state.lock() {
                                g.lookup_loading = false;
                                match *result {
                                    Ok(dossier) => {
                                        g.lookup_error = None;
                                        g.lookup_history_count = dossier.my_lookups_count;
                                        if let Some(first_kos) = dossier.kos_matches.first() {
                                            if source != "desktop" {
                                                g.overlay_kos_alert = Some(OverlayKosAlert {
                                                    handle: dossier.citizen.handle.clone(),
                                                    uee_record_id: Some(dossier.citizen.uee_record_id),
                                                    org_tag: first_kos.organization_tag.clone(),
                                                    severity: first_kos.severity.clone(),
                                                    reason: first_kos.reason.clone(),
                                                    source_label: source,
                                                    triggered_at_ms: current_unix_ms() as i64,
                                                });
                                                kos_sound_manual = Some(g.manual_status.clone());
                                            }
                                        }
                                        g.lookup_dossier = Some(dossier);
                                    }
                                    Err(err) => {
                                        g.lookup_error = Some(err);
                                    }
                                }
                            }
                            publish(&shared_state, &state_tx);
                            if let Some(ms) = kos_sound_manual {
                                let full_cfg = Config::load(&resolve_config_path());
                                overlay_win32::play_alert_cue(full_cfg.lookup.kos_sound_alert, &ms);
                            }
                            spawn_history_refresh(webapp_base.clone(), token_str.clone(), lookup_tx.clone());
                        }
                        LookupTaskEvent::Organization(result) => {
                            if let Ok(mut g) = shared_state.lock() {
                                g.lookup_org_loading = false;
                                match *result {
                                    Ok(dossier) => {
                                        g.lookup_org_error = None;
                                        g.lookup_org_dossier = Some(dossier);
                                    }
                                    Err(err) => {
                                        g.lookup_org_error = Some(err);
                                    }
                                }
                            }
                            publish(&shared_state, &state_tx);
                        }
                        LookupTaskEvent::History(Ok(hist)) => {
                            if let Ok(mut g) = shared_state.lock() {
                                g.lookup_history_count = hist.total_count;
                                g.lookup_history = hist.items;
                            }
                            publish(&shared_state, &state_tx);
                        }
                        LookupTaskEvent::History(Err(_)) => {}
                        LookupTaskEvent::Watchlist(Ok(payload)) => {
                            let cache = KosWatchlistCache::from_payload(payload);
                            cache.save(&watchlist_path);
                            let count = cache.entries.len() as u32;
                            let entries = cache.entries.clone();
                            if let Ok(mut wl) = watchlist_cache.lock() {
                                *wl = cache;
                            }
                            if let Ok(mut g) = shared_state.lock() {
                                g.kos_watchlist_count = count;
                                g.kos_watchlist = entries;
                            }
                            publish(&shared_state, &state_tx);
                        }
                        LookupTaskEvent::Watchlist(Err(_)) => {}
                        LookupTaskEvent::Suggestions {
                            request_id,
                            query,
                            result,
                        } => {
                            if request_id != suggest_request_id {
                                continue;
                            }
                            if let Ok(mut g) = shared_state.lock() {
                                g.lookup_suggest_loading = false;
                                match result {
                                    Ok(resp) => {
                                        g.lookup_suggest_query = if resp.query.is_empty() {
                                            query
                                        } else {
                                            resp.query
                                        };
                                        g.lookup_suggestions = resp.items;
                                        g.lookup_suggest_degraded = resp.rsi_degraded;
                                        g.lookup_suggest_error = None;
                                    }
                                    Err(err) => {
                                        g.lookup_suggest_query = query;
                                        g.lookup_suggest_degraded = false;
                                        g.lookup_suggestions.clear();
                                        g.lookup_suggest_error = Some(err);
                                    }
                                }
                            }
                            publish(&shared_state, &state_tx);
                        }
                    }
                }
                Some(meta_res) = meta_rx.recv() => {
                    if let Ok(mut g) = shared_state.lock() {
                        let errs = apply_metadata_to_state(&mut g, meta_res, &presence_cache);
                        if g.connected {
                            g.status_message = if errs.is_empty() {
                                "Verbunden".to_string()
                            } else {
                                format!("Verbunden (Warnung: {})", errs.join(" · "))
                            };
                        }
                    }
                    publish(&shared_state, &state_tx);
                }
                _ = meta_interval.tick() => {
                    spawn_metadata_refresh(
                        webapp_base.clone(),
                        token_str.clone(),
                        meta_tx.clone(),
                    );
                }
                _ = ping_interval.tick() => {
                    let frame = json!({ "type": "ping", "ts": chrono::Utc::now().timestamp_millis() });
                    if ws_tx.send(Message::Text(frame.to_string().into())).await.is_err() {
                        should_reconnect = true;
                    }
                }
                _ = status_interval.tick() => {
                    let frame = json!({
                        "type": "presence.set_status",
                        "manual_status": cfg.manual_status,
                        "game_running": last_game_running,
                        "is_idle": is_windows_idle(cfg.auto_away_minutes),
                    });
                    let _ = ws_tx.send(Message::Text(frame.to_string().into())).await;
                }
            }
        }

        let _ = ws_tx.close().await;
        if let Ok(mut g) = shared_state.lock() {
            g.connected = false;
        }
        publish(&shared_state, &state_tx);
    }
}

async fn send_group_sos_frame<S>(ws_tx: &mut S, group_ulid: &str, ctx: &DownedContext)
where
    S: SinkExt<Message> + Unpin,
{
    let frame = json!({
        "type": "group.sos.trigger",
        "group_ulid": group_ulid,
        "alert_id": ctx.alert_id,
        "threat_tags": Vec::<String>::new(),
        "note": Value::Null,
        "location": ctx.location_display,
        "shard": ctx.shard,
    });
    let _ = ws_tx.send(Message::Text(frame.to_string().into())).await;
}

fn dispatch_rest_command(base: &str, token: &str, active_gid: Option<&str>, cmd: IpcCommand) {
    let auth = format!("Bearer {}", token.trim());
    match cmd {
        IpcCommand::AssignSelfToShip {
            ship_ulid,
            crew_role,
        } => {
            let Some(gid) = active_gid else { return };
            let _ = ureq::put(&format!("{base}/api/v1/client/groups/{gid}/assignments/self"))
                .set("Authorization", &auth)
                .set("Accept", "application/json")
                .timeout(Duration::from_secs(8))
                .send_json(json!({ "ship_ulid": ship_ulid, "crew_role": crew_role }));
        }
        IpcCommand::ToggleContractStatus {
            contract_ulid,
            completed,
        } => {
            let Some(gid) = active_gid else { return };
            let status = if completed { "completed" } else { "open" };
            let _ = ureq::patch(&format!(
                "{base}/api/v1/client/groups/{gid}/contracts/{contract_ulid}"
            ))
            .set("Authorization", &auth)
            .set("Accept", "application/json")
            .timeout(Duration::from_secs(8))
            .send_json(json!({ "status": status }));
        }
        IpcCommand::CreateContract { title, location } => {
            let Some(gid) = active_gid else { return };
            let _ = ureq::post(&format!("{base}/api/v1/client/groups/{gid}/contracts"))
                .set("Authorization", &auth)
                .set("Accept", "application/json")
                .timeout(Duration::from_secs(8))
                .send_json(json!({ "title": title, "location": location }));
        }
        IpcCommand::PushEconomyToPayout { delta, note } => {
            let Some(gid) = active_gid else { return };
            let _ = ureq::post(&format!("{base}/api/v1/client/groups/{gid}/payouts/entries"))
                .set("Authorization", &auth)
                .set("Accept", "application/json")
                .timeout(Duration::from_secs(8))
                .send_json(json!({
                    "delta": delta,
                    "note": note,
                    "source": "economy_sync",
                }));
        }
        _ => {}
    }
}

enum LookupTaskEvent {
    Dossier {
        result: Box<Result<lookup::LookupDossierDto, String>>,
        source: String,
    },
    Organization(Box<Result<lookup::LookupOrgDossierDto, String>>),
    History(Result<lookup::LookupHistoryResponseDto, String>),
    Watchlist(Result<lookup::KosWatchlistPayload, String>),
    Suggestions {
        request_id: u64,
        query: String,
        result: Result<lookup::LookupSuggestionsResponseDto, String>,
    },
}

fn spawn_watchlist_refresh(
    base: String,
    token: String,
    tx: mpsc::UnboundedSender<LookupTaskEvent>,
) {
    tokio::task::spawn_blocking(move || {
        let _ = tx.send(LookupTaskEvent::Watchlist(lookup::fetch_kos_watchlist(
            &base, &token,
        )));
    });
}

fn spawn_history_refresh(
    base: String,
    token: String,
    tx: mpsc::UnboundedSender<LookupTaskEvent>,
) {
    tokio::task::spawn_blocking(move || {
        let _ = tx.send(LookupTaskEvent::History(lookup::fetch_history(
            &base, &token,
        )));
    });
}

fn persist_sync_config(sync_cfg: &CitizenLinkSyncConfig) {
    let path = resolve_config_path();
    let mut full = Config::load(&path);
    full.sync = sync_cfg.clone();
    let _ = full.save(&path);
}

#[cfg(target_os = "windows")]
fn is_windows_idle(auto_away_minutes: u32) -> bool {
    if auto_away_minutes == 0 {
        return false;
    }
    use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
    unsafe {
        let mut lii = LASTINPUTINFO {
            cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32,
            dwTime: 0,
        };
        if GetLastInputInfo(&mut lii) == 0 {
            return false;
        }
        #[link(name = "kernel32")]
        extern "system" {
            fn GetTickCount() -> u32;
        }
        let now = GetTickCount();
        let elapsed_ms = now.wrapping_sub(lii.dwTime);
        elapsed_ms >= auto_away_minutes.saturating_mul(60_000)
    }
}

#[cfg(not(target_os = "windows"))]
fn is_windows_idle(_auto_away_minutes: u32) -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_ws_url_appends_ws_v1_when_missing_path() {
        assert_eq!(
            normalize_ws_url("wss://srv.citizenlink.space"),
            "wss://srv.citizenlink.space/ws/v1"
        );
        assert_eq!(
            normalize_ws_url("wss://srv.citizenlink.space/"),
            "wss://srv.citizenlink.space/ws/v1"
        );
        assert_eq!(
            normalize_ws_url("ws://127.0.0.1:8090"),
            "ws://127.0.0.1:8090/ws/v1"
        );
        assert_eq!(
            normalize_ws_url("wss://srv.citizenlink.space/ws/v1/"),
            "wss://srv.citizenlink.space/ws/v1"
        );
        assert_eq!(
            normalize_ws_url("wss://srv.citizenlink.space/custom/ws"),
            "wss://srv.citizenlink.space/custom/ws"
        );
    }

    #[test]
    fn parses_friends_and_inbox_payloads() {
        let friends_val = json!({
            "friends": [
                { "ulid": "01FRIEND000000000000000001", "name": "Pilot A", "rsi_handle": "PilotA" },
                { "ulid": "01FRIEND000000000000000002", "name": "Pilot B", "rsi_handle": null }
            ]
        });
        let friends = parse_friends_json(&friends_val);
        assert_eq!(friends.len(), 2);
        assert_eq!(friends[0].name, "Pilot A");
        assert_eq!(friends[0].rsi_handle.as_deref(), Some("PilotA"));
        assert_eq!(friends[1].rsi_handle, None);

        let inbox_val = json!({
            "friend_requests": [
                { "id": 42, "name": "Wingman", "rsi_handle": "Wingman_SC" }
            ],
            "group_invitations": [
                { "ulid": "01GINV00000000000000000001", "group_name": "Stanton Salvage", "inviter_name": "Cap" }
            ],
            "organization_invitations": [
                { "ulid": "01OINV00000000000000000001", "organization_name": "Vanguard", "organization_tag": "VNG", "inviter_name": "Admiral" }
            ]
        });
        let inbox = parse_inbox_json(&inbox_val);
        assert_eq!(inbox.len(), 3);
        assert_eq!(inbox[0].kind, "friend_request");
        assert_eq!(inbox[0].id, "42");
        assert_eq!(inbox[1].kind, "group_invitation");
        assert_eq!(inbox[2].kind, "organization_invitation");
        assert_eq!(inbox[2].title, "[VNG] Vanguard");
    }
}
