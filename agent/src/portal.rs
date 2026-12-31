use std::env;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::os::fd::OwnedFd;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use anyhow::{Context, Result, bail};

use crate::eis::EisBackend;
use crate::uinput::UinputBackend;
use ashpd::desktop::screencast::{CursorMode, Screencast, SelectSourcesOptions, SourceType};
use ashpd::desktop::{
    PersistMode, Session,
    remote_desktop::{
        DeviceType, KeyState, NotifyKeyboardKeycodeOptions, NotifyPointerAxisOptions,
        NotifyPointerButtonOptions, NotifyPointerMotionAbsoluteOptions, RemoteDesktop,
        SelectDevicesOptions,
    },
};

pub struct PortalSession {
    pub _connection: ashpd::zbus::Connection,
    pub _remote: RemoteDesktop,
    pub _screencast: Screencast,
    pub _session: Session<RemoteDesktop>,
    pub fd: OwnedFd,
    pub node_id: u32,
    pub logical_width: u32,
    pub logical_height: u32,
    pub restore_token: Option<String>,
    eis: Option<EisBackend>,
    uinput: Mutex<Option<UinputBackend>>,
}

impl PortalSession {
    pub async fn pointer_motion_absolute(&self, x: f64, y: f64) -> Result<()> {
        if let Some(eis) = &self.eis {
            let max_x = f64::from(self.logical_width.saturating_sub(1)).max(1.0);
            let max_y = f64::from(self.logical_height.saturating_sub(1)).max(1.0);
            let nx = (x / max_x) as f32;
            let ny = (y / max_y) as f32;
            if eis.pointer_motion_absolute(nx, ny) {
                return Ok(());
            }
        }
        match self
            ._remote
            .notify_pointer_motion_absolute(
                &self._session,
                self.node_id,
                x,
                y,
                NotifyPointerMotionAbsoluteOptions::default(),
            )
            .await
        {
            Ok(()) => Ok(()),
            Err(error) => {
                if self.with_uinput(|u| u.pointer_motion_absolute(x, y)).is_ok() {
                    Ok(())
                } else {
                    Err(error.into())
                }
            }
        }
    }

    pub async fn pointer_button(&self, button: i32, pressed: bool) -> Result<()> {
        if let Some(eis) = &self.eis {
            if eis.pointer_button(button, pressed) {
                return Ok(());
            }
        }
        let state = if pressed {
            KeyState::Pressed
        } else {
            KeyState::Released
        };
        match self
            ._remote
            .notify_pointer_button(
                &self._session,
                button,
                state,
                NotifyPointerButtonOptions::default(),
            )
            .await
        {
            Ok(()) => Ok(()),
            Err(error) => {
                if self.with_uinput(|u| u.pointer_button(button, pressed)).is_ok() {
                    Ok(())
                } else {
                    Err(error.into())
                }
            }
        }
    }

    pub async fn pointer_scroll_steps(&self, dx: i32, dy: i32) -> Result<()> {
        if dx == 0 && dy == 0 {
            return Ok(());
        }
        if let Some(eis) = &self.eis {
            if eis.pointer_scroll_steps(dx, dy) {
                return Ok(());
            }
        }
        const AXIS_UNITS_PER_STEP: f64 = 15.0;
        // KDE's portal sends positive axis values as scroll up. The protocol
        // defines positive y as scroll down, so flip the vertical sign.
        match self
            ._remote
            .notify_pointer_axis(
                &self._session,
                f64::from(dx) * AXIS_UNITS_PER_STEP,
                -f64::from(dy) * AXIS_UNITS_PER_STEP,
                NotifyPointerAxisOptions::default().set_finish(true),
            )
            .await
        {
            Ok(()) => Ok(()),
            Err(error) => {
                if self.with_uinput(|u| u.pointer_scroll_steps(dx, dy)).is_ok() {
                    Ok(())
                } else {
                    Err(error.into())
                }
            }
        }
    }

    pub async fn keyboard_keycode(&self, keycode: i32, pressed: bool) -> Result<()> {
        if let Some(eis) = &self.eis {
            if eis.keyboard_keycode(keycode, pressed) {
                return Ok(());
            }
        }
        let state = if pressed {
            KeyState::Pressed
        } else {
            KeyState::Released
        };
        match self
            ._remote
            .notify_keyboard_keycode(
                &self._session,
                keycode,
                state,
                NotifyKeyboardKeycodeOptions::default(),
            )
            .await
        {
            Ok(()) => Ok(()),
            Err(error) => {
                if self.with_uinput(|u| u.keyboard_keycode(keycode, pressed)).is_ok() {
                    Ok(())
                } else {
                    Err(error.into())
                }
            }
        }
    }

    fn with_uinput<F>(&self, action: F) -> Result<()>
    where
        F: FnOnce(&UinputBackend) -> Result<()>,
    {
        let mut guard = self.uinput.lock().unwrap_or_else(|e| e.into_inner());
        if guard.is_none() {
            match UinputBackend::new(self.logical_width, self.logical_height) {
                Ok(backend) => {
                    tracing::warn!("portal Notify input failed; using /dev/uinput fallback");
                    *guard = Some(backend);
                }
                Err(error) => {
                    tracing::warn!(%error, "uinput fallback unavailable");
                    return Err(error);
                }
            }
        }
        action(guard.as_ref().expect("uinput initialized"))
    }
}

pub fn default_token_path() -> PathBuf {
    let base = env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|home| PathBuf::from(home).join(".local/state")))
        .unwrap_or_else(|| PathBuf::from("/tmp"));
    base.join("pipit/portal.token")
}

fn read_token(path: &Path) -> Option<String> {
    fs::read_to_string(path)
        .ok()
        .map(|token| token.trim().to_owned())
        .filter(|token| !token.is_empty())
}

fn write_token(path: &Path, token: &str) -> Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
        fs::set_permissions(parent, fs::Permissions::from_mode(0o700))?;
    }
    let mut file = OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(0o600)
        .open(path)?;
    file.write_all(token.as_bytes())?;
    file.sync_all()?;
    Ok(())
}

pub async fn start_with_token(token_path: &Path) -> Result<PortalSession> {
    let token = read_token(token_path);
    let session = match start(token.as_deref()).await {
        Ok(session) => session,
        Err(error) if token.is_some() => {
            eprintln!("portal: saved restore token failed ({error}); trying a fresh prompt");
            start(None).await?
        }
        Err(error) => return Err(error),
    };
    if let Some(token) = &session.restore_token {
        if let Err(error) = write_token(token_path, token) {
            eprintln!("portal: could not save restore token: {error}");
        }
    }
    Ok(session)
}

pub async fn start(restore_token: Option<&str>) -> Result<PortalSession> {
    let connection = ashpd::zbus::Connection::session()
        .await
        .context("connect to session bus")?;
    let remote = RemoteDesktop::with_connection(connection.clone()).await?;
    let screencast = Screencast::with_connection(connection.clone()).await?;
    let session = remote.create_session(Default::default()).await?;

    let devices = SelectDevicesOptions::default()
        .set_devices(DeviceType::KEYBOARD | DeviceType::POINTER)
        .set_persist_mode(PersistMode::ExplicitlyRevoked)
        .set_restore_token(restore_token);
    remote.select_devices(&session, devices).await?.response()?;

    let sources = SelectSourcesOptions::default()
        .set_sources(SourceType::MONITOR)
        .set_cursor_mode(CursorMode::EMBEDDED)
        .set_multiple(false);
    screencast
        .select_sources(&session, sources)
        .await?
        .response()?;

    let response = remote
        .start(&session, None, Default::default())
        .await?
        .response()?;
    let stream = response
        .streams()
        .first()
        .context("portal returned no streams")?;
    let node_id = stream.pipe_wire_node_id();
    let (logical_width, logical_height) = stream
        .size()
        .map(|(width, height)| (width.max(1) as u32, height.max(1) as u32))
        .unwrap_or((1920, 1080));
    let restore_token = response.restore_token().map(str::to_owned);
    let fd = screencast
        .open_pipe_wire_remote(&session, Default::default())
        .await
        .context("open PipeWire remote")?;

    if !response
        .devices()
        .contains(DeviceType::KEYBOARD | DeviceType::POINTER)
    {
        bail!("portal did not grant keyboard and pointer");
    }

    let force_portal = std::env::var("PIPIT_INPUT_BACKEND")
        .map(|value| value.eq_ignore_ascii_case("portal"))
        .unwrap_or(false);
    let eis = if force_portal {
        tracing::info!("input backend=portal (forced by PIPIT_INPUT_BACKEND)");
        None
    } else {
        match EisBackend::connect(&remote, &session).await {
            Ok(eis) => Some(eis),
            Err(error) => {
                tracing::warn!(%error, "EIS input unavailable; using portal Notify input");
                None
            }
        }
    };

    Ok(PortalSession {
        _connection: connection,
        _remote: remote,
        _screencast: screencast,
        _session: session,
        fd,
        node_id,
        logical_width,
        logical_height,
        restore_token,
        eis,
        uinput: Mutex::new(None),
    })
}
