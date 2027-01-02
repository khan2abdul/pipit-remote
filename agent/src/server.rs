use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result, anyhow, bail};
use axum::Router;
use axum::extract::ws::{Message as WsMessage, WebSocket, WebSocketUpgrade};
use axum::extract::{ConnectInfo, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum_server::tls_rustls::RustlsConfig;
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use futures_util::{SinkExt, StreamExt};
use tokio::sync::mpsc::{Sender, channel};

use crate::auth::{self, Allowlist, Lockout, PairingResult, PairingWindow, public_key_fingerprint};
use crate::capture::{self, CaptureSpec, Encoder};
use crate::encoder;
use crate::input::InputController;
use crate::portal::{self, PortalSession};
use crate::protocol::{ErrorCode, Message, SessionState, State as ProtocolState};
use crate::tls;
use crate::video::LatestQueue;

#[derive(Clone)]
struct AppState {
    inner: Arc<Mutex<ServerInner>>,
    state_dir: PathBuf,
    token_path: PathBuf,
    video_seconds: u64,
    listen: SocketAddr,
    pair_host: String,
    network_path: String,
    fingerprint_prefix: String,
    connections: Arc<AtomicUsize>,
}

const MAX_CONNECTIONS: usize = 32;

struct ConnectionGuard(Arc<AtomicUsize>);

impl Drop for ConnectionGuard {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

fn current_uid() -> u32 {
    std::fs::metadata("/proc/self")
        .map(|meta| {
            use std::os::unix::fs::MetadataExt;
            meta.uid()
        })
        .unwrap_or(u32::MAX)
}

fn ensure_private_dir(dir: &Path) -> Result<()> {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    match std::fs::symlink_metadata(dir) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || !meta.is_dir() {
                bail!("{} is not a private directory", dir.display());
            }
            if meta.uid() != current_uid() {
                bail!("{} is not owned by this user", dir.display());
            }
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            std::fs::create_dir_all(dir)
                .with_context(|| format!("create {}", dir.display()))?;
        }
        Err(error) => return Err(error.into()),
    }
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    Ok(())
}

struct ActiveSession {
    device_name: String,
    device_id_prefix: String,
    fps: u32,
    bitrate_kbps: u32,
    started_at: Instant,
}

struct PendingPair {
    device_name: String,
    public_key: Vec<u8>,
    response: Option<tokio::sync::oneshot::Sender<bool>>,
}

struct ServerInner {
    allowlist: Allowlist,
    lockout: Lockout,
    pairing: Option<PairingWindow>,
    pending_pair: Option<PendingPair>,
    active_session: bool,
    active: Option<ActiveSession>,
    disconnect_tx: Option<tokio::sync::oneshot::Sender<()>>,
}

impl ServerInner {
    fn end_active(&mut self) {
        self.active_session = false;
        self.active = None;
        self.disconnect_tx = None;
    }
}

struct PendingAuth {
    device_id: String,
    key_fingerprint: String,
    ip_key: String,
    nonce: String,
    expires_at: Instant,
}

enum Outbound {
    Text(String),
    Binary(Vec<u8>),
}

struct VideoHandle {
    queue: Arc<LatestQueue>,
    capture: tokio::task::JoinHandle<()>,
    done: Option<tokio::sync::oneshot::Receiver<Result<(), String>>>,
}

impl VideoHandle {
    fn take_done(&mut self) -> Option<tokio::sync::oneshot::Receiver<Result<(), String>>> {
        self.done.take()
    }

    async fn stop(mut self) {
        self.done = None;
        self.queue.close();
        let _ = tokio::time::timeout(std::time::Duration::from_secs(3), self.capture).await;
    }
}

pub struct ServerOptions {
    pub bind: SocketAddr,
    pub state_dir: PathBuf,
    pub token_path: PathBuf,
    pub pair_code: Option<String>,
    pub video_seconds: u64,
    pub network_path: String,
    pub pair_host: Option<String>,
}

pub async fn serve(options: ServerOptions) -> Result<()> {
    ensure_private_dir(&options.state_dir)?;
    let mut ips = vec![IpAddr::V4(Ipv4Addr::LOCALHOST)];
    if !options.bind.ip().is_unspecified() && options.bind.ip() != IpAddr::V4(Ipv4Addr::LOCALHOST) {
        ips.push(options.bind.ip());
    }
    let identity = tls::load_or_create(&options.state_dir, &[], &ips)?;
    let rustls_config = RustlsConfig::from_config(Arc::new(identity.server_config()?));
    let allowlist = Allowlist::load(&options.state_dir.join("allowlist.json"))?;
    let lockout = Lockout::load(&options.state_dir.join("lockout.json"))?;
    let pairing = options
        .pair_code
        .map(|code| PairingWindow::with_code(code, Instant::now()));
    if pairing.is_some() {
        tracing::info!("pairing open");
    }
    tracing::info!(prefix = %identity.display_prefix(), "certificate loaded");

    let state = AppState {
        inner: Arc::new(Mutex::new(ServerInner {
            allowlist,
            lockout,
            pairing,
            pending_pair: None,
            active_session: false,
            active: None,
            disconnect_tx: None,
        })),
        state_dir: options.state_dir,
        token_path: options.token_path,
        video_seconds: options.video_seconds,
        listen: options.bind,
        pair_host: options
            .pair_host
            .filter(|host| !host.trim().is_empty())
            .unwrap_or_else(|| detect_pair_host(options.bind)),
        network_path: options.network_path,
        fingerprint_prefix: identity.display_prefix(),
        connections: Arc::new(AtomicUsize::new(0)),
    };
    spawn_control_socket(crate::control::default_socket_path(), state.clone())?;
    tracing::info!(
        listen = %options.bind,
        network_path = %state.network_path,
        "agent listening"
    );

    let app = Router::new()
        .route("/ws", get(ws_handler))
        .with_state(state);
    axum_server::bind_rustls(options.bind, rustls_config)
        .serve(app.into_make_service_with_connect_info::<SocketAddr>())
        .await
        .map_err(|error| anyhow!("server error: {error}"))
}

fn detect_pair_host(bind: SocketAddr) -> String {
    if let Ok(host) = std::env::var("PIPIT_PAIR_HOST") {
        if !host.trim().is_empty() {
            return host.trim().to_owned();
        }
    }
    if !bind.ip().is_unspecified() && !bind.ip().is_loopback() {
        return bind.ip().to_string();
    }
    if let Ok(output) = std::process::Command::new("tailscale").args(["ip", "-4"]).output() {
        if output.status.success() {
            if let Some(line) = String::from_utf8_lossy(&output.stdout).lines().next() {
                let line = line.trim();
                if !line.is_empty() {
                    return line.to_owned();
                }
            }
        }
    }
    bind.ip().to_string()
}

async fn ws_handler(
    ws: WebSocketUpgrade,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    State(state): State<AppState>,
) -> Response {
    let active = state.connections.fetch_add(1, Ordering::SeqCst);
    if active >= MAX_CONNECTIONS {
        state.connections.fetch_sub(1, Ordering::SeqCst);
        return (StatusCode::SERVICE_UNAVAILABLE, "too many connections").into_response();
    }
    let guard = ConnectionGuard(Arc::clone(&state.connections));
    ws.max_message_size(60 * 1024)
        .max_frame_size(60 * 1024)
        .on_upgrade(move |socket| async move {
            let _guard = guard;
            handle_socket(socket, state, peer.ip()).await;
        })
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0)
}

fn ip_key(ip: IpAddr) -> String {
    auth::ip_key(&ip.to_string())
}

fn now_millis() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_millis() as u64)
        .unwrap_or(0)
}

fn send_text(tx: &Sender<Outbound>, message: &Message) {
    if let Ok(text) = message.to_json_text() {
        let _ = tx.try_send(Outbound::Text(text));
    }
}

fn send_error(tx: &Sender<Outbound>, code: ErrorCode, text: &str, retryable: bool) {
    send_text(
        tx,
        &Message::Error {
            code,
            message: text.to_owned(),
            retryable,
        },
    );
}

async fn handle_socket(socket: WebSocket, state: AppState, ip: IpAddr) {
    let (mut sink, mut stream) = socket.split();
    let (out_tx, mut out_rx) = channel::<Outbound>(128);
    let mut send_task = tokio::spawn(async move {
        while let Some(out) = out_rx.recv().await {
            let ws_message = match out {
                Outbound::Text(text) => WsMessage::Text(text.into()),
                Outbound::Binary(bytes) => WsMessage::Binary(bytes.into()),
            };
            if sink.send(ws_message).await.is_err() {
                break;
            }
        }
    });

    let pairing_open = {
        let inner = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner
            .pairing
            .as_ref()
            .is_some_and(|window| window.active(Instant::now()))
    };
    let mut session = SessionState::new(pairing_open);
    let mut pairing_open = pairing_open;
    let mut authenticating = None::<PendingAuth>;
    let mut authenticated = false;
    let mut portal_session: Option<PortalSession> = None;
    let mut video: Option<VideoHandle> = None;
    let mut video_done: Option<tokio::sync::oneshot::Receiver<Result<(), String>>> = None;
    let mut disconnect_rx: Option<tokio::sync::oneshot::Receiver<()>> = None;
    let mut pair_decision: Option<tokio::sync::oneshot::Receiver<bool>> = None;
    let mut inhibitor: Option<crate::inhibitor::IdleInhibitor> = None;
    let mut video_fps: u32 = 15;
    let mut video_bitrate: u32 = 2500;
    let mut input = InputController::new();
    let ip_key = ip_key(ip);
    let mut ping_interval = tokio::time::interval_at(
        tokio::time::Instant::now() + std::time::Duration::from_secs(5),
        std::time::Duration::from_secs(5),
    );
    ping_interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    let mut last_seen = Instant::now();

    loop {
        let frame = tokio::select! {
            frame = stream.next() => match frame {
                Some(frame) => frame,
                None => {
                    tracing::info!("phone connection closed");
                    break;
                }
            },
            _ = ping_interval.tick() => {
                if last_seen.elapsed() > std::time::Duration::from_secs(15)
                    && pair_decision.is_none()
                {
                    tracing::warn!("heartbeat timeout; closing session");
                    break;
                }
                if authenticated {
                    send_text(&out_tx, &Message::Ping { ts: now_millis() });
                }
                continue;
            }
            done = async {
                match video_done.as_mut() {
                    Some(receiver) => receiver.await.ok(),
                    None => std::future::pending::<Option<Result<(), String>>>().await,
                }
            } => {
                let message = match done {
                    Some(Ok(())) => "video stream ended".to_owned(),
                    Some(Err(error)) => format!("video error: {error}"),
                    None => "video stream stopped".to_owned(),
                };
                tracing::warn!(%message, "video ended");
                send_error(&out_tx, ErrorCode::VideoError, &message, false);
                break;
            }
            _ = async {
                match disconnect_rx.as_mut() {
                    Some(receiver) => { let _ = receiver.await; }
                    None => std::future::pending::<()>().await,
                }
            } => {
                send_text(&out_tx, &Message::SessionEnd { reason: "desktop disconnected".to_owned() });
                break;
            }
            decision = async {
                match pair_decision.as_mut() {
                    Some(receiver) => receiver.await.ok(),
                    None => std::future::pending::<Option<bool>>().await,
                }
            } => {
                let approved = decision.unwrap_or(false);
                let pending = state
                    .inner
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .pending_pair
                    .take();
                let Some(pending) = pending else {
                    send_error(&out_tx, ErrorCode::PairingClosed, "pairing was cancelled", false);
                    break;
                };
                pair_decision = None;
                if !approved {
                    tracing::info!(device = %pending.device_name, "pairing denied");
                    send_text(
                        &out_tx,
                        &Message::PairResult {
                            ok: false,
                            device_id: None,
                            reason: Some("denied".to_owned()),
                        },
                    );
                    break;
                }
                let record = {
                    let mut inner = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                    let record =
                        inner
                            .allowlist
                            .add(&pending.device_name, pending.public_key, now_secs());
                    if let Err(error) = inner
                        .allowlist
                        .save(&state.state_dir.join("allowlist.json"))
                    {
                        drop(inner);
                        send_error(&out_tx, ErrorCode::Internal, &error.to_string(), true);
                        break;
                    }
                    record
                };
                tracing::info!(device = %record.device_name, device_id = %record.device_id.chars().take(8).collect::<String>(), "pairing allowed");
                send_text(
                    &out_tx,
                    &Message::PairResult {
                        ok: true,
                        device_id: Some(record.device_id),
                        reason: None,
                    },
                );
                session.pairing_finished(true);
                pairing_open = false;
                continue;
            }
        };
        last_seen = Instant::now();
        let text = match frame {
            Ok(WsMessage::Text(text)) => text,
            Ok(WsMessage::Binary(_)) => {
                send_error(
                    &out_tx,
                    ErrorCode::BadMessage,
                    "binary frame before auth",
                    false,
                );
                break;
            }
            Ok(WsMessage::Close(_)) => {
                tracing::info!("phone closed websocket");
                break;
            }
            Err(error) => {
                tracing::warn!(%error, "websocket read error");
                break;
            }
            Ok(_) => continue,
        };
        let message = match Message::from_json_text(text.as_str()) {
            Ok(message) => message,
            Err(error) => {
                tracing::warn!(error = %error, "protocol message rejected");
                send_error(&out_tx, error.code(), &error.to_string(), false);
                break;
            }
        };

        if matches!(message, Message::PairBegin { .. }) {
            if !pairing_open {
                send_error(
                    &out_tx,
                    ErrorCode::PairingClosed,
                    "pairing is closed",
                    false,
                );
                break;
            }
            if !matches!(session.state(), ProtocolState::Ready) {
                send_error(&out_tx, ErrorCode::BadMessage, "message not allowed", false);
                break;
            }
            session.accept(&message).ok();
        } else if let Err(error) = session.accept(&message) {
            send_error(&out_tx, error.code(), &error.to_string(), false);
            break;
        }

        if matches!(
            message,
            Message::InputPointer { .. }
                | Message::InputButton { .. }
                | Message::InputScroll { .. }
                | Message::InputKey { .. }
        ) {
            if let Some(portal) = portal_session.as_ref() {
                if std::env::var_os("PIPIT_DEBUG_INPUT").is_some() {
                    eprintln!("input: {message:?}");
                }
                if let Err(error) = input.handle(portal, &message).await {
                    tracing::warn!(%error, "input call failed");
                }
            }
            continue;
        }

        match message {
            Message::Hello { .. } => {
                let available = !state
                    .inner
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .active_session;
                send_text(
                    &out_tx,
                    &Message::HelloOk {
                        v: crate::protocol::PROTOCOL_VERSION,
                        agent_version: env!("CARGO_PKG_VERSION").to_owned(),
                        session_available: available,
                    },
                );
            }
            Message::PairBegin {
                code,
                device_name,
                pubkey,
            } => {
                let Ok(spki) = URL_SAFE_NO_PAD.decode(pubkey.as_bytes()) else {
                    send_error(
                        &out_tx,
                        ErrorCode::BadMessage,
                        "bad public key encoding",
                        false,
                    );
                    break;
                };
                if !auth::valid_public_key(&spki) {
                    send_error(&out_tx, ErrorCode::BadMessage, "bad public key", false);
                    break;
                }
                let result = {
                    let mut inner = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                    let Some(window) = inner.pairing.as_mut() else {
                        drop(inner);
                        send_error(
                            &out_tx,
                            ErrorCode::PairingClosed,
                            "pairing is closed",
                            false,
                        );
                        break;
                    };
                    let result = window.verify(&code, Instant::now());
                    if result == PairingResult::Ok {
                        let (tx, rx) = tokio::sync::oneshot::channel();
                        inner.pending_pair = Some(PendingPair {
                            device_name: device_name.clone(),
                            public_key: spki,
                            response: Some(tx),
                        });
                        drop(inner);
                        pair_decision = Some(rx);
                        pairing_open = false;
                        tracing::info!(device = %device_name, "pairing request");
                        send_text(&out_tx, &Message::PairPending {});
                        continue;
                    }
                    result
                };
                let (code, text) = match result {
                    PairingResult::Wrong => (ErrorCode::BadCode, "wrong pairing code"),
                    PairingResult::Closed | PairingResult::Expired => {
                        (ErrorCode::PairingClosed, "pairing is closed")
                    }
                    PairingResult::Ok => unreachable!(),
                };
                send_error(&out_tx, code, text, false);
                break;
            }
            Message::AuthBegin { device_id } => {
                let device = {
                    let inner = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                    inner.allowlist.find(&device_id).cloned()
                };
                let Some(device) = device else {
                    tracing::warn!("auth begin from unknown device");
                    send_error(&out_tx, ErrorCode::NotPaired, "device is not paired", false);
                    break;
                };
                let key_fingerprint = public_key_fingerprint(&device.public_key);
                let now = now_secs();
                let locked = {
                    let inner = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                    inner
                        .lockout
                        .check(&key_fingerprint, now)
                        .and_then(|_| inner.lockout.check(&ip_key, now))
                };
                if locked.is_err() {
                    send_error(&out_tx, ErrorCode::LockedOut, "locked out", true);
                    break;
                }
                let now = Instant::now();
                let nonce = {
                    let mut store = auth::NonceStore::new();
                    store.issue(now)
                };
                authenticating = Some(PendingAuth {
                    device_id,
                    key_fingerprint,
                    ip_key: ip_key.clone(),
                    nonce: nonce.clone(),
                    expires_at: now + std::time::Duration::from_secs(auth::NONCE_TTL_SECS),
                });
                send_text(&out_tx, &Message::AuthChallenge { nonce });
            }
            Message::AuthProof { signature } => {
                let Some(pending) = authenticating.take() else {
                    send_error(&out_tx, ErrorCode::BadMessage, "no auth in progress", false);
                    break;
                };
                if Instant::now() > pending.expires_at {
                    send_error(&out_tx, ErrorCode::AuthFailed, "challenge expired", false);
                    break;
                }
                let device = {
                    let inner = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                    inner.allowlist.find(&pending.device_id).cloned()
                };
                let signature_der = URL_SAFE_NO_PAD
                    .decode(signature.as_bytes())
                    .unwrap_or_default();
                let valid = device.as_ref().is_some_and(|device| {
                    auth::verify_proof(&pending.nonce, &device.public_key, &signature_der)
                });
                let now = now_secs();
                if !valid {
                    let locked = {
                        let mut inner = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                        let key_result =
                            inner.lockout.record_failure(&pending.key_fingerprint, now);
                        let ip_result = inner.lockout.record_failure(&pending.ip_key, now);
                        let _ = inner.lockout.save(&state.state_dir.join("lockout.json"));
                        key_result.is_err() || ip_result.is_err()
                    };
                    if locked {
                        tracing::warn!(device_id = %pending.device_id.chars().take(8).collect::<String>(), "auth lockout");
                        send_error(&out_tx, ErrorCode::LockedOut, "locked out", true);
                    } else {
                        tracing::warn!(device_id = %pending.device_id.chars().take(8).collect::<String>(), "auth failed");
                        send_error(&out_tx, ErrorCode::AuthFailed, "bad signature", false);
                    }
                    break;
                }
                let device_name = device
                    .as_ref()
                    .map(|device| device.device_name.clone())
                    .unwrap_or_else(|| "phone".to_owned());
                // Grace period: let a dropping session finish cleanup before
                // rejecting a fast reconnect with session_busy.
                let grace_deadline = Instant::now() + std::time::Duration::from_secs(5);
                while Instant::now() < grace_deadline {
                    let busy = state
                        .inner
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .active_session;
                    if !busy {
                        break;
                    }
                    tokio::time::sleep(std::time::Duration::from_millis(100)).await;
                }
                let (session_id, disconnect_signal) = {
                    let mut inner = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                    inner.lockout.record_success(&pending.key_fingerprint);
                    inner.lockout.record_success(&pending.ip_key);
                    let _ = inner.lockout.save(&state.state_dir.join("lockout.json"));
                    if inner.active_session {
                        drop(inner);
                        send_error(
                            &out_tx,
                            ErrorCode::SessionBusy,
                            "session already active",
                            true,
                        );
                        break;
                    }
                    inner.active_session = true;
                    let (tx, rx) = tokio::sync::oneshot::channel();
                    inner.disconnect_tx = Some(tx);
                    inner.active = Some(ActiveSession {
                        device_name: device_name.clone(),
                        device_id_prefix: pending.device_id.chars().take(8).collect(),
                        fps: video_fps,
                        bitrate_kbps: video_bitrate,
                        started_at: Instant::now(),
                    });
                    (format!("sess_{}", &auth::generate_device_id()[..16]), rx)
                };
                disconnect_rx = Some(disconnect_signal);
                tracing::info!(device = %device_name, device_id = %pending.device_id.chars().take(8).collect::<String>(), "session start");
                session.authenticated();
                authenticated = true;
                send_text(&out_tx, &Message::AuthOk { session_id });
                let portal_result = tokio::select! {
                    result = tokio::time::timeout(
                        std::time::Duration::from_secs(120),
                        portal::start_with_token(&state.token_path),
                    ) => match result {
                        Ok(result) => result,
                        Err(_) => Err(anyhow!("portal start timed out")),
                    },
                    _ = async {
                        match disconnect_rx.as_mut() {
                            Some(receiver) => { let _ = receiver.await; }
                            None => std::future::pending::<()>().await,
                        }
                    } => {
                        tracing::info!("disconnect requested while portal was starting");
                        send_text(
                            &out_tx,
                            &Message::SessionEnd {
                                reason: "desktop disconnected".to_owned(),
                            },
                        );
                        break;
                    }
                };
                match portal_result {
                    Ok(portal) => {
                        match start_video(&state, &out_tx, &portal, video_fps, video_bitrate).await {
                            Ok(mut handle) => {
                                video_done = handle.take_done();
                                video = Some(handle);
                                portal_session = Some(portal);
                                inhibitor = match crate::inhibitor::IdleInhibitor::acquire().await {
                                    Ok(inhibitor) => Some(inhibitor),
                                    Err(error) => {
                                        tracing::warn!(%error, "idle inhibitor unavailable");
                                        None
                                    }
                                };
                            }
                            Err(error) => {
                                let mut inner =
                                    state.inner.lock().unwrap_or_else(|e| e.into_inner());
                                inner.end_active();
                                drop(inner);
                                send_error(
                                    &out_tx,
                                    ErrorCode::PortalUnavailable,
                                    &error.to_string(),
                                    true,
                                );
                                break;
                            }
                        }
                    }
                    Err(error) => {
                        let mut inner = state.inner.lock().unwrap_or_else(|e| e.into_inner());
                        inner.end_active();
                        drop(inner);
                        send_error(
                            &out_tx,
                            ErrorCode::PortalUnavailable,
                            &error.to_string(),
                            true,
                        );
                        break;
                    }
                }
            }
            Message::QualityRequest {
                fps,
                bitrate_kbps,
            } => {
                if let Some(portal) = portal_session.as_ref() {
                    if fps != video_fps || bitrate_kbps != video_bitrate {
                        video_done = None;
                        if let Some(old) = video.take() {
                            old.stop().await;
                        }
                        match start_video(&state, &out_tx, portal, fps, bitrate_kbps).await {
                            Ok(mut handle) => {
                                video_done = handle.take_done();
                                video = Some(handle);
                                video_fps = fps;
                                video_bitrate = bitrate_kbps;
                                let mut inner =
                                    state.inner.lock().unwrap_or_else(|e| e.into_inner());
                                if let Some(active) = inner.active.as_mut() {
                                    active.fps = fps;
                                    active.bitrate_kbps = bitrate_kbps;
                                }
                            }
                            Err(error) => {
                                tracing::warn!(%error, "quality restart failed");
                            }
                        }
                    }
                }
            }
            Message::StatsReport {
                decoded_fps,
                p95_frame_ms,
                dropped_frames,
            } => {
                tracing::info!(
                    decoded_fps,
                    p95_frame_ms,
                    dropped_frames,
                    "stats report"
                );
            }
            Message::Ping { ts } => send_text(&out_tx, &Message::Pong { ts }),
            Message::SessionEnd { reason } => {
                tracing::info!(%reason, "phone ended session");
                break;
            }
            _ => {}
        }
    }

    if let Some(video) = video.take() {
        video.stop().await;
    }
    if let Some(portal) = portal_session.as_ref() {
        input.release_all(portal).await;
    }
    drop(portal_session);
    if pair_decision.is_some() {
        let pending = state
            .inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pending_pair
            .take();
        drop(pending);
    }
    drop(inhibitor);
    if authenticated {
        tracing::info!("session end");
        let mut inner = state.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.end_active();
    }
    drop(out_tx);
    if tokio::time::timeout(std::time::Duration::from_millis(500), &mut send_task)
        .await
        .is_err()
    {
        send_task.abort();
    }
}

fn spawn_control_socket(path: PathBuf, state: AppState) -> Result<()> {
    use std::os::unix::fs::{FileTypeExt, PermissionsExt};
    if let Some(parent) = path.parent() {
        ensure_private_dir(parent)?;
    }
    match std::fs::symlink_metadata(&path) {
        Ok(meta) if meta.file_type().is_socket() => {
            let _ = std::fs::remove_file(&path);
        }
        Ok(_) => bail!("control socket path {} is not a socket", path.display()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => return Err(error.into()),
    }
    let listener = tokio::net::UnixListener::bind(&path)
        .with_context(|| format!("bind control socket {}", path.display()))?;
    std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    tracing::info!(control = %path.display(), "control socket ready");
    tokio::spawn(async move {
        loop {
            match listener.accept().await {
                Ok((stream, _)) => {
                    let state = state.clone();
                    tokio::spawn(async move {
                        if let Err(error) = handle_control(stream, state).await {
                            tracing::warn!(%error, "control connection failed");
                        }
                    });
                }
                Err(error) => tracing::warn!(%error, "control accept failed"),
            }
        }
    });
    Ok(())
}

async fn handle_control(stream: tokio::net::UnixStream, state: AppState) -> Result<()> {
    use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
    let (reader, mut writer) = stream.into_split();
    let mut reader = BufReader::new(reader);
    let mut line: Vec<u8> = Vec::with_capacity(256);
    let mut too_large = false;
    let read = tokio::time::timeout(std::time::Duration::from_secs(5), async {
        loop {
            let buf = reader.fill_buf().await?;
            if buf.is_empty() {
                return Ok::<(), std::io::Error>(());
            }
            let newline = buf.iter().position(|&byte| byte == b'\n');
            let take = newline.map(|index| index + 1).unwrap_or(buf.len());
            if line.len() + take > 4096 {
                too_large = true;
                return Ok(());
            }
            line.extend_from_slice(&buf[..take]);
            reader.consume(take);
            if newline.is_some() {
                return Ok(());
            }
        }
    })
    .await;
    if too_large {
        let mut text = serde_json::json!({"ok": false, "error": "request too large"}).to_string();
        text.push('\n');
        let _ = writer.write_all(text.as_bytes()).await;
        return Ok(());
    }
    if !matches!(read, Ok(Ok(()))) || line.is_empty() {
        return Ok(());
    }
    let line = String::from_utf8_lossy(&line);
    let reply = match serde_json::from_str::<serde_json::Value>(line.trim()) {
        Ok(request) => match request.get("cmd").and_then(|value| value.as_str()) {
            Some("status") => control_status(&state),
            Some("disconnect") => control_disconnect(&state),
            Some("pair.start") => control_pair_start(&state),
            Some("pair.allow") => control_pair_answer(&state, true),
            Some("pair.deny") => control_pair_answer(&state, false),
            Some("pair.cancel") => control_pair_cancel(&state),
            Some("devices.unpair") => control_unpair(&state, &request),
            _ => serde_json::json!({"ok": false, "error": "unknown command"}),
        },
        Err(_) => serde_json::json!({"ok": false, "error": "bad json"}),
    };
    let mut text = serde_json::to_string(&reply)?;
    text.push('\n');
    writer.write_all(text.as_bytes()).await?;
    writer.flush().await?;
    Ok(())
}

fn control_status(state: &AppState) -> serde_json::Value {
    let inner = state.inner.lock().unwrap_or_else(|e| e.into_inner());
    let now = Instant::now();
    let pairing_open = inner
        .pairing
        .as_ref()
        .is_some_and(|window| window.active(now));
    let pairing = if let Some(window) = inner.pairing.as_ref().filter(|w| w.active(now)) {
        serde_json::json!({
            "open": true,
            "code": window.code(),
            "fingerprint_prefix": state.fingerprint_prefix,
            "host": state.pair_host,
            "port": state.listen.port(),
            "expires_in_s": window.expires_in(now).unwrap_or(0),
        })
    } else if let Some(pending) = inner.pending_pair.as_ref() {
        serde_json::json!({
            "open": false,
            "request": true,
            "device_name": pending.device_name,
        })
    } else {
        serde_json::Value::Null
    };
    let state_name = if inner.active_session {
        "active"
    } else if pairing_open || inner.pending_pair.is_some() {
        "pairing"
    } else {
        "idle"
    };
    let devices: Vec<serde_json::Value> = inner
        .allowlist
        .devices()
        .iter()
        .map(|device| {
            serde_json::json!({
                "device_id_prefix": device.device_id.chars().take(8).collect::<String>(),
                "device_name": device.device_name,
                "added_at": device.added_at,
            })
        })
        .collect();
    let session = inner.active.as_ref().map(|active| {
        serde_json::json!({
            "device_name": active.device_name,
            "device_id_prefix": active.device_id_prefix,
            "fps": active.fps,
            "bitrate_kbps": active.bitrate_kbps,
            "duration_s": active.started_at.elapsed().as_secs(),
        })
    });
    serde_json::json!({
        "ok": true,
        "state": state_name,
        "network_path": state.network_path,
        "listen": state.listen.to_string(),
        "fingerprint_prefix": state.fingerprint_prefix,
        "pairing": pairing,
        "devices": devices,
        "session": session,
    })
}

fn control_pair_start(state: &AppState) -> serde_json::Value {
    let mut inner = state.inner.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(mut pending) = inner.pending_pair.take() {
        if let Some(response) = pending.response.take() {
            let _ = response.send(false);
        }
    }
    let window = PairingWindow::new(Instant::now());
    tracing::info!("pairing window opened via control");
    let now = Instant::now();
    let reply = serde_json::json!({
        "ok": true,
        "code": window.code(),
        "fingerprint_prefix": state.fingerprint_prefix,
        "host": state.pair_host,
        "port": state.listen.port(),
        "expires_in_s": window.expires_in(now).unwrap_or(0),
    });
    inner.pairing = Some(window);
    reply
}

fn control_pair_answer(state: &AppState, allow: bool) -> serde_json::Value {
    let response = state
        .inner
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .pending_pair
        .as_mut()
        .and_then(|pending| pending.response.take());
    match response {
        Some(response) => {
            let _ = response.send(allow);
            serde_json::json!({"ok": true})
        }
        None => serde_json::json!({"ok": false, "error": "no pairing request"}),
    }
}

fn control_unpair(state: &AppState, request: &serde_json::Value) -> serde_json::Value {
    let prefix = request
        .get("device_id")
        .and_then(|value| value.as_str())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if prefix.len() < 4 || !prefix.chars().all(|c| c.is_ascii_hexdigit()) {
        return serde_json::json!({"ok": false, "error": "give at least 4 hex characters of the device id"});
    }
    let mut inner = state.inner.lock().unwrap_or_else(|e| e.into_inner());
    let matches: Vec<String> = inner
        .allowlist
        .devices()
        .iter()
        .filter(|device| device.device_id.starts_with(&prefix))
        .map(|device| device.device_id.clone())
        .collect();
    if matches.is_empty() {
        return serde_json::json!({"ok": false, "error": "no matching device"});
    }
    if matches.len() > 1 {
        return serde_json::json!({"ok": false, "error": "device id prefix is ambiguous"});
    }
    let device_id = matches[0].clone();
    let name = inner
        .allowlist
        .find(&device_id)
        .map(|device| device.device_name.clone())
        .unwrap_or_default();
    inner.allowlist.remove(&device_id);
    if let Err(error) = inner.allowlist.save(&state.state_dir.join("allowlist.json")) {
        return serde_json::json!({"ok": false, "error": error.to_string()});
    }
    let active_matches = inner
        .active
        .as_ref()
        .is_some_and(|active| device_id.starts_with(&active.device_id_prefix));
    if active_matches {
        if let Some(tx) = inner.disconnect_tx.take() {
            let _ = tx.send(());
        }
    }
    tracing::info!(device = %name, device_id = %device_id.chars().take(8).collect::<String>(), "device unpaired");
    serde_json::json!({
        "ok": true,
        "device_name": name,
        "device_id_prefix": device_id.chars().take(8).collect::<String>(),
    })
}

fn control_pair_cancel(state: &AppState) -> serde_json::Value {
    let mut inner = state.inner.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(mut pending) = inner.pending_pair.take() {
        if let Some(response) = pending.response.take() {
            let _ = response.send(false);
        }
    }
    if let Some(window) = inner.pairing.as_mut() {
        window.cancel();
    }
    tracing::info!("pairing cancelled");
    serde_json::json!({"ok": true})
}

fn control_disconnect(state: &AppState) -> serde_json::Value {
    let mut inner = state.inner.lock().unwrap_or_else(|e| e.into_inner());
    match inner.disconnect_tx.take() {
        Some(tx) => {
            tracing::info!("disconnect requested via control");
            let _ = tx.send(());
            serde_json::json!({"ok": true})
        }
        None => serde_json::json!({"ok": false, "error": "no active session"}),
    }
}

async fn start_video(
    state: &AppState,
    out_tx: &Sender<Outbound>,
    portal_session: &PortalSession,
    fps: u32,
    bitrate_kbps: u32,
) -> Result<VideoHandle> {
    let (width, height) =
        capture::fit_box(portal_session.logical_width, portal_session.logical_height);
    let keyframe_interval = fps.saturating_mul(2).max(1);
    let encoder = std::env::var("PIPIT_ENCODER")
        .ok()
        .and_then(|value| Encoder::parse(value.trim()).ok())
        .unwrap_or(Encoder::NvH264);
    tracing::info!(encoder = encoder.name(), "video encoder selected");
    let spec = CaptureSpec {
        width,
        height,
        fps,
        bitrate_kbps,
        seconds: state.video_seconds,
        encoder,
    };
    send_text(
        out_tx,
        &Message::VideoConfig {
            codec: "h264".into(),
            width,
            height,
            fps,
            bitrate_kbps,
            logical_width: portal_session.logical_width,
            logical_height: portal_session.logical_height,
            keyframe_interval,
        },
    );

    let (config_tx, mut config_rx) = tokio::sync::mpsc::unbounded_channel::<(u32, u32)>();
    let config_out = out_tx.clone();
    let logical_width = portal_session.logical_width;
    let logical_height = portal_session.logical_height;
    tokio::spawn(async move {
        while let Some((new_width, new_height)) = config_rx.recv().await {
            tracing::info!(width = new_width, height = new_height, "resolution changed");
            send_text(
                &config_out,
                &Message::VideoConfig {
                    codec: "h264".into(),
                    width: new_width,
                    height: new_height,
                    fps,
                    bitrate_kbps,
                    logical_width,
                    logical_height,
                    keyframe_interval,
                },
            );
        }
    });

    let queue = LatestQueue::new(2);
    let writer_queue = Arc::clone(&queue);
    let writer_tx = out_tx.clone();
    std::thread::spawn(move || {
        while let Some(frame) = writer_queue.pop() {
            let Ok(chunks) = encoder::packetize(frame.id, frame.flags, &frame.payload) else {
                continue;
            };
            for chunk in chunks {
                let Ok(bytes) = encoder::encode_chunk(&chunk) else {
                    continue;
                };
                if writer_tx.try_send(Outbound::Binary(bytes)).is_err() {
                    writer_queue.close();
                    return;
                }
            }
        }
    });

    let capture_queue = Arc::clone(&queue);
    let fd = {
        use std::os::fd::AsRawFd;
        portal_session.fd.as_raw_fd()
    };
    let node_id = portal_session.node_id;
    let capture_spec = spec.clone();
    let capture_handle = tokio::task::spawn_blocking(move || {
        capture::capture(fd, node_id, &capture_spec, capture_queue, Some(config_tx))
    });
    let wrapper_queue = Arc::clone(&queue);
    let (done_tx, done_rx) = tokio::sync::oneshot::channel::<Result<(), String>>();
    let capture = tokio::spawn(async move {
        let result = match capture_handle.await {
            Ok(Ok(_stats)) => Ok(()),
            Ok(Err(error)) => Err(error.to_string()),
            Err(error) => Err(format!("capture task failed: {error}")),
        };
        wrapper_queue.close();
        let _ = done_tx.send(result);
    });
    Ok(VideoHandle {
        queue,
        capture,
        done: Some(done_rx),
    })
}

#[cfg(test)]
mod security_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn private_dir_rejects_shared_tmp() {
        assert!(ensure_private_dir(Path::new("/tmp")).is_err());
    }

    #[test]
    fn private_dir_creates_and_tightens_owned_dir() {
        let dir = std::env::temp_dir().join(format!("pipit-priv-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        ensure_private_dir(&dir).unwrap();
        assert_eq!(
            std::fs::metadata(&dir).unwrap().permissions().mode() & 0o777,
            0o700
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
