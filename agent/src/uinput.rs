//! /dev/uinput fallback input backend. Used only when portal Notify input fails.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::fd::AsRawFd;

use anyhow::{Context, Result, bail};

const EV_SYN: u16 = 0;
const EV_KEY: u16 = 1;
const EV_REL: u16 = 2;
const EV_ABS: u16 = 3;
const SYN_REPORT: u16 = 0;

const ABS_X: u16 = 0;
const ABS_Y: u16 = 1;
const REL_HWHEEL: u16 = 6;
const REL_WHEEL: u16 = 8;
const BTN_LEFT: u16 = 0x110;
const BTN_MIDDLE: u16 = 0x112;
const BTN_RIGHT: u16 = 0x111;
const KEY_MAX: u16 = 767;

const UI_DEV_CREATE: libc::c_ulong = 0x5501;
const UI_SET_EVBIT: libc::c_ulong = 0x4004_5564;
const UI_SET_KEYBIT: libc::c_ulong = 0x4004_5565;
const UI_SET_RELBIT: libc::c_ulong = 0x4004_5566;
const UI_SET_ABSBIT: libc::c_ulong = 0x4004_5567;
const UI_DEV_DESTROY: libc::c_ulong = 0x5502;
const UI_DEV_SETUP: libc::c_ulong = 0x405c_5503;
const UI_ABS_SETUP: libc::c_ulong = 0x401c_5504;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct InputEvent {
    time: libc::timeval,
    event_type: u16,
    code: u16,
    value: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct UinputId {
    bustype: u16,
    vendor: u16,
    product: u16,
    version: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct UinputSetup {
    id: UinputId,
    name: [u8; 80],
    ff_effects_max: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct InputAbsInfo {
    value: i32,
    minimum: i32,
    maximum: i32,
    fuzz: i32,
    flat: i32,
    resolution: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct UinputAbsSetup {
    code: u16,
    padding: u16,
    absinfo: InputAbsInfo,
}

pub struct UinputBackend {
    file: File,
    _width: u32,
    _height: u32,
}

fn ioc<A>(file: &File, request: libc::c_ulong, arg: A) -> Result<()> {
    // SAFETY: the file descriptor is open and arg points to the documented
    // uinput ioctl structure for this request.
    let result = unsafe { libc::ioctl(file.as_raw_fd(), request, &arg) };
    if result < 0 {
        bail!(
            "uinput ioctl 0x{request:x} failed: {}",
            std::io::Error::last_os_error()
        );
    }
    Ok(())
}

fn ioc_value(file: &File, request: libc::c_ulong, value: i32) -> Result<()> {
    // SAFETY: request is a _IOW('U', .., int) ioctl that reads one int.
    let result = unsafe { libc::ioctl(file.as_raw_fd(), request, value) };
    if result < 0 {
        bail!(
            "uinput ioctl 0x{request:x} failed: {}",
            std::io::Error::last_os_error()
        );
    }
    Ok(())
}

impl UinputBackend {
    pub fn new(width: u32, height: u32) -> Result<Self> {
        let file = OpenOptions::new()
            .write(true)
            .open("/dev/uinput")
            .context("open /dev/uinput")?;
        for event_type in [EV_KEY, EV_REL, EV_ABS, EV_SYN] {
            ioc_value(&file, UI_SET_EVBIT, i32::from(event_type))?;
        }
        for key in [BTN_LEFT, BTN_RIGHT, BTN_MIDDLE] {
            ioc_value(&file, UI_SET_KEYBIT, i32::from(key))?;
        }
        for key in 0..=KEY_MAX {
            ioc_value(&file, UI_SET_KEYBIT, i32::from(key))?;
        }
        for rel in [REL_WHEEL, REL_HWHEEL] {
            ioc_value(&file, UI_SET_RELBIT, i32::from(rel))?;
        }
        for abs in [ABS_X, ABS_Y] {
            ioc_value(&file, UI_SET_ABSBIT, i32::from(abs))?;
        }
        let abs_x = UinputAbsSetup {
            code: ABS_X,
            padding: 0,
            absinfo: InputAbsInfo {
                minimum: 0,
                maximum: width.saturating_sub(1) as i32,
                ..Default::default()
            },
        };
        ioc(&file, UI_ABS_SETUP, abs_x)?;
        let abs_y = UinputAbsSetup {
            code: ABS_Y,
            padding: 0,
            absinfo: InputAbsInfo {
                minimum: 0,
                maximum: height.saturating_sub(1) as i32,
                ..Default::default()
            },
        };
        ioc(&file, UI_ABS_SETUP, abs_y)?;

        let mut name = [0u8; 80];
        let label = b"Pipit Virtual Input";
        name[..label.len()].copy_from_slice(label);
        let setup = UinputSetup {
            id: UinputId {
                bustype: 0x03,
                vendor: 0x1234,
                product: 0x5678,
                version: 1,
            },
            name,
            ff_effects_max: 0,
        };
        ioc(&file, UI_DEV_SETUP, setup)?;
        // UI_DEV_CREATE has no argument; passing 0 is accepted by the kernel.
        let result = unsafe { libc::ioctl(file.as_raw_fd(), UI_DEV_CREATE, 0) };
        if result < 0 {
            bail!(
                "uinput UI_DEV_CREATE failed: {}",
                std::io::Error::last_os_error()
            );
        }
        Ok(Self {
            file,
            _width: width,
            _height: height,
        })
    }

    fn emit(&self, events: &[InputEvent]) -> Result<()> {
        // SAFETY: InputEvent is repr(C) and events is a valid slice.
        let bytes = unsafe {
            std::slice::from_raw_parts(
                events.as_ptr().cast::<u8>(),
                std::mem::size_of_val(events),
            )
        };
        let mut file = &self.file;
        file.write_all(bytes).context("write uinput events")?;
        Ok(())
    }

    fn event(event_type: u16, code: u16, value: i32) -> InputEvent {
        InputEvent {
            time: libc::timeval {
                tv_sec: 0,
                tv_usec: 0,
            },
            event_type,
            code,
            value,
        }
    }

    pub fn pointer_motion_absolute(&self, x: f64, y: f64) -> Result<()> {
        let px = x.round().clamp(0.0, f64::from(self._width.saturating_sub(1))) as i32;
        let py = y.round().clamp(0.0, f64::from(self._height.saturating_sub(1))) as i32;
        self.emit(&[
            Self::event(EV_ABS, ABS_X, px),
            Self::event(EV_ABS, ABS_Y, py),
            Self::event(EV_SYN, SYN_REPORT, 0),
        ])
    }

    pub fn pointer_button(&self, button: i32, pressed: bool) -> Result<()> {
        let value = i32::from(pressed);
        self.emit(&[
            Self::event(EV_KEY, button as u16, value),
            Self::event(EV_SYN, SYN_REPORT, 0),
        ])
    }

    pub fn pointer_scroll_steps(&self, dx: i32, dy: i32) -> Result<()> {
        if dx == 0 && dy == 0 {
            return Ok(());
        }
        let mut events = Vec::new();
        if dy != 0 {
            events.push(Self::event(EV_REL, REL_WHEEL, -dy));
        }
        if dx != 0 {
            events.push(Self::event(EV_REL, REL_HWHEEL, dx));
        }
        events.push(Self::event(EV_SYN, SYN_REPORT, 0));
        self.emit(&events)
    }

    pub fn keyboard_keycode(&self, keycode: i32, pressed: bool) -> Result<()> {
        let value = i32::from(pressed);
        self.emit(&[
            Self::event(EV_KEY, keycode as u16, value),
            Self::event(EV_SYN, SYN_REPORT, 0),
        ])
    }
}

impl Drop for UinputBackend {
    fn drop(&mut self) {
        // SAFETY: the file descriptor is open; UI_DEV_DESTROY takes no argument.
        unsafe {
            libc::ioctl(self.file.as_raw_fd(), UI_DEV_DESTROY, 0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "requires /dev/uinput access"]
    fn creates_and_destroys_virtual_device() {
        let device = UinputBackend::new(1920, 1080).expect("create uinput device");
        drop(device);
    }

    #[test]
    fn builds_expected_event_structs() {
        let event = UinputBackend::event(EV_ABS, ABS_X, 42);
        assert_eq!(event.event_type, 3);
        assert_eq!(event.code, 0);
        assert_eq!(event.value, 42);
        assert_eq!(std::mem::size_of::<InputEvent>() > 0, true);
    }
}
