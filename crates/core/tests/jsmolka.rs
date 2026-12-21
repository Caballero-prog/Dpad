//! jsmolka's gba-tests (test-roms/jsmolka). Each ROM runs its tests, leaves 0
//! in r12 if all pass (or the number of the first failed test), draws the
//! verdict on screen (black text on white, in a bitmap mode) and then idles in a
//! `b idle` loop.
//!
//! The tests check all three: r12, the final idle loop and the verdict screen.

use dpad_core::Gba;
use std::path::PathBuf;

/// Enough for every jsmolka ROM to finish and draw its verdict.
const FRAMES: usize = 30;

fn load(name: &str) -> Gba {
    let path: PathBuf = [
        env!("CARGO_MANIFEST_DIR"),
        "..",
        "..",
        "test-roms",
        "jsmolka",
        name,
    ]
    .iter()
    .collect();
    let rom =
        std::fs::read(&path).unwrap_or_else(|e| panic!("missing test ROM {}: {e}", path.display()));
    Gba::new(rom).unwrap()
}

/// Counts the frame's pure black and pure white pixels (RGBA).
fn black_and_white(frame: &[u8]) -> (usize, usize) {
    let mut black = 0;
    let mut white = 0;
    for px in frame.as_chunks::<4>().0 {
        match px[..3] {
            [0, 0, 0] => black += 1,
            [255, 255, 255] => white += 1,
            _ => {}
        }
    }
    (black, white)
}

/// Runs a test ROM and returns r12: 0 = all passed, otherwise the number of
/// the first failed test (look it up in the ROM's source on GitHub).
fn run(name: &str) -> u32 {
    let mut gba = load(name);
    for _ in 0..FRAMES {
        gba.run_frame();
    }
    let r12 = gba.cpu_state().regs[12];

    // The ROM must have reached its final `b idle`: a branch to itself, so
    // PC is the same at the end of every frame.
    let mut pcs = Vec::new();
    for _ in 0..4 {
        gba.run_frame();
        pcs.push(gba.cpu_state().regs[15]);
    }
    assert!(
        pcs.windows(2).all(|w| w[0] == w[1]),
        "{name} never reached its idle loop (r12 = {r12}, PCs {pcs:08X?})"
    );

    // And the verdict must be on screen: mostly white, with black text.
    let (black, white) = black_and_white(gba.frame());
    assert!(
        black > 0 && white > black,
        "{name} shows no verdict ({black} black, {white} white pixels, r12 = {r12})"
    );
    r12
}

#[test]
fn arm_instructions() {
    assert_eq!(run("arm.gba"), 0, "number of the first failed ARM test");
}

#[test]
fn thumb_instructions() {
    assert_eq!(run("thumb.gba"), 0, "number of the first failed Thumb test");
}

#[test]
fn memory_mirrors_and_video_byte_writes() {
    assert_eq!(
        run("memory.gba"),
        0,
        "number of the first failed memory test"
    );
}
