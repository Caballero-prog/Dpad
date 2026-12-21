<!--
  Settings (docs/plan.md, "Layout"): one scrolling page of cards, over the
  Library or over a paused game. Every change works at once.
-->
<script lang="ts">
  import IconArrowDown from '@tabler/icons-svelte-runes/icons/arrow-down'
  import IconArrowLeft from '@tabler/icons-svelte-runes/icons/arrow-left'
  import IconArrowRight from '@tabler/icons-svelte-runes/icons/arrow-right'
  import IconArrowUp from '@tabler/icons-svelte-runes/icons/arrow-up'
  import IconChange from '@tabler/icons-svelte-runes/icons/switch-horizontal'
  import IconCheck from '@tabler/icons-svelte-runes/icons/check'
  import IconFast from '@tabler/icons-svelte-runes/icons/player-track-next-filled'
  import IconFolder from '@tabler/icons-svelte-runes/icons/folder'
  import IconGamepad from '@tabler/icons-svelte-runes/icons/device-gamepad'
  import IconInfo from '@tabler/icons-svelte-runes/icons/info-circle'
  import IconKeyboard from '@tabler/icons-svelte-runes/icons/keyboard'
  import IconLogs from '@tabler/icons-svelte-runes/icons/file-text'
  import IconLook from '@tabler/icons-svelte-runes/icons/palette'
  import IconMoon from '@tabler/icons-svelte-runes/icons/moon'
  import IconMute from '@tabler/icons-svelte-runes/icons/volume-off'
  import IconReset from '@tabler/icons-svelte-runes/icons/arrow-back-up'
  import IconVolume from '@tabler/icons-svelte-runes/icons/volume'
  import { getVersion } from '@tauri-apps/api/app'
  import { onMount } from 'svelte'
  import type { Attachment } from 'svelte/attachments'
  import { loadGames, openGamesFolder, pickFolder } from '../library/library'
  import Bar from '../Bar.svelte'
  import Hints from '../Hints.svelte'
  import IconButton from '../IconButton.svelte'
  import { onNav, pad, padName, type Nav } from '../pad.svelte'
  import Looks from './Looks.svelte'
  import { blip } from './blip'
  import {
    loadSettings,
    openLogs,
    padButtons,
    resetKeys,
    resetPad,
    setDark,
    setUpdates,
    setFastForward,
    setKey,
    setLook,
    setMuted,
    setPadButton,
    settings,
    setVolume,
    type KeyAction,
    type PadAction,
  } from './kept.svelte'
  import { moveFocus } from './move'

  interface Props {
    /** Over a game: its folder can't be changed now. */
    inGame?: boolean
    onback: () => void
  }

  let { inGame = false, onback }: Props = $props()

  let problem = $state('')
  let version = $state('')
  /** Nothing can be changed before that, or the answer would undo it. */
  let loaded = $state(false)
  /** Controls shows the gamepad's buttons, not the keyboard's keys. */
  let onGamepad = $state(false)
  /** The button whose new key is being waited for. */
  let waiting = $state<KeyAction | PadAction | null>(null)
  /** What the keys say on this keyboard, e.g. Semicolon is Ö on a Finnish one. */
  let letters = $state.raw<Map<string, string>>()

  /** Shows the sentence `action` fails with. */
  async function run(action: Promise<unknown>) {
    problem = ''
    try {
      await action
    } catch (e) {
      problem = String(e)
    }
  }

  /** Under the games folder: how many games it has, or why it can't be read. */
  let found = $state('')

  function count(games: unknown[] | null) {
    if (games) found = games.length === 1 ? '1 game' : `${games.length} games`
  }

  async function changeFolder() {
    const games = await pickFolder()
    if (!games) return
    count(games)
    await loadSettings()
  }

  function changeVolume(volume: number) {
    run(setVolume(volume))
    if (!settings.muted) blip(volume)
  }

  const names = ['Up', 'Down', 'Left', 'Right', 'A', 'B', 'L', 'R', 'Start', 'Select', 'Fast-forward'] as const
  const keyNames: KeyAction[] = [...names, 'Mute']
  const padNames: PadAction[] = [...names, 'Pause menu']
  const arrows: Record<string, typeof IconArrowUp> = {
    ArrowUp: IconArrowUp,
    ArrowDown: IconArrowDown,
    ArrowLeft: IconArrowLeft,
    ArrowRight: IconArrowRight,
    DPadUp: IconArrowUp,
    DPadDown: IconArrowDown,
    DPadLeft: IconArrowLeft,
    DPadRight: IconArrowRight,
  }

  function keyName(key: string) {
    const letter = letters?.get(key)?.trim()
    if (letter) return letter.toUpperCase()
    return key.replace(/^(Key|Digit)/, '').replace(/([a-z])([A-Z0-9])/g, '$1 $2')
  }

  /** Keys that Windows or Dpad itself needs. */
  const taken = /^(F11|Control.*|Alt.*|Meta.*|)$/

  function onkeydown(e: KeyboardEvent) {
    if (waiting) {
      e.preventDefault()
      if (e.repeat) return
      if (e.code === 'Escape') waiting = null
      else if (!onGamepad && !taken.test(e.code)) {
        run(setKey(waiting as KeyAction, e.code))
        waiting = null
      }
    } else if (e.code === 'Escape' && !e.repeat) {
      e.preventDefault()
      onback()
    }
  }

  const cards = [
    { id: 'folder', name: 'Games folder', icon: IconFolder },
    { id: 'look', name: 'Screen look', icon: IconLook },
    { id: 'sound', name: 'Sound', icon: IconVolume },
    { id: 'controls', name: 'Controls', icon: IconKeyboard },
    { id: 'about', name: 'About', icon: IconInfo },
  ]

  /** The first thing to change in `area`, or what is chosen there. */
  const first = (area: Element) =>
    area.querySelector<HTMLElement>('[aria-pressed=true], [aria-checked=true]') ??
    area.querySelector<HTMLElement>('button, input')

  function goTo(id: string) {
    const card = document.getElementById(id)!
    card.scrollIntoView({ behavior: 'smooth' })
    // So keys and the gamepad go on from there.
    ;(id === 'sound' ? slider : first(card))?.focus({ preventScroll: true })
  }

  let backButton: HTMLElement
  let scroll: HTMLElement
  let looks = $state<Looks>()
  let slider = $state<HTMLElement>()

  function padPressed(nav: Nav | undefined, button: string) {
    const at = document.activeElement
    if (waiting && onGamepad) {
      if (button.startsWith('Stick')) return
      run(setPadButton(waiting as PadAction, button))
      waiting = null
    } else if (nav === 'back') {
      if (waiting) waiting = null
      else onback()
    } else if (nav === 'ok') {
      if (at instanceof HTMLButtonElement) at.click()
      else if (at === document.body) backButton.focus()
    } else if (nav === 'left' || nav === 'right') {
      const by = nav === 'left' ? -1 : 1
      if (at === slider) changeVolume(Math.min(Math.max(settings.volume + 5 * by, 0), 100))
      else if (at?.getAttribute('role') === 'radio') looks?.step(by)
      else if (scroll.contains(at)) moveFocus(scroll, nav)
    } else if (nav === 'down' || nav === 'up') {
      // From Back, always to the top of the page.
      if (!scroll.contains(at)) {
        if (nav === 'down') scroll.querySelector<HTMLElement>('button')?.focus()
      } else if (!moveFocus(scroll, nav) && nav === 'up') backButton.focus()
      // In a row with a choice, to what is chosen; never straight to Reset.
      const row = document.activeElement?.closest('.row, [role=radiogroup]')
      row?.querySelector<HTMLElement>('[aria-pressed=true], [aria-checked=true]')?.focus()
    }
  }

  const isBack: Attachment<HTMLElement> = (element) => {
    backButton = element
    element.focus()
  }

  onMount(() => {
    run(loadSettings()).then(() => (loaded = true))
    if (!inGame) loadGames().then(count, (e) => (found = String(e)))
    getVersion().then((v) => (version = v))
    // Not in TypeScript's list yet.
    const keyboard = (navigator as { keyboard?: { getLayoutMap(): Promise<Map<string, string>> } }).keyboard
    keyboard?.getLayoutMap().then(
      (map) => (letters = map),
      () => {},
    )
    return onNav(padPressed)
  })
</script>

<svelte:window {onkeydown} />

{#snippet title(Icon: typeof IconFolder, name: string)}
  <h2><Icon size={24} />{name}</h2>
{/snippet}

<main>
  <Bar {inGame}>
    <IconButton icon={IconArrowLeft} name="Back" key="Esc" onclick={onback} attach={isBack} />
    <h1>Settings</h1>
  </Bar>
  <div class="scroll" bind:this={scroll}>
    <div class="page">
      {#if problem}<p role="alert">{problem}</p>{/if}
      {#if loaded}
        <nav aria-label="Go to">
          {#each inGame ? cards.slice(1) : cards as { id, name, icon: Icon } (id)}
            <button onclick={() => goTo(id)}><Icon size={24} />{name}</button>
          {/each}
        </nav>
        {#if !inGame}
          <section id="folder">
            {@render title(IconFolder, 'Games folder')}
            <div class="row">
              <span class="words">
                {settings.games_folder ?? 'Not chosen yet'}
                {#if settings.games_folder}<small>{found}</small>{/if}
              </span>
              {#if settings.games_folder}
                <button class="button" onclick={() => run(openGamesFolder())}><IconFolder size={20} />Open</button>
              {/if}
              <button class="button" onclick={() => run(changeFolder())}><IconChange size={20} />Change</button>
            </div>
          </section>
        {/if}
        <section id="look">
          {@render title(IconLook, 'Screen look')}
          <Looks bind:this={looks} onchoose={(look) => run(setLook(look))} />
          <div class="row">
            <IconMoon size={20} />
            <span class="words" id="dark">Dark look</span>
            <button
              class="switch"
              role="switch"
              aria-checked={settings.dark}
              aria-labelledby="dark"
              onclick={() => run(setDark(!settings.dark))}
            ></button>
          </div>
        </section>
        <section id="sound">
          {@render title(IconVolume, 'Sound and speed')}
          <div class="rows">
            <div class="row">
              <IconVolume size={20} />
              <label class="words" for="volume">Volume</label>
              <input
                id="volume"
                bind:this={slider}
                type="range"
                max="100"
                value={settings.volume}
                style:--at={settings.volume / 100}
                oninput={(e) => (settings.volume = e.currentTarget.valueAsNumber)}
                onchange={(e) => changeVolume(e.currentTarget.valueAsNumber)}
              />
              <output for="volume">{settings.volume}%</output>
            </div>
            <div class="row">
              <IconMute size={20} />
              <span class="words" id="mute">Mute <small>({keyName(settings.keys.Mute)})</small></span>
              <button
                class="switch"
                role="switch"
                aria-checked={settings.muted}
                aria-labelledby="mute"
                onclick={() => run(setMuted(!settings.muted))}
              ></button>
            </div>
            <div class="row">
              <IconFast size={20} />
              <span class="words">
                Fast-forward
                <small>
                  (hold {keyName(settings.keys['Fast-forward'])}{pad.connected
                    ? ` or ${padName(padButtons()['Fast-forward'])}`
                    : ''})
                </small>
              </span>
              <div class="speeds" role="group" aria-label="Fast-forward speed">
                {#each [2, 3, 4] as speed (speed)}
                  <button
                    class="button"
                    aria-pressed={settings.fast_forward === speed}
                    onclick={() => run(setFastForward(speed))}>{speed}×</button
                  >
                {/each}
              </div>
            </div>
          </div>
        </section>
        <section id="controls">
          <div class="head">
            {@render title(IconKeyboard, 'Controls')}
            <div class="row" role="group" aria-label="Controls for">
              <button class="button" aria-pressed={!onGamepad} onclick={() => (onGamepad = false)}>
                <IconKeyboard size={20} />Keyboard
              </button>
              <button class="button" aria-pressed={onGamepad} onclick={() => (onGamepad = true)}>
                <IconGamepad size={20} />Gamepad
              </button>
              <button class="button reset" onclick={() => run(onGamepad ? resetPad() : resetKeys())}>
                <IconReset size={20} />Reset
              </button>
            </div>
          </div>
          {#if onGamepad}
            <div class="pad-name">
              <IconGamepad size={28} />
              {#if pad.connected}
                <div>
                  <b>{pad.name}</b>
                  <small><IconCheck size={16} stroke={2.5} />Connected</small>
                </div>
              {:else}
                No gamepad found. Plug one in or turn it on.
              {/if}
            </div>
          {/if}
          <div class="keys">
            {#each onGamepad ? padNames : keyNames as name (name)}
              {@const key = onGamepad ? padButtons()[name as PadAction] : settings.keys[name as KeyAction]}
              {@const label = onGamepad ? padName(key) : keyName(key)}
              {@const Arrow = arrows[key]}
              {@const shown = name === 'Pause menu' ? 'Menu' : name}
              <div class="row">
                <span class="words">{shown}</span>
                <button
                  class="key"
                  class:waiting={waiting === name}
                  aria-label="{shown}: {waiting === name ? `press a ${onGamepad ? 'button' : 'key'}` : label}"
                  onclick={() => (waiting = name)}
                  onblur={() => (waiting = null)}
                >
                  {#if waiting === name}
                    Press a {onGamepad ? 'button' : 'key'}
                  {:else if Arrow}
                    <Arrow size={20} stroke={2.5} />
                  {:else}
                    {label}
                  {/if}
                </button>
              </div>
            {/each}
          </div>
          <small>
            {onGamepad
              ? 'Click one, then press the button you want. The left stick always moves too.'
              : 'Click one, then press the key you want.'}
          </small>
        </section>
        <section id="about">
          {@render title(IconInfo, 'About')}
          <div class="row">
            <span class="words">
              Dpad {version}
              <small class="line">Logs stay on this PC. Nothing is sent anywhere.</small>
            </span>
            <button class="button" onclick={() => run(openLogs())}><IconLogs size={20} />Open logs</button>
          </div>
          <div class="row">
            <span class="words" id="updates">
              Look for updates
              <small class="line">When Dpad starts, it asks GitHub for a newer version. Nothing else is sent.</small>
            </span>
            <button
              class="switch"
              role="switch"
              aria-checked={settings.updates}
              aria-labelledby="updates"
              onclick={() => run(setUpdates(!settings.updates))}
            ></button>
          </div>
        </section>
      {/if}
    </div>
  </div>
  <Hints does={{ ok: 'Choose', back: 'Back' }} />
</main>

<style>
  main {
    position: absolute;
    inset: 0;
    display: flex;
    flex-direction: column;
    background: var(--background);
  }

  h1 {
    margin: 0 0 0 4px;
    font-size: var(--name, 20px);
    font-weight: 600;
  }

  .scroll {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 28px 32px;
  }

  .page {
    --gap: 20px;
    max-width: 880px;
    margin: 0 auto;
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: var(--gap);
  }

  p {
    margin: 0;
    overflow-wrap: anywhere;
  }

  /* The buttons at the top, one for each card. */
  nav {
    display: flex;
    gap: 12px;
  }

  nav button {
    flex: 1;
    min-width: 0;
    height: 76px;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    gap: 6px;
    border-radius: 16px;
    background: var(--control);
    font-size: 14px;
  }

  nav button:hover,
  .key:hover {
    background: var(--control-hover);
  }

  section {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    gap: 18px;
    padding: 22px 24px 24px;
    border: 1px solid var(--line);
    border-radius: 24px;
    scroll-margin: var(--gap);
  }

  h2 {
    display: flex;
    align-items: center;
    gap: 12px;
    min-height: 42px;
    margin: 0;
    font-size: 20px;
    font-weight: 600;
  }

  /* Moving with a gamepad brings the heading into view too. */
  .scroll :is(button, input) {
    scroll-margin: 90px;
  }

  .row {
    display: flex;
    align-items: center;
    gap: 14px;
    min-height: 44px;
    font-size: 16px;
  }

  .row > :global(svg) {
    flex: none;
  }

  .words {
    flex: 1;
    min-width: 0;
    overflow-wrap: anywhere;
  }

  small {
    font-size: 14px;
    color: var(--text-quiet);
  }

  #folder small,
  .line {
    display: block;
  }

  #sound {
    gap: 10px;
  }

  .rows {
    display: grid;
    gap: 10px;
  }

  .button {
    font-size: 15px;
    font-weight: 400;
  }

  .button[aria-pressed='true'] {
    background: var(--set);
    color: var(--on-set);
  }

  .speeds {
    display: flex;
    gap: 8px;
  }

  .speeds .button {
    width: 48px;
    padding: 0;
  }

  .head {
    display: flex;
    justify-content: space-between;
  }

  .head .row {
    gap: 12px;
    min-height: 0;
  }

  .reset {
    margin-left: 24px;
  }

  .pad-name {
    display: flex;
    align-items: center;
    gap: 14px;
    min-height: 68px;
    padding: 10px 18px;
    border-radius: 12px;
    background: var(--surface);
  }

  .pad-name > :global(svg) {
    flex: none;
  }

  .pad-name b {
    font-size: 16px;
    font-weight: 600;
  }

  .pad-name small {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .keys {
    display: grid;
    grid-auto-flow: column;
    grid-template-rows: repeat(6, auto);
    grid-auto-columns: minmax(0, 1fr);
    gap: 8px 48px;
  }

  .key {
    flex: none;
    width: 150px;
    height: 42px;
    padding: 0 6px;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
    border-radius: 10px;
    background: var(--control);
    font-size: 15px;
    font-weight: 600;
  }

  .key.waiting {
    outline: 3px solid var(--accent);
    outline-offset: 0;
    background: var(--background);
  }

  .key > :global(svg) {
    display: block;
    margin: auto;
  }

  /* As wide as 100%, so the slider stays still. */
  output {
    flex: none;
    width: 44px;
    font-weight: 600;
    text-align: right;
    font-variant-numeric: tabular-nums;
  }

  .switch {
    flex: none;
    width: 52px;
    height: 30px;
    padding: 0 4px;
    border-radius: 15px;
    background: var(--outline);
  }

  .switch::before {
    content: '';
    display: block;
    width: 22px;
    height: 22px;
    border-radius: 50%;
    background: var(--on-set);
  }

  .switch[aria-checked='true'] {
    background: var(--set);
  }

  .switch[aria-checked='true']::before {
    margin-left: auto;
  }

  input {
    appearance: none;
    flex: 0 1 320px;
    min-width: 0;
    height: 24px;
    margin: 0;
    border-radius: 12px;
    background: none;
  }

  /* Thick and dark up to the middle of the knob, which is 24 px wide. */
  input::-webkit-slider-runnable-track {
    height: 6px;
    border-radius: 3px;
    background:
      linear-gradient(var(--set) 0 0) 0 / calc(12px + (100% - 24px) * var(--at)) no-repeat,
      linear-gradient(var(--outline) 0 0) 0 50% / 100% 4px no-repeat;
  }

  input::-webkit-slider-thumb {
    appearance: none;
    width: 24px;
    height: 24px;
    margin-top: -9px;
    border-radius: 50%;
    background: var(--set);
  }

  /* In the handheld's window, or a small one. */
  @media (max-width: 800px) {
    .scroll {
      padding: 16px;
    }

    .page {
      --gap: 16px;
    }

    .head {
      display: grid;
      justify-content: stretch;
      gap: 18px;
    }

    .head .row {
      gap: 8px;
    }

    .reset {
      margin-left: auto;
    }

    .keys {
      grid-auto-flow: row;
      grid-template-rows: none;
    }

    input {
      flex-basis: 180px;
    }
  }

  /* The smallest handheld. */
  @media (max-width: 500px) {
    nav {
      gap: 8px;
    }

    nav button {
      font-size: 13px;
    }

    section {
      padding: 14px 16px 16px;
    }

    input {
      flex-basis: 140px;
    }

    .head .button {
      padding: 0 14px;
    }

    .head .button > :global(svg) {
      display: none;
    }
  }
</style>
