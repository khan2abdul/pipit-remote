use std::time::Duration;

use anyhow::Result;
use ksni::{Icon, MenuItem, Tray, TrayMethods, menu::StandardItem};
use pipitd::control;
use serde_json::{Value, json};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Kind {
    Offline,
    Idle,
    PairingOpen,
    PairingRequest,
    Active,
}

#[derive(Debug, Clone, PartialEq)]
struct TrayState {
    kind: Kind,
    paired_device: Option<String>,
    pairing_code: Option<String>,
    pairing_fingerprint: Option<String>,
    pairing_host: Option<String>,
    pairing_port: Option<u64>,
    pairing_expires_s: u64,
    pairing_device: Option<String>,
    session_device: Option<String>,
    fps: u64,
    bitrate_kbps: u64,
    duration_s: u64,
}

impl TrayState {
    fn offline() -> Self {
        Self {
            kind: Kind::Offline,
            paired_device: None,
            pairing_code: None,
            pairing_fingerprint: None,
            pairing_host: None,
            pairing_port: None,
            pairing_expires_s: 0,
            pairing_device: None,
            session_device: None,
            fps: 0,
            bitrate_kbps: 0,
            duration_s: 0,
        }
    }
}

fn format_seconds(seconds: u64) -> String {
    format!("{}:{:02}", seconds / 60, seconds % 60)
}

fn parse_status(reply: &Value) -> TrayState {
    if reply.get("ok").and_then(Value::as_bool) != Some(true) {
        return TrayState::offline();
    }
    let mut state = TrayState::offline();
    state.paired_device = reply["devices"]
        .as_array()
        .and_then(|devices| devices.first())
        .and_then(|device| device["device_name"].as_str())
        .map(str::to_owned);
    let pairing = reply.get("pairing").and_then(Value::as_object);
    if let Some(pairing) = pairing {
        if pairing.get("open").and_then(Value::as_bool) == Some(true) {
            state.kind = Kind::PairingOpen;
            state.pairing_code = pairing["code"].as_str().map(str::to_owned);
            state.pairing_fingerprint =
                pairing["fingerprint_prefix"].as_str().map(str::to_owned);
            state.pairing_host = pairing["host"].as_str().map(str::to_owned);
            state.pairing_port = pairing["port"].as_u64();
            state.pairing_expires_s = pairing["expires_in_s"].as_u64().unwrap_or(0);
        } else if pairing.get("request").and_then(Value::as_bool) == Some(true) {
            state.kind = Kind::PairingRequest;
            state.pairing_device = pairing["device_name"].as_str().map(str::to_owned);
        }
    }
    match reply["state"].as_str().unwrap_or("") {
        "active" => {
            state.kind = Kind::Active;
            if let Some(session) = reply.get("session").and_then(Value::as_object) {
                state.session_device = session["device_name"].as_str().map(str::to_owned);
                state.fps = session["fps"].as_u64().unwrap_or(0);
                state.bitrate_kbps = session["bitrate_kbps"].as_u64().unwrap_or(0);
                state.duration_s = session["duration_s"].as_u64().unwrap_or(0);
            }
        }
        "idle" => state.kind = Kind::Idle,
        "pairing" if state.kind != Kind::PairingOpen && state.kind != Kind::PairingRequest => {
            state.kind = Kind::PairingRequest;
        }
        _ => {}
    }
    state
}

async fn fetch_state() -> TrayState {
    let request = tokio::time::timeout(
        Duration::from_millis(700),
        control::send(&json!({"cmd": "status"})),
    )
    .await;
    match request {
        Ok(Ok(reply)) => parse_status(&reply),
        _ => TrayState::offline(),
    }
}

fn run_command(command: &'static str) {
    tokio::spawn(async move {
        if let Err(error) = control::send(&json!({"cmd": command})).await {
            eprintln!("pipit-tray: {command} failed: {error}");
        }
    });
}

fn sibling_pipit() -> String {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            let candidate = dir.join("pipit");
            if candidate.exists() {
                return candidate.to_string_lossy().into_owned();
            }
        }
    }
    "pipit".to_owned()
}

fn open_pipit() {
    if let Err(error) = std::process::Command::new(sibling_pipit()).arg("ui").spawn() {
        eprintln!("pipit-tray: could not open Pipit window: {error}");
    }
}

fn open_logs() {
    let pipit = sibling_pipit();
    if let Err(error) = std::process::Command::new("konsole")
        .args(["--hold", "-e", &pipit, "logs"])
        .spawn()
    {
        eprintln!("pipit-tray: could not open logs window: {error}");
    }
}

fn icon(color: [u8; 3]) -> Icon {
    const SIZE: i32 = 22;
    let mut data = Vec::with_capacity((SIZE * SIZE * 4) as usize);
    let center = (SIZE as f32 - 1.0) / 2.0;
    for y in 0..SIZE {
        for x in 0..SIZE {
            let dx = x as f32 - center;
            let dy = y as f32 - center;
            let inside = dx * dx + dy * dy <= 8.5 * 8.5;
            if inside {
                data.extend_from_slice(&[0xff, color[0], color[1], color[2]]);
            } else {
                data.extend_from_slice(&[0, 0, 0, 0]);
            }
        }
    }
    Icon {
        width: SIZE,
        height: SIZE,
        data,
    }
}

struct PipitTray {
    state: TrayState,
}

impl PipitTray {
    fn info(&self, label: String) -> MenuItem<Self> {
        StandardItem {
            label,
            enabled: false,
            ..Default::default()
        }
        .into()
    }

    fn action(
        &self,
        label: String,
        icon_name: &str,
        command: &'static str,
    ) -> MenuItem<Self> {
        StandardItem {
            label,
            icon_name: icon_name.to_owned(),
            activate: Box::new(move |_, _| run_command(command)),
            ..Default::default()
        }
        .into()
    }
}

impl Tray for PipitTray {
    const MENU_ON_ACTIVATE: bool = true;

    fn id(&self) -> String {
        "pipit".into()
    }

    fn title(&self) -> String {
        match self.state.kind {
            Kind::Offline => "Pipit — agent offline".into(),
            Kind::Idle => match &self.state.paired_device {
                Some(device) => format!("Pipit — {device} paired"),
                None => "Pipit — ready".into(),
            },
            Kind::PairingOpen => "Pipit — pairing is open".into(),
            Kind::PairingRequest => "Pipit — pairing request".into(),
            Kind::Active => format!(
                "Pipit — {} connected",
                self.state.session_device.as_deref().unwrap_or("phone")
            ),
        }
    }

    fn status(&self) -> ksni::Status {
        ksni::Status::Active
    }

    fn icon_pixmap(&self) -> Vec<Icon> {
        let color = match self.state.kind {
            Kind::Active => [0x7b, 0xd8, 0x8f],
            Kind::PairingOpen | Kind::PairingRequest => [0xf5, 0xc2, 0x6b],
            Kind::Idle => [0x9b, 0xab, 0xb6],
            Kind::Offline => [0xff, 0x7b, 0x7b],
        };
        vec![icon(color)]
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        ksni::ToolTip {
            title: self.title(),
            description: "Pipit remote desktop".into(),
            ..Default::default()
        }
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let mut items = Vec::new();
        match self.state.kind {
            Kind::Offline => {
                items.push(self.info("Pipit — agent offline".into()));
                items.push(self.info("Start pipitd.service to reconnect".into()));
            }
            Kind::Idle => {
                items.push(self.info(self.title()));
                if let Some(device) = &self.state.paired_device {
                    items.push(self.info(format!("Paired: {device}")));
                }
                items.push(self.action(
                    "Pair a phone...".into(),
                    "list-add",
                    "pair.start",
                ));
                items.push(StandardItem {
                    label: "Open Pipit".into(),
                    icon_name: "window-new".into(),
                    activate: Box::new(|_, _| open_pipit()),
                    ..Default::default()
                }
                .into());
            }
            Kind::PairingOpen => {
                items.push(self.info("Pipit — pairing is open".into()));
                items.push(self.info(format!(
                    "Code: {}",
                    self.state.pairing_code.as_deref().unwrap_or("")
                )));
                items.push(self.info(format!(
                    "Fingerprint: {}",
                    self.state.pairing_fingerprint.as_deref().unwrap_or("")
                )));
                items.push(self.info(format!(
                    "Host: {}:{}",
                    self.state.pairing_host.as_deref().unwrap_or(""),
                    self.state.pairing_port.unwrap_or(0)
                )));
                items.push(self.info(format!(
                    "Expires in {}",
                    format_seconds(self.state.pairing_expires_s)
                )));
                items.push(self.action(
                    "Cancel pairing".into(),
                    "process-stop",
                    "pair.cancel",
                ));
                items.push(StandardItem {
                    label: "Open Pipit".into(),
                    icon_name: "window-new".into(),
                    activate: Box::new(|_, _| open_pipit()),
                    ..Default::default()
                }
                .into());
            }
            Kind::PairingRequest => {
                let device = self
                    .state
                    .pairing_device
                    .as_deref()
                    .unwrap_or("Phone");
                items.push(self.info(format!("{device} wants to pair")));
                items.push(self.action(
                    format!("Allow {device}"),
                    "dialog-ok",
                    "pair.allow",
                ));
                items.push(self.action("Deny".into(), "dialog-cancel", "pair.deny"));
                items.push(StandardItem {
                    label: "Open Pipit".into(),
                    icon_name: "window-new".into(),
                    activate: Box::new(|_, _| open_pipit()),
                    ..Default::default()
                }
                .into());
            }
            Kind::Active => {
                let device = self
                    .state
                    .session_device
                    .as_deref()
                    .unwrap_or("Phone");
                items.push(self.info(format!("Pipit — {device} connected")));
                items.push(self.info(format!(
                    "{} fps · {:.1} Mbps · {} s",
                    self.state.fps,
                    self.state.bitrate_kbps as f64 / 1000.0,
                    self.state.duration_s
                )));
                items.push(self.action(
                    "Disconnect phone".into(),
                    "network-disconnect",
                    "disconnect",
                ));
                items.push(StandardItem {
                    label: "Open Pipit".into(),
                    icon_name: "window-new".into(),
                    activate: Box::new(|_, _| open_pipit()),
                    ..Default::default()
                }
                .into());
                items.push(StandardItem {
                    label: "Open logs".into(),
                    icon_name: "text-x-generic".into(),
                    activate: Box::new(|_, _| open_logs()),
                    ..Default::default()
                }
                .into());
            }
        }
        items
    }
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<()> {
    let tray = PipitTray {
        state: TrayState::offline(),
    };
    let handle = tray.spawn().await?;
    loop {
        let state = fetch_state().await;
        handle
            .update(|tray: &mut PipitTray| {
                tray.state = state;
            })
            .await;
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_idle_and_paired_device() {
        let state = parse_status(&json!({
            "ok": true,
            "state": "idle",
            "pairing": null,
            "devices": [{"device_name": "iQOO 13"}]
        }));
        assert_eq!(state.kind, Kind::Idle);
        assert_eq!(state.paired_device.as_deref(), Some("iQOO 13"));
    }

    #[test]
    fn parses_pairing_window_and_request() {
        let open = parse_status(&json!({
            "ok": true,
            "state": "pairing",
            "pairing": {
                "open": true,
                "code": "123456",
                "fingerprint_prefix": "AAAA-BBBB-CCCC-DDDD",
                "host": "100.64.0.1",
                "port": 8443,
                "expires_in_s": 299
            },
            "devices": []
        }));
        assert_eq!(open.kind, Kind::PairingOpen);
        assert_eq!(open.pairing_code.as_deref(), Some("123456"));
        assert_eq!(open.pairing_expires_s, 299);

        let request = parse_status(&json!({
            "ok": true,
            "state": "pairing",
            "pairing": {"open": false, "request": true, "device_name": "iQOO 13"},
            "devices": []
        }));
        assert_eq!(request.kind, Kind::PairingRequest);
        assert_eq!(request.pairing_device.as_deref(), Some("iQOO 13"));
    }

    #[test]
    fn parses_active_session_and_offline() {
        let active = parse_status(&json!({
            "ok": true,
            "state": "active",
            "pairing": null,
            "devices": [],
            "session": {"device_name": "iQOO 13", "fps": 30, "bitrate_kbps": 5000, "duration_s": 42}
        }));
        assert_eq!(active.kind, Kind::Active);
        assert_eq!(active.fps, 30);
        assert_eq!(active.bitrate_kbps, 5000);
        assert_eq!(active.duration_s, 42);

        assert_eq!(parse_status(&json!({"ok": false})).kind, Kind::Offline);
        assert_eq!(format_seconds(299), "4:59");
        assert_eq!(format_seconds(42), "0:42");
    }

    #[test]
    fn tray_icon_has_expected_size() {
        let pixmap = icon([0x7b, 0xd8, 0x8f]);
        assert_eq!(pixmap.width, 22);
        assert_eq!(pixmap.height, 22);
        assert_eq!(pixmap.data.len(), 22 * 22 * 4);
    }
}
