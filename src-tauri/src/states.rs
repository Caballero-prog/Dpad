//! Save states of the open game: four slots, a file each (docs/plan.md,
//! "Library folder"). The file holds the game's picture too.

use crate::files;
use crate::game::{OpenGame, Problem, Running};
use crate::library::Place;
use tauri::State;
use tauri::ipc::Response;

const SLOTS: usize = 4;

/// When each slot was saved, in milliseconds since 1970; `None` if empty.
#[tauri::command(async)]
pub fn states(open: State<OpenGame>) -> [Option<u64>; SLOTS] {
    let times = |game: &Running, place: &Place| {
        std::array::from_fn(|slot| {
            let file = game.run(|gba| place.state_file(gba.header(), slot))?;
            files::changed(&file)
        })
    };
    open.with_place(times).unwrap_or_default()
}

/// A slot's picture (240×160, RGBA); fails if its state can't be used.
#[tauri::command(async)]
pub fn state_picture(slot: usize, open: State<OpenGame>) -> Result<Response, String> {
    open.with_place(|game, place| read(game, place, slot, |state| state.frame().to_vec()))
        .unwrap_or_else(|| Err("No game is open.".into()))
        .map(Response::new)
}

/// Saves the game as it is now in `slot`; fails with a sentence to show.
#[tauri::command(async)]
pub fn save_state(slot: usize, open: State<OpenGame>) -> Result<(), String> {
    open.with_place(|game, place| save(game, place, slot))
        .unwrap_or(Ok(()))
}

/// Goes back to the state in `slot`; fails with a sentence to show, and then
/// the game is as it was.
#[tauri::command(async)]
pub fn load_state(slot: usize, open: State<OpenGame>) -> Result<(), String> {
    open.with_place(|game, place| load(game, place, slot))
        .unwrap_or(Ok(()))
}

const CRASHED: &str = "The game has stopped because of a fault in Dpad.";

fn save(game: &Running, place: &Place, slot: usize) -> Result<(), String> {
    let (file, state) = game
        .run(|gba| (place.state_file(gba.header(), slot), gba.save_state()))
        .ok_or(CRASHED)?;
    files::write(&file, &state).map_err(|e| {
        tracing::error!("Can't write the save state: {e}");
        let folder = file.parent().unwrap_or(&file).display();
        format!("Dpad can't write to {folder}. The disk may be full or locked.")
    })
}

/// Reads the state in `slot` and takes what `f` wants of it.
fn read<R>(
    game: &Running,
    place: &Place,
    slot: usize,
    f: impl FnOnce(dpad_core::State) -> R,
) -> Result<R, String> {
    let file = game
        .run(|gba| place.state_file(gba.header(), slot))
        .ok_or(CRASHED)?;
    let unusable = |e: &dyn std::fmt::Display| {
        tracing::warn!("Can't use the save state in slot {}: {e}", slot + 1);
        format!("Dpad can't use this save state. {e}.")
    };
    let state = std::fs::read(&file).map_err(|e| unusable(&e))?;
    let state = game
        .run(|gba| gba.read_state(&state))
        .ok_or(CRASHED)?
        .map_err(|e| unusable(&e))?;
    Ok(f(state))
}

fn load(game: &Running, place: &Place, slot: usize) -> Result<(), String> {
    // The other PC has the game as it is now.
    if game.linked() {
        return Err("A save state can't be loaded while the link cable is in.".into());
    }
    let state = read(game, place, slot, |state| state)?;
    // The state brings the game's own save of that moment. The one it takes
    // the place of is kept beside it.
    game.save().map_err(|problem| match problem {
        Problem::Unsaved(message) | Problem::Unlinked(message) => message,
        Problem::Crashed => CRASHED.into(),
    })?;
    let replaced = game
        .run(|gba| {
            let save = gba.save_data();
            let replaced = save != state.save_data() && place.save_file(gba.header()).exists();
            replaced.then(|| (place.replaced_save_file(gba.header()), save.to_vec()))
        })
        .ok_or(CRASHED)?;
    if let Some((copy, save)) = replaced {
        files::write(&copy, &save).map_err(|e| {
            tracing::error!("Can't keep a copy of the save: {e}");
            let folder = copy.parent().unwrap_or(&copy).display();
            format!(
                "Dpad can't keep a copy of your save in {folder}, so it didn't load the save \
                 state. The disk may be full or locked."
            )
        })?;
    }
    game.run(|gba| gba.load_state(state)).ok_or(CRASHED)?;
    game.set_clock();
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::game::tests::{saving_rom, temp};
    use dpad_core::Gba;

    #[test]
    fn loading_goes_back_and_keeps_a_copy_of_the_newer_save() {
        let folder = temp("states");
        let place = Place::in_folder(folder.clone(), "a.gba").unwrap();
        let gba = Gba::new(saving_rom()).unwrap();
        let sav = place.save_file(gba.header());
        let copy = place.replaced_save_file(gba.header());
        let state = place.state_file(gba.header(), 0);
        assert!(state.ends_with("Dpad/states/a 1.state"));
        let game = Running::new(gba, sav.clone());
        let first_byte = |file: &std::path::Path| std::fs::read(file).unwrap()[0];

        // Before the game saves, and after.
        save(&game, &place, 0).unwrap();
        game.run(|gba| gba.run_frame());
        game.save().unwrap();
        assert_eq!(first_byte(&sav), 0x5A);

        load(&game, &place, 0).unwrap();
        assert_eq!(first_byte(&copy), 0x5A);
        game.save().unwrap();
        assert_eq!(first_byte(&sav), 0xFF);

        // Again: the save is the state's already, so the copy stays.
        load(&game, &place, 0).unwrap();
        assert_eq!(first_byte(&copy), 0x5A);

        // One that can't be used changes nothing.
        let now = game.run(|gba| gba.save_state()).unwrap();
        std::fs::write(&state, "not a state").unwrap();
        assert!(load(&game, &place, 0).is_err());
        assert!(load(&game, &place, 1).is_err());
        assert!(game.run(|gba| gba.save_state()).unwrap() == now);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
