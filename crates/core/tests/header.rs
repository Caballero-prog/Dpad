//! Loads the real test ROMs (test-roms/jsmolka) through the public API.

use dpad_core::{Gba, LoadError};
use std::path::PathBuf;

fn test_rom(name: &str) -> Vec<u8> {
    let path: PathBuf = [
        env!("CARGO_MANIFEST_DIR"),
        "..",
        "..",
        "test-roms",
        "jsmolka",
        name,
    ]
    .iter()
    .collect();
    std::fs::read(&path).unwrap_or_else(|e| panic!("missing test ROM {}: {e}", path.display()))
}

#[test]
fn jsmolka_roms_load_with_a_valid_header() {
    for name in ["arm.gba", "thumb.gba", "memory.gba"] {
        let gba = Gba::new(test_rom(name)).unwrap_or_else(|e| panic!("{name}: {e}"));
        let h = gba.header();
        assert_eq!(h.title, "GBA Tests", "{name}");
        assert_eq!(h.game_code, "1337", "{name}");
        assert_eq!(h.maker_code, "JS", "{name}");
        assert!(h.checksum_ok, "{name}");
    }
}

#[test]
fn a_text_file_is_not_a_gba_game() {
    let not_a_rom = b"Hello, this is not a ROM. ".repeat(20);
    assert!(matches!(Gba::new(not_a_rom), Err(LoadError::NotGba)));
}
