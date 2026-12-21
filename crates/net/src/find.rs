//! Finding the Dpad that waits, on the home network, without typing in its
//! address. The one who waits keeps a [`Beacon`]; the one who joins calls
//! [`look`], which asks the whole network "any Dpad waiting?" and lists the
//! answers.
//!
//! A question is `DPAD?` and the version (2 bytes). An answer is `DPAD!`,
//! the version, the port the game waits on (2 bytes), then the host's name and
//! the game's title (each a length byte, then the text).

use crate::VERSION;
use std::io;
use std::net::{Ipv4Addr, SocketAddr, UdpSocket};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

const QUESTION: [u8; 5] = *b"DPAD?";
const ANSWER: [u8; 5] = *b"DPAD!";

/// A Dpad waiting for someone to join it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    /// Where to [`join`](crate::join) it.
    pub address: SocketAddr,
    /// Who waits there, e.g. `Player 1`.
    pub name: String,
    /// The game it plays, as its Library shows it.
    pub title: String,
}

/// Answers those who look, until dropped.
pub struct Beacon {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

impl Beacon {
    /// Answers questions that come to `at`: the game waits on port `port`.
    pub fn start(at: SocketAddr, port: u16, name: &str, title: &str) -> io::Result<Self> {
        let socket = UdpSocket::bind(at)?;
        socket.set_read_timeout(Some(Duration::from_millis(100)))?;
        let mut answer = ANSWER.to_vec();
        answer.extend(VERSION.to_le_bytes());
        answer.extend(port.to_le_bytes());
        for text in [name, title] {
            let bytes = &text.as_bytes()[..text.len().min(255)];
            answer.push(bytes.len() as u8);
            answer.extend(bytes);
        }
        let stop = Arc::new(AtomicBool::new(false));
        let thread = std::thread::spawn({
            let stop = Arc::clone(&stop);
            move || {
                let mut question = [0; 16];
                while !stop.load(Ordering::Relaxed) {
                    // Timeouts, and on Windows the echo of an answer that
                    // didn't arrive, come here as errors: just go on.
                    if let Ok((len, from)) = socket.recv_from(&mut question)
                        && question[..len] == asking()
                    {
                        let _ = socket.send_to(&answer, from);
                    }
                }
            }
        });
        Ok(Self {
            stop,
            thread: Some(thread),
        })
    }
}

impl Drop for Beacon {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn asking() -> Vec<u8> {
    let mut question = QUESTION.to_vec();
    question.extend(VERSION.to_le_bytes());
    question
}

/// Asks at each of `to` (e.g. the whole network, and this PC itself), and
/// lists who answers within `wait`. The same Dpad is listed once.
pub fn look(to: &[SocketAddr], wait: Duration) -> io::Result<Vec<Found>> {
    // Only this PC is asked in tests: then Windows doesn't ask about the
    // network either.
    let here = to.iter().all(|address| address.ip().is_loopback());
    let ip = if here {
        Ipv4Addr::LOCALHOST
    } else {
        Ipv4Addr::UNSPECIFIED
    };
    let socket = UdpSocket::bind((ip, 0))?;
    socket.set_broadcast(true)?;
    for &address in to {
        // One may fail, e.g. with no network at all; the others still count.
        let _ = socket.send_to(&asking(), address);
    }
    let mut found: Vec<Found> = Vec::new();
    let until = Instant::now() + wait;
    let mut answer = [0; 600];
    while let Some(left) = until.checked_duration_since(Instant::now()) {
        socket.set_read_timeout(Some(left.max(Duration::from_millis(1))))?;
        let Ok((len, from)) = socket.recv_from(&mut answer) else {
            continue;
        };
        if let Some(one) = read(&answer[..len], from)
            && !found.iter().any(|f| same(f, &one))
        {
            found.push(one);
        }
    }
    Ok(found)
}

/// Are `a` and `b` one Dpad? One on this PC answers twice, from this PC's
/// own address and from its address on the network. Two other PCs are two,
/// even with the same name and game.
fn same(a: &Found, b: &Found) -> bool {
    let this_pc = a.address.ip().is_loopback() || b.address.ip().is_loopback();
    let alike = a.name == b.name && a.title == b.title && a.address.port() == b.address.port();
    a.address == b.address || (this_pc && alike)
}

fn read(answer: &[u8], from: SocketAddr) -> Option<Found> {
    let rest = answer.strip_prefix(&ANSWER)?;
    let (version, rest) = rest.split_first_chunk::<2>()?;
    if u16::from_le_bytes(*version) != VERSION {
        return None;
    }
    let (port, mut rest) = rest.split_first_chunk::<2>()?;
    let mut text = || {
        let (&len, after) = rest.split_first()?;
        let (bytes, after) = after.split_at_checked(usize::from(len))?;
        rest = after;
        Some(String::from_utf8_lossy(bytes).into_owned())
    };
    let (name, title) = (text()?, text()?);
    Some(Found {
        address: SocketAddr::new(from.ip(), u16::from_le_bytes(*port)),
        name,
        title,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_waiting_dpad_is_found_once() {
        // Only on this PC: a test mustn't make Windows ask about the network.
        let at = SocketAddr::from((Ipv4Addr::LOCALHOST, 0));
        let probe = UdpSocket::bind(at).unwrap();
        let free = probe.local_addr().unwrap();
        drop(probe);
        let _beacon = Beacon::start(free, 4321, "Player 1", "Pokémon FireRed").unwrap();
        // Asked twice, answered twice, listed once.
        let found = look(&[free, free], Duration::from_millis(300)).unwrap();
        assert_eq!(
            found,
            [Found {
                address: SocketAddr::from((Ipv4Addr::LOCALHOST, 4321)),
                name: "Player 1".into(),
                title: "Pokémon FireRed".into(),
            }]
        );
    }

    #[test]
    fn two_pcs_with_the_same_game_are_both_listed() {
        let one = |ip: [u8; 4]| Found {
            address: SocketAddr::from((ip, crate::PORT)),
            name: "Player 1".into(),
            title: "Pokémon FireRed".into(),
        };
        assert!(!same(&one([192, 168, 1, 10]), &one([192, 168, 1, 11])));
        assert!(same(&one([127, 0, 0, 1]), &one([192, 168, 1, 10])));
        assert!(same(&one([192, 168, 1, 10]), &one([192, 168, 1, 10])));
    }

    #[test]
    fn answers_from_others_are_left_out() {
        let from = SocketAddr::from((Ipv4Addr::LOCALHOST, 9));
        assert_eq!(read(b"HELLO", from), None);
        let mut other_version = ANSWER.to_vec();
        other_version.extend((VERSION + 1).to_le_bytes());
        other_version.extend([0, 0, 0, 0]);
        assert_eq!(read(&other_version, from), None);
        let mut cut = ANSWER.to_vec();
        cut.extend(VERSION.to_le_bytes());
        cut.extend([1, 0, 5, b'a']);
        assert_eq!(read(&cut, from), None);
    }
}
