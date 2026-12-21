# Dpad: plan

Started 2026-12-18. What goes in is in [emulator-study.md](emulator-study.md)
("What v3 takes"); what to do differently is in [v2-notes.md](v2-notes.md).
Dpad is the third version of this emulator (v1 and v2 were learning builds), and the only copy of
this plan is here. It keeps Tauri + CSS and is Windows only. **Rule: keep it simple.**

**The design** (the user, 2026-12-19) is three pages of the
design canvas (private to the user): "Dpad: game
screen", "Dpad: Library" and "Dpad: Settings". They decide shapes, sizes, layout,
icons and colours. Its older "v3 ..." pages no longer count. Pictures:
[game](sketches/game.png), [its menu](sketches/game-menu.png),
[its icons](sketches/game-icons.png), [library](sketches/library.png),
[More on a game](sketches/library-more.png), [first start](sketches/first-start.png),
[settings](sketches/settings.png), [with a gamepad](sketches/settings-gamepad.png),
[during a game](sketches/settings-in-game.png).

## Name: Dpad (final, 2026-12-18)

- Always written **Dpad**: not "D-Pad", "DPad" or "Dpad Studio". D-Pad Studio is
  a real game company (Owlboy), so keep clear of its spelling.
- Checked: web, App Store, Steam, GitHub and winget; no emulator or launcher
  with this name turned up. The trademark registers were not checked: do that
  before selling it or releasing it widely.
- "D-pad" is an everyday gaming word, so the app is hard to find by name alone:
  call it "Dpad, a GBA emulator" where people will look for it.
- The name goes on the app ID, settings folder, installer and updates. They must
  differ from v2's, so both can be installed side by side.

## Layout

**v2's arrangement and icons, flat** (agreed 2026-12-19). The first version, built
from rough sketches with words for icons, felt like a step back from v2. So:
before leaving out anything v2 had, ask.

- **The bar:** every screen has Dpad's own bar at the top instead of the Windows
  title bar, with minimise, maximise (not in the game window) and close at its
  end. Its empty part drags the window; a double-click there maximises.
- **Library:** the last game large at the top ("Continue playing", with Play and
  Open save folder), then all games with Search and the sort button (Last played
  or A–Z). Bar: the logo, Full screen, Settings.
  - The large picture has no dark frame, unlike in the drawing (the user,
    2026-12-20): that frame is only for the handheld.
  - Each game: its picture, full name, when it was played, More and Play. One
    click on the picture starts it too. The arrow keys move the choice (a coral
    outline) and Enter starts it. Button hints at the bottom only while a pad is
    in use.
  - **More** (also with the right mouse button): Play (Enter), Rename (F2; only
    the name shown, never the file), Change cover, Open save folder, Show game
    file, Earlier saves… (added 2026-12-21, see "Saves" below), Delete save (asks first; it
    goes to the Recycle Bin; save states stay). v2's "Back up save" is left out. A game with a cover of your own also has "Use picture from
    game", as in v2.
  - First start: a folder icon and one button, Choose games folder.
- **Game: the handheld**, with the window fitting the device, as in v2: power
  light, the screen in a dark frame, logo and name, the cross with arrows, B and
  A, Select and Start low in the middle as on a Game Boy (straight, not tilted),
  and the speaker at the bottom right. A, B and the arrows are Tabler icons
  (`letter-a`, `letter-b`, `caret-*-filled`).
  - Bar: back to the Library, the game's name, Menu (the pause icon), Settings.
    Only when it matters: when the game last saved, the fast-forward speed, Muted.
  - The drawing is at 2 CSS pixels for each GBA pixel. In a narrow window the bar
    gets smaller buttons and leaves out the save time, so the name has room.
  - The window opens at the largest whole size (2×, 3×, 4×) that fits the
    screen; after dragging an edge it goes to the nearest one.
  - L and R are not drawn; they work from the keyboard and the pad.
  - Away from Dpad, the game pauses and its picture dims.
- **Pause menu:** Escape or the Menu icon. Each row has an icon: Continue (already
  chosen, filled with coral), Save states, Screen look, Full screen (F11),
  Settings, Back to Library.
- **Save states** (agreed 2026-12-18): four slots with a picture and the time;
  choose a slot, then Load or Save here; saving over a used slot asks first.
  Loading brings back the game's own save of that moment too: a mix of old and
  new could lose Pokemon's next save. The one it replaces is kept beside it, as
  `... before loading.sav`, only the latest. No quick keys, no deleting, no
  automatic state when leaving.
- **Full screen** (agreed 2026-12-18): only the game on black, as big as it fits
  with sharp pixels; the handheld is back when you leave it. F11 anywhere, the
  Library's button or the pause menu. Leaving a game keeps full screen on. The
  mouse pointer hides after 2 seconds without moving. A small extra: v3 is made
  for a PC, not for a TV.
- **Settings** (agreed 2026-12-18): one scrolling page
  of cards, each with its icon: Games folder (Open, Change); Screen look; Sound
  and speed (volume in percent, mute, fast-forward speed); Controls (keyboard,
  gamepad, reset); About (version, logs; "Look for updates" when step 9 is back).
  Icon buttons at the top jump to each card. The gamepad's name and "Connected"
  show when there is one. Changes work at once. A key another button has swaps
  with it; Escape cancels; the fast-forward key can be changed too. Moving the volume plays a
  short tone, as no game plays then. From a game it opens in the handheld's
  window, in one column and without Games folder. Dropped from v2: save
  location, accent colour, smooth pixels (replaced by Screen look), Show FPS,
  the switch for fast-forward sound (it is always on) and Copy debug info.
- **Screen look** (7b): Sharp; GBA screen (paler colours, a fine dark grid
  between the pixels); Smooth motion (each picture blended with the one before).
  Chosen by a little scene drawn in each look. From the pause menu it is a low
  panel that leaves the game's picture clear, to see the change; the game stays
  paused, so Smooth motion shows only once it goes on.
- **Mute** (2026-12-19, as in v2): M in a game (can be changed), and a switch in
  Settings. It is kept; the volume stays as it was.
- **Fast-forward** (7b): hold Tab (can be changed); 2×, 3× or 4×. The sound plays faster and
  higher, as in v2 (the user, 2026-12-19; first built silent).
- **Gamepad** (agreed 2026-12-19): works at once when plugged in. Cross or left
  stick, A and B as printed on the pad, shoulders L and R, right trigger
  fast-forward, top button pause menu; can be changed in Settings. Buttons go by
  the names of the pad's maker (Xbox, PlayStation, Nintendo; others as Xbox).
  - Hints (8b): a line at the bottom, only while a pad is in use; in a game only
    while a menu is open. In the Library the left button (X on Xbox) opens More.
  - In menus A chooses and B goes back, whatever is chosen for games; a direction
    held down repeats; Menu opens Settings in the Library. Up from the first row
    of games goes to the buttons above, row by row (with the arrow keys too).
  - Searching, typing a name and choosing a file or folder still need a mouse or
    keyboard.
- **Icons:** Tabler everywhere, as in the design. A button with only an icon shows
  its name, and its key if it has one, when the mouse is over it. One icon, one
  meaning. Import each icon by itself (`@tabler/icons-svelte-runes/icons/...`),
  never the whole pack. The
  hints are Dpad's own (`Tip.svelte`): small, dark Slate, never Windows' boxes
  (`title`). On the key buttons, the arrows too are icons, drawn a bit
  bolder (stroke 2.5) beside bold text. Never arrow characters from a font: v2's
  key caps use those, and they look thin.

## Look (chosen 2026-12-18)

- **Flat, no shadows and no gradients** (the user, 2026-12-19), with v2's
  arrangement. This replaces "Plain" and the outlined buttons that came after it.
- **Colours: Slate** (Tailwind's), **light** is the main look:
  - 50 `#f8fafc`: the window, bar and menus. 200 `#e2e8f0`: the handheld,
    buttons, the "Continue playing" panel. 300 `#cbd5e1`: lines, a button under
    the mouse.
  - 500 `#64748b`: Select and Start, outline of the search box, the empty part of
    the slider. 600 `#475569`: the cross and B, small text. 700 `#334155`: icons
    on buttons. 800 `#1e293b`: the frame around the screen. 900 `#0f172a`: text.
  - 400 `#94a3b8`: only the speaker, which is decoration, and the scrollbar.
- **One accent colour: coral** `#f43f5e`, with dark text on it. Only for the
  chosen item, the main button, A and the power light.
- **Dark Slate** `#334155` with white marks a setting that is on (2x, Keyboard,
  the switch, the volume), so coral stays rare.
- **Shapes:** buttons are filled and round-ended; key buttons have 10 px corners;
  cards have a thin 300 outline. What is chosen has a 3 px coral outline.
- **Corners** (the user, 2026-12-20): outer radius = inner radius + the space
  between, worked out in the CSS so they stay matched. Where the space is wide
  (24 px and up: the cards in Settings, messages) the outer one is 24 px. The
  window's own corners are Windows'.
- **Contrast, measured 2026-12-19** (text needs 4.5, shapes 3): all text passes,
  lowest 4.86 (dark on coral). Coral on the handheld (2.98) and Slate 200 buttons on
  the window (1.18) are below 3, so their letter or icon must always be there. White
  on coral is only 3.7: never use it.
- **Dark look** (built 2026-12-20): a switch, "Dark look", in the Screen look card;
  off at first, and kept. Background 900 `#0f172a`, handheld, menus 800 `#1e293b`,
  its buttons 500, icons 400 `#94a3b8`, text 100 `#f1f5f9`, coral `#fb7185`. What is
  on turns light (300 with dark marks). Only a second set in `colours.css`. Measured:
  text is at least 4.76, the handheld's buttons 3.07.
- Tried and turned down: amber, red, lime and green schemes ("cheap or dated");
  a detailed handheld with one big cover ("too much"); the bare first version
  ("we had better ui ux").

## Logo: "One arm" (chosen 2026-12-18)

- A dark Slate plus with its right arm in coral, on a light tile with rounded
  corners: [icon](logo/dpad-icon.svg), [without the tile](logo/dpad-mark.svg).
- The installer and the uninstaller (chosen 2026-12-21): the plus with a small
  Slate badge in its empty corner, an arrow down to install and a minus to
  uninstall: [setup](logo/dpad-setup.svg), [uninstall](logo/dpad-uninstall.svg).
  Made into `src-tauri/icons/setup.ico` and `uninstall.ico` with `tauri icon`.
- Never a plus that is all red or coral: that looks like the Red Cross sign,
  which is protected by law.
- Checked: no company or emulator with this logo turned up, and D-Pad Studio's
  is yellow lettering. Icon sets have a similar black "D-pad right" icon, so the
  idea is common. Trademark registers were not searched by picture.

## Core

Keep v2's core and its tests, rebuild only the app (2026-12-18).

- **Smoother sound:** done in v2's core 2026-12-18, checked by the user. See
  v2's own plan, after the core milestones.
- **The faint hum is the game's own** (2026-12-18): the user hears the same in
  mGBA. Nothing to fix; no filter added.
- **Save states:** built 2026-12-19 (`crates/core/src/state.rs`). After loading,
  every picture and sound is the same as without it: checked with LeafGreen, Ruby
  and the six homebrew games below. A state only works in a Dpad with the same
  state version, so a change to what the core keeps may end old ones; a test
  says when.
- **Cartridge read-ahead** ("prefetch", `WAITCNT` bit 14): built 2026-12-18. 38
  small programs from mGBA's test suite take exactly as long as on a real GBA
  (`crates/core/tests/timing.rs`). LeafGreen gets about 19% more done per frame.
- **More games tried** (2026-12-18), played without a window with made-up button
  presses: LeafGreen and Ruby (30 minutes of game time each, part of it from a
  save) and six free homebrew games (10 minutes each): Celeste Classic, Blind
  Jump, Skyland, Feline, GBA Microjam '23, sym_merged. No crash, no wrong
  picture seen, nothing to fix. This doesn't hear whether the sound is right,
  and the two Pokemon games hardly left their first house.
- **Link cable:** being built, see "Link" below.
- Left out: video capture, a real BIOS file.

## Library folder (agreed 2026-12-18)

Choosing a games folder makes one folder inside it, `Dpad\`, with
everything about the games:

```
D:\Games\GBA\
├── LeafGreen.gba
├── Pokemon\Ruby.gba      (games in subfolders are found)
└── Dpad\
    ├── saves\            the games' own saves
    │   └── backups\      earlier saves, the last 10 of each game
    ├── states\           save states, with their pictures inside
    ├── covers\           pictures for the Library
    └── library.json      names, last played, which covers are your own
```

- Or all in one (the user's own, 2026-12-20): choose a folder that is itself
  called `Dpad`, with the games in it. Then `saves\`, `covers\` and the rest are
  right beside the games, with no second `Dpad\` inside.
- AppData holds only settings and logs. Uninstalling never touches the library
  folder, so copying the games folder takes everything along.
- Game files are never changed, moved or renamed. Looking for games skips the
  library folder.
- A folder the app can't write to: say so, and ask for another.
- **Covers** are a picture of the game, taken when you leave it; until then a
  Slate tile with a picture icon. One you choose yourself is copied to `covers\`
  as `... .own.jpg` and stays until you take it back. A screen of one colour (a fade) is not kept.
  Nothing is downloaded.
- **Names** are the file's name without the codes in brackets.
- The folder is read again whenever you come back to Dpad's window, so new
  games show up; nothing watches it in between.
- Saves follow the game's built-in name, as in v2, so a moved or renamed game
  keeps its save; two copies of one game share it.
- A save is written a second after the game last changed it, and when you leave
  the game or close Dpad. If that fails, the game pauses and says so, and Dpad
  keeps trying. A save that can't be used (wrong size, unreadable) stops the game
  from opening, so it is never written over.
- **Earlier saves** (agreed and built 2026-12-21): the first time a play writes
  over the save, the one that was there is copied to `saves\backups\`, named
  after when it was written ("LEAF [BPGE] 2026-12-21 18-30-05.sav"). One a
  play, so a play with no saving adds none; the last 10 of each game are kept.
  The game's More menu has Earlier saves…, a list by date; choosing one asks
  first, and the save it replaces is kept too, so going back can be undone.
  Not while a game is open.
- **v2's saves are not brought over:** they were only tests, so v3 starts fresh.
  v2's own `saves\` folder is left alone.

## Link (agreed 2026-12-20)

Trading as with a real link cable, for the user and a second player: each with their
own PC, Dpad and game, on the same home network. Wi-Fi, the router, or one network
cable from PC to PC. Not over the internet.

- **How:** both GBAs run in one program, with the cable between them inside it
  (`crates/core/src/link.rs`). For two PCs, each runs both games and only the
  buttons travel, so slow Wi-Fi hurts least; then both PCs need both game files.
  The other way, sending the cable's messages, needs only each one's own game but
  waits for the network each time: a trade sends about 20 a frame, too many for
  Wi-Fi. **Decided (the user, 2026-12-21): only the buttons travel.**
- The user has one PC. Two Dpads on it talk through the network as two PCs
  would, and a test switch makes it slow and lossy like bad Wi-Fi. Only the last
  check needs a second PC.
- Built on the branch `link`, so the working Dpad stays as it is. Tests with real
  games use copies of the saves, never the saves themselves.
- FireRed and LeafGreen (both 1.1) first: one generation and nearly one program.
  They trade with Ruby, Sapphire and Emerald only after a long quest. Emerald,
  FireRed and LeafGreen also know a wireless adapter: there must seem to be none.
- Step 2 is checked with `dpad-link` (`crates/cli/src/bin/dpad-link.rs`): two
  games run headless from one script of buttons, with pictures of both screens.
  Two FireReds found each other at the Cable Club ("2P LINK"), linked and walked
  into the Trade Center together. The core needed no change for it. Note: on
  "Start link with 2 players" the leader's game wants A still held as the box
  closes; a quick tap goes back a screen.
- Step 3, FireRed with FireRed, done 2026-12-21: Milotic for Charizard in the
  Trade Center, both games saved, and after a restart from the saves they wrote
  each had the other's Pokemon. FireRed with LeafGreen the same day, with a
  downloaded finished LeafGreen save: Milotic for Raichu, still there after a
  restart. The core needed no change for any of it.
- Step 4 in three parts (2026-12-21):
  - **4a** two Dpads talk and stay in step, headless (`crates/net`): at the start
    they swap their game as a save state and check that each has the other's
    game file; then each frame only the buttons travel, counting 4 frames
    (67 ms) after they were pressed; every 2 seconds both compare a fingerprint
    of the pair. Tested with `dpad-link --host/--join` and `dpad-relay`
    (pretend Wi-Fi: each message held back a random time, a 300 ms hiccup now
    and then).
  - **4b** in Dpad: Host and Join in the pause menu, the other's game running
    unseen, only this one's sound and save.
  - **4c** the user tries two Dpad windows side by side.
- Two linked games need twice the work: 74 frames a second on the user's PC,
  60 needed. The one behind runs ahead up to 1024 cycles at a time (one
  instruction at a time managed only 64). Two Dpads on one PC can end up on
  one core and slow each other down; two PCs don't have that.
- 4a done 2026-12-21: FireRed (host) and LeafGreen (joined) as two programs,
  each pressing only its own buttons, linked at the Cable Club and traded
  Milotic for Raichu; both ended with the same fingerprints and the same saves,
  also through pretend home and bad Wi-Fi. At real speed, a hiccup is a pause
  of up to half a second, then it goes on.
- 4b built 2026-12-21: "Link cable" in the pause menu, with Host and Join. The
  host's Dpad answers on the home network with "Player 1" (never the PC's name) and its game
  ("Player 1 – Pokemon FireRed"; the one who joins is Player 2); Join lists those it finds, nothing to type.
  Windows asks once on each PC about the network: allow it. While linked: a
  plug in the bar, the game goes on behind other windows, a pause on one PC
  stops both ("The other player has paused."), no fast-forward, no loading of
  save states, no clock. If the link ends, both are told why and play on
  alone. Only this PC's game is shown and heard, only its save written.
  Every GBA of a link makes sound at 48,000 a second on both PCs, heard or
  not, because the sound's alarms are part of the game's state; the trade
  came out byte for byte the same as without sound. That costs a little: 66
  frames a second for the pair, 60 needed.
- 4c with the user, 2026-12-21: FireRed and LeafGreen traded between two Dpad
  windows on one PC. Two faults found and fixed on the way. (1) Dpad cleared
  "the save changed" only on its own copy, so the first check failed. (2) Now
  and then "Communication error" in the Trade Center (always with LeafGreen
  hosting in the user's tries; with either one in tests): Dpad's own BIOS
  functions ran in one go, so a game's serial interrupt waited through a big
  decompression and a message was lost (the games' checksums differed). Now
  a long BIOS function does its work, then its time passes like a halt that
  an interrupt ends, as on a real GBA. Found with `dpad-link --skew` (the two
  GBAs out of step by some cycles when the cable goes in): before, 7 of 20
  skews failed; after, none. The user then traded with LeafGreen hosting too.
- Step 5 begun 2026-12-21: Emerald (hosting) traded with FireRed and with
  LeafGreen, in two Dpad windows. While linked the cartridge clock stands
  still and catches up after unplugging (the user agreed: nothing to build).
  Still to try: Ruby or Sapphire; then the real test on two PCs with a
  second player.
- Merged into main 2026-12-21 as version 1.1.0: both PCs must run the same
  version to link.

| # | Step | Done when |
|---|---|---|
| 1 (built 2026-12-20) | **One number** through the cable, with a tiny test program | Each gets exactly what the other sent; a game played alone runs as before |
| 2 (built 2026-12-20) | FireRed and FireRed notice each other | Both say they are connected |
| 3 (built 2026-12-21) | A trade inside one PC: FireRed and FireRed, then FireRed and LeafGreen | The traded Pokemon is still there after a restart |
| 4 (built 2026-12-21) | Two Dpads over the network (a cable and Wi-Fi are the same to Dpad), tested on one PC with pretend Wi-Fi. Before it: the installer | A trade works between two Dpads on one PC, also with pretend bad Wi-Fi; then the user trades with a second player |
| 5 | The other pairs; Host and Join in the pause menu | Both can do it without help |

## Build steps (agreed 2026-12-18)

Each step ends with a commit, a screenshot check against the design, the user
trying it, and a pause.

| # | Step | Done when |
|---|---|---|
| 1 (built 2026-12-18) | **Start:** a new `Dpad` folder with git; v2's core and tests copied in; an empty window with Dpad's name and icon; every colour in one file; the day-one list (window hidden until drawn, strict CSP, Tauri's own data folders, logs, the screenshot script) | The window opens without a white flash; the core's tests pass |
| 2 (built 2026-12-18) | **Library:** choose or drag in a folder, games in subfolders, the `Dpad\` folder, covers, search; moving with the arrow keys (the pad uses the same moves later) | The user's games show up |
| 3 (built 2026-12-18) | **Game:** the handheld, picture, sound, keys, the game's own saves; the window fits the device | LeafGreen plays, saves and loads |
| 4 (built 2026-12-19) | **Core:** cartridge read-ahead; try more of the user's games | Every game tried runs right, or its fault is written down |
| 5 (built 2026-12-19) | **Pause menu and full screen** | Escape opens it; Continue, Back to Library and full screen work |
| 6 (built 2026-12-19) | **Save states:** in the core, then the four slots | Saving and loading in the middle of a game gives exactly the same game |
| 7 (built 2026-12-19) | **Settings and Screen look** | Every setting works at once and is kept |
| 8 (built 2026-12-19) | **Gamepad** on every screen, with button hints | The whole app works with only a pad |
| 9a (built 2026-12-21) | **Installer:** for the Windows user only, no admin; version 1.0.0 | Dpad installs, starts from the Start menu, and uninstalls without touching the games or saves |
| 9b (built 2026-12-21) | **Updates:** the signing key, the Update button and the "Look for updates" switch; version 1.3.0 | A signed installer and its signature are built |
| 9c (done 2026-12-21) | **The first release** on GitHub, then a test update (1.3.1) | An installed 1.3.0 shows "Update to 1.3.1" and updates itself (the user confirmed) |

**The new design** (agreed 2026-12-19), one screen at a time. After each, the user
compares it with its drawing before the next one starts.

| # | Step | Done when |
|---|---|---|
| A (built 2026-12-19) | **Game screen:** the bar, the handheld, the pause menu with icons and Full screen; the save states and Screen look panels in the same style | It looks like the drawing at every window size; nobody has to guess where the menu is |
| B (built 2026-12-20) | **Library:** Continue playing, sort, More with everything in it, first start | Every button and icon in the drawing works |
| C (built 2026-12-20) | **Settings:** the cards, the icon buttons at the top, the gamepad's name, Open for the games folder | It looks like the drawing, also during a game |

- Changed since the drawings (the user, 2026-12-20): the speaker is 5 by 5 dots,
  equal both ways; scrollbars are slim and without arrows, everywhere.
- The bar replaces Windows' own, so check: dragging, resizing from every edge,
  maximising, and Windows' snapping.
- The gamepad must still reach everything, the new buttons too.
- A also gave the Library and Settings the new bar, because it replaces the title
  bar on every screen, and the filled, round buttons. 

Notes on steps 1 to 9:

- Step 3 is in two parts: **3a** plays (picture, sound, keys, the window);
  **3b** remembers (the game's saves, its clock, covers, last played) and says
  what is wrong if a game can't save or crashes.
- Step 7 is in two parts: **7a** (built 2026-12-19) the Settings page: games
  folder, volume, keys, version, logs; **7b** (built 2026-12-19) Screen look and
  fast-forward. The
  Gamepad button on the page comes with step 8, "Look for updates" with 9.
- Step 8 is in two parts: **8a** (built 2026-12-19) playing with a pad, the
  Gamepad buttons in Settings, and the screen kept on while a game runs (Windows
  doesn't count a pad as use); **8b** (built 2026-12-19) moving around every
  screen, with hints.
- The buttons at the top of the Library come with the step that makes them work:
  Search 2, Full screen 5, Settings 7.
- The pause menu shows only what works, like the Library's buttons: Continue and
  Back to Library in step 5, Save states in 6, Settings in 7a, Screen look in 7b.
- Read-ahead comes before save states because it adds to what a state must hold.
- **Step 9 was postponed** (the user, 2026-12-19); 9a, the installer, started
  2026-12-21 because the link cable needs it (a second PC). The rest stays
  postponed. Proposed for when it comes back, not agreed yet: **9a** an installer
  for the Windows user only, version 1.0.0; **9b** an Update button at the top of
  the Library and the "Look for updates" switch; **9c** the first release.
  Published 2026-12-21 on GitHub (public, MIT) with a fresh history: the old one
  had the user's email address; commits now use GitHub's private address. Keep the signing key outside the project, with a backup.
- v2's app code is for looking things up, not for copying whole screens.
- **Updates** (built 2026-12-21): when Dpad starts, if "Look for updates" (in
  About; on at first) is on, it asks GitHub for `latest.json` of the newest
  release. A newer version shows "Update to 1.3.1" at the top of the Library;
  nothing happens without that click. Dpad installs only an update signed with
  its own key. The key is `C:\Users\<user>\.tauri\dpad.key`, outside the
  project, with no password; keep a backup (a USB stick). Losing it means no
  more updates; it must never be committed.

## Releasing

1. Raise the version in `package.json`, `package-lock.json` (twice) and
   `Cargo.toml`; commit and push.
2. Build signed: `TAURI_SIGNING_PRIVATE_KEY=<path to dpad.key>`,
   `TAURI_SIGNING_PRIVATE_KEY_PASSWORD=` (empty), then `npx tauri build`.
3. `node scripts/latest-json.mjs "What changed."` writes `latest.json` beside
   the installer in `target\release\bundle\nsis`.
4. On GitHub: Releases, Draft a new release, tag `v<version>`, upload
   `Dpad_<version>_x64-setup.exe` and `latest.json`, Publish.

## Good to know

- Run: `npm run tauri dev`. Build: `npx tauri build`. Checks: `npm run check`,
  `cargo test --workspace`, `cargo clippy --workspace --all-targets`.
- `scripts/shot.ps1 <out.png>` takes a picture of Dpad's own window.
- Closing Dpad from a script: close the window titled "Dpad" (or the game's name). Tauri also has an
  invisible helper window ("Tao Thread Event Target"), which exists first and
  which Windows calls the main window for a moment. Closing that one leaves the
  app running without a window. A person can't do this.
- The determinism tests can also run a real game: set `DPAD_TEST_ROM` to its
  path. LeafGreen and Ruby pass all five.
