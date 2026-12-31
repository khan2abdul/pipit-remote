use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const PROTOCOL_VERSION: u8 = 1;
pub const MAX_TEXT_BYTES: usize = 8 * 1024;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type")]
pub enum Message {
    #[serde(rename = "hello")]
    Hello { v: u8, app_version: String },
    #[serde(rename = "hello.ok")]
    HelloOk {
        v: u8,
        agent_version: String,
        session_available: bool,
    },
    #[serde(rename = "error")]
    Error {
        code: ErrorCode,
        message: String,
        retryable: bool,
    },
    #[serde(rename = "pair.begin")]
    PairBegin {
        code: String,
        device_name: String,
        pubkey: String,
    },
    #[serde(rename = "pair.pending")]
    PairPending {},
    #[serde(rename = "pair.result")]
    PairResult {
        ok: bool,
        device_id: Option<String>,
        reason: Option<String>,
    },
    #[serde(rename = "auth.begin")]
    AuthBegin { device_id: String },
    #[serde(rename = "auth.challenge")]
    AuthChallenge { nonce: String },
    #[serde(rename = "auth.proof")]
    AuthProof { signature: String },
    #[serde(rename = "auth.ok")]
    AuthOk { session_id: String },
    #[serde(rename = "video.config")]
    VideoConfig {
        codec: String,
        width: u32,
        height: u32,
        fps: u32,
        bitrate_kbps: u32,
        logical_width: u32,
        logical_height: u32,
        keyframe_interval: u32,
    },
    #[serde(rename = "quality.request")]
    QualityRequest { fps: u32, bitrate_kbps: u32 },
    #[serde(rename = "stats.report")]
    StatsReport {
        decoded_fps: f32,
        p95_frame_ms: f32,
        dropped_frames: u64,
    },
    #[serde(rename = "input.pointer")]
    InputPointer { x: f64, y: f64 },
    #[serde(rename = "input.button")]
    InputButton { button: Button, state: PressState },
    #[serde(rename = "input.scroll")]
    InputScroll { dx: f64, dy: f64 },
    #[serde(rename = "input.key")]
    InputKey { keycode: u32, state: PressState },
    #[serde(rename = "session.end")]
    SessionEnd { reason: String },
    #[serde(rename = "ping")]
    Ping { ts: u64 },
    #[serde(rename = "pong")]
    Pong { ts: u64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Button {
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PressState {
    Down,
    Up,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    BadMessage,
    BadVersion,
    NotPaired,
    PairingClosed,
    BadCode,
    AuthFailed,
    LockedOut,
    SessionBusy,
    PortalDenied,
    PortalUnavailable,
    VideoError,
    Internal,
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ProtocolError {
    #[error("text message is too large")]
    TooLarge,
    #[error("invalid JSON")]
    BadJson,
    #[error("invalid message")]
    BadMessage,
    #[error("unsupported protocol version v{0} (agent speaks v1)")]
    BadVersion(u8),
    #[error("field out of range: {0}")]
    OutOfRange(&'static str),
    #[error("message is not allowed in this state")]
    UnexpectedMessage,
}

impl ProtocolError {
    pub fn code(&self) -> ErrorCode {
        match self {
            Self::BadVersion(_) => ErrorCode::BadVersion,
            _ => ErrorCode::BadMessage,
        }
    }
}

impl Message {
    pub fn from_json_text(text: &str) -> Result<Self, ProtocolError> {
        if text.len() > MAX_TEXT_BYTES {
            return Err(ProtocolError::TooLarge);
        }
        let message: Self = serde_json::from_str(text).map_err(|_| ProtocolError::BadJson)?;
        message.validate()?;
        Ok(message)
    }

    pub fn to_json_text(&self) -> Result<String, ProtocolError> {
        let text = serde_json::to_string(self).map_err(|_| ProtocolError::BadJson)?;
        if text.len() > MAX_TEXT_BYTES {
            return Err(ProtocolError::TooLarge);
        }
        Ok(text)
    }

    pub fn validate(&self) -> Result<(), ProtocolError> {
        match self {
            Self::Hello { v, app_version } => {
                if *v != PROTOCOL_VERSION {
                    return Err(ProtocolError::BadVersion(*v));
                }
                validate_text(app_version, 1, 64, "app_version")?;
            }
            Self::HelloOk {
                v, agent_version, ..
            } => {
                if *v != PROTOCOL_VERSION {
                    return Err(ProtocolError::BadVersion(*v));
                }
                validate_text(agent_version, 1, 64, "agent_version")?;
            }
            Self::Error { message, .. } => validate_text(message, 1, 512, "message")?,
            Self::PairBegin {
                code,
                device_name,
                pubkey,
            } => {
                validate_text(code, 6, 6, "code")?;
                if !code.bytes().all(|byte| byte.is_ascii_digit()) {
                    return Err(ProtocolError::BadMessage);
                }
                validate_text(device_name, 1, 64, "device_name")?;
                validate_text(pubkey, 1, 1024, "pubkey")?;
            }
            Self::PairPending {} => {}
            Self::PairResult {
                ok,
                device_id,
                reason,
            } => {
                if *ok && device_id.as_deref().is_none_or(str::is_empty) {
                    return Err(ProtocolError::BadMessage);
                }
                if let Some(reason) = reason {
                    validate_text(reason, 1, 256, "reason")?;
                }
            }
            Self::AuthBegin { device_id } => validate_text(device_id, 1, 128, "device_id")?,
            Self::AuthChallenge { nonce } => validate_text(nonce, 1, 256, "nonce")?,
            Self::AuthProof { signature } => validate_text(signature, 1, 1024, "signature")?,
            Self::AuthOk { session_id } => validate_text(session_id, 1, 128, "session_id")?,
            Self::VideoConfig {
                codec,
                width,
                height,
                fps,
                bitrate_kbps,
                logical_width,
                logical_height,
                keyframe_interval,
            } => {
                if codec != "h264" {
                    return Err(ProtocolError::BadMessage);
                }
                validate_range(*width, 2, 4096, "width")?;
                validate_range(*height, 2, 4096, "height")?;
                validate_range(*fps, 5, 30, "fps")?;
                validate_range(*bitrate_kbps, 500, 5000, "bitrate_kbps")?;
                validate_range(*logical_width, 2, 16384, "logical_width")?;
                validate_range(*logical_height, 2, 16384, "logical_height")?;
                validate_range(*keyframe_interval, 1, 600, "keyframe_interval")?;
            }
            Self::QualityRequest { fps, bitrate_kbps } => {
                validate_range(*fps, 5, 30, "fps")?;
                validate_range(*bitrate_kbps, 500, 5000, "bitrate_kbps")?;
            }
            Self::StatsReport {
                decoded_fps,
                p95_frame_ms,
                ..
            } => {
                if !decoded_fps.is_finite() || !(0.0..=240.0).contains(decoded_fps) {
                    return Err(ProtocolError::OutOfRange("decoded_fps"));
                }
                if !p95_frame_ms.is_finite() || *p95_frame_ms < 0.0 {
                    return Err(ProtocolError::OutOfRange("p95_frame_ms"));
                }
            }
            Self::InputPointer { x, y } => {
                if !x.is_finite() || !(0.0..=1.0).contains(x) {
                    return Err(ProtocolError::OutOfRange("x"));
                }
                if !y.is_finite() || !(0.0..=1.0).contains(y) {
                    return Err(ProtocolError::OutOfRange("y"));
                }
            }
            Self::InputButton { .. } => {}
            Self::InputScroll { dx, dy } => {
                if !dx.is_finite() || dx.abs() > 1000.0 {
                    return Err(ProtocolError::OutOfRange("dx"));
                }
                if !dy.is_finite() || dy.abs() > 1000.0 {
                    return Err(ProtocolError::OutOfRange("dy"));
                }
            }
            Self::InputKey { keycode, .. } => validate_range(*keycode, 0, 767, "keycode")?,
            Self::SessionEnd { reason } => validate_text(reason, 1, 256, "reason")?,
            Self::Ping { .. } | Self::Pong { .. } => {}
        }
        Ok(())
    }
}

fn validate_text(
    value: &str,
    min: usize,
    max: usize,
    field: &'static str,
) -> Result<(), ProtocolError> {
    if value.len() < min || value.len() > max {
        return Err(ProtocolError::OutOfRange(field));
    }
    Ok(())
}

fn validate_range(
    value: u32,
    min: u32,
    max: u32,
    field: &'static str,
) -> Result<(), ProtocolError> {
    if value < min || value > max {
        return Err(ProtocolError::OutOfRange(field));
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum State {
    AwaitHello,
    Ready,
    PairingPending,
    AwaitAuthProof,
    Authenticated,
}

pub struct SessionState {
    state: State,
    pairing_open: bool,
}

impl SessionState {
    pub fn new(pairing_open: bool) -> Self {
        Self {
            state: State::AwaitHello,
            pairing_open,
        }
    }

    pub fn state(&self) -> State {
        self.state
    }

    pub fn set_pairing_open(&mut self, open: bool) {
        self.pairing_open = open;
    }

    pub fn pairing_finished(&mut self, accepted: bool) {
        if self.state == State::PairingPending && accepted {
            self.state = State::Ready;
        }
    }

    pub fn authenticated(&mut self) {
        if self.state == State::AwaitAuthProof {
            self.state = State::Authenticated;
        }
    }

    pub fn accept(&mut self, message: &Message) -> Result<(), ProtocolError> {
        message.validate()?;
        let allowed = match (&self.state, message) {
            (State::AwaitHello, Message::Hello { .. }) => {
                self.state = State::Ready;
                true
            }
            (State::Ready, Message::PairBegin { .. }) if self.pairing_open => {
                self.state = State::PairingPending;
                true
            }
            (State::Ready, Message::AuthBegin { .. }) => {
                self.state = State::AwaitAuthProof;
                true
            }
            (State::AwaitAuthProof, Message::AuthProof { .. }) => true,
            (
                State::Authenticated,
                Message::InputPointer { .. }
                | Message::InputButton { .. }
                | Message::InputScroll { .. }
                | Message::InputKey { .. }
                | Message::QualityRequest { .. }
                | Message::StatsReport { .. }
                | Message::SessionEnd { .. },
            ) => true,
            (
                State::Ready | State::AwaitAuthProof | State::Authenticated,
                Message::Ping { .. } | Message::Pong { .. },
            ) => true,
            _ => false,
        };
        if allowed {
            Ok(())
        } else {
            Err(ProtocolError::UnexpectedMessage)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all_messages() -> Vec<Message> {
        vec![
            Message::Hello {
                v: 1,
                app_version: "1.0.0".into(),
            },
            Message::HelloOk {
                v: 1,
                agent_version: "1.0.0".into(),
                session_available: true,
            },
            Message::Error {
                code: ErrorCode::BadMessage,
                message: "bad".into(),
                retryable: false,
            },
            Message::PairBegin {
                code: "482913".into(),
                device_name: "iQOO 13".into(),
                pubkey: "abc".into(),
            },
            Message::PairPending {},
            Message::PairResult {
                ok: true,
                device_id: Some("dev_1".into()),
                reason: None,
            },
            Message::AuthBegin {
                device_id: "dev_1".into(),
            },
            Message::AuthChallenge {
                nonce: "abc".into(),
            },
            Message::AuthProof {
                signature: "abc".into(),
            },
            Message::AuthOk {
                session_id: "sess_1".into(),
            },
            Message::VideoConfig {
                codec: "h264".into(),
                width: 1280,
                height: 720,
                fps: 15,
                bitrate_kbps: 2500,
                logical_width: 1536,
                logical_height: 864,
                keyframe_interval: 30,
            },
            Message::QualityRequest {
                fps: 15,
                bitrate_kbps: 2500,
            },
            Message::StatsReport {
                decoded_fps: 15.0,
                p95_frame_ms: 38.0,
                dropped_frames: 0,
            },
            Message::InputPointer { x: 0.5, y: 0.5 },
            Message::InputButton {
                button: Button::Left,
                state: PressState::Down,
            },
            Message::InputScroll { dx: 0.0, dy: 1.0 },
            Message::InputKey {
                keycode: 30,
                state: PressState::Up,
            },
            Message::SessionEnd {
                reason: "ended".into(),
            },
            Message::Ping { ts: 1 },
            Message::Pong { ts: 1 },
        ]
    }

    #[test]
    fn round_trips_every_message() {
        for message in all_messages() {
            let text = message.to_json_text().unwrap();
            assert_eq!(Message::from_json_text(&text).unwrap(), message);
        }
    }

    #[test]
    fn rejects_wrong_version_unknown_type_and_oversized_text() {
        let bad_version = r#"{"type":"hello","v":2,"app_version":"1"}"#;
        assert_eq!(
            Message::from_json_text(bad_version),
            Err(ProtocolError::BadVersion(2))
        );
        assert_eq!(
            Message::from_json_text(r#"{"type":"nope"}"#),
            Err(ProtocolError::BadJson)
        );
        let huge = "x".repeat(MAX_TEXT_BYTES + 1);
        assert_eq!(Message::from_json_text(&huge), Err(ProtocolError::TooLarge));
    }

    #[test]
    fn rejects_out_of_range_fields() {
        assert!(Message::InputPointer { x: 1.1, y: 0.5 }.validate().is_err());
        assert!(
            Message::InputPointer { x: 0.5, y: -0.1 }
                .validate()
                .is_err()
        );
        assert!(
            Message::QualityRequest {
                fps: 4,
                bitrate_kbps: 2500
            }
            .validate()
            .is_err()
        );
        assert!(
            Message::QualityRequest {
                fps: 15,
                bitrate_kbps: 5001
            }
            .validate()
            .is_err()
        );
        assert!(
            Message::InputKey {
                keycode: 768,
                state: PressState::Down
            }
            .validate()
            .is_err()
        );
    }

    #[test]
    fn state_machine_enforces_order_and_pairing_gate() {
        let mut state = SessionState::new(false);
        assert_eq!(
            state.accept(&Message::AuthBegin {
                device_id: "d".into()
            }),
            Err(ProtocolError::UnexpectedMessage)
        );
        state
            .accept(&Message::Hello {
                v: 1,
                app_version: "1".into(),
            })
            .unwrap();
        assert_eq!(
            state.accept(&Message::PairBegin {
                code: "482913".into(),
                device_name: "phone".into(),
                pubkey: "key".into(),
            }),
            Err(ProtocolError::UnexpectedMessage)
        );
        state.set_pairing_open(true);
        state
            .accept(&Message::PairBegin {
                code: "482913".into(),
                device_name: "phone".into(),
                pubkey: "key".into(),
            })
            .unwrap();
        assert_eq!(state.state(), State::PairingPending);
        state.pairing_finished(true);
        state
            .accept(&Message::AuthBegin {
                device_id: "d".into(),
            })
            .unwrap();
        assert_eq!(state.state(), State::AwaitAuthProof);
        assert!(
            state
                .accept(&Message::InputPointer { x: 0.5, y: 0.5 })
                .is_err()
        );
        state
            .accept(&Message::AuthProof {
                signature: "sig".into(),
            })
            .unwrap();
        state.authenticated();
        assert_eq!(state.state(), State::Authenticated);
        state
            .accept(&Message::InputPointer { x: 0.5, y: 0.5 })
            .unwrap();
    }
}
