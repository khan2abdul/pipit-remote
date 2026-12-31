//! EIS (libei) input backend. The desktop portal hands us an EIS socket
//! through ConnectToEIS; we speak the client side of the protocol with reis.

use std::os::unix::net::UnixStream;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, anyhow};
use ashpd::desktop::Session;
use ashpd::desktop::remote_desktop::{ConnectToEISOptions, RemoteDesktop};
use futures_util::StreamExt;
use reis::ei;
use reis::enumflags2::BitFlags;
use reis::event::{self, DeviceCapability, EiEvent};
use tokio::sync::oneshot;

struct EisDevice {
    device: event::Device,
    pointer_abs: Option<ei::PointerAbsolute>,
    button: Option<ei::Button>,
    scroll: Option<ei::Scroll>,
    keyboard: Option<ei::Keyboard>,
    started: bool,
    sequence: u32,
}

struct EisState {
    connection: Option<event::Connection>,
    devices: Vec<EisDevice>,
    next_sequence: u32,
    region: Option<(f32, f32, f32, f32)>,
    ready: bool,
    disconnected: bool,
}

impl EisState {
    fn refresh_ready(&mut self) {
        let mut pointer_abs = false;
        let mut button = false;
        let mut keyboard = false;
        for device in &self.devices {
            if !device.started {
                continue;
            }
            pointer_abs |= device.pointer_abs.is_some();
            button |= device.button.is_some();
            keyboard |= device.keyboard.is_some();
        }
        self.ready = pointer_abs && button && keyboard && self.region.is_some();
    }

    fn update_region(&mut self) {
        self.region = None;
        for device in &self.devices {
            if device.pointer_abs.is_none() {
                continue;
            }
            if let Some(region) = device.device.regions().first() {
                self.region = Some((
                    region.x as f32,
                    region.y as f32,
                    region.width.max(1) as f32,
                    region.height.max(1) as f32,
                ));
                break;
            }
        }
    }
}

pub struct EisBackend {
    shared: Arc<Mutex<EisState>>,
    shutdown: Option<oneshot::Sender<()>>,
}

impl Drop for EisBackend {
    fn drop(&mut self) {
        if let Some(sender) = self.shutdown.take() {
            let _ = sender.send(());
        }
    }
}

fn monotonic_us() -> u64 {
    let mut ts = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // SAFETY: ts is a valid, owned timespec for the duration of the call.
    let result = unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut ts) };
    if result == 0 {
        (ts.tv_sec as u64)
            .saturating_mul(1_000_000)
            .saturating_add((ts.tv_nsec as u64) / 1_000)
    } else {
        0
    }
}

fn frame_and_flush(device: &event::Device, connection: &event::Connection) {
    device.device().frame(connection.serial(), monotonic_us());
    if let Err(error) = connection.flush() {
        tracing::warn!(%error, "EIS flush failed");
    }
}

impl EisBackend {
    pub async fn connect(
        remote: &RemoteDesktop,
        session: &Session<RemoteDesktop>,
    ) -> Result<Self> {
        let fd = remote
            .connect_to_eis(session, ConnectToEISOptions::default())
            .await
            .context("ConnectToEIS")?;
        let shared = Arc::new(Mutex::new(EisState {
            connection: None,
            devices: Vec::new(),
            next_sequence: 1,
            region: None,
            ready: false,
            disconnected: false,
        }));
        let task_shared = Arc::clone(&shared);
        let (sender_tx, sender_rx) = std::sync::mpsc::channel::<oneshot::Sender<()>>();
        std::thread::Builder::new()
            .name("pipit-eis".into())
            .spawn(move || {
                let Ok(runtime) = tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                else {
                    tracing::warn!("could not start EIS runtime");
                    return;
                };
                let local = tokio::task::LocalSet::new();
                local.block_on(&runtime, async move {
                    run_eis(fd, task_shared, sender_tx).await;
                });
            })
            .context("spawn EIS thread")?;
        let timeout = tokio::time::Instant::now() + Duration::from_secs(2);
        let shutdown = loop {
            match sender_rx.try_recv() {
                Ok(sender) => break sender,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    return Err(anyhow!("EIS task stopped before it was ready"));
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
            if tokio::time::Instant::now() >= timeout {
                return Err(anyhow!("EIS handshake timed out"));
            }
            let ready = shared
                .lock()
                .map(|state| state.ready && !state.disconnected)
                .unwrap_or(false);
            if ready {
                match sender_rx.try_recv() {
                    Ok(sender) => break sender,
                    Err(_) => return Err(anyhow!("EIS task stopped before it was ready")),
                }
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        };
        let backend = Self {
            shared,
            shutdown: Some(shutdown),
        };
        if backend.is_ready() {
            tracing::info!("input backend=eis");
            return Ok(backend);
        }
        // The task is still warming up; wait for the device to become ready.
        let deadline = tokio::time::Instant::now() + Duration::from_millis(1200);
        while tokio::time::Instant::now() < deadline {
            if backend.is_ready() {
                tracing::info!("input backend=eis");
                return Ok(backend);
            }
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        Err(anyhow!("EIS device not ready"))
    }

    fn is_ready(&self) -> bool {
        self.shared
            .lock()
            .map(|state| state.ready && !state.disconnected)
            .unwrap_or(false)
    }

    pub fn pointer_motion_absolute(&self, nx: f32, ny: f32) -> bool {
        let Ok(state) = self.shared.lock() else {
            return false;
        };
        let Some(connection) = state.connection.as_ref() else {
            return false;
        };
        let Some((rx, ry, rw, rh)) = state.region else {
            return false;
        };
        let Some(device) = state.devices.iter().find(|d| d.started && d.pointer_abs.is_some()) else {
            return false;
        };
        let (x, y) = map_region(nx, ny, rx, ry, rw, rh);
        device
            .pointer_abs
            .as_ref()
            .expect("pointer_abs checked")
            .motion_absolute(x, y);
        frame_and_flush(&device.device, connection);
        true
    }

    pub fn pointer_button(&self, button: i32, pressed: bool) -> bool {
        let Ok(state) = self.shared.lock() else {
            return false;
        };
        let Some(connection) = state.connection.as_ref() else {
            return false;
        };
        let Some(device) = state.devices.iter().find(|d| d.started && d.button.is_some()) else {
            return false;
        };
        let state_value = if pressed {
            ei::button::ButtonState::Press
        } else {
            ei::button::ButtonState::Released
        };
        device
            .button
            .as_ref()
            .expect("button checked")
            .button(button as u32, state_value);
        frame_and_flush(&device.device, connection);
        true
    }

    pub fn pointer_scroll_steps(&self, dx: i32, dy: i32) -> bool {
        if dx == 0 && dy == 0 {
            return true;
        }
        let Ok(state) = self.shared.lock() else {
            return false;
        };
        let Some(connection) = state.connection.as_ref() else {
            return false;
        };
        let Some(device) = state.devices.iter().find(|d| d.started && d.scroll.is_some()) else {
            return false;
        };
        device
            .scroll
            .as_ref()
            .expect("scroll checked")
            .scroll(dx as f32 * 15.0, dy as f32 * 15.0);
        frame_and_flush(&device.device, connection);
        true
    }

    pub fn keyboard_keycode(&self, keycode: i32, pressed: bool) -> bool {
        let Ok(state) = self.shared.lock() else {
            return false;
        };
        let Some(connection) = state.connection.as_ref() else {
            return false;
        };
        let Some(device) = state.devices.iter().find(|d| d.started && d.keyboard.is_some()) else {
            return false;
        };
        let state_value = if pressed {
            ei::keyboard::KeyState::Press
        } else {
            ei::keyboard::KeyState::Released
        };
        device
            .keyboard
            .as_ref()
            .expect("keyboard checked")
            .key(keycode as u32, state_value);
        frame_and_flush(&device.device, connection);
        true
    }
}

async fn run_eis(
    fd: std::os::fd::OwnedFd,
    shared: Arc<Mutex<EisState>>,
    sender_tx: std::sync::mpsc::Sender<oneshot::Sender<()>>,
) {
    let stream = UnixStream::from(fd);
    let context = match ei::Context::new(stream) {
        Ok(context) => context,
        Err(error) => {
            tracing::warn!(%error, "EIS context failed");
            if let Ok(mut state) = shared.lock() {
                state.disconnected = true;
            }
            return;
        }
    };
    let (connection, mut events) = match context
        .handshake_tokio("Pipit", ei::handshake::ContextType::Sender)
        .await
    {
        Ok(result) => result,
        Err(error) => {
            tracing::warn!(%error, "EIS handshake failed");
            if let Ok(mut state) = shared.lock() {
                state.disconnected = true;
            }
            return;
        }
    };
    if let Ok(mut state) = shared.lock() {
        state.connection = Some(connection.clone());
    }
    let (shutdown, mut shutdown_rx) = oneshot::channel::<()>();
    if sender_tx.send(shutdown).is_err() {
        return;
    }
    loop {
        tokio::select! {
            _ = &mut shutdown_rx => break,
            item = events.next() => {
                let Some(result) = item else { break; };
                let event = match result {
                    Ok(event) => event,
                    Err(error) => {
                        tracing::warn!(%error, "EIS event error");
                        break;
                    }
                };
                if !handle_event(&shared, &connection, event) {
                    break;
                }
            }
        }
    }
    if let Ok(mut state) = shared.lock() {
        state.ready = false;
        state.devices.clear();
        state.connection = None;
        state.disconnected = true;
    }
    tracing::info!("EIS input task stopped");
}

fn handle_event(
    shared: &Arc<Mutex<EisState>>,
    connection: &event::Connection,
    event: EiEvent,
) -> bool {
    match event {
        EiEvent::SeatAdded(added) => {
            added.seat.bind_capabilities(
                BitFlags::from(DeviceCapability::PointerAbsolute)
                    | DeviceCapability::Button
                    | DeviceCapability::Scroll
                    | DeviceCapability::Keyboard,
            );
            if let Err(error) = connection.flush() {
                tracing::warn!(%error, "EIS seat bind flush failed");
            }
            true
        }
        EiEvent::DeviceAdded(added) => {
            let device = added.device;
            let pointer_abs = device.interface::<ei::PointerAbsolute>();
            let button = device.interface::<ei::Button>();
            let scroll = device.interface::<ei::Scroll>();
            let keyboard = device.interface::<ei::Keyboard>();
            tracing::info!(
                device = ?device.name(),
                pointer_abs = pointer_abs.is_some(),
                button = button.is_some(),
                scroll = scroll.is_some(),
                keyboard = keyboard.is_some(),
                regions = ?device.regions(),
                "EIS device added"
            );
            if let Ok(mut state) = shared.lock() {
                state.devices.push(EisDevice {
                    device,
                    pointer_abs,
                    button,
                    scroll,
                    keyboard,
                    started: false,
                    sequence: 0,
                });
                state.update_region();
                state.refresh_ready();
            }
            true
        }
        EiEvent::DeviceResumed(resumed) => {
            if let Ok(mut state) = shared.lock() {
                let sequence = state.next_sequence;
                if let Some(entry) = state.devices.iter_mut().find(|d| d.device == resumed.device) {
                    if !entry.started {
                        entry.sequence = sequence;
                        entry.device.device().start_emulating(resumed.serial, sequence);
                        entry.started = true;
                        state.next_sequence = state.next_sequence.wrapping_add(1).max(1);
                    }
                }
                state.refresh_ready();
            }
            if let Err(error) = connection.flush() {
                tracing::warn!(%error, "EIS start_emulating flush failed");
            }
            true
        }
        EiEvent::DevicePaused(paused) => {
            if let Ok(mut state) = shared.lock() {
                if let Some(entry) = state.devices.iter_mut().find(|d| d.device == paused.device) {
                    entry.started = false;
                }
                state.refresh_ready();
            }
            true
        }
        EiEvent::DeviceRemoved(removed) => {
            if let Ok(mut state) = shared.lock() {
                state.devices.retain(|d| d.device != removed.device);
                state.update_region();
                state.refresh_ready();
            }
            true
        }
        EiEvent::Disconnected(disconnected) => {
            tracing::warn!(
                reason = ?disconnected.reason,
                explanation = ?disconnected.explanation,
                "EIS disconnected"
            );
            if let Ok(mut state) = shared.lock() {
                state.ready = false;
                state.disconnected = true;
                state.devices.clear();
            }
            false
        }
        _ => true,
    }
}

fn map_region(nx: f32, ny: f32, rx: f32, ry: f32, rw: f32, rh: f32) -> (f32, f32) {
    let x = rx + nx.clamp(0.0, 1.0) * (rw - 1.0).max(0.0);
    let y = ry + ny.clamp(0.0, 1.0) * (rh - 1.0).max(0.0);
    (x, y)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_normalized_pointer_into_region() {
        assert_eq!(map_region(0.0, 0.0, 0.0, 0.0, 1920.0, 1080.0), (0.0, 0.0));
        assert_eq!(map_region(1.0, 1.0, 0.0, 0.0, 1920.0, 1080.0), (1919.0, 1079.0));
        assert_eq!(map_region(0.5, 0.5, 100.0, 200.0, 1000.0, 500.0), (599.5, 449.5));
    }

    #[test]
    fn clamps_pointer_to_region() {
        assert_eq!(map_region(-1.0, 2.0, 0.0, 0.0, 100.0, 100.0), (0.0, 99.0));
        assert_eq!(map_region(0.5, 0.5, 0.0, 0.0, 1.0, 1.0), (0.0, 0.0));
    }
}
