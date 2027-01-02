use std::fs::File;
use std::io::Write;
use std::net::SocketAddr;
use std::os::fd::AsRawFd;
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, anyhow, bail};
use clap::{Parser, Subcommand};
use tracing_subscriber::EnvFilter;

use pipitd::capture::{self, CaptureSpec, Encoder};
use pipitd::config::Config;
use pipitd::encoder::{self, FrameChunk};
use pipitd::portal;
use pipitd::server::{self, ServerOptions};
use pipitd::sink;
use pipitd::tls;
use pipitd::video::{Frame, LatestQueue};

#[derive(Parser)]
#[command(name = "pipitd", version, about = "Pipit desktop agent")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Capture the portal stream and write H.264 to a file or local sink.
    VideoTest {
        #[arg(long, default_value_t = 10)]
        seconds: u64,
        #[arg(long, default_value_t = 15)]
        fps: u32,
        #[arg(long, default_value_t = 2500)]
        bitrate_kbps: u32,
        #[arg(long, default_value = "nvh264enc")]
        encoder: String,
        #[arg(long, default_value = "/tmp/pipit-video.h264")]
        out: PathBuf,
        #[arg(long)]
        sink: Option<PathBuf>,
        #[arg(long, default_value_t = 0)]
        slow_ms: u64,
        #[arg(long)]
        token_file: Option<PathBuf>,
    },
    /// Receive PIT1 chunks from video-test and write raw H.264.
    VideoSink {
        #[arg(long, default_value = "/tmp/pipit-video.sock")]
        socket: PathBuf,
        #[arg(long, default_value = "/tmp/pipit-sink.h264")]
        out: PathBuf,
        #[arg(long, default_value_t = 30)]
        seconds: u64,
    },
    /// Run the TLS WebSocket agent.
    Run {
        #[arg(long)]
        bind: Option<SocketAddr>,
        #[arg(long)]
        state_dir: Option<PathBuf>,
        #[arg(long)]
        token_file: Option<PathBuf>,
        #[arg(long)]
        pair_code: Option<String>,
        /// Stream duration in seconds. 0 means no limit.
        #[arg(long, default_value_t = 0)]
        video_seconds: u64,
    },
    /// Show or regenerate the desktop certificate.
    Cert {
        #[command(subcommand)]
        command: CertCommand,
    },
}

#[derive(Subcommand)]
enum CertCommand {
    Show {
        #[arg(long)]
        state_dir: Option<PathBuf>,
    },
    Regenerate {
        #[arg(long)]
        state_dir: Option<PathBuf>,
        #[arg(long)]
        yes: bool,
    },
}

fn default_state_dir() -> PathBuf {
    portal::default_token_path()
        .parent()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp/pipit-state"))
}

enum Target {
    File(File),
    Socket(UnixStream),
}

impl Target {
    fn send(&mut self, chunk: &FrameChunk) -> Result<()> {
        match self {
            Self::File(file) => {
                file.write_all(&chunk.payload)?;
                Ok(())
            }
            Self::Socket(stream) => sink::write_chunk(stream, chunk),
        }
    }

    fn flush(&mut self) -> Result<()> {
        match self {
            Self::File(file) => Ok(file.flush()?),
            Self::Socket(stream) => Ok(stream.flush()?),
        }
    }
}

fn send_frame(target: &mut Target, frame: Frame) -> Result<(u64, u64)> {
    let chunks = encoder::packetize(frame.id, frame.flags, &frame.payload)?;
    let mut payload_bytes = 0u64;
    for chunk in &chunks {
        target.send(chunk)?;
        payload_bytes += chunk.payload.len() as u64;
    }
    Ok((chunks.len() as u64, payload_bytes))
}


fn warm_gstreamer_registry() {
    let result = std::process::Command::new("gst-inspect-1.0")
        .arg("nvh264enc")
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status();
    match result {
        Ok(status) if status.success() => tracing::info!("GStreamer plugin registry ready"),
        Ok(status) => tracing::warn!(code = ?status.code(), "GStreamer registry warmup failed"),
        Err(error) => tracing::warn!(%error, "gst-inspect-1.0 not available"),
    }
}

fn tailscale_ipv4() -> Option<String> {
    let output = std::process::Command::new("tailscale")
        .args(["ip", "-4"])
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .map(str::to_owned)
}

async fn wait_for_session(config: &Config) -> Result<()> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(60);
    loop {
        let wayland = std::env::var("WAYLAND_DISPLAY")
            .map(|value| !value.is_empty())
            .unwrap_or(false);
        let kde = std::env::var("XDG_CURRENT_DESKTOP")
            .map(|value| value.to_ascii_uppercase().contains("KDE"))
            .unwrap_or(false);
        let network_ready = config.network.path != "tailscale" || tailscale_ipv4().is_some();
        if wayland && kde && network_ready {
            if let Ok(connection) = zbus::Connection::session().await {
                if let Ok(dbus) = zbus::fdo::DBusProxy::new(&connection).await {
                    if let Ok(name) = zbus::names::BusName::try_from("org.freedesktop.portal.Desktop") {
                        if let Ok(true) = dbus.name_has_owner(name).await {
                            return Ok(());
                        }
                    }
                }
            }
        }
        if tokio::time::Instant::now() >= deadline {
            bail!("graphical session, network, and portal are not ready after 60 s");
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

#[tokio::main]
async fn main() -> Result<()> {
    let filter = EnvFilter::builder()
        .with_default_directive(tracing::Level::INFO.into())
        .from_env_lossy();
    tracing_subscriber::fmt().with_env_filter(filter).init();

    match Cli::parse().command {
        Command::Run {
            bind,
            state_dir,
            token_file,
            pair_code,
            video_seconds,
        } => {
            warm_gstreamer_registry();
            capture::init()?;
            let config = Config::load(None)?;
            let bind = match bind {
                Some(bind) => bind,
                None => config.bind_addr()?,
            };
            wait_for_session(&config).await?;
            let state_dir = state_dir.unwrap_or_else(default_state_dir);
            let token_path = token_file.unwrap_or_else(|| state_dir.join("portal.token"));
            server::serve(ServerOptions {
                bind,
                state_dir,
                token_path,
                pair_code,
                video_seconds,
                network_path: config.network.path.clone(),
                pair_host: (!config.network.public_host.trim().is_empty())
                    .then(|| config.network.public_host.trim().to_owned()),
            })
            .await?;
        }
        Command::Cert { command } => {
            let state_dir = match &command {
                CertCommand::Show { state_dir } | CertCommand::Regenerate { state_dir, .. } => {
                    state_dir.clone().unwrap_or_else(default_state_dir)
                }
            };
            match command {
                CertCommand::Show { .. } => {
                    let identity = tls::load_or_create(
                        &state_dir,
                        &[],
                        &[std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)],
                    )?;
                    println!("fingerprint={}", identity.fingerprint_hex());
                    println!("prefix={}", identity.display_prefix());
                }
                CertCommand::Regenerate { yes, .. } => {
                    if !yes {
                        eprintln!("warning: the phone must pair again after regeneration");
                        eprintln!("run with --yes to replace the certificate");
                    } else {
                        let identity = tls::regenerate(
                            &state_dir,
                            &[],
                            &[std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)],
                        )?;
                        println!("fingerprint={}", identity.fingerprint_hex());
                        println!("prefix={}", identity.display_prefix());
                    }
                }
            }
        }
        Command::VideoSink {
            socket,
            out,
            seconds,
        } => {
            let stats = sink::run_sink(&socket, &out, seconds)?;
            println!(
                "sink frames={} chunks={} payload_bytes={} out={}",
                stats.frames,
                stats.chunks,
                stats.payload_bytes,
                out.display()
            );
        }
        Command::VideoTest {
            seconds,
            fps,
            bitrate_kbps,
            encoder,
            out,
            sink: sink_path,
            slow_ms,
            token_file,
        } => {
            let encoder = Encoder::parse(&encoder)?;
            let token_path = token_file.unwrap_or_else(portal::default_token_path);
            let session = portal::start_with_token(&token_path).await?;
            let (width, height) = capture::fit_box(session.logical_width, session.logical_height);
            let spec = CaptureSpec {
                width,
                height,
                fps,
                bitrate_kbps,
                seconds,
                encoder,
            };
            eprintln!(
                "portal: stream={} logical={}x{} output={}x{} encoder={} token={}",
                session.node_id,
                session.logical_width,
                session.logical_height,
                width,
                height,
                encoder.name(),
                if session.restore_token.is_some() {
                    "yes"
                } else {
                    "no"
                }
            );

            let queue = LatestQueue::new(2);
            let writer_queue = Arc::clone(&queue);
            let sink_path_for_writer = sink_path.clone();
            let out_for_writer = out.clone();
            let writer = std::thread::spawn(move || -> Result<sink::SinkStats> {
                let mut target = match sink_path_for_writer {
                    Some(path) => Target::Socket(sink::connect(&path)?),
                    None => Target::File(
                        File::create(&out_for_writer)
                            .with_context(|| format!("create {}", out_for_writer.display()))?,
                    ),
                };
                let mut stats = sink::SinkStats::default();
                while let Some(frame) = writer_queue.pop() {
                    let (chunks, payload_bytes) = send_frame(&mut target, frame)?;
                    stats.frames += 1;
                    stats.chunks += chunks;
                    stats.payload_bytes += payload_bytes;
                    if slow_ms > 0 {
                        std::thread::sleep(Duration::from_millis(slow_ms));
                    }
                }
                target.flush()?;
                Ok(stats)
            });

            let capture_queue = Arc::clone(&queue);
            let capture_stats = tokio::task::spawn_blocking(move || {
                let fd = session.fd.as_raw_fd();
                let result = capture::capture(fd, session.node_id, &spec, capture_queue, None);
                drop(session);
                result
            })
            .await
            .context("capture task panicked")??;

            queue.close();
            let writer_stats = writer
                .join()
                .map_err(|_| anyhow!("writer task panicked"))??;
            println!(
                "capture frames={} payload_bytes={} keyframe_requests={} dropped={} config_changes={}",
                capture_stats.frames,
                capture_stats.payload_bytes,
                capture_stats.keyframe_requests,
                queue.dropped(),
                capture_stats.config_changes
            );
            println!(
                "sink frames={} chunks={} payload_bytes={} out={}",
                writer_stats.frames,
                writer_stats.chunks,
                writer_stats.payload_bytes,
                sink_path
                    .map(|path| path.display().to_string())
                    .unwrap_or_else(|| out.display().to_string())
            );
        }
    }
    Ok(())
}
