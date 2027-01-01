use crate::config::appdata_dir;
use crate::sync_protocol::{IpcCommand, SyncUiState};
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::sync::{mpsc, watch};

const IPC_INFO_FILE: &str = "ipc.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct IpcEndpointInfo {
    pub port: u16,
    pub token: String,
    pub pid: u32,
}

pub fn ipc_info_path() -> PathBuf {
    appdata_dir()
        .map(|d| d.join(IPC_INFO_FILE))
        .unwrap_or_else(|| PathBuf::from(IPC_INFO_FILE))
}

fn generate_token() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id();
    let u = ulid::Ulid::new();
    format!("{pid:x}_{nanos:x}_{u}")
}

pub fn read_endpoint_info() -> Option<IpcEndpointInfo> {
    let raw = fs::read_to_string(ipc_info_path()).ok()?;
    serde_json::from_str(&raw).ok()
}

pub fn clear_endpoint_info() {
    let path = ipc_info_path();
    if path.exists() {
        let _ = fs::remove_file(path);
    }
}

/// Starts a loopback-only authenticated JSON-lines IPC hub inside the Tray daemon.
pub fn spawn_ipc_hub(
    state_rx: watch::Receiver<SyncUiState>,
    cmd_tx: mpsc::UnboundedSender<IpcCommand>,
) -> Result<IpcEndpointInfo, String> {
    let listener = TcpListener::bind("127.0.0.1:0")
        .map_err(|e| format!("IPC-Loopback-Bind fehlgeschlagen: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("IPC-Port konnte nicht gelesen werden: {e}"))?
        .port();
    let info = IpcEndpointInfo {
        port,
        token: generate_token(),
        pid: std::process::id(),
    };

    let path = ipc_info_path();
    if let Some(parent) = path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let json = serde_json::to_string(&info)
        .map_err(|e| format!("IPC-Info Serialisierung fehlgeschlagen: {e}"))?;
    fs::write(&path, json).map_err(|e| format!("IPC-Info speichern fehlgeschlagen: {e}"))?;

    let expected_token = info.token.clone();
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let token = expected_token.clone();
            let s_rx = state_rx.clone();
            let c_tx = cmd_tx.clone();
            thread::spawn(move || {
                handle_ipc_client(stream, token, s_rx, c_tx);
            });
        }
    });

    Ok(info)
}

fn handle_ipc_client(
    stream: TcpStream,
    expected_token: String,
    state_rx: watch::Receiver<SyncUiState>,
    cmd_tx: mpsc::UnboundedSender<IpcCommand>,
) {
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let Ok(read_stream) = stream.try_clone() else {
        return;
    };
    let mut reader = BufReader::new(read_stream);
    let mut first_line = String::new();
    if reader.read_line(&mut first_line).is_err() {
        return;
    }

    #[derive(Deserialize)]
    struct AuthLine {
        token: String,
    }
    let Ok(auth) = serde_json::from_str::<AuthLine>(first_line.trim()) else {
        return;
    };
    if auth.token != expected_token {
        return;
    }

    let _ = stream.set_read_timeout(None);
    let mut writer = stream;

    // Writer thread pushing state snapshots whenever revision changes
    let mut push_rx = state_rx.clone();
    let stop_flag = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop_writer = Arc::clone(&stop_flag);
    let writer_handle = thread::spawn(move || {
        let mut last_rev = 0u64;
        loop {
            if stop_writer.load(std::sync::atomic::Ordering::SeqCst) {
                break;
            }
            let snap = push_rx.borrow_and_update().clone();
            if snap.revision != last_rev || last_rev == 0 {
                last_rev = snap.revision.max(1);
                if let Ok(line) = serde_json::to_string(&snap) {
                    if writer.write_all(line.as_bytes()).is_err()
                        || writer.write_all(b"\n").is_err()
                        || writer.flush().is_err()
                    {
                        break;
                    }
                }
            }
            thread::sleep(Duration::from_millis(200));
        }
    });

    // Reader loop forwarding commands from --app / --overlay to the sync client
    let mut line = String::new();
    loop {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                if let Ok(cmd) = serde_json::from_str::<IpcCommand>(line.trim()) {
                    let _ = cmd_tx.send(cmd);
                }
            }
        }
    }

    stop_flag.store(true, std::sync::atomic::Ordering::SeqCst);
    let _ = writer_handle.join();
}

/// Lightweight client used by `--app` and `--overlay` child processes.
#[derive(Clone)]
pub struct IpcClient {
    latest: Arc<Mutex<SyncUiState>>,
    cmd_tx: mpsc::UnboundedSender<IpcCommand>,
}

impl IpcClient {
    pub fn start() -> Self {
        let latest = Arc::new(Mutex::new(SyncUiState::default()));
        let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<IpcCommand>();

        let latest_bg = Arc::clone(&latest);
        thread::spawn(move || {
            let pending_cmds: Arc<Mutex<Vec<IpcCommand>>> = Arc::new(Mutex::new(Vec::new()));
            let p_bg = Arc::clone(&pending_cmds);
            thread::spawn(move || {
                while let Some(cmd) = cmd_rx.blocking_recv() {
                    if let Ok(mut g) = p_bg.lock() {
                        g.push(cmd);
                    }
                }
            });

            loop {
                let Some(info) = read_endpoint_info() else {
                    if let Ok(mut g) = latest_bg.lock() {
                        let msg = "Hintergrunddienst (Tray) nicht erreichbar. Bitte CitizenLink über das Tray starten.";
                        if g.connected || g.status_message != msg {
                            g.connected = false;
                            g.status_message = msg.to_string();
                            g.revision = g.revision.wrapping_add(1);
                        }
                    }
                    thread::sleep(Duration::from_secs(1));
                    continue;
                };
                let addr = format!("127.0.0.1:{}", info.port);
                let Ok(mut stream) = TcpStream::connect(&addr) else {
                    if let Ok(mut g) = latest_bg.lock() {
                        let msg = "Hintergrunddienst (Tray) nicht erreichbar. Bitte CitizenLink über das Tray starten.";
                        if g.connected || g.status_message != msg {
                            g.connected = false;
                            g.status_message = msg.to_string();
                            g.revision = g.revision.wrapping_add(1);
                        }
                    }
                    thread::sleep(Duration::from_secs(1));
                    continue;
                };

                let auth_line = format!("{{\"token\":\"{}\"}}\n", info.token);
                if stream.write_all(auth_line.as_bytes()).is_err() || stream.flush().is_err() {
                    thread::sleep(Duration::from_secs(1));
                    continue;
                }

                let Ok(mut write_stream) = stream.try_clone() else {
                    thread::sleep(Duration::from_secs(1));
                    continue;
                };
                let stop_sender = Arc::new(std::sync::atomic::AtomicBool::new(false));
                let stop_s = Arc::clone(&stop_sender);
                let p_s = Arc::clone(&pending_cmds);
                let sender_thread = thread::spawn(move || {
                    while !stop_s.load(std::sync::atomic::Ordering::SeqCst) {
                        let cmds: Vec<IpcCommand> = p_s
                            .lock()
                            .ok()
                            .map(|mut g| std::mem::take(&mut *g))
                            .unwrap_or_default();
                        for cmd in cmds {
                            if let Ok(line) = serde_json::to_string(&cmd) {
                                if write_stream.write_all(line.as_bytes()).is_err()
                                    || write_stream.write_all(b"\n").is_err()
                                    || write_stream.flush().is_err()
                                {
                                    return;
                                }
                            }
                        }
                        thread::sleep(Duration::from_millis(80));
                    }
                });

                let mut reader = BufReader::new(stream);
                let mut buf = String::new();
                loop {
                    buf.clear();
                    match reader.read_line(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {
                            if let Ok(state) = serde_json::from_str::<SyncUiState>(buf.trim()) {
                                if let Ok(mut g) = latest_bg.lock() {
                                    *g = state;
                                }
                            }
                        }
                    }
                }

                stop_sender.store(true, std::sync::atomic::Ordering::SeqCst);
                let _ = sender_thread.join();
                thread::sleep(Duration::from_secs(1));
            }
        });

        Self { latest, cmd_tx }
    }

    pub fn latest(&self) -> SyncUiState {
        self.latest
            .lock()
            .ok()
            .map(|g| g.clone())
            .unwrap_or_default()
    }

    pub fn send(&self, cmd: IpcCommand) {
        let _ = self.cmd_tx.send(cmd);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipc_hub_rejects_bad_token_and_roundtrips_valid_client() {
        let init_state = SyncUiState {
            revision: 7,
            connected: true,
            status_message: "OK".into(),
            ..Default::default()
        };
        let (state_tx, state_rx) = watch::channel(init_state);
        let (cmd_tx, mut cmd_rx) = mpsc::unbounded_channel::<IpcCommand>();

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let token = "secret_ipc_test_token".to_string();
        let expected = token.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten().take(2) {
                let t = expected.clone();
                let rx = state_rx.clone();
                let tx = cmd_tx.clone();
                thread::spawn(move || handle_ipc_client(stream, t, rx, tx));
            }
        });

        // 1. Bad token must NOT receive state
        {
            let mut bad = TcpStream::connect(("127.0.0.1", port)).expect("connect bad");
            bad.set_read_timeout(Some(Duration::from_millis(300))).unwrap();
            bad.write_all(b"{\"token\":\"wrong\"}\n").unwrap();
            let mut line = String::new();
            let mut r = BufReader::new(bad);
            let n = r.read_line(&mut line).unwrap_or(0);
            assert_eq!(n, 0, "bad token should be rejected");
        }

        // 2. Valid token receives state snapshot & forwards commands
        {
            let mut good = TcpStream::connect(("127.0.0.1", port)).expect("connect good");
            good.set_read_timeout(Some(Duration::from_secs(2))).unwrap();
            good.write_all(format!("{{\"token\":\"{token}\"}}\n").as_bytes())
                .unwrap();
            let mut r = BufReader::new(good.try_clone().unwrap());
            let mut line = String::new();
            r.read_line(&mut line).expect("read state");
            let parsed: SyncUiState = serde_json::from_str(line.trim()).expect("valid json");
            assert_eq!(parsed.revision, 7);
            assert!(parsed.connected);

            let cmd = IpcCommand::SetStatus {
                manual_status: "dnd".into(),
            };
            good.write_all(format!("{}\n", serde_json::to_string(&cmd).unwrap()).as_bytes())
                .unwrap();
            good.flush().unwrap();

            let received = cmd_rx.blocking_recv().expect("command received");
            assert!(matches!(received, IpcCommand::SetStatus { manual_status } if manual_status == "dnd"));
        }

        drop(state_tx);
    }
}
