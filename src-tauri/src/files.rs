//! Writing files safely, and showing them in Explorer.

use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::time::UNIX_EPOCH;

/// Writes `path`, making its folder if needed. The new contents go to a file
/// beside it first and then take its place, so a crash or a full disk never
/// leaves half a file, and the old one stays until the new one is whole.
pub fn write(path: &Path, contents: &[u8]) -> io::Result<()> {
    if let Some(folder) = path.parent() {
        fs::create_dir_all(folder)?;
    }
    let mut temp = path.as_os_str().to_owned();
    temp.push(".tmp");
    let mut file = fs::File::create(&temp)?;
    file.write_all(contents)?;
    file.sync_all()?;
    drop(file);
    fs::rename(&temp, path)
}

/// The file's contents; `None` if there is no such file.
pub fn read(path: &Path) -> io::Result<Option<Vec<u8>>> {
    match fs::read(path) {
        Ok(contents) => Ok(Some(contents)),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

/// When the file was last written, in milliseconds since 1970; `None` if
/// there is no such file.
pub fn changed(path: &Path) -> Option<u64> {
    let time = fs::metadata(path).ok()?.modified().ok()?;
    Some(time.duration_since(UNIX_EPOCH).ok()?.as_millis() as u64)
}

// These ask the Explorer that is already running, which takes a third of the
// time of starting explorer.exe.

/// Opens a folder in Explorer.
pub fn open_folder(folder: &Path) -> io::Result<()> {
    tauri_plugin_opener::open_path(folder, None::<&str>).map_err(io::Error::other)
}

/// Shows a file in its folder, chosen.
pub fn show(file: &Path) -> io::Result<()> {
    tauri_plugin_opener::reveal_item_in_dir(file).map_err(io::Error::other)
}
