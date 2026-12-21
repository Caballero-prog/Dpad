//! The link cable to another PC's Dpad on the home network (docs/plan.md,
//! "Link"): one waits (hosts), the other finds it and joins. Then the game
//! runs linked, in `game.rs`.

use crate::game::{OpenGame, Running};
use crate::library::{self, Place};
use dpad_net::find::{self, Beacon};
use dpad_net::{PORT, Side, Wanted};
use serde::Serialize;
use std::cell::RefCell;
use std::io::{self, ErrorKind};
use std::net::{Ipv4Addr, SocketAddr, TcpListener};
use std::sync::atomic::Ordering;
use std::time::Duration;
use tauri::{AppHandle, State};

const NO_GAME: &str = "No game is open.";

/// Another Dpad waiting for someone to link with.
#[derive(Serialize)]
pub struct Waiting {
    /// Where it is, to join it.
    address: String,
    /// Who waits there: Player 1.
    name: String,
    /// The game it plays.
    title: String,
}

/// What the one who hosts is called on the other PC. Not the PC's own name:
/// that is often the owner's, and would show in videos and screenshots.
const HOST: &str = "Player 1";

/// Waits for another Dpad to join, and links with it; tells the other's game.
/// Fails with a sentence to show, or with nothing after [`link_cancel`].
#[tauri::command(async)]
pub fn link_host(app: AppHandle, open: State<OpenGame>) -> Result<String, String> {
    let game = open.game().ok_or(NO_GAME)?;
    let (file, title) = open
        .with_place(|_, place| (place.file.clone(), place.title()))
        .ok_or(NO_GAME)?;
    game.cancel.store(false, Ordering::Relaxed);
    let anywhere = Ipv4Addr::UNSPECIFIED;
    // Another program may have the usual port; then any other does.
    let listener = TcpListener::bind((anywhere, PORT))
        .or_else(|_| TcpListener::bind((anywhere, 0)))
        .map_err(network)?;
    let port = listener.local_addr().map_err(network)?.port();
    let beacon = Beacon::start((anywhere, PORT).into(), port, HOST, &title).map_err(|e| {
        tracing::warn!("Can't answer those who look: {e}");
        "Another Dpad on this PC is already waiting for someone to link with.".to_string()
    })?;
    tracing::info!("Waiting for someone to link with, on port {port}");
    listener.set_nonblocking(true).map_err(network)?;
    let stream = loop {
        match listener.accept() {
            Ok((stream, _)) => break stream,
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                if game.cancel.load(Ordering::Relaxed) {
                    return Err(String::new());
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => return Err(network(e)),
        }
    };
    drop(beacon);
    stream.set_nonblocking(false).map_err(network)?;
    let mine = side(&game, &file)?;
    let theirs = RefCell::new(String::new());
    let session = dpad_net::host(stream, mine, |wanted| {
        let (rom, title) = find_game(&app, wanted)?;
        *theirs.borrow_mut() = title;
        Some(rom)
    })
    .map_err(|e| e.to_string())?;
    if game.cancel.load(Ordering::Relaxed) {
        session.leave();
        return Err(String::new());
    }
    game.link(session);
    tracing::info!("Linked, as the host");
    Ok(theirs.into_inner())
}

/// Stops waiting for someone to join.
#[tauri::command]
pub fn link_cancel(open: State<OpenGame>) {
    if let Some(game) = open.game() {
        game.cancel.store(true, Ordering::Relaxed);
    }
}

/// The Dpads waiting on the home network, and on this PC.
#[tauri::command(async)]
pub fn link_look() -> Result<Vec<Waiting>, String> {
    let to = [
        (Ipv4Addr::BROADCAST, PORT).into(),
        (Ipv4Addr::LOCALHOST, PORT).into(),
    ];
    let found = find::look(&to, Duration::from_millis(700)).map_err(network)?;
    Ok(found
        .into_iter()
        .map(|found| Waiting {
            address: found.address.to_string(),
            name: found.name,
            title: found.title,
        })
        .collect())
}

/// Joins the Dpad waiting at `address`, and links with it. Fails with a
/// sentence to show.
#[tauri::command(async)]
pub fn link_join(address: &str, app: AppHandle, open: State<OpenGame>) -> Result<(), String> {
    let game = open.game().ok_or(NO_GAME)?;
    let file = open
        .with_place(|_, place| place.file.clone())
        .ok_or(NO_GAME)?;
    let address: SocketAddr = address.parse().map_err(|_| "That isn't an address.")?;
    let mine = side(&game, &file)?;
    let session = dpad_net::join(address, mine, |wanted| {
        find_game(&app, wanted).map(|(rom, _)| rom)
    })
    .map_err(|e| e.to_string())?;
    game.link(session);
    tracing::info!("Linked, as the one who joined");
    Ok(())
}

/// Ends the link; the game goes on alone.
#[tauri::command(async)]
pub fn unplug(open: State<OpenGame>) {
    if let Some(game) = open.game() {
        game.unplug();
        tracing::info!("Unplugged");
    }
}

/// The open game as it is now, to start the other PC's copy of it.
fn side(game: &Running, file: &std::path::Path) -> Result<Side, String> {
    let rom = std::fs::read(file).map_err(|e| {
        tracing::warn!("Can't read the game: {e}");
        "Dpad can't read this game's file.".to_string()
    })?;
    let state = game
        .run(|gba| gba.save_state())
        .ok_or("The game has stopped because of a fault in Dpad.")?;
    Ok(Side { rom, state })
}

/// This PC's copy of the other player's game, and its title, if it is in
/// the Library.
fn find_game(app: &AppHandle, wanted: &Wanted) -> Option<(Vec<u8>, String)> {
    library::places(app)
        .into_iter()
        .filter(|place: &Place| {
            place
                .header()
                .is_some_and(|h| h.game_code == wanted.game_code)
        })
        .find_map(|place| {
            let rom = std::fs::read(&place.file).ok()?;
            (dpad_net::rom_id(&rom) == wanted.id).then(|| (rom, place.title()))
        })
}

fn network(e: io::Error) -> String {
    tracing::warn!("Network: {e}");
    format!("The network failed: {e}")
}
