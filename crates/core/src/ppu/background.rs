//! Backgrounds: one line of one layer (GBATEK, "LCD VRAM Overview",
//! "LCD I/O BG Control", "LCD I/O BG Rotation/Scaling").
//!
//! `BGxCNT`: bits 0–1 priority, 2–3 tile data base (× 16 KB), 6 mosaic,
//! 7 colours (0 = 16 palettes of 16, 1 = one palette of 256), 8–12 map base
//! (× 2 KB), 13 affine wrap-around, 14–15 size.
//!
//! **Text** backgrounds scroll by `BGxHOFS` / `BGxVOFS` and wrap around.
//! Their map is made of 32×32-tile blocks of 2 KB: one, two side by side,
//! two stacked, or four (2×2). Each entry is a halfword: tile number (bits
//! 0–9), horizontal and vertical flip (10, 11), palette (12–15, 16-colour
//! tiles only).
//!
//! **Affine** backgrounds are square (128 to 1024 pixels), always 256
//! colours, with one byte per map entry. For each screen pixel the hardware
//! steps through the background from the line's reference point by (PA, PC)
//! per pixel; the reference point moves by (PB, PD) per line
//! ([`super::Ppu`]). Outside the background is transparent, or wraps if
//! bit 13 says so.
//!
//! **Bitmap** modes are an affine background 2 whose "map" is a picture:
//! mode 3 is 240×160 15-bit colours, mode 4 two 240×160 pages of palette
//! indices (0 = transparent), mode 5 two 160×128 pages of 15-bit colours.

use super::{
    FRAME_SELECT, Line, REG_BG0CNT, REG_BG0HOFS, REG_BG2PA, TRANSPARENT, VideoMemory, WIDTH,
};

/// Tiles can't come from the sprites' part of VRAM: in tile modes it starts
/// at 64 KB, and a background reaching it shows nothing there.
const BG_VRAM_END: usize = 0x1_0000;

/// Text background `bg`'s line `y`.
pub fn text(mem: &VideoMemory, bg: usize, y: usize) -> Line {
    let cnt = mem.reg(REG_BG0CNT + bg * 2);
    let hofs = usize::from(mem.reg(REG_BG0HOFS + bg * 4) & 0x1FF);
    let vofs = usize::from(mem.reg(REG_BG0HOFS + bg * 4 + 2) & 0x1FF);
    let tile_base = usize::from((cnt >> 2) & 3) * 0x4000;
    let map_base = usize::from((cnt >> 8) & 0x1F) * 0x800;
    let colors_256 = cnt & (1 << 7) != 0;
    let size = cnt >> 14;
    let width_mask = if size & 1 != 0 { 511 } else { 255 };
    let height_mask = if size & 2 != 0 { 511 } else { 255 };

    let map_y = (y + vofs) & height_mask;
    // The 2 KB block below the first: block 2 of four, block 1 of two stacked.
    let block_down = if map_y >= 256 {
        if size == 3 { 2 } else { 1 }
    } else {
        0
    };
    let row_base = map_base + block_down * 0x800 + (map_y % 256 / 8) * 64;

    let mut line = [TRANSPARENT; WIDTH];
    for (x, out) in line.iter_mut().enumerate() {
        let map_x = (x + hofs) & width_mask;
        let block_right = usize::from(map_x >= 256);
        let entry = mem.vram16(row_base + block_right * 0x800 + (map_x % 256 / 8) * 2);

        let tile = usize::from(entry & 0x3FF);
        let mut px = map_x % 8;
        let mut py = map_y % 8;
        if entry & (1 << 10) != 0 {
            px = 7 - px;
        }
        if entry & (1 << 11) != 0 {
            py = 7 - py;
        }
        *out = if colors_256 {
            let at = tile_base + tile * 64 + py * 8 + px;
            match if at < BG_VRAM_END { mem.vram8(at) } else { 0 } {
                0 => TRANSPARENT,
                index => mem.bg_color(usize::from(index)),
            }
        } else {
            let at = tile_base + tile * 32 + py * 4 + px / 2;
            let byte = if at < BG_VRAM_END { mem.vram8(at) } else { 0 };
            match (byte >> ((px & 1) * 4)) & 0xF {
                0 => TRANSPARENT,
                index => mem.bg_color(usize::from(entry >> 12) * 16 + usize::from(index)),
            }
        };
    }
    line
}

/// The per-pixel step (PA, PC) of affine background `bg` (2 or 3).
fn pixel_step(mem: &VideoMemory, bg: usize) -> (i32, i32) {
    let params = REG_BG2PA + (bg - 2) * 0x10;
    (
        i32::from(mem.reg(params) as i16),
        i32::from(mem.reg(params + 4) as i16),
    )
}

/// Walks one line of an affine layer: calls `texel(x, y)` for each screen
/// pixel's position in the layer, in whole pixels.
fn walk(
    mem: &VideoMemory,
    bg: usize,
    (ref_x, ref_y): (i32, i32),
    mut texel: impl FnMut(i32, i32) -> u16,
) -> Line {
    let (pa, pc) = pixel_step(mem, bg);
    let mut line = [TRANSPARENT; WIDTH];
    for (x, out) in line.iter_mut().enumerate() {
        let x = x as i32;
        *out = texel((ref_x + pa * x) >> 8, (ref_y + pc * x) >> 8);
    }
    line
}

/// Affine background `bg` (2 or 3) from its line's reference point.
pub fn affine(mem: &VideoMemory, bg: usize, reference: (i32, i32)) -> Line {
    let cnt = mem.reg(REG_BG0CNT + bg * 2);
    let tile_base = usize::from((cnt >> 2) & 3) * 0x4000;
    let map_base = usize::from((cnt >> 8) & 0x1F) * 0x800;
    let wrap = cnt & (1 << 13) != 0;
    let size = 128i32 << (cnt >> 14);
    let tiles_per_row = (size / 8) as usize;

    walk(mem, bg, reference, |mut tx, mut ty| {
        if wrap {
            tx &= size - 1;
            ty &= size - 1;
        } else if !(0..size).contains(&tx) || !(0..size).contains(&ty) {
            return TRANSPARENT;
        }
        let (tx, ty) = (tx as usize, ty as usize);
        let tile = usize::from(mem.vram8(map_base + (ty / 8) * tiles_per_row + tx / 8));
        let at = tile_base + tile * 64 + (ty % 8) * 8 + tx % 8;
        match if at < BG_VRAM_END { mem.vram8(at) } else { 0 } {
            0 => TRANSPARENT,
            index => mem.bg_color(usize::from(index)),
        }
    })
}

/// Background 2 in bitmap mode 3, 4 or 5, from its line's reference point.
pub fn bitmap(mem: &VideoMemory, mode: u16, reference: (i32, i32)) -> Line {
    let page = if mem.dispcnt() & FRAME_SELECT != 0 {
        0xA000
    } else {
        0
    };
    let (width, height) = if mode == 5 { (160, 128) } else { (240, 160) };
    walk(mem, 2, reference, |tx, ty| {
        if !(0..width).contains(&tx) || !(0..height).contains(&ty) {
            return TRANSPARENT;
        }
        let i = (ty * width + tx) as usize;
        match mode {
            3 => mem.vram16(i * 2) & 0x7FFF,
            4 => match mem.vram8(page + i) {
                0 => TRANSPARENT,
                index => mem.bg_color(usize::from(index)),
            },
            _ => mem.vram16(page + i * 2) & 0x7FFF,
        }
    })
}
