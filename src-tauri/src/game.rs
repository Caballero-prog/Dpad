//! The game being played.
//!
//! The sound card runs the game (`sound.rs`). The game's own thread opens the
//! sound and passes finished frames to the window, so the sound never waits
//! for either. With no sound device, that thread runs the game on a timer.
//! It also writes the game's save and sets the cartridge's clock.
//!
//! A game linked to another PC's (`link.rs`) is run by its own thread instead,
//! a frame at a time: the other PC's buttons decide when a frame can run. The
//! sound then only plays what the game made.

use crate::library::Place;
use crate::settings::Settings;
use crate::{backups, files, sound, window};
use dpad_core::{CPU_HZ, CYCLES_PER_FRAME, ClockTime, Gba, SaveType};
use dpad_net::SAMPLE_RATE;
use serde::Serialize;
use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU16, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, sync_channel};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tauri::ipc::{Channel, InvokeResponseBody};
use tauri::{AppHandle, Manager, State, WebviewWindow};

/// How often the game's thread looks up when no frame comes.
const TICK: Duration = Duration::from_millis(50);
/// Without a sound device: how long until it is looked for again.
const RETRY_SOUND: Duration = Duration::from_secs(2);
/// The save is written once the game has left it alone this long.
const SAVE_DELAY: Duration = Duration::from_secs(1);
/// A linked game runs ahead of its sound by this much, in samples: enough for
/// a frame that waits a little for the other PC.
const AHEAD: usize = SAMPLE_RATE as usize / 20;

/// What a game sends to the window, besides its frames.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(tag = "kind", content = "message", rename_all = "lowercase")]
pub enum Problem {
    /// The save can't be written; the sentence to show.
    Unsaved(String),
    /// The emulator crashed.
    Crashed,
    /// The link has ended, and why; the game goes on alone.
    Unlinked(String),
}

/// The game, alone or linked to another PC's.
#[allow(clippy::large_enum_variant)] // There is only one, kept in place.
pub enum Engine {
    Alone(Gba),
    /// `None` only for a moment, while it is unplugged.
    Linked(Option<Box<dpad_net::Session>>),
}

impl Engine {
    /// This PC's GBA.
    pub fn gba(&mut self) -> &mut Gba {
        match self {
            Engine::Alone(gba) => gba,
            Engine::Linked(session) => {
                let session = session.as_mut().expect("linked");
                let me = session.me();
                session.link_mut().gba_mut(me)
            }
        }
    }

    /// Whether this PC's game changed its save since the last call.
    fn take_saved(&mut self) -> bool {
        match self {
            Engine::Alone(gba) => gba.take_save_dirty(),
            Engine::Linked(session) => session.as_mut().is_some_and(|s| s.take_saved()),
        }
    }

    /// Ends the link, if there is one; the other Dpad is told.
    fn unplug(&mut self) {
        if let Engine::Linked(session) = self {
            let session = session.take().expect("linked");
            let me = session.me();
            let [parent, child] = session.leave().unplug();
            *self = Engine::Alone(if me == 0 { parent } else { child });
        }
    }
}

/// What the sound, the game's thread and the window share.
pub struct Running {
    /// Poisoned once the emulator has crashed, and then never run again.
    gba: Mutex<Engine>,
    /// Whether `gba` is linked.
    linked: AtomicBool,
    /// A linked game's sound, at `SAMPLE_RATE`, waiting to be played.
    pub heard: Mutex<VecDeque<f32>>,
    /// Stops waiting for someone to link with.
    pub cancel: AtomicBool,
    buttons: AtomicU16,
    paused: AtomicBool,
    /// 0 to 100.
    volume: AtomicU8,
    muted: AtomicBool,
    /// How many times as fast as a GBA: 1, or more while fast-forwarding.
    speed: AtomicU8,
    stop: AtomicBool,
    /// Where the save goes. Locked while it is written.
    save_file: Mutex<PathBuf>,
    /// The save on disk before this play is kept among the earlier saves.
    backed_up: AtomicBool,
    /// When the game last changed its save, in milliseconds after `started`;
    /// 0 when all of it is on disk.
    unsaved: AtomicU64,
    started: Instant,
}

impl Running {
    /// The game starts paused; the window starts it when it is ready.
    pub fn new(gba: Gba, save_file: PathBuf) -> Self {
        Running {
            gba: Mutex::new(Engine::Alone(gba)),
            linked: AtomicBool::new(false),
            heard: Mutex::new(VecDeque::new()),
            cancel: AtomicBool::new(false),
            buttons: AtomicU16::new(0),
            paused: AtomicBool::new(true),
            volume: AtomicU8::new(100),
            muted: AtomicBool::new(false),
            speed: AtomicU8::new(1),
            stop: AtomicBool::new(false),
            save_file: Mutex::new(save_file),
            backed_up: AtomicBool::new(false),
            unsaved: AtomicU64::new(0),
            started: Instant::now(),
        }
    }

    pub fn paused(&self) -> bool {
        self.paused.load(Ordering::Relaxed)
    }

    pub fn linked(&self) -> bool {
        self.linked.load(Ordering::Relaxed)
    }

    pub fn speed(&self) -> usize {
        self.speed.load(Ordering::Relaxed).clamp(1, 4).into()
    }

    /// What to multiply the sound by. Squared, because ears hear it that way:
    /// half on the slider then sounds about half as loud.
    pub fn loudness(&self) -> f32 {
        if self.muted.load(Ordering::Relaxed) {
            return 0.0;
        }
        (f32::from(self.volume.load(Ordering::Relaxed).min(100)) / 100.0).powi(2)
    }

    /// Runs `f` on the game with the held buttons; `None` once it has crashed.
    /// A crash stays in here (the panic hook in `logs.rs` writes it down), so
    /// the app goes on.
    pub fn run<R>(&self, f: impl FnOnce(&mut Gba) -> R) -> Option<R> {
        self.run_engine(|engine| {
            // A linked game's buttons are the session's to set.
            if let Engine::Alone(gba) = engine {
                gba.set_buttons(self.buttons.load(Ordering::Relaxed));
            }
            f(engine.gba())
        })
    }

    /// The same, unless the game is linked: then only its own thread runs it,
    /// a frame at a time.
    pub fn run_alone<R>(&self, f: impl FnOnce(&mut Gba) -> R) -> Option<R> {
        self.run_engine(|engine| match engine {
            Engine::Alone(gba) => {
                gba.set_buttons(self.buttons.load(Ordering::Relaxed));
                Some(f(gba))
            }
            Engine::Linked(_) => None,
        })
        .flatten()
    }

    /// The same for the game alone or linked.
    pub fn run_engine<R>(&self, f: impl FnOnce(&mut Engine) -> R) -> Option<R> {
        catch_unwind(AssertUnwindSafe(|| {
            let mut engine = self.gba.lock().ok()?;
            let result = f(&mut engine);
            if engine.take_saved() {
                self.unsaved.store(self.now(), Ordering::Relaxed);
            }
            Some(result)
        }))
        .ok()
        .flatten()
    }

    /// Milliseconds after `started`, never 0.
    fn now(&self) -> u64 {
        self.started.elapsed().as_millis().max(1) as u64
    }

    /// Writes the save, if the game changed it. If that fails, it counts as
    /// changed just now, so it is tried again. After a crash the file stays as
    /// it was: the game may have been halfway through a save.
    pub fn save(&self) -> Result<(), Problem> {
        let file = self.save_file.lock().unwrap();
        let save = self.run(|gba| {
            let unsaved = self.unsaved.swap(0, Ordering::Relaxed) != 0;
            unsaved.then(|| gba.save_data().to_vec())
        });
        let Some(Some(save)) = save else {
            return Ok(());
        };
        // Only a warning: the new save matters more. Tried again next time.
        if !self.backed_up.swap(true, Ordering::Relaxed)
            && let Err(e) = backups::keep(&file)
        {
            self.backed_up.store(false, Ordering::Relaxed);
            tracing::warn!("Can't keep the earlier save: {e}");
        }
        files::write(&file, &save).map_err(|e| {
            self.unsaved.store(self.now(), Ordering::Relaxed);
            tracing::error!("Can't write the save: {e}");
            let folder = file.parent().unwrap_or(&file).display();
            Problem::Unsaved(format!(
                "Dpad can't write the game's save to {folder}. The disk may be full or locked."
            ))
        })?;
        tracing::info!("Saved");
        Ok(())
    }

    /// From now on the game runs linked to the other PC's, in `session`:
    /// this PC's GBA is the one there.
    pub fn link(&self, session: dpad_net::Session) {
        self.run_engine(|engine| *engine = Engine::Linked(Some(Box::new(session))));
        self.linked.store(true, Ordering::Relaxed);
    }

    /// Ends the link, if there is one; the game goes on alone.
    pub fn unplug(&self) {
        self.run_engine(Engine::unplug);
        self.linked.store(false, Ordering::Relaxed);
    }

    pub fn set_clock(&self) {
        let now =
            time::OffsetDateTime::now_local().unwrap_or_else(|_| time::OffsetDateTime::now_utc());
        self.run_alone(|gba| {
            gba.set_clock(ClockTime {
                year: now.year().clamp(2000, 2099) as u16,
                month: now.month().into(),
                day: now.day(),
                weekday: now.weekday().number_days_from_sunday(),
                hour: now.hour(),
                minute: now.minute(),
                second: now.second(),
            })
        });
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed) || self.gba.is_poisoned()
    }

    /// The game's thread.
    fn play(self: &Arc<Self>, screen: &impl Screen) {
        let mut chores = Chores::default();
        while !self.stopped() {
            if self.linked() {
                self.play_linked(screen, &mut chores);
                continue;
            }
            let (frames_in, frames) = sync_channel(2);
            let lost = Arc::new(AtomicBool::new(false));
            chores.run(self, screen);
            match sound::open(Arc::clone(self), frames_in, Arc::clone(&lost)) {
                Ok(_stream) => self.pass_on(&frames, &lost, screen, &mut chores),
                Err(e) => {
                    tracing::warn!("No sound: {e}");
                    self.run_alone(|gba| gba.set_sample_rate(0));
                    self.run_on_timer(Instant::now() + RETRY_SOUND, screen, &mut chores);
                }
            }
        }
        if self.gba.is_poisoned() {
            screen.problem(Problem::Crashed);
        }
    }

    /// Shows the frames the sound makes, until it is lost.
    fn pass_on(
        &self,
        frames: &Receiver<Vec<u8>>,
        lost: &AtomicBool,
        screen: &impl Screen,
        chores: &mut Chores,
    ) {
        while !self.stopped() && !lost.load(Ordering::Relaxed) && !self.linked() {
            match frames.recv_timeout(TICK) {
                Ok(frame) => screen.frame(frame),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
            chores.run(self, screen);
        }
    }

    /// Runs the game silently at the GBA's speed.
    fn run_on_timer(&self, until: Instant, screen: &impl Screen, chores: &mut Chores) {
        let frame_time = Duration::from_secs_f64(CYCLES_PER_FRAME as f64 / CPU_HZ as f64);
        let mut next = Instant::now();
        while !self.stopped() && Instant::now() < until && !self.linked() {
            if !self.paused() {
                let frame = self.run_alone(|gba| {
                    for _ in 0..self.speed() {
                        gba.run_frame();
                    }
                    gba.frame().to_vec()
                });
                if let Some(frame) = frame {
                    screen.frame(frame);
                }
            }
            chores.run(self, screen);
            // Behind (the PC was busy): go on from now instead of racing.
            next = (next + frame_time).max(Instant::now());
            std::thread::sleep(next - Instant::now());
        }
    }

    /// Runs the linked game a frame at a time, as fast as its sound plays,
    /// or at the GBA's speed without sound, until the link ends.
    fn play_linked(self: &Arc<Self>, screen: &impl Screen, chores: &mut Chores) {
        self.heard.lock().unwrap().clear();
        let lost = Arc::new(AtomicBool::new(false));
        let sound = sound::open_linked(Arc::clone(self), Arc::clone(&lost))
            .inspect_err(|e| tracing::warn!("No sound: {e}"))
            .ok();
        let playing = || sound.is_some() && !lost.load(Ordering::Relaxed);
        self.run_linked(playing, screen, chores);
    }

    /// The same, after the sound is opened: `playing` says whether it plays.
    fn run_linked(&self, playing: impl Fn() -> bool, screen: &impl Screen, chores: &mut Chores) {
        let frame_time = Duration::from_secs_f64(CYCLES_PER_FRAME as f64 / CPU_HZ as f64);
        let mut next = Instant::now();
        let mut they_paused = false;
        while !self.stopped() && self.linked() {
            if playing() {
                while self.heard.lock().unwrap().len() / 2 > AHEAD && !self.stopped() {
                    std::thread::sleep(Duration::from_millis(2));
                }
            } else {
                // No one would take the sound.
                self.heard.lock().unwrap().clear();
                next = (next + frame_time).max(Instant::now());
                std::thread::sleep(next - Instant::now());
            }
            let paused = self.paused();
            let held = self.buttons.load(Ordering::Relaxed);
            let step = self.run_engine(|engine| {
                let Engine::Linked(Some(session)) = engine else {
                    return Ok(None);
                };
                let ran = if paused {
                    session.pause().map(|()| false)
                } else {
                    session.run_frame(held)
                };
                let paused = session.their_pause();
                let me = session.me();
                let gba = session.link_mut().gba_mut(me);
                let sound: Vec<f32> = gba.drain_audio().collect();
                ran.map(|ran| Some((ran.then(|| gba.frame().to_vec()), sound, paused)))
            });
            match step {
                Some(Ok(Some((frame, sound, paused)))) => {
                    self.heard.lock().unwrap().extend(sound);
                    if let Some(frame) = frame {
                        screen.frame(frame);
                    } else {
                        // Waiting: for this PC's own pause, or the other's.
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    if paused != they_paused {
                        they_paused = paused;
                        screen.they_paused(paused);
                    }
                }
                Some(Ok(None)) | None => {}
                Some(Err(e)) => {
                    tracing::warn!("The link ended: {e}");
                    self.unplug();
                    screen.problem(Problem::Unlinked(e.to_string()));
                }
            }
            chores.run(self, screen);
        }
        if they_paused {
            screen.they_paused(false);
        }
    }
}

/// Where a game's output goes: the window, or a test.
trait Screen {
    /// A finished frame: 240×160, RGBA.
    fn frame(&self, frame: Vec<u8>);
    /// The game's save has just been written.
    fn saved(&self);
    fn problem(&self, problem: Problem);
    /// The other player of a link has paused, or gone on.
    fn they_paused(&self, paused: bool);
}

impl Screen for Channel<InvokeResponseBody> {
    fn frame(&self, frame: Vec<u8>) {
        let _ = self.send(InvokeResponseBody::Raw(frame));
    }

    fn saved(&self) {
        let _ = self.send(InvokeResponseBody::Json(r#"{"kind":"saved"}"#.into()));
    }

    fn problem(&self, problem: Problem) {
        let json = serde_json::to_string(&problem).expect("a problem is plain text");
        let _ = self.send(InvokeResponseBody::Json(json));
    }

    fn they_paused(&self, paused: bool) {
        let json = format!(r#"{{"kind":"theyPaused","message":{paused}}}"#);
        let _ = self.send(InvokeResponseBody::Json(json));
    }
}

/// What the game's thread does on the side.
#[derive(Default)]
struct Chores {
    clock_set: Option<Instant>,
    /// The window has been told that saving fails; not again until it works.
    told: bool,
}

impl Chores {
    fn run(&mut self, game: &Running, screen: &impl Screen) {
        if self
            .clock_set
            .is_none_or(|at| at.elapsed() >= Duration::from_secs(1))
        {
            self.clock_set = Some(Instant::now());
            // A linked game's clock would have to be the same on both PCs.
            if !game.linked() {
                game.set_clock();
            }
            if !game.paused() {
                window::keep_screen_on();
            }
        }
        let unsaved = game.unsaved.load(Ordering::Relaxed);
        if unsaved != 0 && game.now().saturating_sub(unsaved) >= SAVE_DELAY.as_millis() as u64 {
            match game.save() {
                Ok(()) => {
                    self.told = false;
                    screen.saved();
                }
                Err(problem) if !self.told => {
                    self.told = true;
                    screen.problem(problem);
                }
                Err(_) => {}
            }
        }
    }
}

struct Session {
    game: Arc<Running>,
    thread: JoinHandle<()>,
    place: Place,
    screen: Channel<InvokeResponseBody>,
}

/// The one game that can be open.
#[derive(Default)]
pub struct OpenGame(Mutex<Option<Session>>);

impl OpenGame {
    /// Saves and stops the game, and keeps its last picture as the cover. If
    /// it can't be saved it stays open, paused, unless `anyway`.
    fn leave(&self, anyway: bool) -> Result<(), Problem> {
        let mut open = self.0.lock().unwrap();
        let Some(session) = &*open else {
            return Ok(());
        };
        let game = &session.game;
        game.paused.store(true, Ordering::Relaxed);
        game.cancel.store(true, Ordering::Relaxed);
        game.unplug();
        if let Err(problem) = game.save()
            && !anyway
        {
            return Err(problem);
        }
        if let Some(frame) = game.run(|gba| gba.frame().to_vec())
            && let Err(e) = session.place.keep_cover(&frame)
        {
            tracing::warn!("Can't keep the cover: {e}");
        }
        game.stop.store(true, Ordering::Relaxed);
        if let Some(session) = open.take() {
            let _ = session.thread.join();
        }
        Ok(())
    }

    /// Leaves the game because Dpad is closing. If it can't be saved, the
    /// window is told why, and this is false.
    pub fn leave_to_close(&self) -> bool {
        let Err(problem) = self.leave(false) else {
            return true;
        };
        if let Some(session) = &*self.0.lock().unwrap() {
            session.screen.problem(problem);
        }
        false
    }

    pub fn set_volume(&self, volume: u8) {
        self.with(|game| game.volume.store(volume, Ordering::Relaxed));
    }

    pub fn set_muted(&self, muted: bool) {
        self.with(|game| game.muted.store(muted, Ordering::Relaxed));
    }

    /// The open game, if there is one.
    pub fn game(&self) -> Option<Arc<Running>> {
        let open = self.0.lock().unwrap();
        open.as_ref().map(|s| Arc::clone(&s.game))
    }

    fn with(&self, f: impl FnOnce(&Running)) {
        if let Some(session) = &*self.0.lock().unwrap() {
            f(&session.game);
        }
    }

    /// Runs `f` on the open game and its place, if there is one.
    pub fn with_place<R>(&self, f: impl FnOnce(&Running, &Place) -> R) -> Option<R> {
        let open = self.0.lock().unwrap();
        open.as_ref().map(|s| f(&s.game, &s.place))
    }
}

/// Opens a game, paused. Its frames (240×160, RGBA), saves and problems go to
/// `screen`. Returns when it was last saved, in milliseconds since 1970.
#[tauri::command(async)]
pub fn open_game(
    id: &str,
    screen: Channel<InvokeResponseBody>,
    app: AppHandle,
    window: WebviewWindow,
    open: State<OpenGame>,
) -> Result<Option<u64>, String> {
    let place = Place::of(id, &app)?;
    let title = place.title();
    let rom = std::fs::read(&place.file).map_err(|e| {
        tracing::warn!("Can't read the game: {e}");
        format!("Dpad can't open {title}.")
    })?;
    let mut gba = Gba::new(rom).map_err(|e| format!("Dpad can't open {title}. {e}."))?;
    tracing::info!("Opening {}", gba.header().game_code);
    let save_file = place.save_file(gba.header());
    load_save(&mut gba, &save_file)?;
    let saved = files::changed(&save_file);

    let _ = open.leave(true);
    if let Err(e) = place.played() {
        tracing::warn!("Can't write library.json: {e}");
    }
    let game = Arc::new(Running::new(gba, save_file));
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    let settings = Settings::load(&dir);
    game.volume.store(settings.volume, Ordering::Relaxed);
    game.muted.store(settings.muted, Ordering::Relaxed);
    let thread = std::thread::Builder::new()
        .name("game".into())
        .spawn({
            let (game, screen) = (Arc::clone(&game), screen.clone());
            move || game.play(&screen)
        })
        .map_err(|e| e.to_string())?;
    *open.0.lock().unwrap() = Some(Session {
        game,
        thread,
        place,
        screen,
    });
    let _ = window.set_title(&title);
    Ok(saved)
}

/// Gives the game its save, if it has one. A save that can't be used stops
/// the game from opening: playing on would write over it.
fn load_save(gba: &mut Gba, file: &Path) -> Result<(), String> {
    if gba.save_type() == SaveType::None {
        return Ok(());
    }
    let problem = match files::read(file) {
        Ok(None) => return Ok(()),
        Ok(Some(save)) => match gba.load_save(&save) {
            Ok(()) => return Ok(()),
            Err(e) => e.to_string(),
        },
        Err(e) => e.to_string(),
    };
    tracing::warn!("Can't use the save: {problem}");
    Err(format!(
        "Dpad can't use this game's save, {}. It may be damaged. Move it away to start a new one.",
        file.display()
    ))
}

/// Leaves the game and gives the window back to the Library. Fails with a
/// sentence to show if the game can't be saved, unless `anyway`.
#[tauri::command(async)]
pub fn close_game(
    anyway: bool,
    window: WebviewWindow,
    open: State<OpenGame>,
    shape: State<window::GameWindow>,
) -> Result<(), Problem> {
    open.leave(anyway)?;
    let _ = window.set_title("Dpad");
    if let Err(e) = shape.leave(&window) {
        tracing::warn!("Can't put the window back: {e}");
    }
    Ok(())
}

// Not `async`: these run on one thread, so presses and releases stay in order.

/// The buttons now held: an OR of `dpad_core::buttons`.
#[tauri::command]
pub fn set_buttons(held: u16, open: State<OpenGame>) {
    open.with(|game| game.buttons.store(held, Ordering::Relaxed));
}

#[tauri::command]
pub fn set_paused(paused: bool, open: State<OpenGame>) {
    open.with(|game| game.paused.store(paused, Ordering::Relaxed));
}

/// 1, or more while the fast-forward key is held.
#[tauri::command]
pub fn set_speed(speed: u8, open: State<OpenGame>) {
    open.with(|game| game.speed.store(speed, Ordering::Relaxed));
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    /// A ROM with an SRAM chip that saves one byte, 0x5A, and then waits.
    pub fn saving_rom() -> Vec<u8> {
        let mut rom = vec![0; 0xC0];
        rom[..4].copy_from_slice(&0xEA00_002E_u32.to_le_bytes()); // b 0xC0
        rom[0xB2] = 0x96;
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

    /// A running test ROM whose save goes to `save_file`.
    fn game(save_file: &Path) -> Running {
        let rom = include_bytes!("../../test-roms/jsmolka/arm.gba");
        let game = Running::new(Gba::new(rom.to_vec()).unwrap(), save_file.into());
        game.paused.store(false, Ordering::Relaxed);
        game
    }

    /// Counts frames and saves, and keeps problems.
    #[derive(Default)]
    struct Seen {
        frames: Cell<usize>,
        saves: Cell<usize>,
        problems: RefCell<Vec<Problem>>,
    }

    impl Screen for Seen {
        fn frame(&self, _: Vec<u8>) {
            self.frames.set(self.frames.get() + 1);
        }

        fn saved(&self) {
            self.saves.set(self.saves.get() + 1);
        }

        fn problem(&self, problem: Problem) {
            self.problems.borrow_mut().push(problem);
        }

        fn they_paused(&self, _: bool) {}
    }

    /// Runs the game on the timer for `millis`.
    fn run(game: &Running, millis: u64) -> Seen {
        let seen = Seen::default();
        let until = Instant::now() + Duration::from_millis(millis);
        game.run_on_timer(until, &seen, &mut Chores::default());
        seen
    }

    /// A path in the temporary folder where nothing is yet.
    pub fn temp(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("dpad-game-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        path
    }

    #[test]
    fn without_sound_the_game_runs_at_the_gbas_speed() {
        let frames = run(&game(Path::new("")), 500).frames.get();
        // 59.73 a second; a busy PC may drop some.
        assert!((15..=31).contains(&frames), "{frames}");
    }

    #[test]
    fn a_paused_game_stands_still() {
        let game = game(Path::new(""));
        game.paused.store(true, Ordering::Relaxed);
        assert_eq!(run(&game, 100).frames.get(), 0);
    }

    #[test]
    fn a_crash_stops_the_game_but_not_the_app() {
        let game = Arc::new(game(Path::new("")));
        assert_eq!(game.run(|_| panic!("a test crash")), None::<()>);
        assert!(game.stopped());
        assert_eq!(game.run(|_| ()), None);
        let seen = Seen::default();
        game.play(&seen);
        assert_eq!(*seen.problems.borrow(), [Problem::Crashed]);
    }

    #[test]
    fn a_save_is_written_a_second_after_the_game_changed_it() {
        let dir = temp("save");
        let file = dir.join("saves/a.sav");
        let game = Running::new(Gba::new(saving_rom()).unwrap(), file.clone());
        game.paused.store(false, Ordering::Relaxed);
        run(&game, 300);
        assert!(!file.exists(), "too early");
        assert_eq!(run(&game, 1000).saves.get(), 1);
        assert_eq!(std::fs::read(&file).unwrap()[..2], [0x5A, 0xFF]);
        assert_eq!(game.unsaved.load(Ordering::Relaxed), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_play_keeps_the_save_it_found_once() {
        let dir = temp("backup");
        let file = dir.join("saves/a.sav");
        files::write(&file, b"before").unwrap();
        let game = Running::new(Gba::new(saving_rom()).unwrap(), file.clone());
        for _ in 0..3 {
            game.unsaved.store(1, Ordering::Relaxed);
            game.save().unwrap();
        }
        let kept = backups::list(&file).unwrap();
        assert_eq!(kept.len(), 1);
        let copy = dir.join("saves/backups").join(&kept[0].name);
        assert_eq!(std::fs::read(copy).unwrap(), b"before");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_save_that_fails_is_told_once_and_kept_for_another_try() {
        // Its folder can't be made: a file is in the way.
        let blocker = temp("blocked");
        std::fs::write(&blocker, "").unwrap();
        let game = game(&blocker.join("a.sav"));
        game.unsaved.store(1, Ordering::Relaxed);
        let seen = run(&game, 2500);
        assert_eq!(seen.problems.borrow().len(), 1);
        assert!(game.save().is_err());
        std::fs::remove_file(&blocker).unwrap();
        assert_eq!(game.save(), Ok(()));
        assert!(blocker.join("a.sav").exists());
        std::fs::remove_dir_all(blocker).unwrap();
    }

    /// Two games linked over this PC's own network, as if on two PCs.
    fn linked_pair() -> (Arc<Running>, Arc<Running>) {
        let rom = include_bytes!("../../test-roms/jsmolka/arm.gba").to_vec();
        let side = || dpad_net::Side {
            rom: rom.clone(),
            state: Gba::new(rom.clone()).unwrap().save_state(),
        };
        let listener = std::net::TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let address = listener.local_addr().unwrap();
        let find = |_: &dpad_net::Wanted| Some(rom.clone());
        let joiner = std::thread::scope(|s| {
            let joiner = s.spawn(|| dpad_net::join(address, side(), find).unwrap());
            let (stream, _) = listener.accept().unwrap();
            let host = dpad_net::host(stream, side(), find).unwrap();
            (host, joiner.join().unwrap())
        });
        let (host, joiner) = joiner;
        [host, joiner]
            .map(|session| {
                let game = game(Path::new(""));
                game.link(session);
                Arc::new(game)
            })
            .into()
    }

    /// Runs a linked game without sound, in a thread, until it is unlinked.
    fn run_linked(game: &Arc<Running>) -> std::thread::JoinHandle<Seen> {
        let game = Arc::clone(game);
        std::thread::spawn(move || {
            let seen = Seen::default();
            game.run_linked(|| false, &seen, &mut Chores::default());
            seen
        })
    }

    #[test]
    fn linked_games_run_together_until_one_unplugs() {
        let (host, joiner) = linked_pair();
        let (far, near) = (run_linked(&host), run_linked(&joiner));
        std::thread::sleep(Duration::from_millis(500));
        host.unplug();
        let (far, near) = (far.join().unwrap(), near.join().unwrap());
        assert!(far.frames.get() > 10, "{}", far.frames.get());
        assert!(near.frames.get() > 10, "{}", near.frames.get());
        // The one who stayed hears why, and plays on alone.
        assert!(far.problems.borrow().is_empty());
        assert_eq!(
            *near.problems.borrow(),
            [Problem::Unlinked("The other player ended the link.".into())]
        );
        assert!(!joiner.linked());
        assert!(joiner.run(|gba| gba.run_frame()).is_some());
    }

    #[test]
    fn a_save_of_the_wrong_size_is_refused_and_left_alone() {
        let mut gba = Gba::new(saving_rom()).unwrap();
        assert_eq!(gba.save_type(), SaveType::Sram);
        let file = temp("size");
        assert_eq!(load_save(&mut gba, &file), Ok(()), "no save yet");
        std::fs::write(&file, "short").unwrap();
        assert!(load_save(&mut gba, &file).is_err());
        assert_eq!(std::fs::read(&file).unwrap(), b"short");
        std::fs::write(&file, vec![7; gba.save_data().len()]).unwrap();
        assert_eq!(load_save(&mut gba, &file), Ok(()));
        assert!(gba.save_data().iter().all(|&b| b == 7));
        std::fs::remove_file(file).unwrap();
    }
}
