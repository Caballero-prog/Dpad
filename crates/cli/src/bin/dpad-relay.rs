//! `dpad-relay`: pretend bad Wi-Fi between two Dpads, for testing the link
//! cable on one PC.
//!
//! Usage: dpad-relay <port> <address:port> <min-ms> <max-ms>
//!
//! Waits for one connection on `<port>`, connects it to `<address:port>` and
//! passes everything along both ways, each piece held back by a random
//! time between `<min-ms>` and `<max-ms>`. About one piece in 300 (every 2–3
//! seconds while two Dpads play) gets a hiccup of 300 ms more, as Wi-Fi does
//! now and then. The order is kept, as it is on a real network.

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::process::ExitCode;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

const USAGE: &str = "Usage: dpad-relay <port> <address:port> <min-ms> <max-ms>";
const HICCUP: Duration = Duration::from_millis(300);

/// A small random number maker (xorshift), different every run.
struct Dice(u64);

impl Dice {
    fn new(salt: u64) -> Self {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(1, |t| t.as_nanos() as u64);
        Self((now ^ salt.wrapping_mul(0x9E37_79B9_7F4A_7C15)) | 1)
    }

    fn roll(&mut self, below: u64) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % below.max(1)
    }
}

/// Passes `from` to `to`, holding each piece back.
fn pass(mut from: TcpStream, mut to: TcpStream, min: u64, max: u64, salt: u64) {
    let (sender, pieces) = mpsc::channel::<(Instant, Vec<u8>)>();
    let writer = thread::spawn(move || {
        for (due, piece) in pieces {
            thread::sleep(due.saturating_duration_since(Instant::now()));
            if to.write_all(&piece).is_err() {
                break;
            }
        }
        let _ = to.shutdown(Shutdown::Write);
    });
    let mut dice = Dice::new(salt);
    let mut last = Instant::now();
    let mut buffer = [0; 64 * 1024];
    loop {
        let n = match from.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(n) => n,
        };
        let mut wait = Duration::from_millis(min + dice.roll(max - min + 1));
        if dice.roll(300) == 0 {
            wait += HICCUP;
        }
        // Never before the piece in front of it: the order is kept.
        last = last.max(Instant::now() + wait);
        if sender.send((last, buffer[..n].to_vec())).is_err() {
            break;
        }
    }
    drop(sender);
    let _ = writer.join();
}

fn run() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [port, target, min, max] = args.as_slice() else {
        return Err(USAGE.into());
    };
    let number = |text: &str| text.parse::<u64>().map_err(|_| USAGE.to_string());
    let (min, max) = (number(min)?, number(max)?);
    if min > max {
        return Err(USAGE.into());
    }
    let listener = TcpListener::bind(("127.0.0.1", number(port)? as u16))
        .map_err(|e| format!("can't wait on port {port}: {e}"))?;
    println!("relay waiting on port {port}, {min}–{max} ms");
    let (near, _) = listener.accept().map_err(|e| e.to_string())?;
    let far = TcpStream::connect(target).map_err(|e| format!("can't reach {target}: {e}"))?;
    for stream in [&near, &far] {
        stream.set_nodelay(true).map_err(|e| e.to_string())?;
    }
    let (near2, far2) = (
        near.try_clone().map_err(|e| e.to_string())?,
        far.try_clone().map_err(|e| e.to_string())?,
    );
    let there = thread::spawn(move || pass(near, far, min, max, 1));
    pass(far2, near2, min, max, 2);
    let _ = there.join();
    println!("relay done");
    Ok(())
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
