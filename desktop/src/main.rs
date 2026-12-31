use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::time::Duration;

use serde_json::{Value, json};
use tauri::Manager;

fn socket_path() -> PathBuf {
    if let Some(path) = std::env::var_os("PIPIT_CONTROL_SOCKET") {
        return PathBuf::from(path);
    }
    if let Some(runtime) = std::env::var_os("XDG_RUNTIME_DIR") {
        return PathBuf::from(runtime).join("pipit/agent.sock");
    }
    PathBuf::from("/tmp/pipit-agent.sock")
}

fn send(request: &Value) -> Value {
    let result = (|| -> std::io::Result<Value> {
        let mut stream = UnixStream::connect(socket_path())?;
        stream.set_read_timeout(Some(Duration::from_millis(700)))?;
        stream.set_write_timeout(Some(Duration::from_millis(700)))?;
        let mut line = serde_json::to_string(request)
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))?;
        line.push('\n');
        stream.write_all(line.as_bytes())?;
        let mut reader = BufReader::new(stream);
        let mut reply = String::new();
        reader.read_line(&mut reply)?;
        if reply.trim().is_empty() {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "agent closed the control connection",
            ));
        }
        serde_json::from_str(reply.trim())
            .map_err(|error| std::io::Error::new(std::io::ErrorKind::InvalidData, error))
    })();
    match result {
        Ok(value) => value,
        Err(error) => json!({"ok": false, "error": error.to_string()}),
    }
}

#[tauri::command]
fn status() -> Value {
    send(&json!({"cmd": "status"}))
}

fn encode_host(host: &str) -> String {
    let mut encoded = String::new();
    for byte in host.trim().bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'.' | b'-' | b'_' | b'~') {
            encoded.push(byte as char);
        } else {
            encoded.push_str(&format!("%{byte:02X}"));
        }
    }
    encoded
}

#[tauri::command]
fn pair_qr() -> Value {
    let reply = send(&json!({"cmd": "status"}));
    if reply.get("ok").and_then(Value::as_bool) != Some(true) {
        return json!({"ok": false, "error": "agent offline"});
    }
    let Some(pairing) = reply.get("pairing").and_then(Value::as_object) else {
        return json!({"ok": false, "error": "no pairing window"});
    };
    if pairing.get("open").and_then(Value::as_bool) != Some(true) {
        return json!({"ok": false, "error": "no pairing window"});
    }
    let host = pairing["host"].as_str().unwrap_or("");
    let port = pairing["port"].as_u64().unwrap_or(8443);
    let code = pairing["code"].as_str().unwrap_or("");
    let fingerprint = pairing["fingerprint_prefix"].as_str().unwrap_or("");
    let uri = format!(
        "pipit://pair?host={}&port={port}&code={code}&fp={fingerprint}",
        encode_host(host)
    );
    match qrcode::QrCode::new(uri.as_bytes()) {
        Ok(qr) => {
            let svg = qr
                .render::<qrcode::render::svg::Color>()
                .min_dimensions(220, 220)
                .build();
            json!({"ok": true, "uri": uri, "svg": svg})
        }
        Err(error) => json!({"ok": false, "error": error.to_string()}),
    }
}

#[tauri::command]
fn unpair_device(prefix: String) -> Value {
    send(&json!({"cmd": "devices.unpair", "device_id": prefix}))
}

#[tauri::command]
fn control(cmd: String) -> Value {
    const ALLOWED: [&str; 6] = [
        "status",
        "disconnect",
        "pair.start",
        "pair.allow",
        "pair.deny",
        "pair.cancel",
    ];
    if !ALLOWED.contains(&cmd.as_str()) {
        return json!({"ok": false, "error": "unknown command"});
    }
    send(&json!({"cmd": cmd}))
}

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| {
            if let Some(window) = app.get_webview_window("main") {
                let _ = window.unminimize();
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .invoke_handler(tauri::generate_handler![status, control, pair_qr, unpair_device])
        .run(tauri::generate_context!())
        .expect("error while running Pipit window");
}
