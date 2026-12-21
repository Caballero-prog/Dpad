//! The Library: the games in the chosen folder and its subfolders.
//!
//! Dpad keeps everything about the games in one folder of its own inside it,
//! `Dpad\` (docs/plan.md, "Library folder"). Game files are never changed.

use crate::game::OpenGame;
use crate::settings::Settings;
use crate::{backups, files};
use dpad_core::{Header, SCREEN_HEIGHT, SCREEN_WIDTH};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};
use tauri::ipc::Response;
use tauri::{AppHandle, Manager, State, WebviewWindow};
use tauri_plugin_dialog::DialogExt;

/// Dpad's own folder inside the games folder; or the games folder itself, if
/// it has that name: then the games and all about them are in one folder.
fn own_folder(folder: &Path) -> PathBuf {
    const NAME: &str = "Dpad";
    if folder
        .file_name()
        .is_some_and(|n| n.eq_ignore_ascii_case(NAME))
    {
        folder.to_owned()
    } else {
        folder.join(NAME)
    }
}

/// One game, as the Library shows it.
#[derive(Debug, PartialEq, Serialize)]
pub struct Game {
    /// The file's place in the games folder, e.g. `Pokemon/Ruby.gba`.
    id: String,
    title: String,
    /// The title it has without a name from the user.
    file_title: String,
    /// When its cover was made, in milliseconds since 1970; `None` without one.
    cover: Option<u64>,
    /// The cover is a picture the user chose.
    own_cover: bool,
    /// When it was last played, the same way; `None` if never.
    played: Option<u64>,
}

/// `Dpad\library.json`: what Dpad remembers about the games, by their id.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Notes {
    games: HashMap<String, GameNotes>,
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct GameNotes {
    /// Seconds since 1970.
    last_played: Option<u64>,
    /// The user's own name for it.
    #[serde(skip_serializing_if = "Option::is_none")]
    name: Option<String>,
    /// The ending of the picture the user chose as its cover, e.g. `jpg`.
    #[serde(skip_serializing_if = "Option::is_none")]
    own_cover: Option<String>,
}

/// One change at a time, so none is lost.
static CHANGING: Mutex<()> = Mutex::new(());

impl Notes {
    fn file(folder: &Path) -> PathBuf {
        own_folder(folder).join("library.json")
    }

    fn load(folder: &Path) -> Self {
        Self::read(folder).unwrap_or_else(|e| {
            tracing::warn!("library.json can't be read: {e}");
            Self::default()
        })
    }

    fn read(folder: &Path) -> io::Result<Self> {
        let Some(text) = files::read(&Self::file(folder))? else {
            return Ok(Self::default());
        };
        Ok(serde_json::from_slice(&text).unwrap_or_else(|e| {
            tracing::warn!("library.json is damaged: {e}");
            Self::default()
        }))
    }
}

/// The games in `folder`, by name.
fn games_in(folder: &Path) -> Result<Vec<Game>, String> {
    let mut files = Vec::new();
    find_games(folder, &own_folder(folder), &mut files).map_err(|e| {
        tracing::warn!("Can't read {}: {e}", folder.display());
        format!("Dpad can't find or open {}.", folder.display())
    })?;
    let notes = Notes::load(folder);
    let none = GameNotes::default();
    let mut games: Vec<Game> = files
        .iter()
        .map(|file| {
            let id = id(folder, file);
            let notes = notes.games.get(&id).unwrap_or(&none);
            let file_title = title(file);
            Game {
                cover: files::changed(&cover_file(folder, &id, notes)),
                own_cover: notes.own_cover.is_some(),
                played: notes.last_played.map(|s| s * 1000),
                title: notes.name.clone().unwrap_or_else(|| file_title.clone()),
                file_title,
                id,
            }
        })
        .collect();
    games.sort_by_cached_key(|game| (game.title.to_lowercase(), game.id.clone()));
    Ok(games)
}

/// Every game in the games folder.
pub fn places(app: &AppHandle) -> Vec<Place> {
    let Ok(dir) = app.path().app_config_dir() else {
        return Vec::new();
    };
    let Some(folder) = Settings::load(&dir).games_folder else {
        return Vec::new();
    };
    let mut files = Vec::new();
    if let Err(e) = find_games(&folder, &own_folder(&folder), &mut files) {
        tracing::warn!("Can't read {}: {e}", folder.display());
    }
    files
        .iter()
        .filter_map(|file| Place::in_folder(folder.clone(), &id(&folder, file)))
        .collect()
}

/// Adds every `.gba` file in `dir` and its subfolders, except in `skip`.
/// Links to other folders are not followed, so this always ends.
fn find_games(dir: &Path, skip: &Path, files: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in std::fs::read_dir(dir)?.flatten() {
        let path = entry.path();
        if entry.file_type().is_ok_and(|t| t.is_dir()) {
            if path != skip
                && let Err(e) = find_games(&path, skip, files)
            {
                tracing::warn!("Skipped {}: {e}", path.display());
            }
        } else if path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("gba"))
        {
            files.push(path);
        }
    }
    Ok(())
}

fn id(folder: &Path, file: &Path) -> String {
    let inside = file.strip_prefix(folder).unwrap_or(file);
    inside.to_string_lossy().replace('\\', "/")
}

/// The game's own picture, or the one the user chose.
fn cover_file(folder: &Path, id: &str, notes: &GameNotes) -> PathBuf {
    let covers = own_folder(folder).join("covers");
    covers.join(id).with_extension(match &notes.own_cover {
        Some(ending) => format!("own.{ending}"),
        None => "png".into(),
    })
}

/// Where one game and everything Dpad keeps about it are.
pub struct Place {
    folder: PathBuf,
    id: String,
    pub file: PathBuf,
}

impl Place {
    /// The place of the game called `id`: always inside the games folder.
    pub fn of(id: &str, app: &AppHandle) -> Result<Self, String> {
        let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
        let folder = Settings::load(&dir).games_folder;
        folder
            .and_then(|folder| Self::in_folder(folder, id))
            .ok_or_else(|| "Dpad can't find this game.".into())
    }

    pub fn in_folder(folder: PathBuf, id: &str) -> Option<Self> {
        Some(Place {
            file: file_in(&folder, id)?,
            id: id.into(),
            folder,
        })
    }

    fn notes(&self) -> GameNotes {
        let mut notes = Notes::load(&self.folder);
        notes.games.remove(&self.id).unwrap_or_default()
    }

    /// Changes what is remembered about the game. Notes that can't be read now
    /// are left alone.
    fn change_notes(&self, change: impl FnOnce(&mut GameNotes)) -> io::Result<()> {
        let _one = CHANGING.lock().unwrap();
        let mut notes = Notes::read(&self.folder)?;
        change(notes.games.entry(self.id.clone()).or_default());
        let text = serde_json::to_vec_pretty(&notes)?;
        files::write(&Notes::file(&self.folder), &text)
    }

    pub fn title(&self) -> String {
        self.notes().name.unwrap_or_else(|| title(&self.file))
    }

    /// Shows the game as `name` from now on; empty: by its file's name again.
    fn rename(&self, name: &str) -> io::Result<()> {
        let name = name.trim();
        let name = (!name.is_empty() && name != title(&self.file)).then(|| name.to_owned());
        self.change_notes(|notes| notes.name = name)
    }

    /// Makes a copy of `picture` the game's cover; without one, its own
    /// picture is the cover again.
    fn set_cover(&self, picture: Option<&Path>) -> io::Result<()> {
        let before = self.notes();
        let mut now = GameNotes::default();
        if let Some(picture) = picture {
            let ending = picture.extension().unwrap_or_default().to_string_lossy();
            now.own_cover = Some(ending.to_lowercase());
            let copy = cover_file(&self.folder, &self.id, &now);
            files::write(&copy, &std::fs::read(picture)?)?;
        }
        let ending = now.own_cover.clone();
        self.change_notes(|notes| notes.own_cover = ending)?;
        if before.own_cover.is_some() && before.own_cover != now.own_cover {
            let _ = std::fs::remove_file(cover_file(&self.folder, &self.id, &before));
        }
        Ok(())
    }

    /// The game's header. Reads only the start of the game's file.
    pub fn header(&self) -> Option<Header> {
        let mut start = Vec::new();
        let file = std::fs::File::open(&self.file).ok()?;
        file.take(0xC0).read_to_end(&mut start).ok()?;
        Header::parse(&start).ok()
    }

    /// Where the game's own save is.
    fn find_save(&self) -> Option<PathBuf> {
        Some(self.save_file(&self.header()?))
    }

    /// The game's own save.
    pub fn save_file(&self, header: &Header) -> PathBuf {
        self.own_file("saves", header, ".sav")
    }

    /// The game's own save as it was before a save state took its place.
    pub fn replaced_save_file(&self, header: &Header) -> PathBuf {
        self.own_file("saves", header, " before loading.sav")
    }

    /// The save state in `slot`, counted from 0 (from 1 in its name).
    pub fn state_file(&self, header: &Header, slot: usize) -> PathBuf {
        self.own_file("states", header, &format!(" {}.state", slot + 1))
    }

    /// A file of the game's, named after the game's built-in name, so a moved
    /// or renamed game keeps it. A game without one goes by its file's name.
    fn own_file(&self, folder: &str, header: &Header, ending: &str) -> PathBuf {
        let name = if header.title.is_empty() || header.game_code.is_empty() {
            self.file
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into()
        } else {
            format!("{} [{}]", header.title, header.game_code)
        };
        let name = name.replace(|c| r#"<>:"/\|?*"#.contains(c), "_");
        let folder = own_folder(&self.folder).join(folder);
        folder.join(format!("{name}{ending}"))
    }

    /// Keeps `frame` (RGBA) as the game's own picture for its cover. Not if it is all one colour,
    /// as in a fade to black: then the last cover stays.
    pub fn keep_cover(&self, frame: &[u8]) -> io::Result<()> {
        if frame.chunks(4).all(|pixel| pixel == &frame[..4]) {
            return Ok(());
        }
        let mut png = Vec::new();
        let mut encoder = png::Encoder::new(&mut png, SCREEN_WIDTH as u32, SCREEN_HEIGHT as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.write_header()?.write_image_data(frame)?;
        let file = cover_file(&self.folder, &self.id, &GameNotes::default());
        files::write(&file, &png)
    }

    /// Notes that the game is played now.
    pub fn played(&self) -> io::Result<()> {
        let now = SystemTime::now().duration_since(UNIX_EPOCH);
        self.change_notes(|notes| {
            notes.last_played = Some(now.unwrap_or_default().as_secs());
        })
    }
}

fn file_in(folder: &Path, id: &str) -> Option<PathBuf> {
    let inside = Path::new(id);
    inside
        .components()
        .all(|part| matches!(part, Component::Normal(_)))
        .then(|| folder.join(inside))
}

/// The file's name without its codes in brackets:
/// `Pokemon - Ruby Version (U) (V1.1).gba` is `Pokemon - Ruby Version`.
fn title(file: &Path) -> String {
    let name = file.file_stem().unwrap_or_default().to_string_lossy();
    let mut title = String::new();
    let mut depth = 0;
    for c in name.chars() {
        match c {
            '(' | '[' => depth += 1,
            ')' | ']' if depth > 0 => depth -= 1,
            _ if depth == 0 => title.push(c),
            _ => {}
        }
    }
    let title = title.split_whitespace().collect::<Vec<_>>().join(" ");
    if title.is_empty() {
        name.into_owned()
    } else {
        title
    }
}

/// Makes Dpad's own folder in `folder`, and checks that it can be written to.
fn prepare(folder: &Path) -> Result<(), String> {
    if !folder.is_dir() {
        return Err("That isn't a folder. Choose the folder your games are in.".into());
    }
    let own = own_folder(folder);
    let make = || {
        for name in ["saves", "states", "covers"] {
            std::fs::create_dir_all(own.join(name))?;
        }
        let test = own.join("write-test.tmp");
        std::fs::write(&test, "")?;
        std::fs::remove_file(&test)
    };
    make().map_err(|e| {
        tracing::warn!("Can't write to {}: {e}", own.display());
        format!(
            "Dpad can't save anything in {}. Choose another folder.",
            folder.display()
        )
    })
}

/// Makes `folder` the games folder, and gives its games.
fn switch_to(folder: &Path, app: &AppHandle) -> Result<Vec<Game>, String> {
    prepare(folder)?;
    let games = games_in(folder)?;
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    Settings::change(&dir, |settings| {
        settings.games_folder = Some(folder.to_owned());
    })?;
    tracing::info!("Games folder chosen: {} games", games.len());
    Ok(games)
}

// Commands. `async` keeps them off the window's own thread.

/// The games; `None` if no folder is chosen yet.
#[tauri::command(async)]
pub fn library(app: AppHandle) -> Result<Option<Vec<Game>>, String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    let folder = Settings::load(&dir).games_folder;
    folder.map(|folder| games_in(&folder)).transpose()
}

/// A game's cover: the picture file as it is.
#[tauri::command(async)]
pub fn cover(id: &str, app: AppHandle) -> Result<Response, String> {
    let place = Place::of(id, &app)?;
    let file = cover_file(&place.folder, id, &place.notes());
    let picture = std::fs::read(file).map_err(|e| e.to_string())?;
    Ok(Response::new(picture))
}

/// Asks for a folder with Windows' own window; `None` if cancelled.
#[tauri::command(async)]
pub fn pick_folder(app: AppHandle, window: WebviewWindow) -> Result<Option<Vec<Game>>, String> {
    let picked = app
        .dialog()
        .file()
        .set_title("Choose games folder")
        .set_parent(&window)
        .blocking_pick_folder();
    let Some(picked) = picked else {
        return Ok(None);
    };
    let folder = picked.into_path().map_err(|e| e.to_string())?;
    switch_to(&folder, &app).map(Some)
}

/// Shows the games folder.
#[tauri::command(async)]
pub fn open_games_folder(app: AppHandle) -> Result<(), String> {
    let dir = app.path().app_config_dir().map_err(|e| e.to_string())?;
    match Settings::load(&dir).games_folder {
        Some(folder) => {
            files::open_folder(&folder).map_err(|e| failed("Dpad can't open the games folder.", e))
        }
        None => Err("Dpad can't find the games folder.".into()),
    }
}

/// Uses the folder dropped on the window.
#[tauri::command(async)]
pub fn use_folder(folder: PathBuf, app: AppHandle) -> Result<Vec<Game>, String> {
    switch_to(&folder, &app)
}

/// Logs `e` and gives the sentence to show.
fn failed(sentence: &str, e: impl std::fmt::Display) -> String {
    tracing::warn!("{sentence} {e}");
    sentence.into()
}

#[tauri::command(async)]
pub fn rename_game(id: &str, name: &str, app: AppHandle) -> Result<(), String> {
    let place = Place::of(id, &app)?;
    place
        .rename(name)
        .map_err(|e| failed("Dpad couldn't save the new name.", e))
}

/// Asks for a picture with Windows' own window and makes it the cover.
#[tauri::command(async)]
pub fn pick_cover(id: &str, app: AppHandle, window: WebviewWindow) -> Result<(), String> {
    let place = Place::of(id, &app)?;
    let picked = app
        .dialog()
        .file()
        .set_title(format!("A cover for {}", place.title()))
        .add_filter("Pictures", &["png", "jpg", "jpeg", "webp", "gif", "bmp"])
        .set_parent(&window)
        .blocking_pick_file();
    let Some(picked) = picked else {
        return Ok(());
    };
    let picture = picked.into_path().map_err(|e| e.to_string())?;
    place
        .set_cover(Some(&picture))
        .map_err(|e| failed("Dpad couldn't use that picture.", e))
}

/// Makes the game's own picture its cover again.
#[tauri::command(async)]
pub fn reset_cover(id: &str, app: AppHandle) -> Result<(), String> {
    let place = Place::of(id, &app)?;
    place
        .set_cover(None)
        .map_err(|e| failed("Dpad couldn't change the cover.", e))
}

/// When the game was last saved, in milliseconds since 1970; `None` if never.
#[tauri::command(async)]
pub fn saved(id: &str, app: AppHandle) -> Result<Option<u64>, String> {
    let save = Place::of(id, &app)?.find_save();
    Ok(save.and_then(|save| files::changed(&save)))
}

/// Shows the game's save in Explorer; without one, the folder it will be in.
#[tauri::command(async)]
pub fn open_save_folder(id: &str, app: AppHandle) -> Result<(), String> {
    let place = Place::of(id, &app)?;
    let shown = match place.find_save().filter(|save| save.exists()) {
        Some(save) => files::show(&save),
        None => files::open_folder(&own_folder(&place.folder).join("saves")),
    };
    shown.map_err(|e| failed("Dpad can't open the save folder.", e))
}

#[tauri::command(async)]
pub fn show_game_file(id: &str, app: AppHandle) -> Result<(), String> {
    let place = Place::of(id, &app)?;
    files::show(&place.file).map_err(|e| failed("Dpad can't show the game's file.", e))
}

/// Moves the game's own save to the Recycle Bin. Its save states stay.
#[tauri::command(async)]
pub fn delete_save(id: &str, app: AppHandle) -> Result<(), String> {
    let place = Place::of(id, &app)?;
    let Some(save) = place.find_save().filter(|save| save.exists()) else {
        return Ok(());
    };
    trash::delete(&save).map_err(|e| failed("Dpad couldn't delete the save.", e))?;
    tracing::info!("Save moved to the Recycle Bin");
    Ok(())
}

/// The game's earlier saves, newest first.
#[tauri::command(async)]
pub fn earlier_saves(id: &str, app: AppHandle) -> Result<Vec<backups::Earlier>, String> {
    let Some(save) = Place::of(id, &app)?.find_save() else {
        return Ok(Vec::new());
    };
    backups::list(&save).map_err(|e| failed("Dpad can't read the earlier saves.", e))
}

/// Puts the earlier save `name` back as the game's save.
#[tauri::command(async)]
pub fn restore_save(
    id: &str,
    name: &str,
    app: AppHandle,
    open: State<OpenGame>,
) -> Result<(), String> {
    if open.game().is_some() {
        return Err("Leave the game first.".into());
    }
    let place = Place::of(id, &app)?;
    let save = place
        .find_save()
        .ok_or("Dpad can't read this game's file.")?;
    backups::restore(&save, name).map_err(|e| failed("Dpad couldn't go back to that save.", e))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder with these empty files in it, removed again afterwards.
    struct Folder(PathBuf);

    impl Folder {
        fn with(name: &str, files: &[&str]) -> Self {
            let dir = std::env::temp_dir().join(format!("dpad-{name}-{}", std::process::id()));
            std::fs::create_dir_all(&dir).unwrap();
            for file in files {
                let path = dir.join(file);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                std::fs::write(path, "").unwrap();
            }
            Folder(dir)
        }

        fn titles(&self) -> Vec<String> {
            let games = games_in(&self.0).unwrap();
            games.into_iter().map(|g| g.title).collect()
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn finds_games_in_subfolders_but_not_in_dpads_own() {
        let folder = Folder::with(
            "find",
            &["b.GBA", "more/deep/A.gba", "a.sav", "Dpad/saves/no.gba"],
        );
        let games = games_in(&folder.0).unwrap();
        let ids: Vec<_> = games.iter().map(|g| g.id.as_str()).collect();
        assert_eq!(ids, ["more/deep/A.gba", "b.GBA"]);
    }

    #[test]
    fn games_moved_into_dpads_folder_keep_everything() {
        let folder = Folder::with("inside", &["a.gba"]);
        let frame = [vec![255], vec![0; SCREEN_WIDTH * SCREEN_HEIGHT * 4 - 1]].concat();
        prepare(&folder.0).unwrap();
        let place = Place::in_folder(folder.0.clone(), "a.gba").unwrap();
        place.rename("mine").unwrap();
        place.keep_cover(&frame).unwrap();
        let before = games_in(&folder.0).unwrap();
        let own = folder.0.join("Dpad");
        std::fs::rename(folder.0.join("a.gba"), own.join("a.gba")).unwrap();
        prepare(&own).unwrap();
        assert_eq!(games_in(&own).unwrap(), before);
        assert!(!own.join("Dpad").exists());
    }

    #[test]
    fn a_renamed_game_keeps_its_file_and_other_notes() {
        let folder = Folder::with("rename", &["a.gba", "b (U).gba"]);
        prepare(&folder.0).unwrap();
        // From before games could have a name.
        let notes = r#"{"games":{"b (U).gba":{"last_played":2}}}"#;
        std::fs::write(folder.0.join("Dpad/library.json"), notes).unwrap();
        let place = Place::in_folder(folder.0.clone(), "b (U).gba").unwrap();
        place.rename("  0 first ").unwrap();
        assert_eq!(place.title(), "0 first");
        let games = games_in(&folder.0).unwrap();
        assert_eq!(games[0].title, "0 first");
        assert_eq!(games[0].file_title, "b");
        assert_eq!(games[0].played, Some(2000));
        assert!(folder.0.join("b (U).gba").exists());
        place.rename(" ").unwrap();
        assert_eq!(folder.titles(), ["a", "b"]);
    }

    #[test]
    fn a_chosen_cover_stays_until_it_is_taken_back() {
        let folder = Folder::with("cover", &["a.gba"]);
        std::fs::write(folder.0.join("mine.JPG"), "a picture").unwrap();
        let place = Place::in_folder(folder.0.clone(), "a.gba").unwrap();
        let covers = folder.0.join("Dpad/covers");
        let game = || games_in(&folder.0).unwrap().remove(0);

        place.set_cover(Some(&folder.0.join("mine.JPG"))).unwrap();
        assert!(game().own_cover && game().cover.is_some());
        let copy = std::fs::read(covers.join("a.own.jpg")).unwrap();
        assert_eq!(copy, b"a picture");
        // Leaving the game keeps its own picture too, for later.
        let mut frame = vec![0; SCREEN_WIDTH * SCREEN_HEIGHT * 4];
        frame[0] = 255;
        place.keep_cover(&frame).unwrap();
        assert!(game().own_cover);

        place.set_cover(None).unwrap();
        assert!(!game().own_cover && game().cover.is_some());
        assert!(!covers.join("a.own.jpg").exists());
        assert!(folder.0.join("mine.JPG").exists());
    }

    #[test]
    fn a_save_is_found_without_opening_the_game() {
        let folder = Folder::with("find-save", &["empty.gba"]);
        let place = |id| Place::in_folder(folder.0.clone(), id).unwrap();
        assert_eq!(place("empty.gba").find_save(), None);
        std::fs::write(folder.0.join("a.gba"), crate::game::tests::saving_rom()).unwrap();
        let saves = folder.0.join("Dpad/saves");
        assert_eq!(place("a.gba").find_save(), Some(saves.join("a.sav")));
    }

    #[test]
    fn an_id_never_leads_out_of_the_games_folder() {
        let folder = Path::new("games");
        assert_eq!(file_in(folder, "a/b.gba"), Some(folder.join("a/b.gba")));
        assert_eq!(file_in(folder, "../b.gba"), None);
        assert_eq!(file_in(folder, "/b.gba"), None);
    }

    #[test]
    fn saves_are_named_after_the_games_built_in_name() {
        let place = Place::in_folder("games".into(), "sub/My game (U).gba").unwrap();
        let mut header = Header {
            title: "POKEMON: LEAF".into(),
            game_code: "BPGE".into(),
            maker_code: "01".into(),
            version: 0,
            checksum_ok: true,
        };
        let saves = Path::new("games/Dpad/saves");
        assert_eq!(
            place.save_file(&header),
            saves.join("POKEMON_ LEAF [BPGE].sav")
        );
        header.title.clear();
        assert_eq!(place.save_file(&header), saves.join("My game (U).sav"));
    }

    #[test]
    fn a_played_game_has_its_time_and_cover() {
        let folder = Folder::with("played", &["a.gba", "sub/b.gba"]);
        let place = Place::in_folder(folder.0.clone(), "sub/b.gba").unwrap();
        place.played().unwrap();
        let mut frame = vec![0; SCREEN_WIDTH * SCREEN_HEIGHT * 4];
        place.keep_cover(&frame).unwrap();
        assert_eq!(games_in(&folder.0).unwrap()[1].cover, None, "all black");
        frame[0] = 255;
        place.keep_cover(&frame).unwrap();
        let games = games_in(&folder.0).unwrap();
        assert_eq!(games[1].id, "sub/b.gba");
        assert!(games[1].cover.is_some());
        assert!(games[1].played.is_some());
        assert!(folder.0.join("Dpad/covers/sub/b.png").exists());
        assert_eq!(games[0].played, None);
        assert_eq!(games[0].cover, None);
    }

    #[test]
    fn titles_lose_their_codes() {
        let of = |name: &str| title(Path::new(name));
        assert_eq!(
            of("Pokemon - Leaf Green Version (U) (V1.1).gba"),
            "Pokemon - Leaf Green Version"
        );
        assert_eq!(of("Game [!] II.gba"), "Game II");
        assert_eq!(of("(U).gba"), "(U)");
    }

    #[test]
    fn preparing_makes_dpads_folder_and_leaves_the_rest() {
        let folder = Folder::with("prepare", &["a.gba"]);
        prepare(&folder.0).unwrap();
        prepare(&folder.0).unwrap();
        let mut own: Vec<_> = std::fs::read_dir(folder.0.join("Dpad"))
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        own.sort();
        assert_eq!(own, ["covers", "saves", "states"]);
        assert_eq!(folder.titles(), ["a"]);
    }

    #[test]
    fn a_missing_folder_is_an_error_and_is_not_made() {
        let gone = std::env::temp_dir().join("dpad-not-there");
        assert!(prepare(&gone).is_err());
        assert!(games_in(&gone).is_err());
        assert!(!gone.exists());
    }
}
