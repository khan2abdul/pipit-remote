use std::collections::BTreeSet;

use anyhow::Result;

use crate::portal::PortalSession;
use crate::protocol::{Button, Message, PressState};

pub const BTN_LEFT: i32 = 0x110;
pub const BTN_RIGHT: i32 = 0x111;
pub const BTN_MIDDLE: i32 = 0x112;

pub const KEYCODE_MAX: u32 = 767;

pub fn button_code(button: Button) -> i32 {
    match button {
        Button::Left => BTN_LEFT,
        Button::Right => BTN_RIGHT,
        Button::Middle => BTN_MIDDLE,
    }
}

pub fn scroll_steps(delta: f64) -> i32 {
    if !delta.is_finite() {
        return 0;
    }
    (delta.round() as i32).clamp(-1000, 1000)
}

pub fn valid_keycode(keycode: u32) -> bool {
    keycode <= KEYCODE_MAX
}

#[derive(Default)]
pub struct InputController {
    pressed_keys: BTreeSet<i32>,
    pressed_buttons: BTreeSet<i32>,
}

impl InputController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn pressed_keys(&self) -> usize {
        self.pressed_keys.len()
    }

    pub fn pressed_buttons(&self) -> usize {
        self.pressed_buttons.len()
    }

    pub async fn handle(&mut self, portal: &PortalSession, message: &Message) -> Result<()> {
        match message {
            Message::InputPointer { x, y } => {
                if !x.is_finite() || !y.is_finite() || !(0.0..=1.0).contains(x) || !(0.0..=1.0).contains(y) {
                    return Ok(());
                }
                let max_x = f64::from(portal.logical_width.saturating_sub(1));
                let max_y = f64::from(portal.logical_height.saturating_sub(1));
                let px = (x * f64::from(portal.logical_width)).clamp(0.0, max_x);
                let py = (y * f64::from(portal.logical_height)).clamp(0.0, max_y);
                portal.pointer_motion_absolute(px, py).await?;
            }
            Message::InputButton { button, state } => {
                let code = button_code(*button);
                let pressed = matches!(state, PressState::Down);
                if pressed {
                    self.pressed_buttons.insert(code);
                } else {
                    self.pressed_buttons.remove(&code);
                }
                portal.pointer_button(code, pressed).await?;
            }
            Message::InputScroll { dx, dy } => {
                let steps_x = scroll_steps(*dx);
                let steps_y = scroll_steps(*dy);
                if steps_x != 0 || steps_y != 0 {
                    portal.pointer_scroll_steps(steps_x, steps_y).await?;
                }
            }
            Message::InputKey { keycode, state } => {
                if !valid_keycode(*keycode) {
                    return Ok(());
                }
                let code = *keycode as i32;
                let pressed = matches!(state, PressState::Down);
                if pressed {
                    self.pressed_keys.insert(code);
                } else {
                    self.pressed_keys.remove(&code);
                }
                portal.keyboard_keycode(code, pressed).await?;
            }
            _ => {}
        }
        Ok(())
    }

    pub async fn release_all(&mut self, portal: &PortalSession) {
        let keys: Vec<i32> = self.pressed_keys.iter().copied().collect();
        for key in keys {
            let _ = portal.keyboard_keycode(key, false).await;
        }
        self.pressed_keys.clear();
        let buttons: Vec<i32> = self.pressed_buttons.iter().copied().collect();
        for button in buttons {
            let _ = portal.pointer_button(button, false).await;
        }
        self.pressed_buttons.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_buttons_to_linux_evdev_codes() {
        assert_eq!(button_code(Button::Left), 272);
        assert_eq!(button_code(Button::Right), 273);
        assert_eq!(button_code(Button::Middle), 274);
    }

    #[test]
    fn scroll_rounds_to_whole_wheel_steps() {
        assert_eq!(scroll_steps(0.0), 0);
        assert_eq!(scroll_steps(0.4), 0);
        assert_eq!(scroll_steps(0.6), 1);
        assert_eq!(scroll_steps(1.0), 1);
        assert_eq!(scroll_steps(-1.0), -1);
        assert_eq!(scroll_steps(f64::NAN), 0);
        assert_eq!(scroll_steps(1.0e9), 1000);
    }

    #[test]
    fn rejects_keycodes_past_evdev_range() {
        assert!(valid_keycode(0));
        assert!(valid_keycode(30));
        assert!(valid_keycode(767));
        assert!(!valid_keycode(768));
    }
}
