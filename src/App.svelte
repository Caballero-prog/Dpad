<script lang="ts">
  import { Channel } from '@tauri-apps/api/core'
  import { getCurrentWindow } from '@tauri-apps/api/window'
  import Game from './game/Game.svelte'
  import { openGame, type Output } from './game/game'
  import Library from './library/Library.svelte'
  import type { Game as Entry } from './library/library'
  import Settings from './settings/Settings.svelte'
  import Tip from './Tip.svelte'
  import { loadSettings, settings } from './settings/kept.svelte'
  import { toggleFullScreen } from './window.svelte'

  const loaded = loadSettings()

  $effect(() => {
    document.documentElement.classList.toggle('dark', settings.dark)
  })

  /** The open game, with what it sends; null while in the Library. */
  let game = $state.raw<{ title: string; savedBefore: number | null; screen: Channel<Output> } | null>(null)
  let opening = false
  /** Settings is open, from the Library; a game opens its own. */
  let inSettings = $state(false)

  let shown = false

  // The window starts hidden (tauri.conf.json). It is shown once the Library is
  // drawn with its covers, in the right colours, so it never flashes blank or
  // half drawn.
  async function show() {
    if (shown) return
    shown = true
    await loaded.catch(() => {})
    requestAnimationFrame(() => requestAnimationFrame(() => getCurrentWindow().show()))
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.key !== 'F11') return
    e.preventDefault()
    if (!e.repeat) toggleFullScreen()
  }

  async function play({ id, title }: Entry) {
    if (opening) return
    opening = true
    try {
      const screen = new Channel<Output>()
      game = { title, savedBefore: await openGame(id, screen), screen }
    } finally {
      opening = false
    }
  }
</script>

<svelte:window {onkeydown} />

{#if game}
  <Game {...game} onleave={() => (game = null)} />
{:else if inSettings}
  <Settings onback={() => (inSettings = false)} />
{:else}
  <Library onsettings={() => (inSettings = true)} onplay={play} onready={show} />
{/if}
<Tip />
