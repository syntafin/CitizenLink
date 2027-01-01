use crate::alerts::{DownedContext, DownedTriggerEvent};
use crate::config::{resolve_config_path, CitizenLinkSyncConfig, Config};
use crate::ipc;
use crate::secret_store;
use crate::state::PresenceState;
use crate::sync_protocol::{
    build_telemetry_payload, EffectiveStatus, FriendSummary, GroupBoardState, GroupOption,
    IpcCommand, QuickPingItem, ReadyCheckState, ShardConsensus, SosAlertItem, SyncUiState,
    TelemetryPayload,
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
    let groups_count = val
        .get("groups")
        .and_then(|v| v.as_array())
        .map(|a| a.len())
        .unwrap_or(0);
    Ok(format!(
        "Verbunden als {name}{rsi} · {groups_count} Gruppe(n)"
    ))
}

fn fetch_session_and_bootstrap(
    cfg: &CitizenLinkSyncConfig,
    token: &str,
) -> Result<(SessionCredentials, Vec<FriendSummary>, Vec<GroupOption>), String> {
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
        cfg.ws_url.trim().to_string()
    } else if let Some(u) = jwt_resp
        .get("ws_url")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        u.to_string()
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

    let friends_resp: Value = ureq::get(&format!("{base}/api/v1/client/friends"))
        .set("Authorization", &auth)
        .set("Accept", "application/json")
        .timeout(Duration::from_secs(10))
        .call()
        .ok()
        .and_then(|r| r.into_json().ok())
        .unwrap_or_else(|| json!({ "friends": [] }));

    let friends = friends_resp
        .get("friends")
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
        .unwrap_or_default();

    let groups_resp: Value = ureq::get(&format!("{base}/api/v1/client/groups"))
        .set("Authorization", &auth)
        .set("Accept", "application/json")
        .timeout(Duration::from_secs(10))
        .call()
        .ok()
        .and_then(|r| r.into_json().ok())
        .unwrap_or_else(|| json!({ "groups": [], "joinable_org_groups": [] }));

    let mut groups = Vec::new();
    if let Some(arr) = groups_resp.get("groups").and_then(|v| v.as_array()) {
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
    if let Some(arr) = groups_resp
        .get("joinable_org_groups")
        .and_then(|v| v.as_array())
    {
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

    Ok((
        SessionCredentials {
            jwt,
            ws_url,
            ttl_seconds,
            user_ulid,
            user_name,
            rsi_handle,
        },
        friends,
        groups,
    ))
}

async fn run_sync_loop(
    state_tx: watch::Sender<SyncUiState>,
    mut feed_rx: mpsc::UnboundedReceiver<SyncFeedEvent>,
    mut cmd_rx: mpsc::UnboundedReceiver<IpcCommand>,
    cmd_tx: mpsc::UnboundedSender<IpcCommand>,
    overlay_toggle_flag: Arc<AtomicBool>,
    shutdown: Arc<AtomicBool>,
) {
    let shared_state = Arc::new(Mutex::new(SyncUiState::default()));
    let mut cfg = Config::load(&resolve_config_path()).sync;
    let session_ulid = ulid::Ulid::new().to_string();
    let mut last_game_running = false;
    let mut last_active_sos_id: Option<String> = None;

    let publish = |st: &Arc<Mutex<SyncUiState>>, tx: &watch::Sender<SyncUiState>| {
        if let Ok(mut g) = st.lock() {
            g.revision += 1;
            let _ = tx.send(g.clone());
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

        let (creds, friends, groups) = match boot {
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
                tokio::time::sleep(Duration::from_secs(backoff_secs)).await;
                backoff_secs = (backoff_secs * 2).min(30);
                cfg = Config::load(&resolve_config_path()).sync;
                continue;
            }
            Err(_) => {
                tokio::time::sleep(Duration::from_secs(3)).await;
                continue;
            }
        };

        if let Ok(mut g) = shared_state.lock() {
            g.configured = true;
            g.user_ulid = Some(creds.user_ulid.clone());
            g.user_name = Some(creds.user_name.clone());
            g.rsi_handle = creds.rsi_handle.clone();
            g.friends = friends;
            g.groups = groups;
            g.manual_status = cfg.manual_status.clone();
            g.active_group_ulid = cfg.active_group_ulid.clone();
            g.active_group_name = g.active_group_ulid.as_ref().and_then(|gid| {
                g.groups
                    .iter()
                    .find(|x| &x.ulid == gid)
                    .map(|x| x.name.clone())
            });
            g.status_message = "Verbinde mit Echtzeit-Server...".to_string();
        }
        publish(&shared_state, &state_tx);

        let Ok((ws_stream, _)) = connect_async(&creds.ws_url).await else {
            if let Ok(mut g) = shared_state.lock() {
                g.connected = false;
                g.status_message = format!("WebSocket nicht erreichbar ({})", creds.ws_url);
            }
            publish(&shared_state, &state_tx);
            tokio::time::sleep(Duration::from_secs(backoff_secs)).await;
            backoff_secs = (backoff_secs * 2).min(30);
            cfg = Config::load(&resolve_config_path()).sync;
            continue;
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

        let mut last_tel_sent = Instant::now() - Duration::from_secs(5);
        let mut last_tel_sig = String::new();
        let mut ping_interval = tokio::time::interval(Duration::from_secs(20));
        let mut status_interval = tokio::time::interval(Duration::from_secs(10));
        let refresh_at =
            Instant::now() + Duration::from_secs(creds.ttl_seconds.saturating_sub(60).max(60));
        let mut should_reconnect = false;
        let mut presence_cache: HashMap<String, EffectiveStatus> = HashMap::new();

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
                                            g.status_message = "Verbunden".to_string();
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
                                                if let Ok(mut g) = shared_state.lock() {
                                                    g.recent_pings.insert(0, ping);
                                                    g.recent_pings.truncate(12);
                                                }
                                                publish(&shared_state, &state_tx);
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
                                let payload = build_telemetry_payload(&state, snap.as_ref().as_ref(), &cfg, &session_ulid);
                                let critical_sig = format!(
                                    "{:?}|{:?}|{:?}|{:?}|{:?}|{:?}",
                                    payload.shard_name,
                                    payload.location_leaf,
                                    payload.ship.as_ref().and_then(|s| s.name.as_deref()),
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
                                let tx_refresh = cmd_tx.clone();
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
                                        let _ = tx_refresh.send(IpcCommand::RefreshAll);
                                    }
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
