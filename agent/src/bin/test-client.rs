use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, Result, anyhow, bail};
use clap::Parser;
use futures_util::{SinkExt, StreamExt};
use p256::ecdsa::SigningKey;
use rand::{RngExt, rng};
use serde::{Deserialize, Serialize};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message as WsMessage;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::{
    Connector, MaybeTlsStream, WebSocketStream, connect_async_tls_with_config,
};

use pipitd::auth;
use pipitd::encoder;
use pipitd::protocol::Message;
use pipitd::tls;

#[derive(Parser)]
#[command(name = "test-client", about = "Pipit S3 desktop test client")]
struct Cli {
    #[arg(long, default_value = "127.0.0.1")]
    host: String,
    #[arg(long, default_value_t = 8443)]
    port: u16,
    #[arg(long)]
    fingerprint: String,
    #[arg(long)]
    code: Option<String>,
    #[arg(long, default_value = "pair")]
    mode: String,
    #[arg(long, default_value = "iQOO 13")]
    device_name: String,
    #[arg(long, default_value = "/tmp/pipit-client-state.json")]
    client_state: PathBuf,
    #[arg(long, default_value = "/tmp/pipit-client-video.h264")]
    out: PathBuf,
    #[arg(long, default_value_t = 5)]
    seconds: u64,
    #[arg(long)]
    wrong_pin: bool,
    #[arg(long)]
    bad_code: bool,
    #[arg(long)]
    bad_signature: bool,
    #[arg(long)]
    replay: bool,
    #[arg(long)]
    wrong_version: bool,
    #[arg(long)]
    input_demo: bool,
    #[arg(long)]
    quality_test: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct ClientState {
    device_id: String,
    key_hex: String,
    fingerprint: String,
}

type Ws = WebSocketStream<MaybeTlsStream<TcpStream>>;

fn save_state(path: &Path, state: &ClientState) -> Result<()> {
    if let Some(parent) = path.parent() {
        if !parent.exists() {
            fs::create_dir_all(parent)?;
            fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
        }
    }
    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(serde_json::to_vec_pretty(state)?.as_slice())?;
    file.sync_all()?;
    Ok(())
}

async fn send(ws: &mut Ws, message: &Message) -> Result<()> {
    let text = message.to_json_text()?;
    ws.send(WsMessage::Text(text.into()))
        .await
        .context("send websocket text")?;
    Ok(())
}

async fn recv(ws: &mut Ws) -> Result<Message> {
    loop {
        let Some(frame) = ws.next().await else {
            bail!("server closed the connection");
        };
        let frame = frame.context("receive websocket frame")?;
        match frame {
            WsMessage::Text(text) => return Ok(Message::from_json_text(text.as_str())?),
            WsMessage::Close(_) => bail!("server closed the connection"),
            WsMessage::Binary(_) => continue,
            _ => continue,
        }
    }
}

async fn connect(cli: &Cli) -> Result<Ws> {
    let fingerprint = if cli.wrong_pin {
        "00".repeat(32)
    } else {
        cli.fingerprint
            .chars()
            .filter(|c| c.is_ascii_hexdigit())
            .collect()
    };
    let config = tls::pinned_client_config(&fingerprint)?;
    let url = format!("wss://{}:{}/ws", cli.host, cli.port);
    let request = url.into_client_request()?;
    let connector = Connector::Rustls(Arc::new(config));
    let (ws, _) = connect_async_tls_with_config(request, None, true, Some(connector))
        .await
        .map_err(|error| anyhow!("TLS connect failed: {error}"))?;
    Ok(ws)
}

fn print_error(message: &Message) {
    if let Message::Error {
        code,
        message,
        retryable,
    } = message
    {
        println!("error code={code:?} message={message} retryable={retryable}");
    }
}

async fn handshake(cli: &Cli, ws: &mut Ws) -> Result<()> {
    if cli.wrong_version {
        send(
            ws,
            &Message::Hello {
                v: 2,
                app_version: "test".into(),
            },
        )
        .await?;
        let reply = recv(ws).await?;
        print_error(&reply);
        return Ok(());
    }
    send(
        ws,
        &Message::Hello {
            v: 1,
            app_version: "test".into(),
        },
    )
    .await?;
    let reply = recv(ws).await?;
    match reply {
        Message::HelloOk { v, .. } if v == 1 => Ok(()),
        other => bail!("unexpected hello reply: {other:?}"),
    }
}

async fn press(ws: &mut Ws, key: u32) -> Result<()> {
    send(
        ws,
        &Message::InputKey {
            keycode: key,
            state: pipitd::protocol::PressState::Down,
        },
    )
    .await?;
    tokio::time::sleep(Duration::from_millis(50)).await;
    send(
        ws,
        &Message::InputKey {
            keycode: key,
            state: pipitd::protocol::PressState::Up,
        },
    )
    .await?;
    Ok(())
}

async fn input_demo(ws: &mut Ws) -> Result<()> {
    use pipitd::protocol::{Button, PressState};
    println!("input.demo start");
    send(
        ws,
        &Message::InputPointer {
            x: 0.315,
            y: 0.408,
        },
    )
    .await?;
    tokio::time::sleep(Duration::from_millis(300)).await;
    send(
        ws,
        &Message::InputButton {
            button: Button::Left,
            state: PressState::Down,
        },
    )
    .await?;
    tokio::time::sleep(Duration::from_millis(60)).await;
    send(
        ws,
        &Message::InputButton {
            button: Button::Left,
            state: PressState::Up,
        },
    )
    .await?;
    tokio::time::sleep(Duration::from_millis(400)).await;
    send(
        ws,
        &Message::InputPointer {
            x: 0.45,
            y: 0.50,
        },
    )
    .await?;
    tokio::time::sleep(Duration::from_millis(200)).await;
    send(
        ws,
        &Message::InputButton {
            button: Button::Right,
            state: PressState::Down,
        },
    )
    .await?;
    tokio::time::sleep(Duration::from_millis(60)).await;
    send(
        ws,
        &Message::InputButton {
            button: Button::Right,
            state: PressState::Up,
        },
    )
    .await?;
    tokio::time::sleep(Duration::from_millis(300)).await;
    send(
        ws,
        &Message::InputPointer {
            x: 0.50,
            y: 0.55,
        },
    )
    .await?;
    tokio::time::sleep(Duration::from_millis(200)).await;
    send(
        ws,
        &Message::InputScroll {
            dx: 0.0,
            dy: 1.0,
        },
    )
    .await?;
    tokio::time::sleep(Duration::from_millis(250)).await;
    send(
        ws,
        &Message::InputScroll {
            dx: 0.0,
            dy: -1.0,
        },
    )
    .await?;
    tokio::time::sleep(Duration::from_millis(250)).await;
    send(
        ws,
        &Message::InputScroll {
            dx: 1.0,
            dy: 0.0,
        },
    )
    .await?;
    tokio::time::sleep(Duration::from_millis(250)).await;
    send(
        ws,
        &Message::InputScroll {
            dx: -1.0,
            dy: 0.0,
        },
    )
    .await?;
    tokio::time::sleep(Duration::from_millis(250)).await;
    press(ws, 30).await?;
    tokio::time::sleep(Duration::from_millis(100)).await;
    send(
        ws,
        &Message::InputKey {
            keycode: 29,
            state: PressState::Down,
        },
    )
    .await?;
    tokio::time::sleep(Duration::from_millis(50)).await;
    press(ws, 25).await?;
    send(
        ws,
        &Message::InputKey {
            keycode: 29,
            state: PressState::Up,
        },
    )
    .await?;
    // Leave q held on purpose. Disconnecting must release it on the desktop.
    send(
        ws,
        &Message::InputKey {
            keycode: 16,
            state: PressState::Down,
        },
    )
    .await?;
    println!("input.demo done (q left held)");
    Ok(())
}

async fn pair(cli: &Cli, ws: &mut Ws) -> Result<()> {
    let mut key_bytes = [0u8; 32];
    rng().fill(&mut key_bytes);
    let signing_key = SigningKey::from_bytes(&key_bytes.into()).context("device key")?;
    let public_key = auth::public_key_der(&signing_key)?;
    let pubkey = base64_url(&public_key);
    let code = if cli.bad_code {
        "000000".to_owned()
    } else {
        cli.code
            .clone()
            .context("--code is required for pair mode")?
    };
    send(
        ws,
        &Message::PairBegin {
            code,
            device_name: cli.device_name.clone(),
            pubkey,
        },
    )
    .await?;
    let mut device_id = None;
    loop {
        let reply = recv(ws).await?;
        match reply {
            Message::PairPending {} => println!("pair.pending"),
            Message::PairResult {
                ok,
                device_id: id,
                reason,
            } => {
                println!("pair.result ok={ok} reason={reason:?}");
                if ok {
                    device_id = id;
                }
                break;
            }
            Message::Error { .. } => {
                print_error(&reply);
                return Ok(());
            }
            other => bail!("unexpected pair reply: {other:?}"),
        }
    }
    if let Some(device_id) = device_id {
        save_state(
            &cli.client_state,
            &ClientState {
                device_id,
                key_hex: hex(&key_bytes),
                fingerprint: cli.fingerprint.clone(),
            },
        )?;
        println!("saved client state to {}", cli.client_state.display());
    }
    Ok(())
}

async fn auth(cli: &Cli, ws: &mut Ws) -> Result<()> {
    let state: ClientState = serde_json::from_str(
        &fs::read_to_string(&cli.client_state)
            .with_context(|| format!("read {}", cli.client_state.display()))?,
    )?;
    let key_bytes: [u8; 32] = decode_hex(&state.key_hex)?
        .try_into()
        .map_err(|_| anyhow!("client key must be 32 bytes"))?;
    let signing_key = SigningKey::from_bytes(&key_bytes.into()).context("device key")?;
    send(
        ws,
        &Message::AuthBegin {
            device_id: state.device_id.clone(),
        },
    )
    .await?;
    let nonce = match recv(ws).await? {
        Message::AuthChallenge { nonce } => nonce,
        reply @ Message::Error { .. } => {
            print_error(&reply);
            return Ok(());
        }
        other => bail!("unexpected auth reply: {other:?}"),
    };
    let mut signature = auth::sign_proof(&signing_key, &nonce)?;
    if cli.bad_signature {
        signature[0] ^= 0xff;
    }
    let signature_b64 = base64_url(&signature);
    send(
        ws,
        &Message::AuthProof {
            signature: signature_b64.clone(),
        },
    )
    .await?;
    let reply = recv(ws).await?;
    match reply {
        Message::AuthOk { session_id } => println!("auth.ok session_id={session_id}"),
        reply @ Message::Error { .. } => {
            print_error(&reply);
            return Ok(());
        }
        other => bail!("unexpected auth proof reply: {other:?}"),
    }

    if cli.replay {
        send(
            ws,
            &Message::AuthProof {
                signature: signature_b64,
            },
        )
        .await?;
        loop {
            match recv(ws).await? {
                reply @ Message::Error { .. } => {
                    print_error(&reply);
                    return Ok(());
                }
                _ => continue,
            }
        }
    }

    let mut file = fs::File::create(&cli.out)?;
    let mut config_seen = false;
    let mut demo_done = false;
    let mut quality_sent = false;
    let loop_start = Instant::now();
    let mut chunks = 0u64;
    let mut frames = 0u64;
    let mut payload_bytes = 0u64;
    let deadline = Instant::now() + Duration::from_secs(cli.seconds);
    let mut pending_frame_id = None;
    loop {
        if cli.quality_test && config_seen && !quality_sent && loop_start.elapsed() >= Duration::from_secs(3) {
            quality_sent = true;
            send(
                ws,
                &Message::QualityRequest {
                    fps: 30,
                    bitrate_kbps: 5000,
                },
            )
            .await?;
            println!("quality.request sent");
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            break;
        }
        let Some(frame) = tokio::time::timeout(remaining, ws.next()).await.ok() else {
            break;
        };
        let Some(frame) = frame else {
            break;
        };
        let frame = frame?;
        match frame {
            WsMessage::Text(text) => {
                let message = Message::from_json_text(text.as_str())?;
                match message {
                    Message::VideoConfig { .. } => {
                        config_seen = true;
                        println!("video.config seen");
                        if cli.input_demo && !demo_done {
                            demo_done = true;
                            input_demo(ws).await?;
                        }
                    }
                    Message::Error { .. } => {
                        print_error(&message);
                        break;
                    }
                    Message::Ping { ts } => {
                        send(ws, &Message::Pong { ts }).await?;
                    }
                    _ => {}
                }
            }
            WsMessage::Binary(bytes) => {
                let chunk = encoder::decode_chunk(bytes.as_ref())?;
                if chunk.chunk_index == 0 {
                    pending_frame_id = Some(chunk.frame_id);
                }
                file.write_all(&chunk.payload)?;
                chunks += 1;
                payload_bytes += chunk.payload.len() as u64;
                if Some(chunk.frame_id) != pending_frame_id {
                    bail!("chunk from unexpected frame");
                }
                if chunk.chunk_index + 1 == chunk.chunk_count {
                    frames += 1;
                }
            }
            WsMessage::Close(_) => break,
            _ => {}
        }
    }
    file.flush()?;
    println!(
        "video config_seen={config_seen} frames={frames} chunks={chunks} payload_bytes={payload_bytes} out={}",
        cli.out.display()
    );
    let _ = send(
        ws,
        &Message::SessionEnd {
            reason: "test done".into(),
        },
    )
    .await;
    let _ = ws.close(None).await;
    Ok(())
}

fn base64_url(bytes: &[u8]) -> String {
    use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
    URL_SAFE_NO_PAD.encode(bytes)
}

fn hex(bytes: &[u8]) -> String {
    const TABLE: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(TABLE[(byte >> 4) as usize] as char);
        out.push(TABLE[(byte & 0x0f) as usize] as char);
    }
    out
}

fn decode_hex(text: &str) -> Result<Vec<u8>> {
    if text.len() % 2 != 0 {
        bail!("odd hex length");
    }
    (0..text.len())
        .step_by(2)
        .map(|index| {
            u8::from_str_radix(&text[index..index + 2], 16).map_err(|_| anyhow!("bad hex string"))
        })
        .collect()
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();
    let mut ws = match connect(&cli).await {
        Ok(ws) => ws,
        Err(error) if cli.wrong_pin => {
            println!("tls-error expected={error}");
            return Ok(());
        }
        Err(error) => return Err(error),
    };
    handshake(&cli, &mut ws).await?;
    if cli.wrong_version {
        return Ok(());
    }
    match cli.mode.as_str() {
        "pair" => pair(&cli, &mut ws).await?,
        "auth" => auth(&cli, &mut ws).await?,
        other => bail!("unknown mode: {other}"),
    }
    Ok(())
}
