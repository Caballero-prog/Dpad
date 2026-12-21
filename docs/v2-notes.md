# What v2 taught us

v2 (Svelte 5 + Tauri 2 + a new Rust core, December 2026) is the second learning
build. v3 (Dpad) starts from this page. These are lessons, not plans: where this
page and [plan.md](plan.md) differ, the plan is right. v1-notes.md, in FerroBoy's docs, is the same for v1.

## What v2 reached

- A new Rust core: scheduler, ARM + Thumb CPU, graphics, sound, DMA, timers.
  jsmolka's test ROMs pass; a determinism test keeps two runs identical.
- Saves: SRAM, Flash and EEPROM; the cartridge clock (RTC) set from the PC's time.
- Pokémon LeafGreen plays, saves and keeps its in-game clock.
- The app: a Library with covers, sort, search and a card menu; Settings (sound,
  speed, keys, pad, accent); a Player whose window is the device; gamepads
  (read in Rust), logs and crash reports; an NSIS installer of about 3 MB.

## What fit (keep)

- **The Rust core**, with sound driving the timing (cpal) and pads read natively (gilrs).
  These are v1's lessons applied, and they never gave trouble.
- **Tauri + Svelte + CSS for the UI.** CSS was never the problem: every look we
  wanted (shadows, gradients, outlines) was one line. The trouble came from what
  sat around it (below). Native UI (Slint, egui, WinUI) would cost more than it saves.
- **Bits UI** for menus, dialogs and sliders: they worked first time.
- **The Player window fits the device** (decided late in v2): no empty space, the
  bar is the title bar, whole-number size steps keep pixels sharp.

## Where we bent things

| What we did | What we should have done |
|---|---|
| Built the data path `%APPDATA%\Ferroboy` by hand | Tauri's `app_data_dir`. The installer's "Delete app data" would have worked as shipped, with no NSIS hook. |
| A frameless window in the Library: our own title bar, drag areas, window buttons | The normal Windows frame (or Tauri's overlay style) wherever we don't need a custom one. The Player is the one place a custom bar earns its keep. |
| The pad in the Library pretends to be a keyboard (fake key presses, plus a click fallback) | A small focus model of its own (stops, move, activate) that keys and pad both drive. |
| Icons and installer pictures made by screenshotting HTML in headless Edge, a hand-written `.ico` writer, BMPs through PowerShell | Draw the icon once as SVG and install one small image tool. The "no extra installs" rule cost more than the install. |
| Mockups as separate HTML, rebuilt by hand in Svelte | Build mockups as the real components, so there is one copy of each screen. |
| Pad layout defaults written in both Rust and TypeScript | One source in Rust; the page asks for it. |
| White start-up flash and no security policy, both fixed at the very end | A day-one checklist: window hidden until drawn, strict CSP, Tauri's data folders. |
| Animating the window's size was considered | Windows can only jump a window's size. Hide the jump (a 100 ms fade) instead of animating it. |

**The pattern:** most of the bending came from taking the harder custom route to
get a look or avoid an install. **Rule for v3: use the framework's default way
first; go custom only for what makes Ferroboy Ferroboy** (the handheld, the core).

## No one-off exceptions

Several of the last fixes were the same mistake: a rule that applied in only one
place, so the result looked wrong and nobody knew why.

- Backspace was the only key cap with an icon (⌫).
- Below 56 px the logo's 26 shrank into a blue dot, which looked like a status light.
- The compact Player bar showed a save dot the full-size bar didn't.
- One card's save line wrapping made that card taller than its neighbours.

**Rule for v3:** a component behaves the same everywhere. If something must
differ at a size or in a state, it is designed and shown in the mockups, not
added in code. If a special case seems needed, ask first.

## Look and layout

- v2's light neumorphism doesn't work well on a desktop: soft shadows give weak
  edges. Dpad is flat and light instead (plan.md, "Look").
- **Layout first, then the look.** Each screen is designed at its narrowest,
  usual and widest window size before it's built. The Library hero stacking with
  an empty half, and the whole page (title bar too) scrolling, were found only by using it.
- **Concentric corners:** outer radius = inner radius + the gap between them
  (bezel 24 = screen 4 + 20).
- **Motion:** short fades and growth inside the window are cheap and smooth;
  `prefers-reduced-motion` turns them off.
- **The logo:** v2 ends with the "Fe" cell outlined, the 26 readable, "Fe" the
  same size as "rroboy". Dpad has its own logo (plan.md, "Logo").

## Process

1. **Claude couldn't see the app** for most of v2, so every visual question went
   through the user. Late in v2 it got screenshots of Ferroboy's own window
   (`PrintWindow`, never the whole screen, no synthetic input). This should be there from day one.
2. **No git, again.** v1 listed it as a mistake and v2 repeated it: no diffs, no
   undo, hand-made backups. v3 starts with git.
3. **The look was checked at the end.** P3–P7 were built and the look fixed in
   one pass at the end, so the gap from the mockups showed up late. Check each screen as it's built.
4. **PLAN.md became a build log** (440 lines, re-read constantly). Decisions go
   in the plan; per-milestone notes go next to the code or in a notes file.
5. **Check "done when" against the test game.** Milestone 6 needed LeafGreen on
   screen, but LeafGreen needs its save chip (milestone 7).

## For v3, in short

**Decided 2026-12-12: v3 keeps Tauri + CSS.** Slint, our own drawing and
Microsoft's toolkits were considered to save memory, but measured properly v2
uses about 97 MB in the Library and 125 MB in a game, in the normal range for
an emulator (see [emulator-study.md](emulator-study.md)).

1. git, the screenshot script and the day-one checklist before any screen.
2. Framework defaults first; custom only for the handheld and the core.
3. Layout at three window sizes, then the look, then the code, as real components.
4. No one-off exceptions.
5. Keep the v2 core and its tests; rebuild only the app around it (decided 2026-12-18).
