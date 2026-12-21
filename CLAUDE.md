# Dpad

A GBA emulator for Windows: Svelte 5 + Tauri 2, with its own Rust core.

**Read [docs/plan.md](docs/plan.md) first.** It holds every decision (layout,
look, library folder) and the build steps, with the finished ones marked.
What to do differently from v2 is in `docs/v2-notes.md`; where the two differ,
the plan is right.

**Before planning or building a screen, look at its design** on the design
canvas, pages "Dpad: game screen", "Dpad: Library" and "Dpad: Settings"
(pictures in `docs/sketches`). Build what is drawn: every icon, size and colour.
The older "v3 ..." pages no longer count. (The canvas is private; its link
is in Claude's own notes, not here.)

## Rules

- **Keep it simple.** The smallest version that does the job; no extras. But
  simple never means leaving out what is in the design, or what v2 had, without
  asking.
- **One build step at a time.** Agree on it, build it, check it, commit, update
  the plan, then stop so the user can try it.
- **Never put games, BIOS files or saves in this project**, only the open-source
  test ROMs. Never change the user's game files.
- **Colours only in `src/styles/colours.css`**, named by their job.
- The name is always written "Dpad".
- Windows-only calls go behind `cfg(windows)`.

## Where things are

- `crates/core`: the emulator, without any UI. `crates/cli`: runs it without a window.
- `src-tauri`: the app's Rust side. `src`: the screens.

## Before each commit

```
npm run check
cargo fmt --all --check
cargo test --workspace
cargo clippy --workspace --all-targets
```

For a change on screen, also run the app (`npm run tauri dev`), take a picture
with `scripts/shot.ps1 <out.png>` and compare it with its drawing. It pictures
only Dpad's window: never capture the whole screen or send clicks or keys.
