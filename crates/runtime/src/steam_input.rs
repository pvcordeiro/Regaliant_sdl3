//! Direct Steam Controller input through SDL3.
//!
//! SDL is deliberately restricted to the gamepad and event subsystems. Its context, event pump
//! and gamepad handles stay on the runtime's main thread; guest threads only read the published
//! XInput-shaped snapshot. The native Steam Controller is selected by its Valve vendor ID and SDL
//! device name, so SDL's virtual Xbox pad is not counted a second time.

use parking_lot::Mutex;
use sdl3::event::Event;
use sdl3::gamepad::{Axis, Gamepad};
use sdl3::joystick::JoystickId;
use sdl3::{EventPump, GamepadSubsystem, Sdl};
use std::cell::RefCell;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::Relaxed};
use std::time::{Duration, Instant};
use windows_sys::Win32::UI::Input::XboxController::XINPUT_GAMEPAD;

const STEAM_VENDOR_ID: u16 = 0x28de;
const STEAM_TRACKPAD_RIGHT: i32 = 1;

#[derive(Clone, Copy)]
pub struct Snapshot {
    pub gamepad: XINPUT_GAMEPAD,
    pub packet: u32,
}

#[derive(Clone, Copy)]
struct Published {
    connected: bool,
    state: XINPUT_GAMEPAD,
    packet: u32,
}

static PUBLISHED: Mutex<Published> = Mutex::new(Published {
    connected: false,
    state: XINPUT_GAMEPAD {
        wButtons: 0,
        bLeftTrigger: 0,
        bRightTrigger: 0,
        sThumbLX: 0,
        sThumbLY: 0,
        sThumbRX: 0,
        sThumbRY: 0,
    },
    packet: 0,
});

/// Latest XInput-shaped rumble request from the guest thread.
static RUMBLE: AtomicU32 = AtomicU32::new(0);
static RUMBLE_GEN: AtomicU64 = AtomicU64::new(0);

struct Touch {
    id: JoystickId,
    pad: i32,
    finger: i32,
    x: f32,
    y: f32,
}

struct SdlInput {
    // Keep SDL alive for the lifetime of its subsystem and handles.
    _sdl: Sdl,
    subsystem: GamepadSubsystem,
    events: EventPump,
    pads: Vec<Gamepad>,
    touches: Vec<Touch>,
    rumble_gen: u64,
    rumble_at: Instant,
    rumble_warned: bool,
}

thread_local! {
    /// SDL objects are !Send and remain on the host main thread, which created them.
    static INPUT: RefCell<Option<SdlInput>> = const { RefCell::new(None) };
}

/// Initialize SDL before its gamepad subsystem is started. This is a soft dependency: failure
/// to initialize SDL leaves XInput and the direct PlayStation HID backend unchanged.
pub fn init() {
    if crate::input::SYSTEM_OFF.load(Relaxed) {
        return;
    }

    // HIDAPI's Steam driver is disabled by default for Bluetooth Steam Controllers.
    let _ = sdl3::hint::set("SDL_JOYSTICK_HIDAPI_STEAM", "1");
    let sdl = match sdl3::init() {
        Ok(sdl) => sdl,
        Err(e) => {
            crate::warn!(
                "controller: SDL3 did not initialize ({e}); direct Steam Controller input is unavailable"
            );
            return;
        }
    };
    let subsystem = match sdl.gamepad() {
        Ok(subsystem) => subsystem,
        Err(e) => {
            crate::warn!(
                "controller: SDL3 gamepad support did not initialize ({e}); direct Steam Controller input is unavailable"
            );
            return;
        }
    };
    let events = match sdl.event_pump() {
        Ok(events) => events,
        Err(e) => {
            crate::warn!(
                "controller: SDL3 event pump did not initialize ({e}); direct Steam Controller input is unavailable"
            );
            return;
        }
    };

    let mut input = SdlInput {
        _sdl: sdl,
        subsystem,
        events,
        pads: Vec::new(),
        touches: Vec::new(),
        rumble_gen: u64::MAX,
        rumble_at: Instant::now(),
        rumble_warned: false,
    };
    input.open_connected();
    INPUT.with(|slot| *slot.borrow_mut() = Some(input));
    crate::info!("controller: SDL3 gamepad input enabled for native Steam Controllers");
}

/// Match the native hardware rather than Steam Input's XInput-shaped virtual gamepad.
fn is_steam_controller(subsystem: &GamepadSubsystem, id: JoystickId) -> bool {
    subsystem.vendor_for_id(id) == Some(STEAM_VENDOR_ID)
        && subsystem
            .name_for_id(id)
            .is_ok_and(|name| name.to_ascii_lowercase().contains("steam controller"))
}

impl SdlInput {
    fn open_connected(&mut self) {
        match self.subsystem.gamepads() {
            Ok(ids) => {
                for id in ids {
                    self.open(id);
                }
            }
            Err(e) => crate::warn!("controller: SDL3 could not enumerate gamepads ({e})"),
        }
    }

    fn open(&mut self, id: JoystickId) {
        if !is_steam_controller(&self.subsystem, id)
            || self.pads.iter().any(|pad| pad.id().ok() == Some(id))
        {
            return;
        }
        match self.subsystem.open(id) {
            Ok(pad) => {
                crate::info!(
                    "controller: SDL3 opened native Steam Controller '{}'",
                    pad.name().as_deref().unwrap_or("unknown")
                );
                self.pads.push(pad);
            }
            Err(e) => crate::warn!("controller: SDL3 could not open Steam Controller {} ({e})", id.0),
        }
    }

    fn remove(&mut self, id: JoystickId) {
        self.pads.retain(|pad| pad.id().ok() != Some(id));
        self.touches.retain(|touch| touch.id != id);
        crate::info!("controller: SDL3 Steam Controller {} disconnected", id.0);
    }

    fn pump(&mut self) {
        // Collect first so the event pump's mutable borrow does not overlap handle updates.
        let events: Vec<Event> = self.events.poll_iter().collect();
        for event in events {
            match event {
                // SDL's added event carries an enumeration index; refresh the instance IDs.
                Event::ControllerDeviceAdded { .. } => self.open_connected(),
                Event::ControllerDeviceRemoved { which, .. } => self.remove(joystick_id(which)),
                Event::ControllerTouchpadDown {
                    which,
                    touchpad,
                    finger,
                    x,
                    y,
                    ..
                }
                | Event::ControllerTouchpadMotion {
                    which,
                    touchpad,
                    finger,
                    x,
                    y,
                    ..
                } if touchpad == STEAM_TRACKPAD_RIGHT => {
                    self.set_touch(joystick_id(which), touchpad, finger, x, y);
                }
                Event::ControllerTouchpadUp {
                    which,
                    touchpad,
                    finger,
                    ..
                } if touchpad == STEAM_TRACKPAD_RIGHT => {
                    let id = joystick_id(which);
                    self.touches
                        .retain(|t| !(t.id == id && t.pad == touchpad && t.finger == finger));
                }
                _ => {}
            }
        }

        self.pads.retain(Gamepad::connected);
        let mut connected = false;
        let mut merged = unsafe { std::mem::zeroed::<XINPUT_GAMEPAD>() };
        for pad in &self.pads {
            if !pad.connected() {
                continue;
            }
            connected = true;
            let mut state = read_gamepad(pad);
            if let Ok(id) = pad.id() {
                if let Some(touch) = self.touches.iter().find(|touch| touch.id == id) {
                    let (x, y) = touch_stick(touch.x, touch.y);
                    if axis_magnitude(x, y) > axis_magnitude(state.sThumbRX, state.sThumbRY) {
                        state.sThumbRX = x;
                        state.sThumbRY = y;
                    }
                }
            }
            merge(&mut merged, &state);
        }
        publish(connected, merged);
        self.update_rumble();
    }

    fn set_touch(&mut self, id: JoystickId, pad: i32, finger: i32, x: f32, y: f32) {
        if !self
            .pads
            .iter()
            .any(|gamepad| gamepad.id().ok() == Some(id))
        {
            return;
        }
        if let Some(touch) = self
            .touches
            .iter_mut()
            .find(|t| t.id == id && t.pad == pad && t.finger == finger)
        {
            touch.x = x;
            touch.y = y;
        } else {
            self.touches.push(Touch {
                id,
                pad,
                finger,
                x,
                y,
            });
        }
    }

    fn update_rumble(&mut self) {
        let request = RUMBLE.load(Relaxed);
        let generation = RUMBLE_GEN.load(Relaxed);
        let now = Instant::now();
        // SDL rumble requests expire; refresh an unchanged nonzero effect before it expires.
        if generation == self.rumble_gen
            && (request == 0 || now.duration_since(self.rumble_at) < Duration::from_millis(300))
        {
            return;
        }
        self.rumble_gen = generation;
        self.rumble_at = now;
        let (left, right) = ((request >> 16) as u16, request as u16);
        for pad in &mut self.pads {
            if let Err(e) = pad.set_rumble(left, right, 500) {
                if !self.rumble_warned {
                    crate::info!(
                        "controller: SDL3 rumble is unavailable on this Steam Controller ({e})"
                    );
                    self.rumble_warned = true;
                }
            }
        }
    }
}

fn joystick_id(id: u32) -> JoystickId {
    sdl3::sys::joystick::SDL_JoystickID(id)
}

fn read_gamepad(pad: &Gamepad) -> XINPUT_GAMEPAD {
    use sdl3::gamepad::Button as B;
    const DPAD_UP: u16 = 0x0001;
    const DPAD_DOWN: u16 = 0x0002;
    const DPAD_LEFT: u16 = 0x0004;
    const DPAD_RIGHT: u16 = 0x0008;
    const START: u16 = 0x0010;
    const BACK: u16 = 0x0020;
    const LEFT_THUMB: u16 = 0x0040;
    const RIGHT_THUMB: u16 = 0x0080;
    const LEFT_SHOULDER: u16 = 0x0100;
    const RIGHT_SHOULDER: u16 = 0x0200;
    const BUTTON_A: u16 = 0x1000;
    const BUTTON_B: u16 = 0x2000;
    const BUTTON_X: u16 = 0x4000;
    const BUTTON_Y: u16 = 0x8000;

    let mut buttons = 0;
    for (button, bit) in [
        (B::DPadUp, DPAD_UP),
        (B::DPadDown, DPAD_DOWN),
        (B::DPadLeft, DPAD_LEFT),
        (B::DPadRight, DPAD_RIGHT),
        (B::Start, START),
        (B::Back, BACK),
        (B::LeftStick, LEFT_THUMB),
        (B::RightStick, RIGHT_THUMB),
        (B::LeftShoulder, LEFT_SHOULDER),
        (B::RightShoulder, RIGHT_SHOULDER),
        (B::South, BUTTON_A),
        (B::East, BUTTON_B),
        (B::West, BUTTON_X),
        (B::North, BUTTON_Y),
        (B::Touchpad, BACK),
    ] {
        if pad.button(button) {
            buttons |= bit;
        }
    }

    XINPUT_GAMEPAD {
        wButtons: buttons,
        bLeftTrigger: trigger(pad.axis(Axis::TriggerLeft)),
        bRightTrigger: trigger(pad.axis(Axis::TriggerRight)),
        sThumbLX: pad.axis(Axis::LeftX),
        // SDL reports positive Y down; XInput's positive Y is up.
        sThumbLY: -pad.axis(Axis::LeftY),
        sThumbRX: pad.axis(Axis::RightX),
        sThumbRY: -pad.axis(Axis::RightY),
    }
}

fn trigger(value: i16) -> u8 {
    let value = (value as i32).clamp(0, i16::MAX as i32) as u32;
    ((value * 255 + i16::MAX as u32 / 2) / i16::MAX as u32) as u8
}

fn touch_stick(x: f32, y: f32) -> (i16, i16) {
    let axis = |value: f32| {
        let value = value.clamp(0.0, 1.0);
        let mut tilt = (value - 0.5) * 2.0;
        if tilt.abs() < 0.12 {
            tilt = 0.0;
        } else {
            tilt = tilt.signum() * (tilt.abs() - 0.12) / 0.88;
        }
        (tilt * i16::MAX as f32)
            .round()
            .clamp(i16::MIN as f32, i16::MAX as f32) as i16
    };
    (axis(x), axis(1.0 - y))
}

fn axis_magnitude(x: i16, y: i16) -> i32 {
    (x as i32).abs() + (y as i32).abs()
}

fn merge(into: &mut XINPUT_GAMEPAD, from: &XINPUT_GAMEPAD) {
    into.wButtons |= from.wButtons;
    into.bLeftTrigger = into.bLeftTrigger.max(from.bLeftTrigger);
    into.bRightTrigger = into.bRightTrigger.max(from.bRightTrigger);
    if axis_magnitude(from.sThumbLX, from.sThumbLY) > axis_magnitude(into.sThumbLX, into.sThumbLY) {
        into.sThumbLX = from.sThumbLX;
        into.sThumbLY = from.sThumbLY;
    }
    if axis_magnitude(from.sThumbRX, from.sThumbRY) > axis_magnitude(into.sThumbRX, into.sThumbRY) {
        into.sThumbRX = from.sThumbRX;
        into.sThumbRY = from.sThumbRY;
    }
}

fn same(a: &XINPUT_GAMEPAD, b: &XINPUT_GAMEPAD) -> bool {
    a.wButtons == b.wButtons
        && a.bLeftTrigger == b.bLeftTrigger
        && a.bRightTrigger == b.bRightTrigger
        && a.sThumbLX == b.sThumbLX
        && a.sThumbLY == b.sThumbLY
        && a.sThumbRX == b.sThumbRX
        && a.sThumbRY == b.sThumbRY
}

fn publish(connected: bool, state: XINPUT_GAMEPAD) {
    let mut published = PUBLISHED.lock();
    if connected != published.connected || !same(&state, &published.state) {
        published.packet = published.packet.wrapping_add(1);
    }
    published.connected = connected;
    published.state = state;
}

/// The SDL-owned controller snapshot, merged by the main input path with XInput and Sony HID.
pub fn state() -> Option<Snapshot> {
    let published = PUBLISHED.lock();
    published.connected.then_some(Snapshot {
        gamepad: published.state,
        packet: published.packet,
    })
}

/// Called by the runtime's main thread. The short sub-waits keep hot-plug and button latency low
/// without making the monitoring/control loop run more often than before.
pub fn wait_and_pump(duration: Duration) {
    let active = INPUT.with(|slot| slot.borrow().is_some());
    if !active {
        std::thread::sleep(duration);
        return;
    }
    let until = Instant::now() + duration;
    loop {
        pump();
        let now = Instant::now();
        if now >= until {
            break;
        }
        std::thread::sleep((until - now).min(Duration::from_millis(4)));
    }
}

fn pump() {
    if crate::input::SYSTEM_OFF.load(Relaxed) {
        return;
    }
    INPUT.with(|slot| {
        if let Some(input) = slot.borrow_mut().as_mut() {
            input.pump();
        }
    });
}

/// XInput-style rumble request from the guest, sent on the next SDL pump.
pub fn rumble(left: u16, right: u16) {
    RUMBLE.store(((left as u32) << 16) | right as u32, Relaxed);
    RUMBLE_GEN.fetch_add(1, Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn steam_trackpad_maps_to_centered_right_stick() {
        assert_eq!(touch_stick(0.5, 0.5), (0, 0));
        let (left, up) = touch_stick(0.0, 0.0);
        let (right, down) = touch_stick(1.0, 1.0);
        assert!(left < -30_000 && up > 30_000);
        assert!(right > 30_000 && down < -30_000);
    }

    #[test]
    fn trigger_range_is_clamped_and_scaled() {
        assert_eq!(trigger(-1), 0);
        assert_eq!(trigger(0), 0);
        assert_eq!(trigger(i16::MAX), 255);
    }
}
