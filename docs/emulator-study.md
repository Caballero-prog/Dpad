# Emulator study (for v3)

How five emulators are built and laid out, and what Ferroboy v3 takes from them.
Sources and apps were kept in a folder outside the project. Finished 2026-12-18; the result is
"What v3 takes" at the end.

## How they're built (from the code)

| | mGBA | RustBoyAdvance-ng | DuckStation | RetroArch | SkyEmu |
|---|---|---|---|---|---|
| **Systems** | GBA, GB | GBA | PlayStation | Anything (cores) | GB, GBA, DS |
| **Core / app split** | C core library; front ends: Qt, SDL, libretro, consoles | Rust `core` crate; front ends: SDL2, libretro, WebAssembly, Android | C++ `core`; one Qt app | The app has no emulator: each core is a DLL behind the libretro API (`retro_run` per frame; video, audio, input through callbacks) | One C file (9,000 lines) plus a header-only core per system |
| **UI toolkit** | Qt widgets | none (bare SDL window) | Qt widgets, plus an ImGui full-screen UI ("Big Picture") | Its own GPU-drawn menus (XMB, Ozone, RGUI, MaterialUI), plus an optional Qt "desktop menu" | Dear ImGui on sokol |
| **Timing** | Optional waits on audio and on video; a core thread | A frame limiter (`spin_sleep`), audio through a ring buffer | A timer throttle (sleep until the next frame), audio stretching, optional sync to the monitor | Vsync plus dynamic rate control: audio resampled ±0.5% to keep its buffer half full | sokol audio |
| **Library** | Optional, off by default: list or tree, SQLite | none | A game list (table or cover grid) plus Big Picture | Playlists, scanned per system, with thumbnails from an online database | A recent-games list with sort |
| **Settings stored** | `AppData\Roaming\mGBA` (`config.ini`), or next to the exe with `portable.ini` | command line | `Documents\DuckStation` or `AppData\Local\DuckStation`, or next to the exe with `portable.txt` | `retroarch.cfg` next to the exe | `AppData\Roaming\Sky\SkyEmu` |

Ferroboy v2, for comparison: a Rust core crate; a Tauri + Svelte app; sound
drives the timing (the sound card asks for samples and the core runs to fill
them); a Library of covers; `AppData\Roaming\Ferroboy`.

## Size and memory (measured 2026-12-12)

Memory is the private working set, as Task Manager shows it, summed over all of
an app's processes, 10 s after opening, with no game running. (Don't sum the
plain working set: it counts memory the processes share once per process.)

| | Ferroboy v2 | mGBA | SkyEmu | DuckStation | RetroArch |
|---|---|---|---|---|---|
| **Memory** | 97 MB | 72 MB | 197 MB | 40 MB | 88 MB |
| **Processes** | 7 (6 are WebView2) | 1 | 1 | 1 | 1 |
| **On disk** | 11 MB | 50 MB | 32 MB | 179 MB | 554 MB |

With LeafGreen running, Ferroboy (the 8 December build) used 125 MB: 23 MB its
own process, about 100 MB WebView2.

## mGBA (seen in use)

- **Window:** the normal Windows title bar with a menu bar (File, Emulation,
  Audio/Video, Tools); the library and the game screen swap in the same window,
  as in Ferroboy.
- **Size:** Audio/Video → Frame size 1×–6× sets whole-step sizes from a menu.
  Dragging an edge is free; "Lock aspect ratio" and "Force integer scaling" are
  options, and odd sizes get bars around the picture instead of snapping.
- **Menus:** everything is a menu item, for power users and developers
  (debugger, scripting, e-Reader, Dolphin link). Worth noting for Ferroboy:
  **save states** (Shift+F10 / F10, quick slots), **rewind** (~), Recent games,
  **Make portable**, View logs.
- **Settings:** a separate dialog with a list of 15 sections on the left;
  changes apply on OK/Apply (Cancel undoes them). It exposes technical choices
  (audio driver, buffer, sample rate, display driver, frameskip) that Ferroboy
  decides for you. Worth noting: **Fast forward volume** (its own volume while
  fast-forwarding) and **Interframe blending** (mixes each frame with the last,
  like the GBA's slow screen; some games flicker sprites to fake transparency).
- **Settings → Interface:** the library as a list or tree, shown only "when no
  game open". Pause and/or mute separately **when inactive** and **when
  minimised** (Ferroboy always pauses when it loses focus). **Suspend
  screensaver** while playing: with a pad, Windows sees no input and can blank
  the screen or sleep; Ferroboy v2 now does it too (added during this study). **Allow opposing
  directions** (Left + Right together; off by default, as some games break).
  FPS in the title bar; **on-screen messages** ("State saved" and the like).

## DuckStation (seen in use)

- **First start:** a setup wizard with all nine steps listed on the left
  (Language, BIOS Image, Game Directories, Controller Setup, Graphics Setup,
  RetroAchievements, Interface Selection, View Selection, Complete), the current
  one in bold, and Back / Next / Cancel. The first page picks the language and
  theme, and says plainly that it contacts GitHub for updates and how to turn
  that off. Dark grey and flat; the orange logo is the only strong colour.
- **Wizard, BIOS page:** a status row (red ✕, "No BIOS images found. Please
  install one to continue.") with the button that fixes it in the same row, and
  rarely needed options folded under "Advanced Settings".
- **Wizard, Game Directories page:** any number of folders, each with its own
  "Scan Recursively" (look in subfolders) choice; Add… and Remove above the
  list. The empty list says what to do: "Add a folder, or drag one here, to
  choose where your games are stored."
- **Wizard, Controller Setup page:** the keyboard works by default, but a pad
  must be mapped first ("Automatic Mapping", one button per port); Ferroboy's
  pads work when plugged in. A **pause menu** opens in the game with one key
  (Escape, changeable): save/load state, settings and more without a mouse.
- **Wizard, Graphics Setup page:** eight drop-downs and two checkboxes
  (internal resolution, texture filtering, dithering, crop, PGXP…), by technical
  name and with no picture of what they change. Almost all are for PlayStation
  3D and don't apply to the GBA's fixed 240×160 picture.
- **Wizard, Interface Selection page:** Desktop Mode (mouse and keyboard) or
  Big Picture Mode (a pad, on a TV): two separate interfaces for one app. The
  choice itself is two large cards, each with an icon and a name, the chosen one
  filled: a good pattern for Screen look.
- **Wizard, View Selection page:** List View (details in columns; the default)
  or Grid View (covers), with the same two large cards; can be switched later
  from the toolbar.
- **Automatic updater:** a dialog over the main window right after the first
  start, with current and new version, download size, the list of changes, a
  progress bar and Cancel. The changes are raw developer notes ("Qt: Fix
  post-processing config pane…"), which say little to a player.
- **Main window, no games:** in the middle, an icon, "No games in supported
  formats were found.", what to do, and the two buttons that do it (Add Game
  Directory…, Scan For New Games). The toolbar (list/grid, cover size slider,
  type and region filters, search) stays visible but greyed out. The seven file
  formats take more room than the buttons.
- **Not seen in use:** Big Picture, and the game list with games in it (it only
  plays PlayStation games). Its cover-size slider was hard to find greyed out:
  a control needs to be easy to spot and have a name.

## SkyEmu (seen in use)

- **Start:** no setup at all. One screen: load a game from a file (or drag one
  in; .zip works too), and below it the recently played games with search and
  sort. No library folder to choose, no covers.
- **Top bar:** always there, in and out of a game: menu on the left; rewind,
  slow motion (hourglass), play/pause and fast forward in the middle; volume on
  the right. Icons only, with no names.
- **Saves:** `<game>.sav` beside the ROM, as mGBA does; Ferroboy's are apart, in
  `saves\`, so the emulators don't touch each other's.
- **Menu in a game:** a panel on the left, with the game still in view beside
  it, so a display setting shows on the game at once. But it is one very long
  scroll of everything: save states, Google Drive, cheats, RetroAchievements,
  files, GUI, display, touch, every key, controllers, paths, advanced.
- **Save states:** four slots at the top of the menu, each with Capture,
  Restore and a picture of the moment saved; keys 1-4 and F1-F4.
- **Screen:** "LCD & Subpixels" (pixel grid), colour correction and "Screen
  Ghosting" are on by default: the "GBA screen" and "Smooth motion" looks agreed
  for v3. The picture also has a bezel with the app's logo under it.
- **Missing BIOS:** works without one, with a red warning in the menu.

## RetroArch (a quick look in use)

- **First screen:** a pad-friendly menu: sections on the left, the chosen one
  with a thin coloured outline and coloured text, entries with a line of
  explanation on the right. A bar at the bottom always shows what each pad
  button does (OK, Back, Search, Help).
- **But it starts with the app's own ideas** (cores, content, playlists), not
  with your games: you need Load Core, then Load Content, before playing.
- **Quick Menu (F1 in a game):** a short list over the dimmed, paused game:
  Resume first, then Restart, Close Content, Save States, Core Options,
  Controls, Take Screenshot; button hints at the bottom. The game behind is so
  dim that its text only gets in the way of the menu's.

## Decisions for v3, as they were made

- A **library folder created where the ROMs are stored** (2026-12-18; details to
  settle in the v3 plan). In v2 only `saves\` is next to the games; covers and
  `library.json` are in AppData.
- **Agreed (2026-12-18):** drag a folder into the window to choose it, and find
  games in subfolders too (always on, no setting). From DuckStation.
- **Agreed (2026-12-18):** a **pause menu** over the game, opened with Escape
  (in v2 Escape goes straight to the Library) and worked by keyboard, mouse or
  pad. First sketch: Continue, Save state / Load state (if v3 gets save states),
  speed and volume, Settings, Back to Library. To settle in the v3 plan: the pad
  shortcut (perhaps holding Select + Start, v2's "back to Library") and which
  buttons leave the Player's bar. From DuckStation.
- **Agreed as a must (2026-12-18):** one **Screen look** setting, chosen by
  clicking small pictures of a game, not technical names: **Sharp** (default, as
  in v2), **GBA screen** (fine pixel grid, paler colours), **Smooth motion**
  (blends each frame with the last, so flicker used for see-through effects
  looks steady). In Settings and in the pause menu, changing the running game at
  once. From DuckStation's Graphics page (what to avoid) and mGBA's interframe
  blending.
- **Agreed (2026-12-18):** **one interface** for mouse, keyboard and pad, every
  screen fully usable with a pad, plus a **full-screen button** for playing on a
  TV. No separate Big Picture mode (DuckStation has two interfaces; Ferroboy has
  few enough screens for one).
- **Agreed (2026-12-18):** the Library stays **a grid of covers only**, no list
  view; search and sorting find a game. A list can come later if a collection
  ever gets too large for the grid.
- **Agreed as a must (2026-12-18):** v3 can **update itself** and shows what
  changed. Proposal: Tauri's updater plugin with signed updates, hosted on
  GitHub Releases; a quiet "Update available" note in the Library, never a dialog
  on start or during a game; changes written for players; a switch in Settings.
  To settle in the v3 plan: where updates are hosted (needs git + GitHub), where
  the signing key is kept, and the About text "Nothing is ever sent anywhere",
  which must change, as checking for updates contacts a server.
- **Name and look (2026-12-18):** v3 gets a **new name, colours, design and
  logo, all simpler**; chosen later. The name should be settled before the first
  v3 build: it also names the app ID, the data folder, the installer and the
  update address, which are hard to change once people have the app.
- **Left out (2026-12-18):** opening games inside .zip files (SkyEmu does), and
  a cover-size slider (DuckStation; proposed leaving out, the user didn't object).
- **Agreed (2026-12-18):** **save states**, a few slots (about four), each with a
  picture of the moment saved, in the pause menu. The game's own saves work as
  before. From SkyEmu and mGBA.
- **Left out (2026-12-18):** rewind.
- **Rule from the user (2026-12-18): keep v3 simple, no over-engineering.** A
  feature goes in only if it is clearly worth it; when in doubt, leave it out.
- **Agreed (2026-12-18):** **button hints** along the bottom (A = OK, B = Back…),
  shown only while a pad is in use. From RetroArch.

## What v3 takes

1. Drag a folder into the window to choose it.
2. Find games in subfolders (always on).
3. A pause menu over the game.
4. Save states: about four slots, each with a picture; instant.
5. Screen look: Sharp, GBA screen, Smooth motion.
6. One interface for mouse, keyboard and pad; a full-screen button.
7. Button hints, only while a pad is in use.
8. The Library: a grid of covers, and the first thing you see (since 2026-12-19
   with v2's Continue, sort and More: plan.md).
9. Updates from inside the app.
10. A library folder next to the games (details to settle).
11. A new, simpler name, look and logo. The name is **Dpad**; all
    three were chosen 2026-12-18 (plan.md).

**Left out:** rewind, .zip files, a list view, a cover-size slider, a setup
wizard, several games folders, a separate Big Picture mode.

**Rule:** keep it simple; when in doubt, leave it out.
