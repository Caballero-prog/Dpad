//! Sprites ("OBJs"): one line of the sprite layer (GBATEK, "LCD OBJ - OAM
//! Attributes", "LCD OBJ - VRAM Character Mapping").
//!
//! OAM holds 128 sprites of 8 bytes: three attribute halfwords, and a fourth
//! halfword that, across every 4 sprites, makes up the 32 affine parameter
//! groups (PA, PB, PC, PD).
//!
//! - Attribute 0: bits 0–7 Y, 8 affine, 9 double size (affine) or hidden
//!   (not affine), 10–11 mode (normal, semi-transparent, sprite window),
//!   12 mosaic, 13 256 colours, 14–15 shape.
//! - Attribute 1: bits 0–8 X (signed), 9–13 affine group (affine) or
//!   bits 12–13 horizontal and vertical flip (not affine), 14–15 size.
//! - Attribute 2: bits 0–9 tile, 10–11 priority, 12–15 palette.
//!
//! Sprite tiles live in VRAM from 64 KB (80 KB in the bitmap modes, which
//! use the first part for their picture), counted in 32-byte steps. With 2D
//! mapping a sprite's tile rows are 32 tiles apart, as if VRAM were a
//! 256-pixel-wide sheet; with 1D mapping they follow each other.
//!
//! For each pixel the sprite with the lowest priority number wins, and the
//! lower OAM number among equals.

use super::{OBJ_1D, TRANSPARENT, VideoMemory, WIDTH};

const OBJ_VRAM: usize = 0x1_0000;
/// In bitmap modes sprite tiles below this (numbers 0–511) aren't drawn.
const OBJ_VRAM_BITMAP_MODES: usize = 0x1_4000;

/// (width, height) by shape (square, wide, tall) and size.
const SIZES: [[(i32, i32); 4]; 3] = [
    [(8, 8), (16, 16), (32, 32), (64, 64)],
    [(16, 8), (32, 8), (32, 16), (64, 32)],
    [(8, 16), (8, 32), (16, 32), (32, 64)],
];

const MODE_SEMI_TRANSPARENT: u16 = 1;
const MODE_WINDOW: u16 = 2;

/// The sprite layer's line.
pub struct ObjLine {
    pub color: [u16; WIDTH],
    pub priority: [u8; WIDTH],
    pub semi_transparent: [bool; WIDTH],
    /// Pixels a sprite-window sprite covers.
    pub window: [bool; WIDTH],
}

impl ObjLine {
    pub fn empty() -> Self {
        Self {
            color: [TRANSPARENT; WIDTH],
            priority: [4; WIDTH],
            semi_transparent: [false; WIDTH],
            window: [false; WIDTH],
        }
    }
}

pub fn draw(mem: &VideoMemory, y: usize) -> ObjLine {
    let mut line = ObjLine::empty();
    let dispcnt = mem.dispcnt();
    let one_d = dispcnt & OBJ_1D != 0;
    let lowest_tile_address = if dispcnt & 7 >= 3 {
        OBJ_VRAM_BITMAP_MODES
    } else {
        OBJ_VRAM
    };
    let [.., mosaic_w, mosaic_h] = mem.mosaic();
    let oam16 = |at: usize| u16::from_le_bytes([mem.oam[at], mem.oam[at + 1]]);

    for i in 0..128 {
        let [a0, a1, a2] = [0, 2, 4].map(|o| oam16(i * 8 + o));
        let affine = a0 & (1 << 8) != 0;
        let double = affine && a0 & (1 << 9) != 0;
        if !affine && a0 & (1 << 9) != 0 {
            continue; // hidden
        }
        let mode = (a0 >> 10) & 3;
        let shape = usize::from(a0 >> 14);
        if mode == 3 || shape == 3 {
            continue; // not valid settings
        }
        let (w, h) = SIZES[shape][usize::from(a1 >> 14)];
        // The area the sprite covers on screen: double size gives an affine
        // sprite room to rotate.
        let (box_w, box_h) = if double { (w * 2, h * 2) } else { (w, h) };

        let mosaic = a0 & (1 << 12) != 0;
        let screen_y = (if mosaic { y - y % mosaic_h } else { y }) as i32;
        // Y wraps at 256, so a sprite near the bottom also shows at the top.
        let row = (screen_y - i32::from(a0 & 0xFF)).rem_euclid(256);
        if row >= box_h {
            continue;
        }
        let x0 = (i32::from(a1 & 0x1FF) << 23) >> 23; // signed 9-bit

        // From box position (bx, row) to texel position in the sprite.
        // Affine: through the matrix, about the centre, so the sprite turns
        // about its middle. Plain: as is, or flipped.
        let group = usize::from((a1 >> 9) & 0x1F) * 32;
        let [pa, pb, pc, pd] = [6, 14, 22, 30].map(|o| i32::from(oam16(group + o) as i16));
        let hflip = a1 & (1 << 12) != 0;
        let vflip = a1 & (1 << 13) != 0;
        let texel = |bx: i32| -> (i32, i32) {
            if affine {
                let (dx, dy) = (bx - box_w / 2, row - box_h / 2);
                (
                    ((pa * dx + pb * dy) >> 8) + w / 2,
                    ((pc * dx + pd * dy) >> 8) + h / 2,
                )
            } else {
                (
                    if hflip { w - 1 - bx } else { bx },
                    if vflip { h - 1 - row } else { row },
                )
            }
        };

        let colors_256 = a0 & (1 << 13) != 0;
        let mut tile = usize::from(a2 & 0x3FF);
        if colors_256 && !one_d {
            tile &= !1; // 2D mapping ignores the low bit for 256-colour tiles
        }
        let tile_step = if colors_256 { 2 } else { 1 };
        let row_stride = if one_d {
            (w / 8) as usize * tile_step
        } else {
            32
        };
        let priority = ((a2 >> 10) & 3) as u8;
        let palette = usize::from(a2 >> 12) * 16;

        for bx in 0..box_w {
            let x = x0 + bx;
            if !(0..WIDTH as i32).contains(&x) {
                continue;
            }
            let bx = if mosaic {
                bx - bx % mosaic_w as i32
            } else {
                bx
            };
            let (tx, ty) = texel(bx);
            if !(0..w).contains(&tx) || !(0..h).contains(&ty) {
                continue;
            }
            let (tx, ty) = (tx as usize, ty as usize);
            let t = tile + (ty / 8) * row_stride + (tx / 8) * tile_step;
            let base = OBJ_VRAM + (t & 0x3FF) * 32;
            let index = if colors_256 {
                let at = base + (ty % 8) * 8 + tx % 8;
                if base < lowest_tile_address {
                    0
                } else {
                    usize::from(mem.vram8(at))
                }
            } else {
                let at = base + (ty % 8) * 4 + tx % 8 / 2;
                if base < lowest_tile_address {
                    0
                } else {
                    usize::from((mem.vram8(at) >> ((tx & 1) * 4)) & 0xF)
                }
            };
            if index == 0 {
                continue;
            }
            let x = x as usize;
            if mode == MODE_WINDOW {
                line.window[x] = true;
            } else if priority < line.priority[x] {
                line.color[x] = mem.obj_color(if colors_256 { index } else { palette + index });
                line.priority[x] = priority;
                line.semi_transparent[x] = mode == MODE_SEMI_TRANSPARENT;
            }
        }
    }
    line
}
