//! The PPU (picture processing unit): screen timing and drawing.
//!
//! ## Timing (GBATEK, "LCD Dimensions and Timings")
//! A frame is 228 lines of 1232 cycles. Each line is 1006 cycles of drawing
//! ("HDraw") then 226 of HBlank. Lines 0–159 are visible; 160–227 are VBlank.
//! Two scheduler alarms drive it, each booking the other:
//! - **HBlank**: set the HBlank flag, draw the line (if visible), HBlank IRQ.
//! - **HDraw** (next line): clear HBlank, count `VCOUNT` up, VBlank at line
//!   160 (flag + IRQ; the frame is complete), VBlank flag off again at 227,
//!   and the VCount-match flag + IRQ when `VCOUNT` equals the line the game
//!   asked for in `DISPSTAT`.
//!
//! ## Drawing, one line at a time
//! 1. Each enabled background draws its line into a [`Line`] of colours,
//!    with transparent pixels marked ([`background`]): text (tiled,
//!    scrolling) backgrounds, affine (rotated and scaled) ones, and the
//!    bitmap modes 3–5, which are affine too.
//! 2. The sprites draw theirs ([`sprites`]): for each pixel the colour and
//!    priority of the sprite that wins it, whether it is semi-transparent,
//!    and whether a sprite marks it as inside the sprite window.
//! 3. [`compose`] picks, for each pixel, which layers the windows let through,
//!    the top two of those by priority, and applies the colour effect
//!    (alpha blending, brightening or darkening).
//!
//! | Mode | BG0 | BG1 | BG2 | BG3 |
//! |---|---|---|---|---|
//! | 0 | text | text | text | text |
//! | 1 | text | text | affine | |
//! | 2 | | | affine | affine |
//! | 3–5 | | | bitmap | |
//!
//! Not modelled: the limit on how many sprite pixels fit in one line, and
//! changes the game makes in the middle of a line (each line is drawn whole
//! at the start of its HBlank, from the registers as they are then).

mod background;
mod compose;
mod sprites;
#[cfg(test)]
mod tests;

use crate::bus::irq;
use serde::{Deserialize, Serialize};

pub const WIDTH: usize = 240;
pub const HEIGHT: usize = 160;
/// One frame as RGBA bytes.
pub const FRAME_BYTES: usize = WIDTH * HEIGHT * 4;

pub const HDRAW_CYCLES: u64 = 1006;
pub const HBLANK_CYCLES: u64 = 226;
pub const CYCLES_PER_LINE: u64 = HDRAW_CYCLES + HBLANK_CYCLES;
const LINES: u16 = 228;
const VBLANK_START: u16 = 160;
const VBLANK_FLAG_END: u16 = 227;

// DISPSTAT bits.
const VBLANK_FLAG: u16 = 1 << 0;
const HBLANK_FLAG: u16 = 1 << 1;
const VCOUNT_FLAG: u16 = 1 << 2;
const VBLANK_IRQ: u16 = 1 << 3;
const HBLANK_IRQ: u16 = 1 << 4;
const VCOUNT_IRQ: u16 = 1 << 5;
/// Bits the game can write: the three IRQ enables and the VCount target.
const DISPSTAT_WRITABLE: u16 = 0xFF38;

// DISPCNT bits.
const FRAME_SELECT: u16 = 1 << 4;
const OBJ_1D: u16 = 1 << 6;
const FORCED_BLANK: u16 = 1 << 7;
const BG0_ON: u16 = 1 << 8;
const OBJ_ON: u16 = 1 << 12;
const WIN0_ON: u16 = 1 << 13;
const WIN1_ON: u16 = 1 << 14;
const OBJ_WIN_ON: u16 = 1 << 15;

// Video register offsets (from 0x0400_0000), as far as drawing needs them.
const REG_DISPCNT: usize = 0x00;
const REG_BG0CNT: usize = 0x08;
const REG_BG0HOFS: usize = 0x10;
/// BG2's affine parameters PA, PB, PC, PD; BG3's are 0x10 further on.
const REG_BG2PA: usize = 0x20;
const REG_WIN0H: usize = 0x40;
const REG_WIN0V: usize = 0x44;
const REG_WININ: usize = 0x48;
const REG_WINOUT: usize = 0x4A;
const REG_MOSAIC: usize = 0x4C;
const REG_BLDCNT: usize = 0x50;
const REG_BLDALPHA: usize = 0x52;
const REG_BLDY: usize = 0x54;

/// Bit 6 of `BGxCNT` and attribute 0 bit 12 of a sprite: mosaic on.
const MOSAIC_ON: u16 = 1 << 6;

/// A layer's line: 15-bit colours, or [`TRANSPARENT`].
pub type Line = [u16; WIDTH];
/// Marks a pixel where the layer shows nothing (colours use bits 0–14).
pub const TRANSPARENT: u16 = 0x8000;

/// What drawing a line reads.
pub struct VideoMemory<'a> {
    /// The I/O registers (at least the video ones, `0x00..0x56`).
    pub io: &'a [u8],
    pub vram: &'a [u8],
    pub palette: &'a [u8],
    pub oam: &'a [u8],
}

impl VideoMemory<'_> {
    fn reg(&self, offset: usize) -> u16 {
        u16::from_le_bytes([self.io[offset], self.io[offset + 1]])
    }

    fn dispcnt(&self) -> u16 {
        self.reg(REG_DISPCNT)
    }

    /// The mosaic block sizes: (BG width, BG height, OBJ width, OBJ height).
    fn mosaic(&self) -> [usize; 4] {
        let m = self.reg(REG_MOSAIC);
        [0, 4, 8, 12].map(|shift| usize::from((m >> shift) & 0xF) + 1)
    }

    fn vram8(&self, offset: usize) -> u8 {
        self.vram[offset]
    }

    fn vram16(&self, offset: usize) -> u16 {
        u16::from_le_bytes([self.vram[offset], self.vram[offset + 1]])
    }

    /// Background palette entry `index` (the first 256 colours).
    fn bg_color(&self, index: usize) -> u16 {
        u16::from_le_bytes([self.palette[index * 2], self.palette[index * 2 + 1]]) & 0x7FFF
    }

    /// Sprite palette entry `index` (the second 256 colours).
    fn obj_color(&self, index: usize) -> u16 {
        self.bg_color(256 + index)
    }
}

/// How a background is drawn in the current mode.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum BgKind {
    Text,
    Affine,
    Bitmap,
}

fn bg_kind(mode: u16, bg: usize) -> Option<BgKind> {
    match (mode, bg) {
        (0, _) | (1, 0 | 1) => Some(BgKind::Text),
        (1, 2) | (2, 2 | 3) => Some(BgKind::Affine),
        (3..=5, 2) => Some(BgKind::Bitmap),
        _ => None,
    }
}

#[derive(Serialize, Deserialize)]
pub struct Ppu {
    /// The line being drawn (`VCOUNT`).
    vcount: u16,
    /// `DISPSTAT`: flags in bits 0–2, the game's settings above.
    dispstat: u16,
    /// The affine backgrounds' reference points (BG2 X, BG2 Y, BG3 X, BG3 Y)
    /// as last written, in 1/256 pixels...
    reference_regs: [i32; 4],
    /// ...and as the hardware uses them: loaded from the registers when
    /// written and at VBlank, moved by PB / PD after each line.
    reference: [i32; 4],
    /// The picture, RGBA, row by row.
    frame: Box<[u8]>,
    /// Set when VBlank starts: the frame is complete.
    frame_ready: bool,
}

impl Ppu {
    pub fn new() -> Self {
        let mut frame = vec![0u8; FRAME_BYTES].into_boxed_slice();
        for pixel in frame.as_chunks_mut::<4>().0 {
            pixel[3] = 0xFF;
        }
        Self {
            vcount: 0,
            dispstat: 0,
            reference_regs: [0; 4],
            reference: [0; 4],
            frame,
            frame_ready: false,
        }
    }

    pub fn frame(&self) -> &[u8] {
        &self.frame
    }

    pub fn vcount(&self) -> u16 {
        self.vcount
    }

    pub fn dispstat(&self) -> u16 {
        self.dispstat
    }

    /// The game writes `DISPSTAT`; the flags are read-only.
    pub fn write_dispstat(&mut self, value: u16) {
        self.dispstat = (self.dispstat & !DISPSTAT_WRITABLE) | (value & DISPSTAT_WRITABLE);
    }

    /// The game wrote a reference point register: `which` is 0–3 for BG2X,
    /// BG2Y, BG3X, BG3Y; `value` the whole 32-bit register (a 28-bit signed
    /// number of 1/256 pixels). It takes effect from the next line.
    pub fn write_reference(&mut self, which: usize, value: u32) {
        let value = ((value << 4) as i32) >> 4;
        self.reference_regs[which] = value;
        self.reference[which] = value;
    }

    /// Whether a frame was completed (since the last call).
    pub fn take_frame_ready(&mut self) -> bool {
        std::mem::take(&mut self.frame_ready)
    }

    /// HBlank starts. Returns the interrupts to request.
    pub fn hblank(&mut self, mem: VideoMemory) -> u16 {
        self.dispstat |= HBLANK_FLAG;
        if usize::from(self.vcount) < HEIGHT {
            self.draw_line(usize::from(self.vcount), &mem);
            // The affine backgrounds move on by one line: (PB, PD).
            for bg in 0..2 {
                let params = REG_BG2PA + bg * 0x10;
                self.reference[bg * 2] += i32::from(mem.reg(params + 2) as i16);
                self.reference[bg * 2 + 1] += i32::from(mem.reg(params + 6) as i16);
            }
        }
        if self.dispstat & HBLANK_IRQ != 0 {
            irq::HBLANK
        } else {
            0
        }
    }

    /// The next line starts. Returns the interrupts to request.
    pub fn next_line(&mut self) -> u16 {
        let mut irqs = 0;
        self.dispstat &= !HBLANK_FLAG;
        self.vcount = (self.vcount + 1) % LINES;
        match self.vcount {
            VBLANK_START => {
                self.dispstat |= VBLANK_FLAG;
                self.frame_ready = true;
                self.reference = self.reference_regs;
                if self.dispstat & VBLANK_IRQ != 0 {
                    irqs |= irq::VBLANK;
                }
            }
            VBLANK_FLAG_END => self.dispstat &= !VBLANK_FLAG,
            _ => {}
        }
        if self.vcount == self.dispstat >> 8 {
            self.dispstat |= VCOUNT_FLAG;
            if self.dispstat & VCOUNT_IRQ != 0 {
                irqs |= irq::VCOUNT;
            }
        } else {
            self.dispstat &= !VCOUNT_FLAG;
        }
        irqs
    }

    fn draw_line(&mut self, y: usize, mem: &VideoMemory) {
        let rows = y * WIDTH * 4..(y + 1) * WIDTH * 4;
        let dispcnt = mem.dispcnt();
        if dispcnt & FORCED_BLANK != 0 {
            // The screen shows white while the game has it switched off.
            self.frame[rows].fill(0xFF);
            return;
        }
        let mode = dispcnt & 7;
        if mode > 5 {
            warn_once!("invalid display mode {mode}; showing the backdrop");
        }
        let [mosaic_w, mosaic_h, ..] = mem.mosaic();

        let mut bgs: [Option<Line>; 4] = [None; 4];
        for (bg, slot) in bgs.iter_mut().enumerate() {
            if dispcnt & (BG0_ON << bg) == 0 {
                continue;
            }
            let Some(kind) = bg_kind(mode, bg) else {
                continue;
            };
            let cnt = mem.reg(REG_BG0CNT + bg * 2);
            let mosaic = cnt & MOSAIC_ON != 0;
            // Vertical mosaic: every line of a block shows the block's top line.
            let lines_back = if mosaic { y % mosaic_h } else { 0 };
            let mut line = match kind {
                BgKind::Text => background::text(mem, bg, y - lines_back),
                BgKind::Affine | BgKind::Bitmap => {
                    let reference = self.affine_reference(mem, bg, lines_back);
                    if kind == BgKind::Affine {
                        background::affine(mem, bg, reference)
                    } else {
                        background::bitmap(mem, mode, reference)
                    }
                }
            };
            if mosaic {
                horizontal_mosaic(&mut line, mosaic_w);
            }
            *slot = Some(line);
        }

        let objs = if dispcnt & OBJ_ON != 0 {
            sprites::draw(mem, y)
        } else {
            sprites::ObjLine::empty()
        };
        compose::line(mem, y, &bgs, &objs, &mut self.frame[rows]);
    }

    /// The reference point (x, y) of affine BG `bg` (2 or 3) for this line,
    /// or for `lines_back` lines ago (vertical mosaic).
    fn affine_reference(&self, mem: &VideoMemory, bg: usize, lines_back: usize) -> (i32, i32) {
        let i = (bg - 2) * 2;
        let params = REG_BG2PA + (bg - 2) * 0x10;
        let back = lines_back as i32;
        let pb = i32::from(mem.reg(params + 2) as i16);
        let pd = i32::from(mem.reg(params + 6) as i16);
        (
            self.reference[i] - pb * back,
            self.reference[i + 1] - pd * back,
        )
    }
}

impl Default for Ppu {
    fn default() -> Self {
        Self::new()
    }
}

/// Horizontal mosaic: each block of `size` pixels shows its first pixel.
fn horizontal_mosaic(line: &mut Line, size: usize) {
    if size > 1 {
        for x in 0..WIDTH {
            line[x] = line[x - x % size];
        }
    }
}

/// Writes a 15-bit BGR colour (`0bbbbbgggggrrrrr`) as RGBA. Each 5-bit
/// channel is stretched to 8 bits by repeating its top bits, so 31 → 255.
fn put(pixel: &mut [u8], color: u16) {
    let channel = |shift: u16| {
        let c = ((color >> shift) & 0x1F) as u8;
        (c << 3) | (c >> 2)
    };
    pixel[0] = channel(0);
    pixel[1] = channel(5);
    pixel[2] = channel(10);
    pixel[3] = 0xFF;
}
