use std::fmt::Write as _;
use std::io::Write as _;

use std::path::PathBuf;

use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand};
use pipitd::control;
use serde_json::json;

#[derive(Parser)]
#[command(name = "pipit", version, about = "Pipit remote desktop CLI")]
struct Cli {
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Show agent state, network path, devices, and active session.
    Status,
    /// End the active phone session.
    Disconnect,
    /// Open a new 5-minute pairing window and print the pairing details.
    Pair,
    /// Allow the waiting phone pairing request.
    Allow,
    /// Deny the waiting phone pairing request.
    Deny,
    /// Remove a paired device by at least 4 hex characters of its device id.
    Unpair { prefix: String },
    /// Open the Pipit desktop window.
    Ui,
    /// Show recent agent logs from journald.
    Logs,
}

#[tokio::main]
async fn main() -> Result<()> {
    match Cli::parse().command {
        Command::Status => {
            let reply = control::send(&json!({"cmd": "status"})).await?;
            if reply.get("ok").and_then(|v| v.as_bool()) != Some(true) {
                bail!(
                    "{}",
                    reply
                        .get("error")
                        .and_then(|v| v.as_str())
                        .unwrap_or("status failed")
                );
            }
            let mut out = String::new();
            let _ = writeln!(out, "state={}", reply["state"].as_str().unwrap_or("unknown"));
            let _ = writeln!(
                out,
                "network={}",
                reply["network_path"].as_str().unwrap_or("unknown")
            );
            let _ = writeln!(out, "listen={}", reply["listen"].as_str().unwrap_or("unknown"));
            let _ = writeln!(
                out,
                "fingerprint={}",
                reply["fingerprint_prefix"].as_str().unwrap_or("unknown")
            );
            if let Some(pairing) = reply.get("pairing").and_then(|v| v.as_object()) {
                if pairing.get("open").and_then(|v| v.as_bool()) == Some(true) {
                    let _ = writeln!(out, "pairing=open");
                    let _ = writeln!(
                        out,
                        "pairing_host={}",
                        pairing["host"].as_str().unwrap_or("")
                    );
                    let _ = writeln!(out, "pairing_port={}", pairing["port"]);
                    let _ = writeln!(
                        out,
                        "pairing_code={}",
                        pairing["code"].as_str().unwrap_or("")
                    );
                    let _ = writeln!(
                        out,
                        "pairing_fingerprint={}",
                        pairing["fingerprint_prefix"].as_str().unwrap_or("")
                    );
                    let _ = writeln!(
                        out,
                        "pairing_expires_s={}",
                        pairing["expires_in_s"]
                    );
                } else if pairing.get("request").and_then(|v| v.as_bool()) == Some(true) {
                    let _ = writeln!(out, "pairing=request");
                    let _ = writeln!(
                        out,
                        "pairing_device={}",
                        pairing["device_name"].as_str().unwrap_or("phone")
                    );
                }
            } else {
                let _ = writeln!(out, "pairing=closed");
            }
            let devices = reply["devices"].as_array().cloned().unwrap_or_default();
            if devices.is_empty() {
                let _ = writeln!(out, "devices=none");
            }
            for device in devices {
                let _ = writeln!(
                    out,
                    "device={} ({})",
                    device["device_name"].as_str().unwrap_or("phone"),
                    device["device_id_prefix"].as_str().unwrap_or("")
                );
            }
            match reply.get("session").and_then(|v| v.as_object()) {
                Some(session) => {
                    let _ = writeln!(out, "session=active");
                    let _ = writeln!(
                        out,
                        "device_name={}",
                        session["device_name"].as_str().unwrap_or("phone")
                    );
                    let _ = writeln!(out, "fps={}", session["fps"]);
                    let _ = writeln!(out, "bitrate_kbps={}", session["bitrate_kbps"]);
                    let _ = writeln!(out, "duration_s={}", session["duration_s"]);
                }
                None => {
                    let _ = writeln!(out, "session=idle");
                }
            }
            let _ = std::io::stdout().write_all(out.as_bytes());
        }
        Command::Pair => {
            let reply = control::send(&json!({"cmd": "pair.start"})).await?;
            if reply.get("ok").and_then(|v| v.as_bool()) != Some(true) {
                bail!(
                    "{}",
                    reply
                        .get("error")
                        .and_then(|v| v.as_str())
                        .unwrap_or("pairing failed to open")
                );
            }
            let mut out = String::new();
            let _ = writeln!(out, "pairing=open");
            let _ = writeln!(out, "host={}", reply["host"].as_str().unwrap_or(""));
            let _ = writeln!(out, "port={}", reply["port"]);
            let _ = writeln!(out, "code={}", reply["code"].as_str().unwrap_or(""));
            let _ = writeln!(
                out,
                "fingerprint={}",
                reply["fingerprint_prefix"].as_str().unwrap_or("")
            );
            let _ = writeln!(out, "expires_in_s={}", reply["expires_in_s"]);
            let uri = control::pair_uri(
                reply["host"].as_str().unwrap_or(""),
                reply["port"].as_u64().unwrap_or(8443) as u16,
                reply["code"].as_str().unwrap_or(""),
                reply["fingerprint_prefix"].as_str().unwrap_or(""),
            );
            let _ = writeln!(out, "uri={uri}");
            if let Ok(code) = qrcode::QrCode::new(uri.as_bytes()) {
                let qr = code
                    .render::<qrcode::render::unicode::Dense1x2>()
                    .quiet_zone(true)
                    .build();
                let _ = writeln!(out, "{qr}");
            }
            let _ = std::io::stdout().write_all(out.as_bytes());
        }
        Command::Allow => {
            let reply = control::send(&json!({"cmd": "pair.allow"})).await?;
            if reply.get("ok").and_then(|v| v.as_bool()) == Some(true) {
                let _ = std::io::stdout().write_all(b"pairing allowed\n");
            } else {
                bail!(
                    "{}",
                    reply
                        .get("error")
                        .and_then(|v| v.as_str())
                        .unwrap_or("allow failed")
                );
            }
        }
        Command::Deny => {
            let reply = control::send(&json!({"cmd": "pair.deny"})).await?;
            if reply.get("ok").and_then(|v| v.as_bool()) == Some(true) {
                let _ = std::io::stdout().write_all(b"pairing denied\n");
            } else {
                bail!(
                    "{}",
                    reply
                        .get("error")
                        .and_then(|v| v.as_str())
                        .unwrap_or("deny failed")
                );
            }
        }
        Command::Unpair { prefix } => {
            let reply = control::send(&json!({"cmd": "devices.unpair", "device_id": prefix})).await?;
            if reply.get("ok").and_then(|v| v.as_bool()) == Some(true) {
                let mut out = String::new();
                let _ = writeln!(
                    out,
                    "unpaired {} ({})",
                    reply["device_name"].as_str().unwrap_or("phone"),
                    reply["device_id_prefix"].as_str().unwrap_or("")
                );
                let _ = std::io::stdout().write_all(out.as_bytes());
            } else {
                bail!(
                    "{}",
                    reply
                        .get("error")
                        .and_then(|v| v.as_str())
                        .unwrap_or("unpair failed")
                );
            }
        }
        Command::Ui => {
            let local = std::env::current_exe()
                .ok()
                .and_then(|exe| exe.parent().map(|dir| dir.join("pipit-ui")))
                .filter(|path| path.exists());
            let ui = match std::env::var_os("PIPIT_UI_BIN") {
                Some(path) => PathBuf::from(path),
                None => local.unwrap_or_else(|| PathBuf::from("pipit-ui")),
            };
            std::process::Command::new(&ui)
                .spawn()
                .with_context(|| format!("start {} (build desktop/ or install pipit-ui)", ui.display()))?;
        }
        Command::Logs => {
            let status = std::process::Command::new("journalctl")
                .args(["--user", "-u", "pipit.service", "-n", "100", "--no-pager"])
                .status()
                .context("run journalctl")?;
            if !status.success() {
                bail!("journalctl exited with {status}");
            }
        }
        Command::Disconnect => {
            let reply = control::send(&json!({"cmd": "disconnect"})).await?;
            if reply.get("ok").and_then(|v| v.as_bool()) == Some(true) {
                let _ = std::io::stdout().write_all(b"session disconnected\n");
            } else {
                bail!(
                    "{}",
                    reply
                        .get("error")
                        .and_then(|v| v.as_str())
                        .unwrap_or("disconnect failed")
                );
            }
        }
    }
    Ok(())
}
