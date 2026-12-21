//! `dpad-link`: two copies of a game with a link cable between them, played
//! from a list of button presses, for trying the cable with real games.
//!
//! Usage: dpad-link <rom> <save> <script> <out-folder> [--child <rom> <save>]
//! [--states <folder>] [--skew <cycles>] [--host <port> | --join <address:port>]
//! [--real-time]
//!
//! Both GBAs get the game and a copy of the save (never written back); with
//! `--child`, the child gets that game and save instead. With `--states`,
//! they start from `parent.state` and `child.state` in that folder, as
//! written by `keep` below. `--skew` runs the child alone that many cycles
//! before the cable goes in: on real GBAs the two are never in step, and some
//! faults show only at some skews.
//!
//! With `--host` or `--join`, the two GBAs are on two Dpads (`dpad-net`), on
//! this PC only (127.0.0.1, so Windows asks nothing). This one plays the
//! parent (host) or the child (join) with its own game, save or state; the
//! other's game must be in the same folder as `<rom>`. The script may then
//! press only this one's buttons. With `--real-time` it
//! runs at the GBA's own speed, as in the app, and says at the end how often
//! a frame took too long (waiting for the other), and the longest: what a
//! player would feel as stutter. Like the app, it doesn't hurry to catch up.
//!
//! The script, one command a line (`#` starts a note):
//! - `0 A`, `1 Up 30`, `both Start`: hold a button on the parent (0), the
//!   child (1) or both, for a number of frames (6 if none), then let go for 6.
//! - `wait 120`: let 120 frames pass.
//! - `shot name`: both screens side by side in `<out-folder>/name.png`.
//! - `keep`: both GBAs as save states in `<out-folder>`, to go on from later.
//! - `saves`: both games' own saves in `<out-folder>`, as `parent.sav` and
//!   `child.sav`.
//! - `cable`: print what each side's serial port shows.
//! - `check`: print a fingerprint of both games, to compare two Dpads.
//! - `peek 3005008`: print the word at that address (hex) on each side; `peek
//!   3005008 0`: the word at the address found there (plus an offset).

use dpad_core::{CYCLES_PER_FRAME, Gba, Link, SCREEN_HEIGHT, SCREEN_WIDTH, buttons};
use dpad_net::Session;
use std::fs::File;
use std::io::BufWriter;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

const USAGE: &str = "Usage: dpad-link <rom> <save> <script> <out-folder> \
                     [--child <rom> <save>] [--states <folder>] [--skew <cycles>] \
                     [--host <port> | --join <address:port>] [--real-time]";
const NAMES: [&str; 2] = ["parent", "child"];
/// One GBA frame: 280,896 cycles at 16.78 MHz.
const FRAME: Duration = Duration::from_nanos(16_743_000);

fn button(name: &str) -> Result<u16, String> {
    Ok(match name {
        "A" => buttons::A,
        "B" => buttons::B,
        "Select" => buttons::SELECT,
        "Start" => buttons::START,
        "Right" => buttons::RIGHT,
        "Left" => buttons::LEFT,
        "Up" => buttons::UP,
        "Down" => buttons::DOWN,
        "R" => buttons::R,
        "L" => buttons::L,
        _ => return Err(format!("no button called {name}")),
    })
}

/// Where the cable is: both GBAs here, or on two Dpads.
enum Cable {
    Here(Box<Link>),
    Network(Box<Session>),
}

struct Run {
    cable: Cable,
    frames: u64,
    out: PathBuf,
    /// On the network: this one's buttons held now.
    held: u16,
    /// On the network at the GBA's own speed: when the next frame is due,
    /// and the frames that took too long (with the longest).
    real_time: Option<Instant>,
    late: u64,
    longest: Duration,
}

impl Run {
    fn link(&self) -> &Link {
        match &self.cable {
            Cable::Here(link) => link,
            Cable::Network(session) => session.link(),
        }
    }

    fn wait(&mut self, frames: u64) -> Result<(), String> {
        match &mut self.cable {
            Cable::Here(link) => link.run_until((self.frames + frames) * CYCLES_PER_FRAME),
            Cable::Network(session) => {
                for _ in 0..frames {
                    let Some(due) = self.real_time else {
                        while !session.run_frame(self.held).map_err(|e| e.to_string())? {}
                        continue;
                    };
                    std::thread::sleep(due.saturating_duration_since(Instant::now()));
                    let start = Instant::now();
                    while !session.run_frame(self.held).map_err(|e| e.to_string())? {}
                    let took = start.elapsed();
                    if took > FRAME {
                        self.late += 1;
                        self.longest = self.longest.max(took);
                    }
                    self.real_time = Some((due + FRAME).max(Instant::now()));
                }
            }
        }
        self.frames += frames;
        Ok(())
    }

    fn press(&mut self, who: &[usize], button: u16, frames: u64) -> Result<(), String> {
        let set = |run: &mut Self, held: u16| match &mut run.cable {
            Cable::Here(link) => who.iter().for_each(|&i| link.gba_mut(i).set_buttons(held)),
            Cable::Network(_) => run.held = held,
        };
        if let Cable::Network(session) = &self.cable
            && who != [session.me()]
        {
            return Err(format!("on the network only {} can press", session.me()));
        }
        set(self, button);
        self.wait(frames)?;
        set(self, 0);
        self.wait(6)
    }

    fn shot(&self, name: &str) -> Result<(), String> {
        let path = self.out.join(format!("{name}.png"));
        let width = SCREEN_WIDTH * 2 + 8;
        let mut picture = vec![255; width * SCREEN_HEIGHT * 4];
        for i in 0..2 {
            let frame = self.link().gba(i).frame();
            for y in 0..SCREEN_HEIGHT {
                let from = &frame[y * SCREEN_WIDTH * 4..][..SCREEN_WIDTH * 4];
                let at = (y * width + i * (SCREEN_WIDTH + 8)) * 4;
                picture[at..at + SCREEN_WIDTH * 4].copy_from_slice(from);
            }
        }
        let fail = |e: &dyn std::fmt::Display| format!("can't write {}: {e}", path.display());
        let file = File::create(&path).map_err(|e| fail(&e))?;
        let mut encoder =
            png::Encoder::new(BufWriter::new(file), width as u32, SCREEN_HEIGHT as u32);
        encoder.set_color(png::ColorType::Rgba);
        let mut writer = encoder.write_header().map_err(|e| fail(&e))?;
        writer.write_image_data(&picture).map_err(|e| fail(&e))?;
        println!("{name}: frame {}", self.frames);
        Ok(())
    }

    fn keep(&self) -> Result<(), String> {
        for (i, name) in NAMES.iter().enumerate() {
            let path = self.out.join(format!("{name}.state"));
            std::fs::write(&path, self.link().gba(i).save_state())
                .map_err(|e| format!("can't write {}: {e}", path.display()))?;
        }
        println!("kept: frame {}", self.frames);
        Ok(())
    }

    fn saves(&self) -> Result<(), String> {
        for (i, name) in NAMES.iter().enumerate() {
            let path = self.out.join(format!("{name}.sav"));
            std::fs::write(&path, self.link().gba(i).save_data())
                .map_err(|e| format!("can't write {}: {e}", path.display()))?;
        }
        println!("saves: frame {}", self.frames);
        Ok(())
    }

    fn check(&self) {
        let hash = |i: usize| {
            let state = self.link().gba(i).save_state();
            u64::from_le_bytes(state[12..20].try_into().expect("8 bytes"))
        };
        println!(
            "check: frame {} {:016X} {:016X}",
            self.frames,
            hash(0),
            hash(1)
        );
    }

    fn cable(&self) {
        for (i, name) in NAMES.iter().enumerate() {
            let gba = self.link().gba(i);
            let multi: Vec<String> = (0..4)
                .map(|n| format!("{:04X}", gba.peek16(0x0400_0120 + 2 * n)))
                .collect();
            println!(
                "{name}: SIOCNT {:04X} RCNT {:04X} send {:04X} got {} IE {:04X}",
                gba.peek16(0x0400_0128),
                gba.peek16(0x0400_0134),
                gba.peek16(0x0400_012A),
                multi.join(" "),
                gba.peek16(0x0400_0200),
            );
        }
    }

    fn command(&mut self, line: &str) -> Result<(), String> {
        let words: Vec<&str> = line.split_whitespace().collect();
        let number = |at: usize, or: u64| match words.get(at) {
            Some(n) => n.parse().map_err(|_| format!("not a number: {n}")),
            None => Ok(or),
        };
        match words.as_slice() {
            [] => Ok(()),
            ["wait", ..] => self.wait(number(1, 1)?),
            ["check"] => {
                self.check();
                Ok(())
            }
            ["shot", name] => self.shot(name),
            ["keep"] => self.keep(),
            ["saves"] => self.saves(),
            ["peek", addr, rest @ ..] => {
                let hex = |text: &str| {
                    u32::from_str_radix(text, 16).map_err(|_| format!("not hex: {text}"))
                };
                let addr = hex(addr)?;
                let then = rest.first().map(|o| hex(o)).transpose()?;
                for (i, name) in NAMES.iter().enumerate() {
                    let gba = self.link().gba(i);
                    let at = match then {
                        Some(offset) => gba.peek32(addr).wrapping_add(offset),
                        None => addr,
                    };
                    println!("{name}: [{at:08X}] {:08X}", gba.peek32(at));
                }
                Ok(())
            }
            ["cable"] => {
                self.cable();
                Ok(())
            }
            [who, name, ..] => {
                let who: &[usize] = match *who {
                    "0" => &[0],
                    "1" => &[1],
                    "both" => &[0, 1],
                    _ => return Err(format!("not a command: {line}")),
                };
                let frames = number(2, 6)?;
                self.press(who, button(name)?, frames)
            }
            _ => Err(format!("not a command: {line}")),
        }
    }
}

fn gba(rom: &[u8], save: &[u8], state: Option<&Path>) -> Result<Gba, String> {
    let mut gba = Gba::new(rom.to_vec()).map_err(|e| e.to_string())?;
    match state {
        Some(path) => {
            let file = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
            let state = gba.read_state(&file).map_err(|e| e.to_string())?;
            gba.load_state(state);
        }
        None => gba.load_save(save).map_err(|e| e.to_string())?,
    }
    Ok(gba)
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [rom, save, script, out, rest @ ..] = args.as_slice() else {
        return Err(USAGE.into());
    };
    let (mut child, mut states, mut host, mut join) = (None, None, None, None);
    let mut real_time = false;
    let mut skew: u64 = 0;
    let mut rest = rest.iter();
    while let Some(flag) = rest.next() {
        let mut next = || rest.next().ok_or_else(|| USAGE.to_string());
        match flag.as_str() {
            "--child" => child = Some((next()?.clone(), next()?.clone())),
            "--states" => states = Some(PathBuf::from(next()?)),
            "--host" => host = Some(next()?.clone()),
            "--join" => join = Some(next()?.clone()),
            "--real-time" => real_time = true,
            "--skew" => skew = next()?.parse().map_err(|_| USAGE.to_string())?,
            _ => return Err(USAGE.into()),
        }
    }
    let read = |path: &str| std::fs::read(path).map_err(|e| format!("{path}: {e}"));
    let folder = Path::new(rom)
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default();
    let (rom, save, script) = (read(rom)?, read(save)?, read(script)?);
    std::fs::create_dir_all(out).map_err(|e| format!("{out}: {e}"))?;
    if host.is_some() || join.is_some() {
        let me = usize::from(join.is_some());
        let state = states.map(|dir| dir.join(format!("{}.state", NAMES[me])));
        let mine = dpad_net::Side {
            state: gba(&rom, &save, state.as_deref())?.save_state(),
            rom,
        };
        let find = |wanted: &dpad_net::Wanted| find_rom(&folder, wanted.id);
        let session = match (host, join) {
            (Some(port), None) => {
                let port: u16 = port.parse().map_err(|_| format!("not a port: {port}"))?;
                let listener = std::net::TcpListener::bind(("127.0.0.1", port))
                    .map_err(|e| format!("can't wait on port {port}: {e}"))?;
                println!("waiting on port {port}");
                let (stream, _) = listener.accept().map_err(|e| format!("no one came: {e}"))?;
                dpad_net::host(stream, mine, find)
            }
            (None, Some(address)) => {
                let address = address
                    .parse()
                    .map_err(|_| format!("not an address: {address}"))?;
                dpad_net::join(address, mine, find)
            }
            _ => return Err(USAGE.into()),
        }
        .map_err(|e| e.to_string())?;
        println!("connected: this is {}", NAMES[me]);
        let cable = Cable::Network(Box::new(session));
        return play(cable, out, &script, real_time);
    }
    let (child_rom, child_save) = match &child {
        Some((rom, save)) => (read(rom)?, read(save)?),
        None => (rom.clone(), save.clone()),
    };
    let state = |i: usize| {
        states
            .as_ref()
            .map(|dir| dir.join(format!("{}.state", NAMES[i])))
    };
    let parent = gba(&rom, &save, state(0).as_deref())?;
    let mut child = gba(&child_rom, &child_save, state(1).as_deref())?;
    let until = child.cycles() + skew;
    while child.cycles() < until {
        child.step_once();
    }
    let cable = Cable::Here(Box::new(Link::new(parent, child)));
    play(cable, out, &script, false)
}

fn play(cable: Cable, out: &str, script: &[u8], real_time: bool) -> Result<(), String> {
    let mut run = Run {
        cable,
        frames: 0,
        out: out.into(),
        held: 0,
        real_time: real_time.then(Instant::now),
        late: 0,
        longest: Duration::ZERO,
    };
    for line in String::from_utf8_lossy(script).lines() {
        let line = line.split('#').next().unwrap_or("").trim();
        run.command(line)?;
    }
    if run.real_time.is_some() {
        println!(
            "too long: {} of {} frames, the longest {} ms",
            run.late,
            run.frames,
            run.longest.as_millis()
        );
    }
    if let Cable::Network(session) = run.cable {
        session.leave();
    }
    Ok(())
}

/// The game in `folder` whose fingerprint is `id`.
fn find_rom(folder: &Path, id: u64) -> Option<Vec<u8>> {
    let games = std::fs::read_dir(folder).ok()?;
    games
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .is_some_and(|e| e.eq_ignore_ascii_case("gba"))
        })
        .filter_map(|path| std::fs::read(path).ok())
        .find(|rom| dpad_net::rom_id(rom) == id)
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            eprintln!("{e}");
            ExitCode::FAILURE
        }
    }
}
