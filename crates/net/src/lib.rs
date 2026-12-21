//! The link cable between two Dpads on a home network (docs/plan.md, "Link").
//!
//! Each PC runs *both* GBAs, with the cable between them inside
//! ([`dpad_core::Link`]); only the buttons travel. At the start the two swap
//! their game as a save state, so both PCs begin with exactly the same pair,
//! and from then on both run exactly alike: the core is deterministic.
//!
//! A button counts [`DELAY`] frames after it was pressed, which gives it time
//! to reach the other PC. Every [`CHECK_EVERY`] frames both compare a
//! fingerprint of the pair, to be sure they are still the same.
//!
//! The one who waits ([`host`]) has the first GBA (the parent), the one who
//! connects ([`join`]) the second. [`find`] lets the one who joins find the
//! one who waits on the home network.
//!
//! Every GBA makes its sound at [`SAMPLE_RATE`], on both PCs, heard or not:
//! the sound's alarms are part of a GBA's state, so all must have the same.

pub mod find;

use dpad_core::{CYCLES_PER_FRAME, Gba, Header, Link};
use std::collections::VecDeque;
use std::fmt;
use std::io::{self, BufReader, BufWriter, Read, Write};
use std::net::{Shutdown, SocketAddr, TcpStream};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

/// The port the host waits on, and answers on when looked for.
pub const PORT: u16 = 47_101;
/// Frames between pressing a button and the button counting: time for it to
/// reach the other PC. 4 frames is 67 ms.
pub const DELAY: usize = 4;
/// How often (in frames) both compare the pair.
pub const CHECK_EVERY: u64 = 120;
/// The sound of every GBA in a link, in stereo samples a second.
pub const SAMPLE_RATE: u32 = 48_000;
/// How long to wait for the other Dpad before giving up.
const QUIET: Duration = Duration::from_secs(10);
/// The longest [`Session::run_frame`] waits for the other's buttons.
const WAIT: Duration = Duration::from_millis(50);
/// While nothing else is sent, a sign of life is sent this often.
const ALIVE: Duration = Duration::from_secs(1);

const MAGIC: [u8; 4] = *b"DPAD";
/// Changes whenever the messages or the core's behaviour change: two Dpads
/// must run exactly the same core.
const VERSION: u16 = 2; // 2: long BIOS functions let interrupts in
/// A save state is about 400 KB; anything much bigger isn't one.
const MAX_STATE: usize = 8 << 20;

/// One side's game: the ROM, and the game as it is now
/// ([`Gba::save_state`]).
pub struct Side {
    pub rom: Vec<u8>,
    pub state: Vec<u8>,
}

/// The game the other one plays, which this PC needs too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wanted {
    /// A fingerprint of the whole ROM file ([`rom_id`]).
    pub id: u64,
    /// From the cartridge header, e.g. `POKEMON FIRE`.
    pub title: String,
    /// E.g. `BPRE`.
    pub game_code: String,
}

#[derive(Debug)]
pub enum Error {
    /// The network failed, or no Dpad answered.
    Network(io::Error),
    /// Something answered that isn't Dpad.
    NotDpad,
    /// The other Dpad is another version: both must be the same.
    OtherVersion,
    /// This PC doesn't have the other one's game.
    NoGame(Wanted),
    /// The other PC doesn't have this one's game.
    TheyLackGame,
    /// A game couldn't be started from its state.
    BadState,
    /// The other Dpad stopped answering.
    Quiet,
    /// The other Dpad ended the link.
    Left,
    /// The two PCs no longer run the same games: a bug.
    OutOfStep { frame: u64 },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Network(e) => write!(f, "The network failed: {e}"),
            Error::NotDpad => write!(f, "Something answered that isn't Dpad."),
            Error::OtherVersion => write!(f, "The other Dpad is another version."),
            Error::NoGame(game) => write!(
                f,
                "This PC needs the other player's game too: {} ({}).",
                game.title, game.game_code
            ),
            Error::TheyLackGame => write!(f, "The other PC doesn't have this game."),
            Error::BadState => write!(f, "A game couldn't be started."),
            Error::Quiet => write!(f, "The other player's Dpad stopped answering."),
            Error::Left => write!(f, "The other player ended the link."),
            Error::OutOfStep { frame } => {
                write!(f, "The two games no longer match (frame {frame}).")
            }
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Network(e)
    }
}

/// A fingerprint of a whole ROM file: two PCs have the same game when it
/// matches.
pub fn rom_id(rom: &[u8]) -> u64 {
    // FNV-1a, 8 bytes at a time.
    let start = 0xCBF2_9CE4_8422_2325 ^ rom.len() as u64;
    rom.chunks(8).fold(start, |hash, chunk| {
        let mut word = [0; 8];
        word[..chunk.len()].copy_from_slice(chunk);
        let hash = (hash ^ u64::from_le_bytes(word)).wrapping_mul(0x0100_0000_01B3);
        hash ^ hash >> 32
    })
}

/// Starts with the other Dpad, which has just connected to this one's
/// listener. `find` gives this PC's copy of the other one's game, if it has
/// it.
pub fn host(
    stream: TcpStream,
    mine: Side,
    find: impl Fn(&Wanted) -> Option<Vec<u8>>,
) -> Result<Session, Error> {
    Session::start(stream, 0, mine, find)
}

/// Connects to the Dpad waiting at `address`, then starts.
pub fn join(
    address: SocketAddr,
    mine: Side,
    find: impl Fn(&Wanted) -> Option<Vec<u8>>,
) -> Result<Session, Error> {
    let stream = TcpStream::connect_timeout(&address, QUIET)?;
    Session::start(stream, 1, mine, find)
}

/// Two GBAs with the cable between them, kept the same as on the other PC.
pub struct Session {
    link: Link,
    /// Which GBA is this PC's: 0 for the host, 1 for the one who joined.
    me: usize,
    writer: BufWriter<TcpStream>,
    incoming: Receiver<Incoming>,
    /// Frames run since the start.
    frame: u64,
    /// This PC's buttons for the coming frames.
    mine: VecDeque<u16>,
    /// The other's buttons for the coming frames, as they arrive.
    theirs: VecDeque<u16>,
    /// Fingerprints not yet compared: (frame, fingerprint).
    my_checks: VecDeque<(u64, u64)>,
    their_checks: VecDeque<(u64, u64)>,
    /// This PC's buttons for the next frame are sent; it waits for the other's.
    waiting: bool,
    /// The other has paused its game.
    their_pause: bool,
    /// What this PC last said about pausing, and when it last sent anything.
    my_pause: bool,
    sent: Instant,
    /// When the other last sent anything.
    heard: Instant,
    /// This PC's game has changed its save since [`Session::take_saved`].
    saved: bool,
    ended: bool,
}

impl Session {
    fn start(
        stream: TcpStream,
        me: usize,
        mine: Side,
        find: impl Fn(&Wanted) -> Option<Vec<u8>>,
    ) -> Result<Self, Error> {
        stream.set_nodelay(true)?;
        // Read in a thread from the start: both send a big hello at once, and
        // neither may wait for the other to read it.
        let (sender, incoming) = mpsc::channel();
        let reading = stream.try_clone()?;
        std::thread::spawn(move || read_all(reading, &sender));
        let mut writer = BufWriter::new(stream);

        let header = Header::parse(&mine.rom).map_err(|_| Error::BadState)?;
        let my_gba = gba(&mine.rom, &mine.state)?;
        write_hello(&mut writer, rom_id(&mine.rom), &header, &mine.state)?;
        writer.flush()?;

        let hello = match incoming.recv_timeout(QUIET) {
            Ok(Incoming::Hello(hello)) => hello,
            Ok(Incoming::Failed(e)) => return Err(e),
            Ok(Incoming::Message(_)) => return Err(Error::NotDpad),
            Err(RecvTimeoutError::Timeout) => return Err(Error::Quiet),
            Err(RecvTimeoutError::Disconnected) => return Err(Error::Left),
        };
        let rom = find(&hello.wanted).filter(|rom| rom_id(rom) == hello.wanted.id);
        let Some(rom) = rom else {
            // Tell the other why, then stop.
            let _ = write_message(&mut writer, Message::NoGame).and_then(|()| writer.flush());
            return Err(Error::NoGame(hello.wanted));
        };
        let their_gba = gba(&rom, &hello.state)?;
        let [mut parent, mut child] = if me == 0 {
            [my_gba, their_gba]
        } else {
            [their_gba, my_gba]
        };
        parent.set_sample_rate(SAMPLE_RATE);
        child.set_sample_rate(SAMPLE_RATE);
        Ok(Self {
            link: Link::new(parent, child),
            me,
            writer,
            incoming,
            frame: 0,
            // The first frames have no buttons from anyone.
            mine: VecDeque::from(vec![0; DELAY]),
            theirs: VecDeque::from(vec![0; DELAY]),
            my_checks: VecDeque::new(),
            their_checks: VecDeque::new(),
            waiting: false,
            their_pause: false,
            my_pause: false,
            sent: Instant::now(),
            heard: Instant::now(),
            saved: false,
            ended: false,
        })
    }

    /// Which GBA in [`Session::link`] is this PC's.
    pub fn me(&self) -> usize {
        self.me
    }

    /// Frames run since the start.
    pub fn frame(&self) -> u64 {
        self.frame
    }

    pub fn link(&self) -> &Link {
        &self.link
    }

    /// For the sound and the picture. The buttons are set by
    /// [`Session::run_frame`].
    pub fn link_mut(&mut self) -> &mut Link {
        &mut self.link
    }

    /// Whether this PC's game has changed its save since the last call: time
    /// to write it. (Use this, not the GBA's own: the GBAs must stay alike.)
    pub fn take_saved(&mut self) -> bool {
        std::mem::take(&mut self.saved)
    }

    /// Whether the other has paused its game: then this one waits too.
    pub fn their_pause(&self) -> bool {
        self.their_pause
    }

    /// Runs one frame of both games, if the other's buttons for it are here
    /// within a moment; says whether it ran. `held` is this PC's buttons now;
    /// they count [`DELAY`] frames later. Until a frame has run, `held` of
    /// the next calls doesn't count.
    pub fn run_frame(&mut self, held: u16) -> Result<bool, Error> {
        if !self.waiting {
            self.send(Message::Buttons(held))?;
            self.mine.push_back(held);
            self.my_pause = false;
            self.waiting = true;
        }
        let until = Instant::now() + WAIT;
        while self.theirs.is_empty() {
            let Some(left) = until.checked_duration_since(Instant::now()) else {
                self.keep_alive()?;
                return Ok(false);
            };
            match self.receive(left) {
                Err(Error::Quiet) => {}
                other => other?,
            }
        }
        self.waiting = false;
        self.step()?;
        Ok(true)
    }

    /// Instead of [`Session::run_frame`] while this PC's game is paused: tells
    /// the other, and takes in what it sends. Call it every few tenths of a
    /// second at least.
    pub fn pause(&mut self) -> Result<(), Error> {
        if !self.my_pause {
            self.my_pause = true;
            self.send(Message::Here { paused: true })?;
        }
        loop {
            match self.receive(Duration::ZERO) {
                Err(Error::Quiet) => return self.keep_alive(),
                other => other?,
            }
        }
    }

    /// Ends the link; the other Dpad is told. (Just dropping the session
    /// closes the connection, which the other hears as the same.)
    pub fn leave(mut self) -> Link {
        self.say_bye();
        let _ = self.writer.get_ref().shutdown(Shutdown::Write);
        // Wait a moment for the other to close too: closing with its messages
        // still unread would make Windows throw away what is on its way to it.
        let until = Instant::now() + Duration::from_secs(2);
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            match self.incoming.recv_timeout(left) {
                Ok(Incoming::Message(_)) => {}
                _ => break,
            }
        }
        let Self { link, .. } = self;
        link
    }

    fn step(&mut self) -> Result<(), Error> {
        let mut held = [0; 2];
        held[self.me] = self.mine.pop_front().expect("pushed before");
        held[1 - self.me] = self.theirs.pop_front().expect("waited for");
        for (i, buttons) in held.into_iter().enumerate() {
            self.link.gba_mut(i).set_buttons(buttons);
        }
        self.frame += 1;
        self.link.run_until(self.frame * CYCLES_PER_FRAME);
        // The other's sound is the other PC's to play.
        self.link.gba_mut(1 - self.me).drain_audio();
        // Each GBA notes that its save or its picture changed until asked.
        // Both PCs ask here, the same way, so the notes match too.
        for i in 0..2 {
            let gba = self.link.gba_mut(i);
            let saved = gba.take_save_dirty();
            gba.take_frame_ready();
            if i == self.me {
                self.saved |= saved;
            }
        }
        if self.frame.is_multiple_of(CHECK_EVERY) {
            let check = (self.frame, fingerprint(&self.link));
            self.send(Message::Check(check.0, check.1))?;
            self.my_checks.push_back(check);
            self.compare()?;
        }
        Ok(())
    }

    /// Sends a sign of life if nothing was sent for a while, and gives up if
    /// nothing came for [`QUIET`].
    fn keep_alive(&mut self) -> Result<(), Error> {
        if self.heard.elapsed() >= QUIET {
            return Err(Error::Quiet);
        }
        if self.sent.elapsed() >= ALIVE {
            self.send(Message::Here {
                paused: self.my_pause,
            })?;
        }
        Ok(())
    }

    /// Takes in what the other sent, waiting up to `wait` for something;
    /// [`Error::Quiet`] if nothing came.
    fn receive(&mut self, wait: Duration) -> Result<(), Error> {
        let incoming = self.incoming.recv_timeout(wait);
        if let Ok(Incoming::Message(_)) = incoming {
            self.heard = Instant::now();
        }
        match incoming {
            Ok(Incoming::Message(Message::Buttons(held))) => {
                self.their_pause = false;
                self.theirs.push_back(held);
            }
            Ok(Incoming::Message(Message::Here { paused })) => self.their_pause = paused,
            Ok(Incoming::Message(Message::Check(frame, hash))) => {
                self.their_checks.push_back((frame, hash));
                self.compare()?;
            }
            Ok(Incoming::Message(Message::Bye)) => {
                self.ended = true;
                return Err(Error::Left);
            }
            Ok(Incoming::Message(Message::NoGame)) => return Err(Error::TheyLackGame),
            Ok(Incoming::Hello(_)) => return Err(Error::NotDpad),
            Ok(Incoming::Failed(e)) => return Err(e),
            Err(RecvTimeoutError::Timeout) => return Err(Error::Quiet),
            Err(RecvTimeoutError::Disconnected) => return Err(Error::Left),
        }
        Ok(())
    }

    fn compare(&mut self) -> Result<(), Error> {
        while let (Some(&mine), Some(&theirs)) = (self.my_checks.front(), self.their_checks.front())
        {
            if mine != theirs {
                return Err(Error::OutOfStep { frame: mine.0 });
            }
            self.my_checks.pop_front();
            self.their_checks.pop_front();
        }
        Ok(())
    }

    fn send(&mut self, message: Message) -> Result<(), Error> {
        let sent = write_message(&mut self.writer, message).and_then(|()| self.writer.flush());
        self.sent = Instant::now();
        match sent {
            Ok(()) => Ok(()),
            // The other closed the connection: it may have said why first.
            Err(_) => loop {
                if let Err(reason) = self.receive(Duration::from_millis(500)) {
                    return Err(match reason {
                        Error::Quiet => Error::Left,
                        reason => reason,
                    });
                }
            },
        }
    }

    fn say_bye(&mut self) {
        if !self.ended {
            self.ended = true;
            let _ = self.send(Message::Bye);
        }
    }
}

/// Both GBAs as one number. A save state's file carries a hash of its
/// contents (bytes 12–20), so that is used.
fn fingerprint(link: &Link) -> u64 {
    (0..2).fold(0, |all, i| {
        let state = link.gba(i).save_state();
        let hash = u64::from_le_bytes(state[12..20].try_into().expect("8 bytes"));
        all.rotate_left(17) ^ hash
    })
}

fn gba(rom: &[u8], state: &[u8]) -> Result<Gba, Error> {
    let mut gba = Gba::new(rom.to_vec()).map_err(|_| Error::BadState)?;
    let state = gba.read_state(state).map_err(|_| Error::BadState)?;
    gba.load_state(state);
    Ok(gba)
}

// ── Messages ────────────────────────────────────────────────────────────────
//
// First each sends a hello: `DPAD`, the version (2 bytes), the ROM's id (8),
// its title and game code (a length byte, then the text), and its state (a
// length in 4 bytes, then the state). Then messages, each a tag byte and
// what follows it. Numbers are little-endian.

struct Hello {
    wanted: Wanted,
    state: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Message {
    /// The sender's buttons for its next frame.
    Buttons(u16),
    /// The fingerprint of both games after that frame.
    Check(u64, u64),
    /// The sender ends the link.
    Bye,
    /// The sender doesn't have the other's game.
    NoGame,
    /// A sign of life, which says whether the sender's game is paused.
    Here { paused: bool },
}

enum Incoming {
    Hello(Hello),
    Message(Message),
    Failed(Error),
}

fn write_hello(out: &mut impl Write, id: u64, header: &Header, state: &[u8]) -> io::Result<()> {
    out.write_all(&MAGIC)?;
    out.write_all(&VERSION.to_le_bytes())?;
    out.write_all(&id.to_le_bytes())?;
    for text in [&header.title, &header.game_code] {
        let bytes = &text.as_bytes()[..text.len().min(255)];
        out.write_all(&[bytes.len() as u8])?;
        out.write_all(bytes)?;
    }
    out.write_all(&(state.len() as u32).to_le_bytes())?;
    out.write_all(state)
}

fn read_hello(input: &mut impl Read) -> Result<Hello, Error> {
    let magic: [u8; 4] = read_array(input)?;
    if magic != MAGIC {
        return Err(Error::NotDpad);
    }
    if u16::from_le_bytes(read_array(input)?) != VERSION {
        return Err(Error::OtherVersion);
    }
    let id = u64::from_le_bytes(read_array(input)?);
    let mut text = || -> Result<String, Error> {
        let [len] = read_array(input)?;
        let mut bytes = vec![0; usize::from(len)];
        input.read_exact(&mut bytes)?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    };
    let (title, game_code) = (text()?, text()?);
    let len = u32::from_le_bytes(read_array(input)?) as usize;
    if len > MAX_STATE {
        return Err(Error::NotDpad);
    }
    let mut state = vec![0; len];
    input.read_exact(&mut state)?;
    Ok(Hello {
        wanted: Wanted {
            id,
            title,
            game_code,
        },
        state,
    })
}

fn write_message(out: &mut impl Write, message: Message) -> io::Result<()> {
    match message {
        Message::Buttons(held) => {
            out.write_all(&[1])?;
            out.write_all(&held.to_le_bytes())
        }
        Message::Check(frame, hash) => {
            out.write_all(&[2])?;
            out.write_all(&frame.to_le_bytes())?;
            out.write_all(&hash.to_le_bytes())
        }
        Message::Bye => out.write_all(&[3]),
        Message::NoGame => out.write_all(&[4]),
        Message::Here { paused } => out.write_all(&[5, u8::from(paused)]),
    }
}

fn read_message(input: &mut impl Read) -> Result<Message, Error> {
    let [tag] = read_array(input)?;
    Ok(match tag {
        1 => Message::Buttons(u16::from_le_bytes(read_array(input)?)),
        2 => Message::Check(
            u64::from_le_bytes(read_array(input)?),
            u64::from_le_bytes(read_array(input)?),
        ),
        3 => Message::Bye,
        4 => Message::NoGame,
        5 => {
            let [paused] = read_array(input)?;
            Message::Here {
                paused: paused != 0,
            }
        }
        _ => return Err(Error::NotDpad),
    })
}

fn read_array<const N: usize>(input: &mut impl Read) -> Result<[u8; N], Error> {
    let mut bytes = [0; N];
    input.read_exact(&mut bytes).map_err(|e| match e.kind() {
        io::ErrorKind::UnexpectedEof => Error::Left,
        _ => Error::Network(e),
    })?;
    Ok(bytes)
}

/// Reads everything the other sends, for [`Session`], until the connection
/// ends or the session is gone.
fn read_all(stream: TcpStream, sender: &Sender<Incoming>) {
    let mut input = BufReader::new(stream);
    match read_hello(&mut input) {
        Ok(hello) => {
            if sender.send(Incoming::Hello(hello)).is_err() {
                return;
            }
        }
        Err(e) => {
            let _ = sender.send(Incoming::Failed(e));
            return;
        }
    }
    loop {
        let incoming = match read_message(&mut input) {
            Ok(message) => Incoming::Message(message),
            Err(e) => Incoming::Failed(e),
        };
        let failed = matches!(incoming, Incoming::Failed(_));
        if sender.send(incoming).is_err() || failed {
            return;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::{Ipv4Addr, TcpListener};

    /// Runs frames until one runs.
    fn frame(session: &mut Session, held: u16) {
        while !session.run_frame(held).unwrap() {}
    }

    /// Runs frames until one fails.
    fn until_it_fails(session: &mut Session) -> Error {
        loop {
            if let Err(e) = session.run_frame(0) {
                return e;
            }
        }
    }

    #[test]
    fn messages_come_back_as_they_went() {
        let all = [
            Message::Buttons(0x03FF),
            Message::Check(120, 0xDEAD_BEEF_0123_4567),
            Message::Bye,
            Message::NoGame,
            Message::Here { paused: true },
            Message::Here { paused: false },
        ];
        let mut bytes = Vec::new();
        for message in all {
            write_message(&mut bytes, message).unwrap();
        }
        let mut input = bytes.as_slice();
        for message in all {
            assert_eq!(read_message(&mut input).unwrap(), message);
        }
    }

    /// A tiny ROM that does nothing but count in a loop; the counter shows
    /// whether a game ran.
    fn rom(seed: u8) -> Vec<u8> {
        rom_counting_in(seed, 0x03)
    }

    /// A ROM with a save chip (SRAM) that saves once, as a game before the
    /// Cable Club, and then waits.
    fn saving_rom(seed: u8) -> Vec<u8> {
        let mut rom = rom(seed);
        rom.truncate(0xC0);
        for word in [
            0xE3A0_040E_u32, // mov r0, #0x0E000000
            0xE3A0_105A,     // mov r1, #0x5A
            0xE5C0_1000,     // strb r1, [r0]
            0xEAFF_FFFE,     // b here
        ] {
            rom.extend(word.to_le_bytes());
        }
        rom.extend(b"SRAM_V113\0\0\0");
        rom
    }

    /// Counts at the start of the memory at `area` << 24.
    fn rom_counting_in(seed: u8, area: u32) -> Vec<u8> {
        let mut rom = vec![0; 0xC0];
        rom[..4].copy_from_slice(&0xEA00_002E_u32.to_le_bytes()); // b 0xC0
        rom[0xA0..0xAC].copy_from_slice(b"DPAD TEST   ");
        rom[0xAC..0xB0].copy_from_slice(&[b'T', b'E', b'S', b'0' + seed]);
        rom[0xB2] = 0x96;
        for word in [
            0xE3A0_0400 | area, // mov r0, #area << 24
            0xE590_1000,        // ldr r1, [r0]
            0xE281_1001,        // add r1, r1, #1
            0xE580_1000,        // str r1, [r0]
            0xEAFF_FFFB,        // b (back to the ldr)
        ] {
            rom.extend(word.to_le_bytes());
        }
        rom
    }

    fn side(seed: u8) -> Side {
        let rom = rom(seed);
        let state = Gba::new(rom.clone()).unwrap().save_state();
        Side { rom, state }
    }

    /// Both PCs, as two threads on this one.
    fn pair(
        host_has: Vec<Vec<u8>>,
        joiner_has: Vec<Vec<u8>>,
    ) -> (Result<Session, Error>, Result<Session, Error>) {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let find = |has: Vec<Vec<u8>>| {
            move |wanted: &Wanted| has.iter().find(|rom| rom_id(rom) == wanted.id).cloned()
        };
        let joiner = std::thread::spawn(move || join(address, side(2), find(joiner_has)));
        let (stream, _) = listener.accept().unwrap();
        let host = host(stream, side(1), find(host_has));
        (host, joiner.join().unwrap())
    }

    #[test]
    fn both_pcs_run_the_same_pair() {
        let (host, joiner) = pair(vec![rom(2)], vec![rom(1)]);
        let (mut host, mut joiner) = (host.unwrap(), joiner.unwrap());
        assert_eq!((host.me(), joiner.me()), (0, 1));
        let far = std::thread::spawn(move || {
            for i in 0..3 * CHECK_EVERY {
                frame(&mut joiner, if i % 7 == 0 { 1 } else { 0 });
            }
            joiner
        });
        for i in 0..3 * CHECK_EVERY {
            frame(&mut host, if i % 5 == 0 { 2 } else { 0 });
        }
        let joiner = far.join().unwrap();
        assert_eq!(fingerprint(host.link()), fingerprint(joiner.link()));
        // Both games really ran.
        assert!(host.link().gba(0).peek32(0x0300_0000) > 1000);
        assert!(host.link().gba(1).peek32(0x0300_0000) > 1000);
    }

    #[test]
    fn a_pc_asking_its_game_about_its_save_stays_in_step() {
        let saving = |seed| {
            let rom = saving_rom(seed);
            let state = Gba::new(rom.clone()).unwrap().save_state();
            Side { rom, state }
        };
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let find = |wanted: &Wanted| {
            [saving_rom(1), saving_rom(2)]
                .into_iter()
                .find(|rom| rom_id(rom) == wanted.id)
        };
        let far = std::thread::spawn(move || {
            let mut joiner = join(address, saving(2), find).unwrap();
            for _ in 0..2 * CHECK_EVERY {
                frame(&mut joiner, 0);
            }
            joiner
        });
        let (stream, _) = listener.accept().unwrap();
        let mut host = host(stream, saving(1), find).unwrap();
        let mut saved = false;
        for _ in 0..2 * CHECK_EVERY {
            frame(&mut host, 0);
            // As Dpad does, to know when to write the save.
            saved |= host.take_saved();
            assert!(!host.link_mut().gba_mut(0).take_save_dirty());
        }
        let _joiner = far.join().unwrap();
        assert!(saved);
    }

    #[test]
    fn a_missing_game_is_named_on_both_sides() {
        let (host, joiner) = pair(vec![], vec![rom(1)]);
        match host {
            Err(Error::NoGame(wanted)) => assert_eq!(wanted.game_code, "TES2"),
            other => panic!("expected NoGame, got {:?}", other.err()),
        }
        // The joiner had the host's game; it hears why it ended.
        let e = until_it_fails(&mut joiner.unwrap());
        assert!(matches!(e, Error::TheyLackGame), "{e:?}");
    }

    #[test]
    fn leaving_is_heard() {
        let (host, joiner) = pair(vec![rom(2)], vec![rom(1)]);
        let mut joiner = joiner.unwrap();
        let _ = host.unwrap().leave();
        let e = until_it_fails(&mut joiner);
        assert!(matches!(e, Error::Left), "{e:?}");
    }

    #[test]
    fn a_pause_is_heard_and_waited_for() {
        let (host, joiner) = pair(vec![rom(2)], vec![rom(1)]);
        let (mut host, mut joiner) = (host.unwrap(), joiner.unwrap());
        joiner.pause().unwrap();
        // The host runs the frames the delay covers, then waits.
        let ran = (0..10).filter(|_| host.run_frame(0).unwrap()).count();
        assert_eq!(ran, DELAY);
        assert!(host.their_pause());
        // Both go on when the joiner does.
        // The joiner is kept until the host is done: closing with messages
        // unread makes Windows throw away what is on its way.
        let far = std::thread::spawn(move || {
            for _ in 0..60 {
                frame(&mut joiner, 0);
            }
            joiner
        });
        for _ in 0..60 {
            frame(&mut host, 0);
        }
        let _joiner = far.join().unwrap();
        assert!(!host.their_pause());
    }
}
