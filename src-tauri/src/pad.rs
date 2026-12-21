//! Gamepads, read with gilrs on a thread of their own. The page hears what is
//! held whenever that changes (`pad`) and decides what each button does
//! (src/pad.svelte.ts), as with the keyboard.

use gilrs::{Axis, Button, Gamepad, Gilrs};
use serde::Serialize;
use std::sync::Mutex;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, State};

/// Whose names the buttons go by.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// Also for makers not listed: most pads for a PC are like it.
    #[default]
    Xbox,
    PlayStation,
    Nintendo,
}

/// What the page hears.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Pad {
    connected: bool,
    /// Of the pad used last, as Windows calls it.
    name: String,
    /// Of the same pad.
    kind: Kind,
    /// The buttons held on any pad, by gilrs's names, which go by place
    /// (`South`, `LeftTrigger2`), and the left stick's directions (`StickUp`).
    held: Vec<String>,
}

#[derive(Default)]
pub struct Now(Mutex<Pad>);

/// Not `Mode`, the maker's own button: Windows uses that one.
const BUTTONS: [Button; 16] = [
    Button::South,
    Button::East,
    Button::North,
    Button::West,
    Button::LeftTrigger,
    Button::LeftTrigger2,
    Button::RightTrigger,
    Button::RightTrigger2,
    Button::Select,
    Button::Start,
    Button::LeftThumb,
    Button::RightThumb,
    Button::DPadUp,
    Button::DPadDown,
    Button::DPadLeft,
    Button::DPadRight,
];

/// How far the stick must lean to count as a direction, and to go on
/// counting: less, so a stick held near the edge doesn't flicker.
const TILT: f32 = 0.5;
const STILL_TILT: f32 = 0.35;

/// Starts reading gamepads. If that fails, Dpad goes on without them.
pub fn start(app: AppHandle) {
    let read = move || {
        let mut gilrs = match Gilrs::new() {
            Ok(gilrs) => gilrs,
            Err(e) => {
                tracing::warn!("Gamepads don't work: {e}");
                return;
            }
        };
        let mut last = None;
        let mut kind = Kind::default();
        let mut before = Vec::new();
        loop {
            // A pad plugged in before Dpad started may send no event, so look
            // now and then.
            if let Some(event) = gilrs.next_event_blocking(Some(Duration::from_millis(250))) {
                last = Some(event.id);
                let pad = gilrs.gamepad(event.id);
                if event.event == gilrs::EventType::Connected {
                    tracing::info!(
                        "Gamepad: {} ({:04x?}), {:?}",
                        pad.name(),
                        pad.vendor_id(),
                        kind_of(pad.vendor_id())
                    );
                }
            }
            let used = last
                .and_then(|id| gilrs.connected_gamepad(id))
                .or_else(|| gilrs.gamepads().next().map(|(_, pad)| pad));
            // Without a pad, the buttons keep their last names.
            if let Some(pad) = used {
                kind = kind_of(pad.vendor_id());
            }
            let mut pad = Pad {
                name: used.map_or_else(String::new, |pad| pad.name().to_owned()),
                kind,
                ..Pad::default()
            };
            for (_, one) in gilrs.gamepads() {
                pad.connected = true;
                add_held(&one, &before, &mut pad.held);
            }
            before.clone_from(&pad.held);
            let mut now = app.state::<Now>().inner().0.lock().unwrap();
            if *now != pad {
                now.clone_from(&pad);
                let _ = app.emit("pad", pad);
            }
        }
    };
    if let Err(e) = std::thread::Builder::new().name("pads".into()).spawn(read) {
        tracing::warn!("Gamepads don't work: {e}");
    }
}

fn kind_of(maker: Option<u16>) -> Kind {
    match maker {
        Some(0x054C) => Kind::PlayStation,
        Some(0x057E) => Kind::Nintendo,
        _ => Kind::Xbox,
    }
}

/// Adds what is held on `pad` to `held`; `before` is what was held so far.
fn add_held(pad: &Gamepad, before: &[String], held: &mut Vec<String>) {
    let (x, y) = (pad.value(Axis::LeftStickX), pad.value(Axis::LeftStickY));
    let buttons = BUTTONS
        .into_iter()
        .filter(|&button| pad.is_pressed(button))
        .map(|button| format!("{button:?}"));
    let stick = [
        (y, "StickUp"),
        (-y, "StickDown"),
        (-x, "StickLeft"),
        (x, "StickRight"),
    ]
    .into_iter()
    .filter(|(lean, name)| {
        let held = before.iter().any(|b| b == name);
        *lean > if held { STILL_TILT } else { TILT }
    })
    .map(|(_, name)| name.to_owned());
    for name in buttons.chain(stick) {
        if !held.contains(&name) {
            held.push(name);
        }
    }
}

/// The gamepads as they are now, for a page that has just started.
#[tauri::command]
pub fn pad(now: State<Now>) -> Pad {
    now.0.lock().unwrap().clone()
}
