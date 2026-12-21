import { svelte } from '@sveltejs/vite-plugin-svelte'
import { defineConfig } from 'vite'

// Tauri's dev window loads the page from this fixed address (tauri.conf.json → devUrl).
export default defineConfig({
  plugins: [svelte()],
  // Keep Rust compiler errors visible in the terminal.
  clearScreen: false,
  server: {
    port: 1430,
    strictPort: true,
    watch: {
      // Rust changes are rebuilt by Tauri, not Vite. `target` (the Rust
      // build, tens of thousands of files) must stay out: crawling it at
      // start-up holds the first page load for seconds.
      ignored: ['**/src-tauri/**', '**/crates/**', '**/target/**', '**/test-roms/**', '**/dist/**', '**/docs/**'],
    },
  },
  // No PostCSS here (plain CSS with tokens). Saying so stops Vite searching
  // for a PostCSS config on the first CSS file, which cost about 5 s.
  css: { postcss: {} },
})
