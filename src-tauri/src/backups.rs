//! Earlier saves (docs/plan.md, "Saves"). The first time a play writes over a
//! game's save, the save that was there is kept in `saves\backups`, named
//! after when it was written: one a play, the last 10 of each game.

use crate::files;
use serde::Serialize;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};
use time::macros::format_description;
use time::{OffsetDateTime, UtcOffset};

/// How many are kept of each game.
pub const KEPT: usize = 10;

/// One earlier save.
#[derive(Serialize, Debug, PartialEq)]
pub struct Earlier {
    /// Its file's name in the backups folder.
    pub name: String,
    /// When the game wrote it, in milliseconds since 1970.
    pub time: u64,
}

fn folder(save: &Path) -> PathBuf {
    save.parent().unwrap_or(Path::new("")).join("backups")
}

/// The start of the names of `save`'s backups: "TITLE [CODE] ".
fn prefix(save: &Path) -> String {
    let stem = save.file_stem().unwrap_or_default().to_string_lossy();
    format!("{stem} ")
}

/// When, as it is in a name: "2026-12-21 18-30-05", in the PC's time.
fn stamp(time: SystemTime) -> String {
    let utc = OffsetDateTime::from(time);
    let offset = UtcOffset::local_offset_at(utc).unwrap_or(UtcOffset::UTC);
    utc.to_offset(offset)
        .format(format_description!(
            "[year]-[month]-[day] [hour]-[minute]-[second]"
        ))
        .unwrap_or_default()
}

/// Is `rest` a stamp, as `stamp` makes them?
fn is_stamp(rest: &str) -> bool {
    rest.len() == 19
        && rest.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 | 13 | 16 => b == b'-',
            10 => b == b' ',
            _ => b.is_ascii_digit(),
        })
}

/// Keeps a copy of `save` as it is on disk now, if there is one, and lets the
/// oldest copies go.
pub fn keep(save: &Path) -> io::Result<()> {
    let Some(contents) = files::read(save)? else {
        return Ok(());
    };
    let written = fs::metadata(save)?.modified()?;
    let copy = folder(save).join(format!("{}{}.sav", prefix(save), stamp(written)));
    // Already kept: the same save, written at the same second.
    if !copy.exists() {
        files::write(&copy, &contents)?;
        fs::File::options()
            .write(true)
            .open(&copy)?
            .set_modified(written)?;
        tracing::info!("Kept the save as it was");
    }
    for old in list(save)?.into_iter().skip(KEPT) {
        fs::remove_file(folder(save).join(old.name))?;
    }
    Ok(())
}

/// The earlier saves of `save`, newest first.
pub fn list(save: &Path) -> io::Result<Vec<Earlier>> {
    let entries = match fs::read_dir(folder(save)) {
        Ok(entries) => entries,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let prefix = prefix(save);
    let mut all = Vec::new();
    for entry in entries {
        let entry = entry?;
        let name = entry.file_name().to_string_lossy().into_owned();
        let ours = name
            .strip_prefix(&prefix)
            .and_then(|rest| rest.strip_suffix(".sav"))
            .is_some_and(is_stamp);
        if !ours {
            continue;
        }
        let written = entry.metadata()?.modified()?;
        let time = written.duration_since(UNIX_EPOCH).unwrap_or_default();
        all.push(Earlier {
            name,
            time: time.as_millis() as u64,
        });
    }
    // The stamp sorts by time.
    all.sort_by(|a, b| b.name.cmp(&a.name));
    Ok(all)
}

/// Puts the earlier save `name` back in `save`'s place. The save it replaces
/// is kept first, so this too can be undone.
pub fn restore(save: &Path, name: &str) -> io::Result<()> {
    if !list(save)?.iter().any(|earlier| earlier.name == name) {
        return Err(io::Error::new(io::ErrorKind::NotFound, "no such save"));
    }
    let contents = fs::read(folder(save).join(name))?;
    keep(save)?;
    files::write(save, &contents)?;
    tracing::info!("Went back to an earlier save");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn temp(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("dpad-backups-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        path
    }

    /// Writes `save` as if the game wrote it `seconds` after a fixed time.
    fn write_at(save: &Path, contents: &[u8], seconds: u64) {
        files::write(save, contents).unwrap();
        let time = UNIX_EPOCH + Duration::from_secs(1_800_000_000 + seconds * 100);
        fs::File::options()
            .write(true)
            .open(save)
            .unwrap()
            .set_modified(time)
            .unwrap();
    }

    #[test]
    fn the_last_ten_are_kept_newest_first() {
        let folder = temp("ten");
        let save = folder.join("saves").join("GAME [ABCD].sav");
        keep(&save).unwrap();
        assert!(list(&save).unwrap().is_empty(), "no save, no copy");

        for n in 0..12u8 {
            write_at(&save, &[n], n.into());
            keep(&save).unwrap();
            keep(&save).unwrap(); // the same one again: no second copy
        }
        // Another game's, and other files, are left alone.
        let other = folder.join("saves").join("GAME [ABCD] before loading.sav");
        write_at(&other, &[99], 0);
        keep(&other).unwrap();

        let kept = list(&save).unwrap();
        assert_eq!(kept.len(), KEPT);
        let first =
            |earlier: &Earlier| fs::read(super::folder(&save).join(&earlier.name)).unwrap()[0];
        assert_eq!(first(&kept[0]), 11);
        assert_eq!(first(&kept[9]), 2);
        assert!(kept[0].time > kept[1].time);
        assert_eq!(list(&other).unwrap().len(), 1);
        fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn going_back_keeps_the_save_it_replaces() {
        let folder = temp("back");
        let save = folder.join("saves").join("GAME [ABCD].sav");
        write_at(&save, b"old", 1);
        keep(&save).unwrap();
        write_at(&save, b"new", 2);
        let old = list(&save).unwrap().remove(0).name;

        restore(&save, &old).unwrap();
        assert_eq!(fs::read(&save).unwrap(), b"old");
        let kept = list(&save).unwrap();
        assert_eq!(kept.len(), 2);
        assert_eq!(
            fs::read(super::folder(&save).join(&kept[0].name)).unwrap(),
            b"new"
        );

        assert!(restore(&save, "..\\GAME [ABCD].sav").is_err());
        fs::remove_dir_all(&folder).unwrap();
    }
}
