//! The window's shape while a game is open: exactly the bar and the handheld
//! under it, at a whole number of screen pixels per GBA pixel (the "step"), so
//! the picture is sharp.
//!
//! In full screen nothing is changed; the window gets its shape when that ends.

use std::sync::Mutex;
use tauri::window::Color;
use tauri::{LogicalSize, Manager, PhysicalPosition, PhysicalSize, State, Theme, WebviewWindow};

/// The handheld, in GBA pixels. The same numbers are in src/game/Game.svelte.
const WIDTH: u32 = 292;
const HEIGHT: u32 = 410;
/// The narrowest window with room for the bar, in CSS pixels.
const NARROWEST: f64 = 380.0;

/// The bar's height in screen pixels; the same as in src/window.svelte.ts.
/// `scale` is how many screen pixels make a CSS one.
fn bar(step: u32, scale: f64) -> u32 {
    let compact = f64::from(WIDTH * step) / scale < 520.0;
    (if compact { 48.0 } else { 64.0 } * scale).round() as u32
}

fn size(step: u32, scale: f64) -> PhysicalSize<u32> {
    PhysicalSize::new(WIDTH * step, HEIGHT * step + bar(step, scale))
}

/// The largest step that fits in `room`.
fn largest(room: PhysicalSize<u32>, scale: f64) -> u32 {
    let fits = |step: &u32| {
        let size = size(*step, scale);
        size.width <= room.width && size.height <= room.height
    };
    (2..).take_while(fits).last().unwrap_or(1)
}

/// The smallest step with room for the bar.
fn smallest(scale: f64) -> u32 {
    (NARROWEST * scale / f64::from(WIDTH)).ceil() as u32
}

/// The step nearest to a window dragged to `now`, going by the side that was
/// moved most.
fn nearest(now: PhysicalSize<u32>, step: u32, scale: f64) -> u32 {
    let wide = f64::from(now.width) / f64::from(WIDTH);
    let high = f64::from(now.height.saturating_sub(bar(step, scale))) / f64::from(HEIGHT);
    let moved = |to: f64| (to - f64::from(step)).abs();
    let to = if moved(wide) > moved(high) {
        wide
    } else {
        high
    };
    to.round() as u32
}

/// The Library's window, while the game's shape is on it.
struct Library {
    position: PhysicalPosition<i32>,
    size: PhysicalSize<u32>,
    maximised: bool,
}

#[derive(Default)]
struct Shape {
    /// A game is open.
    playing: bool,
    library: Option<Library>,
    /// The last step used, kept until Dpad closes.
    step: Option<u32>,
}

#[derive(Default)]
pub struct GameWindow(Mutex<Shape>);

impl GameWindow {
    fn fit(&self, window: &WebviewWindow) -> tauri::Result<()> {
        let mut shape = self.0.lock().unwrap();
        shape.playing = true;
        if window.is_fullscreen()? {
            return Ok(());
        }
        let entering = shape.library.is_none();
        if entering {
            let maximised = window.is_maximized()?;
            if maximised {
                window.unmaximize()?;
            }
            shape.library = Some(Library {
                position: window.outer_position()?,
                size: window.inner_size()?,
                maximised,
            });
            window.set_maximizable(false)?;
        }
        let Some(monitor) = window.current_monitor()? else {
            return Ok(());
        };
        let area = monitor.work_area();
        let scale = window.scale_factor()?;
        let now = window.inner_size()?;
        let outer = window.outer_size()?;
        let (frame_x, frame_y) = (outer.width - now.width, outer.height - now.height);
        let room = PhysicalSize::new(
            area.size.width.saturating_sub(frame_x),
            area.size.height.saturating_sub(frame_y),
        );
        let most = largest(room, scale);
        // Unless even that is too big for the screen.
        let least = smallest(scale).min(most);
        let wanted = match shape.step {
            Some(step) if !entering => nearest(now, step, scale),
            Some(step) => step,
            None => most,
        };
        let step = wanted.clamp(least, most);
        shape.step = Some(step);
        let new = size(step, scale);
        if new == now {
            return Ok(());
        }
        // Centred where the Library was; later it grows from its corner.
        let mut to = window.outer_position()?;
        if entering {
            to.x += (now.width as i32 - new.width as i32) / 2;
            to.y += (now.height as i32 - new.height as i32) / 2;
        }
        // Never past the edge of the screen.
        let last_x = area.position.x + area.size.width as i32 - (new.width + frame_x) as i32;
        let last_y = area.position.y + area.size.height as i32 - (new.height + frame_y) as i32;
        to.x = to.x.min(last_x).max(area.position.x);
        to.y = to.y.min(last_y).max(area.position.y);
        window.set_min_size(Some(size(least, scale)))?;
        window.set_size(new)?;
        window.set_position(to)
    }

    /// Puts the Library's window back as it was.
    pub fn leave(&self, window: &WebviewWindow) -> tauri::Result<()> {
        let mut shape = self.0.lock().unwrap();
        shape.playing = false;
        if window.is_fullscreen()? {
            return Ok(());
        }
        let Some(library) = shape.library.take() else {
            return Ok(());
        };
        window.set_maximizable(true)?;
        let config = &window.config().app.windows[0];
        window.set_min_size(
            config
                .min_width
                .zip(config.min_height)
                .map(|(width, height)| LogicalSize::new(width, height)),
        )?;
        window.set_size(library.size)?;
        window.set_position(library.position)?;
        if library.maximised {
            window.maximize()?;
        }
        Ok(())
    }
}

/// Goes to full screen, or back to the shape the open screen needs.
#[tauri::command(async)]
pub fn set_full_screen(on: bool, window: WebviewWindow, shape: State<GameWindow>) {
    let switch = || {
        window.set_fullscreen(on)?;
        if on {
            return Ok(());
        }
        let playing = shape.0.lock().unwrap().playing;
        if playing {
            shape.fit(&window)
        } else {
            shape.leave(&window)
        }
    };
    if let Err(e) = switch() {
        tracing::warn!("Can't change full screen: {e}");
    }
}

/// Makes the window fit the handheld: when a game opens, and after the
/// window's edge was dragged.
#[tauri::command(async)]
pub fn fit_window(window: WebviewWindow, shape: State<GameWindow>) {
    if let Err(e) = shape.fit(&window) {
        tracing::warn!("Can't fit the window: {e}");
    }
}

/// The window's own colour, seen before the page is drawn and at the edges
/// while resizing, and the look of Windows' own choosers. The colours are
/// --background in src/styles/colours.css.
pub fn colour(window: &WebviewWindow, dark: bool) {
    let (theme, colour) = if dark {
        (Theme::Dark, Color(0x0F, 0x17, 0x2A, 0xFF))
    } else {
        (Theme::Light, Color(0xF8, 0xFA, 0xFC, 0xFF))
    };
    let set = || {
        window.set_theme(Some(theme))?;
        window.set_background_color(Some(colour))
    };
    if let Err(e) = set() {
        tracing::warn!("Can't colour the window: {e}");
    }
}

/// Puts off the screen going dark and the PC going to sleep, as a key press
/// would: Windows doesn't count a gamepad as use. Called again and again.
#[cfg(windows)]
pub fn keep_screen_on() {
    const ES_SYSTEM_REQUIRED: u32 = 1;
    const ES_DISPLAY_REQUIRED: u32 = 2;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetThreadExecutionState(flags: u32) -> u32;
    }
    // SAFETY: a plain Windows call with constant flags and no pointers.
    unsafe {
        SetThreadExecutionState(ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED);
    }
}

#[cfg(not(windows))]
pub fn keep_screen_on() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_largest_step_fits_both_ways_with_the_bar() {
        assert_eq!(largest(PhysicalSize::new(2560, 1528), 1.5), 3);
        assert_eq!(largest(PhysicalSize::new(600, 1528), 1.0), 2);
        assert_eq!(largest(PhysicalSize::new(584, 884), 1.0), 2);
        assert_eq!(largest(PhysicalSize::new(584, 883), 1.0), 1);
        assert_eq!(largest(PhysicalSize::new(200, 200), 1.0), 1);
    }

    #[test]
    fn the_bar_is_lower_in_a_narrow_window() {
        assert_eq!(size(2, 1.0), PhysicalSize::new(584, 820 + 64));
        assert_eq!(size(2, 1.5), PhysicalSize::new(584, 820 + 72));
        assert_eq!(size(3, 1.5), PhysicalSize::new(876, 1230 + 96));
    }

    #[test]
    fn the_smallest_step_has_room_for_the_bar() {
        assert_eq!(smallest(1.0), 2);
        assert_eq!(smallest(1.5), 2);
        assert_eq!(smallest(2.0), 3);
    }

    #[test]
    fn a_dragged_window_goes_to_the_nearest_step() {
        let to = |wide: u32, high: u32| nearest(PhysicalSize::new(wide, high + 64), 3, 1.0);
        assert_eq!(nearest(size(3, 1.0), 3, 1.0), 3);
        assert_eq!(to(292 * 3, 410 * 2 + 100), 2);
        assert_eq!(to(292 * 4 - 50, 410 * 3), 4);
        assert_eq!(to(292 * 3 - 50, 410 * 3), 3);
    }
}
