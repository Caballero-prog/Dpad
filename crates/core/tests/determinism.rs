//! Milestone 9: the emulator is deterministic. The same game with the same
//! button presses gives exactly the same result (every pixel, every sound
//! sample, the save, the CPU), however it is run.
//!
//! Three checks, each comparing "fingerprints" (hashes of everything the
//! game produced):
//! 1. **Two identical runs match.**
//! 2. **Chunk size doesn't matter.** The sound card decides how many samples
//!    the emulator makes per call (480 on one computer, 441 or 1024 on
//!    another), so runs in chunks of different sizes must match. Button
//!    presses happen at fixed points in the game's own time (a sample
//!    number), not at chunk edges.
//! 3. **Sound on or off doesn't change the game.** The CLI runs silent, the
//!    app with sound; the game must play the same in both.
//!
//! The jsmolka ROMs always run. A real game covers far more (sound, DMA,
//! interrupts, the save chip): set `DPAD_TEST_ROM` to a ROM's path to
//! include it, e.g. in PowerShell
//! `$env:DPAD_TEST_ROM = "C:\path\to\game.gba"; cargo test --test determinism`.
//! The ROM is read where it is and never copied into the project.

use dpad_core::{Gba, buttons};
use std::path::PathBuf;

/// The output rate used for the sound runs.
const RATE: u32 = 48_000;

/// FNV-1a, 64-bit: a simple hash, fixed forever (unlike std's, which may
/// change between Rust versions), so fingerprints mean the same everywhere.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Hash(u64);

impl Hash {
    fn new() -> Self {
        Hash(0xCBF2_9CE4_8422_2325)
    }

    fn bytes(mut self, bytes: &[u8]) -> Self {
        for &b in bytes {
            self.0 = (self.0 ^ u64::from(b)).wrapping_mul(0x0100_0000_01B3);
        }
        self
    }

    fn of(bytes: &[u8]) -> Self {
        Self::new().bytes(bytes)
    }
}

impl std::fmt::Debug for Hash {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "{:016X}", self.0)
    }
}

/// Everything a run produced, summed up.
#[derive(Debug, PartialEq, Eq)]
struct Fingerprint {
    /// At each button change: the cycle it happened and the frame showing.
    checkpoints: Vec<(u64, Hash)>,
    cycles: u64,
    regs: [u32; 16],
    cpsr: u32,
    frame: Hash,
    /// Every sample made (sound runs) or every frame completed (frame runs).
    stream: Hash,
    save: Hash,
}

fn fingerprint(gba: &Gba, checkpoints: Vec<(u64, Hash)>, stream: Hash) -> Fingerprint {
    let cpu = gba.cpu_state();
    Fingerprint {
        checkpoints,
        cycles: gba.cycles(),
        regs: cpu.regs,
        cpsr: cpu.cpsr,
        frame: Hash::of(gba.frame()),
        stream,
        save: Hash::of(gba.save_data()),
    }
}

/// A test game: its ROM and a button script.
struct Game {
    name: String,
    rom: Vec<u8>,
    /// How long to run, in frames (about 1/60 s each).
    frames: u64,
    /// (frame, buttons held from then on), in order.
    script: Vec<(u64, u16)>,
}

impl Game {
    fn jsmolka(name: &str) -> Self {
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
        let rom = std::fs::read(&path)
            .unwrap_or_else(|e| panic!("missing test ROM {}: {e}", path.display()));
        // The ROMs ignore the buttons, but pressing some still exercises
        // the keypad path.
        let script = vec![
            (5, buttons::A),
            (8, 0),
            (12, buttons::START | buttons::RIGHT),
            (14, 0),
        ];
        Game {
            name: name.into(),
            rom,
            frames: 40,
            script,
        }
    }

    /// The game from `DPAD_TEST_ROM`, if set: 25 seconds of play,
    /// pressing A (briefly, every 2 seconds) and Start through the intro and
    /// menus.
    fn from_env() -> Option<Self> {
        let path = std::env::var_os("DPAD_TEST_ROM")?;
        let rom = std::fs::read(&path)
            .unwrap_or_else(|e| panic!("DPAD_TEST_ROM: can't read {path:?}: {e}"));
        let mut script = Vec::new();
        for second in (2..25).step_by(2) {
            let frame = second * 60;
            let button = if second == 14 {
                buttons::START
            } else {
                buttons::A
            };
            script.push((frame, button));
            script.push((frame + 6, 0));
        }
        Some(Game {
            name: "DPAD_TEST_ROM".into(),
            rom,
            frames: 25 * 60,
            script,
        })
    }

    fn boot(&self) -> Gba {
        Gba::new(self.rom.clone()).unwrap()
    }

    /// Runs the game with sound on, the way the sound card drives it:
    /// `run_until_samples` in chunks whose sizes come from `chunks` (used in
    /// turn). A button change scheduled for frame `f` happens at sample
    /// `f × RATE / 60`: at the first chunk edge at or after it. That edge is
    /// the same instruction whatever the chunk sizes, because a run stops
    /// as soon as enough samples exist.
    fn run_with_sound(&self, chunks: &[usize]) -> Fingerprint {
        let mut gba = self.boot();
        gba.set_sample_rate(RATE);
        let at_sample = |frame: u64| (frame * u64::from(RATE) / 60) as usize;
        let total = at_sample(self.frames);

        let mut made = 0;
        let mut script = self.script.iter().peekable();
        let mut checkpoints = Vec::new();
        let mut sound = Hash::new();
        let mut chunk = chunks.iter().cycle();
        while made < total {
            while let Some(&&(frame, held)) = script.peek() {
                if made < at_sample(frame) {
                    break;
                }
                gba.set_buttons(held);
                checkpoints.push((gba.cycles(), Hash::of(gba.frame())));
                script.next();
            }
            let mut want = *chunk.next().unwrap();
            if let Some(&&(frame, _)) = script.peek() {
                want = want.min(at_sample(frame) - made);
            }
            gba.run_until_samples(want.min(total - made));
            let samples: Vec<f32> = gba.drain_audio().collect();
            made += samples.len() / 2;
            for s in samples {
                sound = sound.bytes(&s.to_bits().to_le_bytes());
            }
        }
        fingerprint(&gba, checkpoints, sound)
    }

    /// Runs the game a frame at a time (as the CLI does), with sound output
    /// on or off. Buttons change between frames.
    fn run_by_frames(&self, sound: bool) -> Fingerprint {
        let mut gba = self.boot();
        if sound {
            gba.set_sample_rate(RATE);
        }
        let mut script = self.script.iter().peekable();
        let mut checkpoints = Vec::new();
        let mut frames = Hash::new();
        for frame in 0..self.frames {
            if let Some(&(_, held)) = script.next_if(|&&(at, _)| at == frame) {
                gba.set_buttons(held);
                checkpoints.push((gba.cycles(), Hash::of(gba.frame())));
            }
            gba.run_frame();
            gba.drain_audio(); // only so the samples don't pile up
            frames = frames.bytes(gba.frame());
        }
        fingerprint(&gba, checkpoints, frames)
    }
}

/// The games every check runs on.
fn games() -> Vec<Game> {
    let mut games: Vec<Game> = ["arm.gba", "thumb.gba", "memory.gba"]
        .iter()
        .map(|n| Game::jsmolka(n))
        .collect();
    games.extend(Game::from_env());
    games
}

#[test]
fn two_identical_runs_match() {
    for game in games() {
        let first = game.run_with_sound(&[480]);
        let second = game.run_with_sound(&[480]);
        assert_eq!(first, second, "{}: two identical runs differ", game.name);
        assert_eq!(
            first.checkpoints.len(),
            game.script.len(),
            "{}: every button change happened",
            game.name
        );
    }
}

#[test]
fn chunk_size_does_not_matter() {
    for game in games() {
        let baseline = game.run_with_sound(&[480]);
        // Sizes real sound cards use, one sample at a time, and a mix that
        // changes every call.
        for chunks in [&[441][..], &[1024], &[1], &[7, 480, 1, 1024, 333]] {
            let other = game.run_with_sound(chunks);
            assert_eq!(
                baseline, other,
                "{}: chunks of {chunks:?} differ from chunks of 480",
                game.name
            );
        }
    }
}

/// A save state goes back to exactly that moment: from there the game makes
/// the same pictures and sound as it did without loading. Both in a game that
/// has played on and in one just opened (as after closing Dpad).
#[test]
fn a_loaded_state_plays_on_the_same() {
    for game in games() {
        let play = |gba: &mut Gba, from: u64, to: u64| {
            // The sound starts anew, as it does after loading.
            gba.set_sample_rate(RATE);
            let mut stream = Hash::new();
            for frame in from..to {
                if let Some(&(_, held)) = game.script.iter().find(|(at, _)| *at == frame) {
                    gba.set_buttons(held);
                }
                gba.run_frame();
                stream = stream.bytes(gba.frame());
                for s in gba.drain_audio() {
                    stream = stream.bytes(&s.to_bits().to_le_bytes());
                }
            }
            fingerprint(gba, Vec::new(), stream)
        };
        for part in 1..=4 {
            let from = game.frames * part / 5;
            let mut gba = game.boot();
            play(&mut gba, 0, from);
            // Into the middle of a frame, where the sound card may stop it.
            for _ in 0..1234 {
                gba.step_once();
            }
            let file = gba.save_state();
            let without_loading = play(&mut gba, from, game.frames);
            for mut gba in [gba, game.boot()] {
                let state = gba.read_state(&file).unwrap();
                gba.load_state(state);
                let loaded = play(&mut gba, from, game.frames);
                assert_eq!(without_loading, loaded, "{}: from {from}", game.name);
            }
        }
    }
}

/// Guards the checks above against passing for the wrong reason: the
/// fingerprint must notice a small difference. Pressing the buttons one
/// frame later has to change it. (All of them: a game may ignore any one, as
/// LeafGreen does the first, in its intro.) Real game only (the jsmolka ROMs
/// ignore the buttons).
#[test]
fn presses_one_frame_later_change_the_fingerprint() {
    let Some(mut game) = Game::from_env() else {
        return;
    };
    let baseline = game.run_with_sound(&[480]);
    for (frame, _) in &mut game.script {
        *frame += 1;
    }
    let later = game.run_with_sound(&[480]);
    // Compare what the game made, not the checkpoints (those record the
    // presses' times, so they differ trivially).
    let output = |f: &Fingerprint| (f.regs, f.frame, f.stream);
    assert_ne!(
        output(&baseline),
        output(&later),
        "the game's output didn't notice the presses one frame later"
    );
}

#[test]
fn sound_on_or_off_plays_the_same_game() {
    for game in games() {
        let silent = game.run_by_frames(false);
        let with_sound = game.run_by_frames(true);
        assert_eq!(
            silent, with_sound,
            "{}: turning sound on changed the game",
            game.name
        );
    }
}
