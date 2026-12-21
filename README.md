# Dpad

A Game Boy Advance emulator for Windows, built with Rust, Tauri and Svelte.

Dpad comes without games: you bring your own. It needs no BIOS file.

To run it from source you need Rust, Node.js and Tauri's
[Windows requirements](https://tauri.app/start/prerequisites/):

```
npm install
npm run tauri dev
```

The plan and the reasons behind it are in [docs/plan.md](docs/plan.md).

Dpad is not connected to Nintendo. Game Boy Advance is a trademark of Nintendo.
The test ROMs in `test-roms/jsmolka` are by jsmolka (MIT licence).

Dpad itself is under the MIT licence: see [LICENSE](LICENSE).
