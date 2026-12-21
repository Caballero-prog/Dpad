//! `dpad-cli`: runs a ROM with no UI, for debugging and the jsmolka tests.
//!
//! Usage: dpad-cli <rom.gba> [--frames N] [--screenshot out.png] [--wav out.wav]
//!
//! Prints the cartridge header, the core's warnings as they happen, and the
//! CPU registers at the end; optionally saves the last frame as a PNG and
//! the sound as a WAV file (48 kHz, 16-bit stereo).

use dpad_core::{Gba, SCREEN_HEIGHT, SCREEN_WIDTH};
use std::fs::File;
use std::io::BufWriter;
use std::process::ExitCode;

const USAGE: &str = "Usage: dpad-cli <rom.gba> [--frames N] [--screenshot out.png] [--wav out.wav]";

struct Args {
    rom: String,
    frames: u32,
    screenshot: Option<String>,
    wav: Option<String>,
}

fn parse_args() -> Result<Args, String> {
    let mut rom = None;
    let mut frames = 60;
    let mut screenshot = None;
    let mut wav = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--frames" => {
                let n = args.next().ok_or("--frames needs a number")?;
                frames = n
                    .parse()
                    .map_err(|_| format!("--frames: not a number: {n}"))?;
            }
            "--screenshot" => {
                screenshot = Some(args.next().ok_or("--screenshot needs a file name")?)
            }
            "--wav" => wav = Some(args.next().ok_or("--wav needs a file name")?),
            "-h" | "--help" => return Err(String::new()),
            _ if arg.starts_with('-') => return Err(format!("unknown option {arg}")),
            _ if rom.is_none() => rom = Some(arg),
            _ => return Err(format!("unexpected argument {arg}")),
        }
    }
    Ok(Args {
        rom: rom.ok_or("no ROM given")?,
        frames,
        screenshot,
        wav,
    })
}

/// Saves the frame (RGBA) as a PNG.
fn save_png(path: &str, rgba: &[u8]) -> Result<(), String> {
    let file = File::create(path).map_err(|e| format!("can't create {path}: {e}"))?;
    let mut encoder = png::Encoder::new(
        BufWriter::new(file),
        SCREEN_WIDTH as u32,
        SCREEN_HEIGHT as u32,
    );
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    let mut writer = encoder
        .write_header()
        .map_err(|e| format!("can't write {path}: {e}"))?;
    writer
        .write_image_data(rgba)
        .map_err(|e| format!("can't write {path}: {e}"))
}

/// The sample rate the WAV file is made at.
const WAV_RATE: u32 = 48_000;

/// Saves stereo samples (interleaved, −1.0 to 1.0) as a 16-bit WAV file.
fn save_wav(path: &str, samples: &[f32]) -> Result<(), String> {
    use std::io::Write;
    let fail = |e: std::io::Error| format!("can't write {path}: {e}");
    let mut out = BufWriter::new(File::create(path).map_err(fail)?);
    let bytes = (samples.len() * 2) as u32;
    let mut header = Vec::with_capacity(44);
    header.extend_from_slice(b"RIFF");
    header.extend_from_slice(&(36 + bytes).to_le_bytes());
    header.extend_from_slice(b"WAVEfmt ");
    header.extend_from_slice(&16u32.to_le_bytes()); // format chunk size
    header.extend_from_slice(&1u16.to_le_bytes()); // PCM
    header.extend_from_slice(&2u16.to_le_bytes()); // stereo
    header.extend_from_slice(&WAV_RATE.to_le_bytes());
    header.extend_from_slice(&(WAV_RATE * 4).to_le_bytes()); // bytes per second
    header.extend_from_slice(&4u16.to_le_bytes()); // bytes per sample pair
    header.extend_from_slice(&16u16.to_le_bytes()); // bits
    header.extend_from_slice(b"data");
    header.extend_from_slice(&bytes.to_le_bytes());
    out.write_all(&header).map_err(fail)?;
    for s in samples {
        let v = (s.clamp(-1.0, 1.0) * 32767.0) as i16;
        out.write_all(&v.to_le_bytes()).map_err(fail)?;
    }
    out.flush().map_err(fail)
}

fn print_registers(gba: &Gba, frames: u32) {
    let s = gba.cpu_state();
    println!("After {frames} frames ({} cycles):", gba.cycles());
    for (i, regs) in s.regs.chunks(4).enumerate() {
        let line: Vec<String> = regs
            .iter()
            .enumerate()
            .map(|(j, v)| format!("r{:<2} {v:08X}", i * 4 + j))
            .collect();
        println!("  {}", line.join("  "));
    }
    let flag = |bit: u32, c: char| if s.cpsr & (1 << bit) != 0 { c } else { '-' };
    println!(
        "  cpsr {:08X} [{}{}{}{}] {} mode {:#04X}",
        s.cpsr,
        flag(31, 'N'),
        flag(30, 'Z'),
        flag(29, 'C'),
        flag(28, 'V'),
        if s.cpsr & (1 << 5) != 0 {
            "Thumb"
        } else {
            "ARM"
        },
        s.cpsr & 0x1F
    );
}

fn main() -> ExitCode {
    tracing_subscriber::fmt()
        .with_target(false)
        .without_time()
        .init();

    let args = match parse_args() {
        Ok(args) => args,
        Err(message) => {
            if !message.is_empty() {
                eprintln!("{message}");
            }
            eprintln!("{USAGE}");
            return ExitCode::FAILURE;
        }
    };

    let rom = match std::fs::read(&args.rom) {
        Ok(rom) => rom,
        Err(e) => {
            eprintln!("Can't read {}: {e}", args.rom);
            return ExitCode::FAILURE;
        }
    };
    let mut gba = match Gba::new(rom) {
        Ok(gba) => gba,
        Err(e) => {
            eprintln!("Can't open {}: {e}", args.rom);
            return ExitCode::FAILURE;
        }
    };

    let h = gba.header();
    println!(
        "{} [{}] maker {} v{} · save: {}",
        h.title,
        h.game_code,
        h.maker_code,
        h.version,
        gba.save_type()
    );

    let mut sound = Vec::new();
    if args.wav.is_some() {
        gba.set_sample_rate(WAV_RATE);
    }
    for _ in 0..args.frames {
        gba.run_frame();
        sound.extend(gba.drain_audio());
    }
    print_registers(&gba, args.frames);

    if let Some(path) = &args.screenshot {
        if let Err(e) = save_png(path, gba.frame()) {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
        println!("Screenshot saved to {path}");
    }
    if let Some(path) = &args.wav {
        if let Err(e) = save_wav(path, &sound) {
            eprintln!("{e}");
            return ExitCode::FAILURE;
        }
        let peak = sound.iter().fold(0f32, |m, s| m.max(s.abs()));
        let rms = (sound.iter().map(|s| s * s).sum::<f32>() / sound.len().max(1) as f32).sqrt();
        let seconds = sound.len() as f64 / 2.0 / f64::from(WAV_RATE);
        println!("Sound saved to {path}: {seconds:.2} s, peak {peak:.3}, RMS {rms:.3}");
    }
    ExitCode::SUCCESS
}
