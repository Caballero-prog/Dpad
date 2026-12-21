//! Putting the layers together: windows, priority and colour effects
//! (GBATEK, "LCD I/O Window Feature", "LCD I/O Color Special Effects").
//!
//! **Windows** decide which layers a pixel may show, and whether the colour
//! effect applies there. Window 0 beats window 1, which beats the sprite
//! window (pixels covered by sprites in window mode), which beats "outside".
//! `WININ` holds the settings for windows 0 and 1, `WINOUT` for outside and
//! the sprite window: bits 0–3 BG0–BG3, 4 sprites, 5 colour effect. With no
//! window switched on in `DISPCNT`, everything shows everywhere.
//!
//! **Priority**: the lowest priority number is on top; at equal numbers
//! sprites beat backgrounds and a lower-numbered background beats a higher.
//! Under everything is the backdrop, palette colour 0.
//!
//! **Colour effects** (`BLDCNT` bits 6–7) work on the top layer if it is a
//! "first target" (bits 0–5: BG0–BG3, sprites, backdrop):
//! - alpha blending mixes it with the layer under it, if that one is a
//!   "second target" (bits 8–13): `top × EVA/16 + under × EVB/16`;
//! - brighten moves it towards white by EVY/16, darken towards black.
//!
//! Semi-transparent sprites always blend with a second target under them,
//! whatever `BLDCNT` says.

use super::sprites::ObjLine;
use super::{
    Line, OBJ_WIN_ON, REG_BLDALPHA, REG_BLDCNT, REG_BLDY, REG_WIN0H, REG_WIN0V, REG_WININ,
    REG_WINOUT, TRANSPARENT, VideoMemory, WIDTH, WIN0_ON, WIN1_ON, put,
};

/// Layer numbers, as `BLDCNT` and the window registers count them.
const OBJ: usize = 4;
const BACKDROP: usize = 5;
/// The window setting for "the colour effect may apply here".
const EFFECT: u8 = 1 << 5;

pub fn line(mem: &VideoMemory, y: usize, bgs: &[Option<Line>; 4], objs: &ObjLine, row: &mut [u8]) {
    let dispcnt = mem.dispcnt();
    let backdrop = mem.bg_color(0);
    let priorities = [0, 1, 2, 3].map(|bg| (mem.reg(super::REG_BG0CNT + bg * 2) & 3) as u8);
    let windows = Windows::new(mem, dispcnt, y);

    let bldcnt = mem.reg(REG_BLDCNT);
    let effect = (bldcnt >> 6) & 3;
    let bldalpha = mem.reg(REG_BLDALPHA);
    let eva = (bldalpha & 0x1F).min(16);
    let evb = ((bldalpha >> 8) & 0x1F).min(16);
    let evy = (mem.reg(REG_BLDY) & 0x1F).min(16);
    let first_target = |layer: usize| bldcnt & (1 << layer) != 0;
    let second_target = |layer: usize| bldcnt & (1 << (8 + layer)) != 0;

    for (x, pixel) in row.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        let shown = windows.layers_at(x, objs.window[x]);

        // The top two layers with something at this pixel.
        let mut found = [(backdrop, BACKDROP); 2];
        let mut count = 0;
        'search: for priority in 0..4 {
            if shown & (1 << OBJ) != 0
                && objs.color[x] != TRANSPARENT
                && objs.priority[x] == priority
            {
                found[count] = (objs.color[x], OBJ);
                count += 1;
                if count == 2 {
                    break 'search;
                }
            }
            for bg in 0..4 {
                let Some(line) = &bgs[bg] else { continue };
                if shown & (1 << bg) != 0 && priorities[bg] == priority && line[x] != TRANSPARENT {
                    found[count] = (line[x], bg);
                    count += 1;
                    if count == 2 {
                        break 'search;
                    }
                }
            }
        }
        let [(top, top_layer), (under, under_layer)] = found;

        let semi_transparent = top_layer == OBJ && objs.semi_transparent[x];
        let color = if shown & EFFECT == 0 {
            top
        } else if semi_transparent && second_target(under_layer) {
            alpha(top, under, eva, evb)
        } else if first_target(top_layer) || semi_transparent {
            match effect {
                1 if second_target(under_layer) => alpha(top, under, eva, evb),
                2 => brighten(top, evy),
                3 => darken(top, evy),
                _ => top,
            }
        } else {
            top
        };
        put(pixel, color);
    }
}

/// The windows on one line.
struct Windows {
    any_on: bool,
    /// Window 0 and 1's horizontal ranges, if on and covering this line.
    ranges: [Option<(usize, usize)>; 2],
    obj_window_on: bool,
    /// What shows in window 0, window 1, outside, and the sprite window.
    settings: [u8; 4],
}

impl Windows {
    fn new(mem: &VideoMemory, dispcnt: u16, y: usize) -> Self {
        let winin = mem.reg(REG_WININ);
        let winout = mem.reg(REG_WINOUT);
        let ranges = [0, 1].map(|n| {
            if dispcnt & (WIN0_ON << n) == 0 {
                return None;
            }
            let (top, bottom) = edges(mem.reg(REG_WIN0V + n * 2), 160);
            let (left, right) = edges(mem.reg(REG_WIN0H + n * 2), WIDTH);
            (top..bottom).contains(&y).then_some((left, right))
        });
        Self {
            any_on: dispcnt & (WIN0_ON | WIN1_ON | OBJ_WIN_ON) != 0,
            ranges,
            obj_window_on: dispcnt & OBJ_WIN_ON != 0,
            settings: [
                winin as u8,
                (winin >> 8) as u8,
                winout as u8,
                (winout >> 8) as u8,
            ]
            .map(|s| s & 0x3F),
        }
    }

    /// The layers (and effect bit) that may show at pixel `x`.
    fn layers_at(&self, x: usize, in_obj_window: bool) -> u8 {
        if !self.any_on {
            return 0x3F;
        }
        for (n, range) in self.ranges.iter().enumerate() {
            if matches!(range, Some((left, right)) if (*left..*right).contains(&x)) {
                return self.settings[n];
            }
        }
        if self.obj_window_on && in_obj_window {
            return self.settings[3];
        }
        self.settings[2]
    }
}

/// A window register: the first edge in the high byte, the second (one past
/// the end) in the low byte. GBATEK: an end past the screen, or before the
/// start, counts as the screen's edge.
fn edges(reg: u16, limit: usize) -> (usize, usize) {
    let start = usize::from(reg >> 8);
    let end = usize::from(reg & 0xFF);
    if end > limit || start > end {
        (start, limit)
    } else {
        (start, end)
    }
}

fn channels(color: u16) -> [u16; 3] {
    [color & 0x1F, (color >> 5) & 0x1F, (color >> 10) & 0x1F]
}

fn from_channels([r, g, b]: [u16; 3]) -> u16 {
    r | g << 5 | b << 10
}

fn alpha(top: u16, under: u16, eva: u16, evb: u16) -> u16 {
    let (a, b) = (channels(top), channels(under));
    from_channels([0, 1, 2].map(|i| ((a[i] * eva + b[i] * evb) / 16).min(31)))
}

fn brighten(color: u16, evy: u16) -> u16 {
    from_channels(channels(color).map(|c| c + (31 - c) * evy / 16))
}

fn darken(color: u16, evy: u16) -> u16 {
    from_channels(channels(color).map(|c| c - c * evy / 16))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn effect_arithmetic() {
        let white = 0x7FFF;
        let red = 0x001F;
        assert_eq!(
            alpha(red, 0x7C00, 8, 8),
            0x000F | 0x000F << 10,
            "half red, half blue"
        );
        assert_eq!(alpha(white, white, 16, 16), white, "clamped at 31");
        assert_eq!(brighten(0, 16), white);
        assert_eq!(brighten(0, 8), 0x000F | 0x000F << 5 | 0x000F << 10);
        assert_eq!(darken(white, 16), 0);
        assert_eq!(darken(red, 8), 0x0010);
    }

    #[test]
    fn window_edges_follow_gbatek() {
        assert_eq!(edges(0x10_20, 240), (0x10, 0x20));
        assert_eq!(edges(0x10_F8, 240), (0x10, 240), "end past the screen");
        assert_eq!(edges(0x30_20, 240), (0x30, 240), "end before the start");
    }
}
