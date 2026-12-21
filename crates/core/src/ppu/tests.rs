//! PPU tests: timing, and small hand-made scenes drawn one line at a time.

use super::*;

const RED: u16 = 0x001F;
const GREEN: u16 = 0x03E0;
const BLUE: u16 = 0x7C00;
const WHITE: u16 = 0x7FFF;

/// Where the scenes keep things: tiles from VRAM 0, maps in the last blocks
/// of the background area, sprite tiles at 64 KB.
const MAP: usize = 31 * 0x800;
const MAP_BLOCK: u16 = 31 << 8;
const OBJ_TILES: usize = 0x1_0000;

/// Video memory to draw from, filled in by each test.
struct Scene {
    io: Vec<u8>,
    vram: Vec<u8>,
    palette: Vec<u8>,
    oam: Vec<u8>,
}

impl Scene {
    fn new(dispcnt: u16) -> Self {
        let mut s = Self {
            io: vec![0; 0x60],
            vram: vec![0; 0x1_8000],
            palette: vec![0; 1024],
            oam: vec![0; 1024],
        };
        s.reg(REG_DISPCNT, dispcnt);
        for params in [REG_BG2PA, REG_BG2PA + 0x10] {
            s.reg(params, 0x100); // PA
            s.reg(params + 6, 0x100); // PD
        }
        s
    }

    fn reg(&mut self, at: usize, value: u16) {
        self.io[at..at + 2].copy_from_slice(&value.to_le_bytes());
    }

    /// Palette entry `index`: 0–255 backgrounds, 256–511 sprites.
    fn color(&mut self, index: usize, color: u16) {
        self.palette[index * 2..index * 2 + 2].copy_from_slice(&color.to_le_bytes());
    }

    /// Sets one pixel of a 16-colour tile at `tile`.
    fn px4(&mut self, tile: usize, x: usize, y: usize, index: u8) {
        let at = tile + y * 4 + x / 2;
        let shift = (x & 1) * 4;
        self.vram[at] = (self.vram[at] & !(0xF << shift)) | index << shift;
    }

    fn fill4(&mut self, tile: usize, index: u8) {
        self.vram[tile..tile + 32].fill(index * 0x11);
    }

    fn fill8(&mut self, tile: usize, index: u8) {
        self.vram[tile..tile + 64].fill(index);
    }

    fn vram16(&mut self, at: usize, value: u16) {
        self.vram[at..at + 2].copy_from_slice(&value.to_le_bytes());
    }

    fn sprite(&mut self, i: usize, a0: u16, a1: u16, a2: u16) {
        for (n, a) in [a0, a1, a2].into_iter().enumerate() {
            self.oam[i * 8 + n * 2..i * 8 + n * 2 + 2].copy_from_slice(&a.to_le_bytes());
        }
    }

    fn mem(&self) -> VideoMemory<'_> {
        VideoMemory {
            io: &self.io,
            vram: &self.vram,
            palette: &self.palette,
            oam: &self.oam,
        }
    }

    /// Draws line `y` on a fresh PPU. The affine reference points start
    /// where lines 0 to y - 1 would have moved them with PB = 0, PD = 1.
    fn draw(&self, y: usize) -> Ppu {
        let mut ppu = Ppu::new();
        let down = y as i32 * 256;
        ppu.reference = [0, down, 0, down];
        ppu.draw_line(y, &self.mem());
        ppu
    }

    /// Line `y`'s pixels from `x0` on, as 15-bit colours.
    fn line(&self, y: usize, x0: usize, len: usize) -> Vec<u16> {
        let ppu = self.draw(y);
        (x0..x0 + len).map(|x| pixel(&ppu, x, y)).collect()
    }
}

/// A pixel of the frame back as a 15-bit colour.
fn pixel(ppu: &Ppu, x: usize, y: usize) -> u16 {
    let i = (y * WIDTH + x) * 4;
    let [r, g, b] = [0, 1, 2].map(|c| u16::from(ppu.frame()[i + c] >> 3));
    r | g << 5 | b << 10
}

/// A text background 0 with its map at [`MAP`], tile 1 solid in colour
/// `index`, and the map entry `entry` at map position (0, 0).
fn bg0_scene(entry: u16) -> Scene {
    let mut s = Scene::new(BG0_ON);
    s.reg(REG_BG0CNT, MAP_BLOCK);
    s.vram16(MAP, entry);
    s
}

// ── Timing ────────────────────────────────────────────────────────────────

#[test]
fn colours_stretch_to_full_range() {
    let mut p = [0; 4];
    put(&mut p, 0x7FFF);
    assert_eq!(p, [255, 255, 255, 255]);
    put(&mut p, RED);
    assert_eq!(p, [255, 0, 0, 255]);
    put(&mut p, 0x0001 | 0x0010 << 5); // r = 1, g = 16
    assert_eq!(p, [8, 132, 0, 255]);
}

#[test]
fn a_frame_has_vblank_from_line_160_to_226() {
    let mut ppu = Ppu::new();
    let mut vblank_lines = Vec::new();
    for _ in 0..LINES {
        ppu.next_line();
        if ppu.dispstat() & VBLANK_FLAG != 0 {
            vblank_lines.push(ppu.vcount());
        }
    }
    assert_eq!(ppu.vcount(), 0, "228 lines wrap around");
    assert_eq!(vblank_lines.first(), Some(&160));
    assert_eq!(vblank_lines.last(), Some(&226));
    assert_eq!(vblank_lines.len(), 67);
}

#[test]
fn interrupts_only_when_enabled() {
    let s = Scene::new(0);
    let mut ppu = Ppu::new();
    assert_eq!(ppu.hblank(s.mem()), 0);
    ppu.write_dispstat(HBLANK_IRQ | VBLANK_IRQ | VCOUNT_IRQ | (100 << 8));
    assert_eq!(ppu.hblank(s.mem()), irq::HBLANK);
    let mut raised = 0;
    for _ in 0..LINES {
        raised |= ppu.next_line();
        if ppu.vcount() == 100 {
            assert_ne!(ppu.dispstat() & VCOUNT_FLAG, 0);
        }
    }
    assert_eq!(raised, irq::VBLANK | irq::VCOUNT);
}

#[test]
fn flags_are_read_only() {
    let mut ppu = Ppu::new();
    ppu.write_dispstat(0xFFFF);
    assert_eq!(ppu.dispstat() & 7, 0);
    assert_eq!(ppu.dispstat(), 0xFF38);
}

// ── Bitmap modes ──────────────────────────────────────────────────────────

const BG2_ON: u16 = BG0_ON << 2;

#[test]
fn mode_3_draws_15_bit_colours() {
    let mut s = Scene::new(3 | BG2_ON);
    s.vram16((5 * WIDTH + 7) * 2, GREEN);
    assert_eq!(s.line(5, 7, 2), [GREEN, 0]);
}

#[test]
fn mode_4_uses_the_palette_and_flips_pages() {
    let mut s = Scene::new(4 | BG2_ON);
    s.color(1, RED);
    s.color(2, BLUE);
    s.color(0, GREEN); // backdrop, where index 0 is transparent
    s.vram[3] = 1; // page 0, (3, 0)
    s.vram[0xA000 + 3] = 2; // page 1, (3, 0)
    assert_eq!(s.line(0, 2, 2), [GREEN, RED]);
    s.reg(REG_DISPCNT, 4 | BG2_ON | FRAME_SELECT);
    assert_eq!(s.line(0, 3, 1), [BLUE]);
}

#[test]
fn mode_5_is_160_by_128_with_backdrop_around() {
    let mut s = Scene::new(5 | BG2_ON);
    s.color(0, BLUE);
    s.vram16(159 * 2, RED);
    assert_eq!(s.line(0, 159, 2), [RED, BLUE]);
    assert_eq!(s.line(128, 0, 1), [BLUE]);
}

#[test]
fn bitmaps_scale_through_the_affine_matrix() {
    let mut s = Scene::new(3 | BG2_ON);
    s.vram16(0, RED);
    s.reg(REG_BG2PA, 0x80); // half a pixel per screen pixel: twice as wide
    assert_eq!(s.line(0, 0, 3), [RED, RED, 0]);
}

#[test]
fn forced_blank_is_white_and_bg2_off_is_backdrop() {
    let mut s = Scene::new(3 | BG2_ON | FORCED_BLANK);
    s.vram.fill(0xFF);
    s.color(0, GREEN);
    assert_eq!(s.line(0, 0, 1), [WHITE]);
    s.reg(REG_DISPCNT, 3);
    assert_eq!(s.line(0, 0, 1), [GREEN]);
}

// ── Text backgrounds ──────────────────────────────────────────────────────

#[test]
fn text_tiles_use_their_palette_and_scroll() {
    let mut s = Scene::new(BG0_ON);
    s.reg(REG_BG0CNT, MAP_BLOCK);
    s.vram16(MAP + 64 + 2 * 2, 1 | 3 << 12); // map (2, 1): tile 1, palette 3
    for x in 0..8 {
        s.px4(32, x, 0, 5); // tile 1, top row, colour 5
    }
    s.color(3 * 16 + 5, RED);
    assert_eq!(
        s.line(8, 15, 10),
        [0, RED, RED, RED, RED, RED, RED, RED, RED, 0]
    );
    assert_eq!(s.line(9, 16, 1), [0], "only the top row is coloured");

    s.reg(REG_BG0HOFS, 4);
    s.reg(REG_BG0HOFS + 2, 8 + 3); // scrolled up 11: line 5 shows map row 16 = tile row 2
    s.vram16(MAP + 2 * 64 + 2 * 2, 1 | 3 << 12);
    assert_eq!(
        s.line(5, 11, 10),
        [0, RED, RED, RED, RED, RED, RED, RED, RED, 0]
    );
}

#[test]
fn text_tiles_flip() {
    let mut s = bg0_scene(1);
    s.px4(32, 0, 0, 1); // only the tile's top-left pixel
    s.color(1, RED);
    assert_eq!(s.line(0, 0, 8), [RED, 0, 0, 0, 0, 0, 0, 0]);
    s.vram16(MAP, 1 | 1 << 10); // flipped horizontally
    assert_eq!(s.line(0, 0, 8), [0, 0, 0, 0, 0, 0, 0, RED]);
    s.vram16(MAP, 1 | 1 << 11); // flipped vertically
    assert_eq!(s.line(0, 0, 1), [0]);
    assert_eq!(s.line(7, 0, 1), [RED]);
}

#[test]
fn text_tiles_in_256_colours() {
    let mut s = bg0_scene(1);
    s.reg(REG_BG0CNT, MAP_BLOCK | 1 << 7);
    s.vram[64 + 3] = 200; // tile 1 (64 bytes per tile), pixel (3, 0)
    s.color(200, GREEN);
    assert_eq!(s.line(0, 2, 3), [0, GREEN, 0]);
}

#[test]
fn wide_and_tall_maps_use_the_next_blocks() {
    let mut s = Scene::new(BG0_ON);
    s.fill4(32, 1);
    s.color(1, RED);
    // 512×256: blocks 28 (left) and 29 (right). Scrolled 256 across, the
    // screen starts in block 29.
    s.reg(REG_BG0CNT, 28 << 8 | 1 << 14);
    s.vram16(29 * 0x800, 1);
    s.reg(REG_BG0HOFS, 256);
    assert_eq!(s.line(0, 7, 2), [RED, 0]);

    // 512×512: blocks 28, 29 above 30, 31. Scrolled 256 down: block 30.
    s.reg(REG_BG0CNT, 28 << 8 | 3 << 14);
    s.reg(REG_BG0HOFS, 0);
    s.reg(REG_BG0HOFS + 2, 256);
    assert_eq!(s.line(0, 0, 1), [0]);
    s.vram16(30 * 0x800, 1);
    assert_eq!(s.line(0, 0, 1), [RED]);
}

#[test]
fn background_priority_then_number() {
    let mut s = Scene::new(BG0_ON | BG0_ON << 1);
    s.fill4(32, 1);
    s.fill4(64, 2);
    s.color(1, RED);
    s.color(2, BLUE);
    s.reg(REG_BG0CNT, MAP_BLOCK | 1); // priority 1
    s.reg(REG_BG0CNT + 2, 30 << 8); // BG1: priority 0, its own map
    s.vram16(MAP, 1);
    s.vram16(30 * 0x800, 2);
    assert_eq!(s.line(0, 0, 1), [BLUE], "BG1's priority 0 wins");
    s.reg(REG_BG0CNT, MAP_BLOCK);
    assert_eq!(s.line(0, 0, 1), [RED], "equal: the lower number wins");
}

// ── Affine backgrounds ────────────────────────────────────────────────────

fn affine_scene() -> Scene {
    // Mode 1, BG2: 128×128, map at [`MAP`], map (0, 0) is tile 1, solid red.
    let mut s = Scene::new(1 | BG2_ON);
    s.reg(REG_BG0CNT + 4, MAP_BLOCK);
    s.vram[MAP] = 1;
    s.fill8(64, 1);
    s.color(1, RED);
    s
}

fn draw_affine(s: &Scene, x: i32, y: i32) -> Vec<u16> {
    let mut ppu = Ppu::new();
    ppu.write_reference(0, (x * 256) as u32);
    ppu.write_reference(1, (y * 256) as u32);
    ppu.draw_line(0, &s.mem());
    (0..17).map(|x| pixel(&ppu, x, 0)).collect()
}

#[test]
fn affine_backgrounds_scale_and_wrap() {
    let mut s = affine_scene();
    let red_then_clear = |n: usize| [vec![RED; n], vec![0; 17 - n]].concat();
    assert_eq!(draw_affine(&s, 0, 0), red_then_clear(8));
    s.reg(REG_BG2PA, 0x80); // zoomed in 2×
    assert_eq!(draw_affine(&s, 0, 0), red_then_clear(16));
    s.reg(REG_BG2PA, 0x100);
    assert_eq!(
        draw_affine(&s, 128, 0),
        vec![0; 17],
        "past the edge: nothing"
    );
    s.reg(REG_BG0CNT + 4, MAP_BLOCK | 1 << 13);
    assert_eq!(draw_affine(&s, 128, 0), red_then_clear(8), "wrap-around on");
}

#[test]
fn affine_reference_moves_each_line_and_reloads_at_vblank() {
    let mut s = affine_scene();
    s.vram[64..128].fill(0);
    s.vram[64 + 6 * 8] = 1; // tile 1: only pixel (0, 6)
    let mut ppu = Ppu::new();
    ppu.write_reference(1, 5 * 256); // start at background row 5
    ppu.hblank(s.mem()); // line 0 shows row 5
    ppu.next_line();
    ppu.hblank(s.mem()); // line 1 shows row 6
    assert_eq!([pixel(&ppu, 0, 0), pixel(&ppu, 0, 1)], [0, RED]);
    while ppu.vcount() != VBLANK_START {
        ppu.next_line();
    }
    assert_eq!(ppu.reference[1], 5 * 256, "back to the register at VBlank");
}

// ── Sprites ───────────────────────────────────────────────────────────────

const ONE_D: u16 = OBJ_ON | OBJ_1D;
const TALL: u16 = 2 << 14;
const AFFINE: u16 = 1 << 8;
const DOUBLE: u16 = 1 << 9;

/// Sprite tile `n` (32-byte steps from 64 KB).
fn obj_tile(n: usize) -> usize {
    OBJ_TILES + n * 32
}

#[test]
fn a_sprite_shows_in_its_palette_where_it_is() {
    let mut s = Scene::new(ONE_D);
    s.fill4(obj_tile(1), 3);
    s.color(256 + 2 * 16 + 3, GREEN);
    s.sprite(0, 10, 20, 1 | 2 << 12); // y 10, x 20, tile 1, palette 2
    assert_eq!(
        s.line(10, 19, 10),
        [0, GREEN, GREEN, GREEN, GREEN, GREEN, GREEN, GREEN, GREEN, 0]
    );
    assert_eq!(s.line(17, 20, 1), [GREEN]);
    assert_eq!(s.line(18, 20, 1), [0]);
}

#[test]
fn sprites_flip() {
    let mut s = Scene::new(ONE_D);
    s.px4(obj_tile(1), 0, 0, 1);
    s.color(256 + 1, RED);
    s.sprite(0, 0, 0, 1);
    assert_eq!(s.line(0, 0, 8), [RED, 0, 0, 0, 0, 0, 0, 0]);
    s.sprite(0, 0, 1 << 12, 1);
    assert_eq!(s.line(0, 0, 8), [0, 0, 0, 0, 0, 0, 0, RED]);
    s.sprite(0, 0, 1 << 13, 1);
    assert_eq!(s.line(7, 0, 1), [RED]);
}

#[test]
fn one_and_two_dimensional_tile_mapping() {
    // An 8×16 sprite from tile 2: its lower half is tile 3 in 1D mapping,
    // tile 2 + 32 in 2D.
    let mut s = Scene::new(ONE_D);
    s.fill4(obj_tile(3), 1);
    s.fill4(obj_tile(34), 2);
    s.color(256 + 1, RED);
    s.color(256 + 2, BLUE);
    s.sprite(0, TALL, 0, 2);
    assert_eq!(s.line(8, 0, 1), [RED]);
    s.reg(REG_DISPCNT, OBJ_ON);
    assert_eq!(s.line(8, 0, 1), [BLUE]);
}

#[test]
fn sprites_wrap_left_and_top() {
    let mut s = Scene::new(ONE_D);
    s.fill4(obj_tile(1), 1);
    s.color(256 + 1, RED);
    s.sprite(0, 252, 0x1FC, 1); // x = -4, y = 252: bottom-right quarter shows
    assert_eq!(s.line(0, 0, 5), [RED, RED, RED, RED, 0]);
    assert_eq!(s.line(3, 3, 1), [RED]);
    assert_eq!(s.line(4, 0, 1), [0]);
}

#[test]
fn sprite_priority_against_sprites_and_backgrounds() {
    let mut s = Scene::new(ONE_D | BG0_ON);
    s.fill4(obj_tile(1), 1);
    s.fill4(obj_tile(2), 2);
    s.color(256 + 1, RED);
    s.color(256 + 2, BLUE);
    s.sprite(0, 0, 0, 1 | 1 << 10); // priority 1
    s.sprite(1, 0, 0, 2); // priority 0, later in OAM
    assert_eq!(s.line(0, 0, 1), [BLUE], "the lower priority number wins");
    s.sprite(1, 0, 0, 2 | 1 << 10);
    assert_eq!(s.line(0, 0, 1), [RED], "equal: the lower OAM number wins");

    // A background at priority 0 covers a priority-1 sprite, but not a
    // priority-0 one.
    s.reg(REG_BG0CNT, MAP_BLOCK);
    s.vram16(MAP, 1);
    s.fill4(32, 1);
    s.color(1, GREEN);
    assert_eq!(s.line(0, 0, 1), [GREEN]);
    s.sprite(0, 0, 0, 1);
    assert_eq!(s.line(0, 0, 1), [RED]);
}

#[test]
fn double_size_affine_sprite_sits_in_the_middle_of_its_box() {
    let mut s = Scene::new(ONE_D);
    s.fill4(obj_tile(1), 1);
    s.color(256 + 1, RED);
    s.sprite(0, 10 | AFFINE | DOUBLE, 20, 1); // group 0
    s.oam[6..8].copy_from_slice(&0x100u16.to_le_bytes()); // PA
    s.oam[30..32].copy_from_slice(&0x100u16.to_le_bytes()); // PD
    // The 16×16 box at (20, 10) shows the 8×8 sprite at (24, 14).
    assert_eq!(s.line(13, 24, 1), [0]);
    assert_eq!(
        s.line(14, 23, 10),
        [0, RED, RED, RED, RED, RED, RED, RED, RED, 0]
    );
    assert_eq!(s.line(21, 24, 1), [RED]);
    assert_eq!(s.line(22, 24, 1), [0]);
}

#[test]
fn affine_sprites_scale_about_their_centre() {
    let mut s = Scene::new(ONE_D);
    s.fill4(obj_tile(1), 1);
    s.color(256 + 1, RED);
    s.sprite(0, AFFINE | DOUBLE, 0, 1);
    s.oam[6..8].copy_from_slice(&0x80u16.to_le_bytes()); // PA: 2× wide
    s.oam[30..32].copy_from_slice(&0x100u16.to_le_bytes());
    // Twice as wide fills the 16-pixel box from side to side.
    assert_eq!(s.line(4, 0, 16), vec![RED; 16]);
}

#[test]
fn bitmap_modes_hide_sprite_tiles_below_512() {
    let mut s = Scene::new(3 | ONE_D);
    s.fill4(obj_tile(1), 1);
    s.fill4(obj_tile(512), 1);
    s.color(256 + 1, RED);
    s.sprite(0, 0, 0, 1);
    assert_eq!(s.line(0, 0, 1), [0]);
    s.sprite(0, 0, 0, 512);
    assert_eq!(s.line(0, 0, 1), [RED]);
}

// ── Windows ───────────────────────────────────────────────────────────────

fn red_bg0() -> Scene {
    let mut s = Scene::new(BG0_ON);
    s.reg(REG_BG0CNT, MAP_BLOCK);
    s.fill4(32, 1);
    s.color(1, RED);
    for i in 0..32 * 32 {
        s.vram16(MAP + i * 2, 1);
    }
    s
}

#[test]
fn window_0_shows_only_what_winin_allows() {
    let mut s = red_bg0();
    s.reg(REG_DISPCNT, BG0_ON | WIN0_ON);
    s.reg(REG_WIN0H, 10 << 8 | 12); // x 10–11
    s.reg(REG_WIN0V, 160); // every line
    s.reg(REG_WININ, 0); // nothing inside
    s.reg(REG_WINOUT, 1); // BG0 outside
    assert_eq!(s.line(0, 9, 4), [RED, 0, 0, RED]);
}

#[test]
fn window_1_and_line_range() {
    let mut s = red_bg0();
    s.reg(REG_DISPCNT, BG0_ON | WIN1_ON);
    s.reg(REG_WIN0H + 2, 240);
    s.reg(REG_WIN0V + 2, 5 << 8 | 6); // line 5 only
    s.reg(REG_WININ, 0);
    s.reg(REG_WINOUT, 1);
    assert_eq!(s.line(5, 0, 1), [0]);
    assert_eq!(s.line(6, 0, 1), [RED]);
}

#[test]
fn sprite_window_uses_winout_high_byte() {
    let mut s = red_bg0();
    s.reg(REG_DISPCNT, BG0_ON | ONE_D | OBJ_WIN_ON);
    s.fill4(obj_tile(1), 1);
    s.sprite(0, 2 << 10, 20, 1); // window mode: shapes the window, isn't drawn
    s.reg(REG_WINOUT, 1); // outside: BG0; sprite window: nothing
    assert_eq!(s.line(0, 19, 10), [RED, 0, 0, 0, 0, 0, 0, 0, 0, RED]);
}

// ── Colour effects ────────────────────────────────────────────────────────

/// BG0 red (priority 0) over BG1 blue (priority 1), both covering (0, 0).
fn two_layers() -> Scene {
    let mut s = red_bg0();
    s.reg(REG_DISPCNT, BG0_ON | BG0_ON << 1);
    s.reg(REG_BG0CNT + 2, 30 << 8 | 1);
    s.fill4(64, 2);
    s.color(2, BLUE);
    s.vram16(30 * 0x800, 2);
    s
}

#[test]
fn alpha_blending_needs_both_targets() {
    let mut s = two_layers();
    s.reg(REG_BLDALPHA, 8 | 8 << 8);
    s.reg(REG_BLDCNT, 1 | 1 << 6 | 1 << 9); // BG0 first, alpha, BG1 second
    assert_eq!(s.line(0, 0, 1), [0x000F | 0x000F << 10]);
    s.reg(REG_BLDCNT, 1 | 1 << 6 | 1 << 8); // second target: BG0 only
    assert_eq!(s.line(0, 0, 1), [RED]);
}

#[test]
fn brighten_and_darken() {
    let mut s = two_layers();
    s.reg(REG_BLDY, 16);
    s.reg(REG_BLDCNT, 1 | 2 << 6);
    assert_eq!(s.line(0, 0, 1), [WHITE]);
    s.reg(REG_BLDCNT, 1 | 3 << 6);
    assert_eq!(s.line(0, 0, 1), [0]);
    s.reg(REG_BLDCNT, 2 | 3 << 6); // BG1 isn't on top: no effect
    assert_eq!(s.line(0, 0, 1), [RED]);
}

#[test]
fn windows_can_switch_effects_off() {
    let mut s = two_layers();
    s.reg(REG_BLDY, 16);
    s.reg(REG_BLDCNT, 1 | 2 << 6);
    s.reg(REG_DISPCNT, BG0_ON | BG0_ON << 1 | WIN0_ON);
    s.reg(REG_WIN0H, 240);
    s.reg(REG_WIN0V, 160);
    s.reg(REG_WININ, 0x03); // BG0 and BG1, no effect
    assert_eq!(s.line(0, 0, 1), [RED]);
    s.reg(REG_WININ, 0x23);
    assert_eq!(s.line(0, 0, 1), [WHITE]);
}

#[test]
fn semi_transparent_sprites_always_blend() {
    let mut s = red_bg0();
    s.reg(REG_DISPCNT, BG0_ON | ONE_D);
    s.fill4(obj_tile(1), 1);
    s.color(256 + 1, GREEN);
    s.sprite(0, 1 << 10, 0, 1); // semi-transparent
    s.reg(REG_BLDALPHA, 8 | 8 << 8);
    s.reg(REG_BLDCNT, 1 << 8); // no effect chosen; BG0 is a second target
    assert_eq!(s.line(0, 0, 1), [0x000F | 0x000F << 5]);
}

#[test]
fn the_backdrop_can_be_a_target() {
    let mut s = Scene::new(0);
    s.color(0, RED);
    s.reg(REG_BLDY, 16);
    s.reg(REG_BLDCNT, 1 << 5 | 2 << 6);
    assert_eq!(s.line(0, 0, 1), [WHITE]);
}

// ── Mosaic ────────────────────────────────────────────────────────────────

#[test]
fn mosaic_repeats_each_blocks_first_pixel() {
    let mut s = bg0_scene(1);
    s.px4(32, 4, 0, 1);
    s.px4(32, 5, 0, 2);
    s.px4(32, 0, 2, 2);
    s.color(1, RED);
    s.color(2, BLUE);
    assert_eq!(s.line(0, 4, 4), [RED, BLUE, 0, 0]);
    s.reg(REG_BG0CNT, MAP_BLOCK | MOSAIC_ON);
    s.reg(REG_MOSAIC, 3 | 3 << 4); // 4×4 blocks
    assert_eq!(s.line(0, 4, 4), [RED; 4]);
    assert_eq!(s.line(2, 0, 1), [0], "line 2 shows line 0");
}
