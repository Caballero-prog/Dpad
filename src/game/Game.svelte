<!--
  The bar and the handheld, filling the window (docs/plan.md, "Layout";
  docs/sketches). The handheld's sizes are in GBA pixels (--p), so it scales as
  one piece. The window itself is made to fit it by src-tauri/src/window.rs. In full screen there is
  only the game, without the handheld.
-->
<script lang="ts">
  import IconA from '@tabler/icons-svelte-runes/icons/letter-a'
  import IconB from '@tabler/icons-svelte-runes/icons/letter-b'
  import IconBack from '@tabler/icons-svelte-runes/icons/arrow-left'
  import IconContinue from '@tabler/icons-svelte-runes/icons/player-play-filled'
  import IconDown from '@tabler/icons-svelte-runes/icons/caret-down-filled'
  import IconFast from '@tabler/icons-svelte-runes/icons/player-track-next-filled'
  import IconFullScreen from '@tabler/icons-svelte-runes/icons/maximize'
  import IconLeave from '@tabler/icons-svelte-runes/icons/minimize'
  import IconLeft from '@tabler/icons-svelte-runes/icons/caret-left-filled'
  import IconLink from '@tabler/icons-svelte-runes/icons/plug-connected'
  import IconLook from '@tabler/icons-svelte-runes/icons/palette'
  import IconMuted from '@tabler/icons-svelte-runes/icons/volume-off'
  import IconPause from '@tabler/icons-svelte-runes/icons/player-pause'
  import IconRight from '@tabler/icons-svelte-runes/icons/caret-right-filled'
  import IconSaved from '@tabler/icons-svelte-runes/icons/device-floppy'
  import IconSettings from '@tabler/icons-svelte-runes/icons/adjustments-horizontal'
  import IconStates from '@tabler/icons-svelte-runes/icons/bookmark'
  import IconUp from '@tabler/icons-svelte-runes/icons/caret-up-filled'
  import type { Channel } from '@tauri-apps/api/core'
  import { onMount } from 'svelte'
  import type { Attachment } from 'svelte/attachments'
  import Link from './Link.svelte'
  import SaveStates from './SaveStates.svelte'
  import ScreenLook from './ScreenLook.svelte'
  import Bar from '../Bar.svelte'
  import { clock, day } from '../day'
  import Hints from '../Hints.svelte'
  import IconButton from '../IconButton.svelte'
  import Logo from '../Logo.svelte'
  import Menu from '../Menu.svelte'
  import Settings from '../settings/Settings.svelte'
  import { navOf, onNav, onPad, pad, type Nav } from '../pad.svelte'
  import { buttonFor, padAction, setMuted, settings } from '../settings/kept.svelte'
  import { barHeight, frame as appWindow, isCompact, toggleFullScreen } from '../window.svelte'
  import { Button, closeGame, fitWindow, setButtons, setPaused, setSpeed, type Output, type Problem } from './game'

  interface Props {
    title: string
    /** When the game was last saved, before it was opened. */
    savedBefore: number | null
    screen: Channel<Output>
    onleave: () => void
  }

  let { title, savedBefore, screen, onleave }: Props = $props()

  const fullScreen = $derived(appWindow.fullScreen)
  /** When it was saved since then. */
  let savedNow = $state<number | null>(null)
  const saved = $derived(savedNow ?? savedBefore)

  /** The handheld in GBA pixels. The same numbers are in window.rs. */
  const WIDTH = 292
  const HEIGHT = 410

  let handheld: HTMLElement
  let canvas: HTMLCanvasElement

  /** The window's inside, in real screen pixels, and how many make a CSS one. */
  let inside = $state({ width: WIDTH, height: HEIGHT, ratio: 1 })
  /** One GBA pixel, in CSS pixels. */
  const pixel = $derived.by(() => {
    const { width, height, ratio } = inside
    if (!fullScreen) {
      const fits = Math.min(width / WIDTH, (height - barHeight(width / ratio) * ratio) / HEIGHT)
      // Windows can be a screen pixel off; the game's pixels stay sharp.
      const whole = Math.round(fits)
      return (Math.abs(fits - whole) < 0.01 ? whole : fits) / ratio
    }
    // As big as fits with sharp pixels.
    return Math.max(Math.floor(Math.min(width / 240, height / 160)), 1) / ratio
  })
  /** Hidden while the window changes shape. */
  let visible = $state(false)
  /** Another program is in front. */
  let away = $state(false)
  /** What is wrong, shown over the handheld. */
  let problem = $state<Problem | null>(null)
  /** What is open over the game. */
  let menu = $state<'pause' | 'states' | 'look' | 'link' | 'settings' | null>(null)
  /** Where Settings goes back to: the bar opens it too. */
  let menuBehind: 'pause' | null = null
  /** What the game is linked with (src/game/Link.svelte); null if it isn't. */
  let linked = $state<string | null>(null)
  /** The other player of the link has paused. */
  let theyPaused = $state(false)
  // A linked game goes on behind other windows: the other player plays on.
  const paused = $derived((away && !linked) || menu !== null || problem !== null)
  /** The mouse hasn't moved for a while: in full screen its pointer hides. */
  let still = $state(false)

  // Buttons held, as bits.
  let byKey = $state(0)
  let byMouse = $state(0)
  /** The gamepad's held buttons, by what they do; the cross and stick may do the same. */
  let byPad = $state<Record<string, ReturnType<typeof padAction>>>({})
  const padActions = $derived(Object.values(byPad))
  const padBits = $derived(padActions.reduce((bits, action) => bits | (Button[action as keyof typeof Button] ?? 0), 0))
  const held = $derived(byKey | byMouse | padBits)

  $effect(() => {
    setButtons(held)
  })
  $effect(() => {
    setPaused(paused)
  })

  /** The fast-forward key is held. */
  let fastKey = $state(false)
  // Not while linked: both games run at the same speed.
  const fast = $derived(!linked && (fastKey || padActions.includes('Fast-forward')))
  $effect(() => {
    setSpeed(fast ? settings.fast_forward : 1)
  })

  /** Lets go of everything held. */
  function release() {
    byKey = byMouse = 0
    fastKey = false
    byPad = {}
  }

  // Opening the menu or going to full screen shows the pointer for a while too.
  let resting: ReturnType<typeof setTimeout>
  function stir() {
    still = false
    clearTimeout(resting)
    resting = setTimeout(() => (still = true), 2000)
  }
  $effect(() => {
    void [fullScreen, paused]
    stir()
    return () => clearTimeout(resting)
  })

  function openMenu() {
    if (problem) return
    release()
    menu = 'pause'
  }

  function openSettings() {
    if (problem) return
    release()
    menuBehind = menu ? 'pause' : null
    menu = 'settings'
  }

  function show(what: Problem) {
    release()
    menu = null
    problem = what
  }

  let leaving = false

  async function leave(anyway = false) {
    if (leaving) return
    leaving = true
    visible = false
    try {
      await closeGame(anyway)
      onleave()
    } catch (e) {
      leaving = false
      visible = true
      show(e as Problem)
    }
  }

  function onkeydown(e: KeyboardEvent) {
    if (problem) {
      // The keys work the message's buttons, but not one still held down.
      if (e.repeat) e.preventDefault()
      if (e.code === 'Escape' && !e.repeat) closeProblem()
      return
    }
    if (menu) return // it has its own keys
    if (e.code === 'Escape' && !e.repeat) openMenu()
    if (e.ctrlKey || e.altKey || e.metaKey) return
    // Without a job, Tab would move the focus out of the page and pause the game.
    if (e.code === 'Tab') e.preventDefault()
    if (e.code === settings.keys['Fast-forward']) {
      e.preventDefault()
      if (!e.repeat) fastKey = true
    }
    const button = buttonFor(e.code)
    if (!button) {
      // It mutes even if that can't be kept.
      if (e.code === settings.keys.Mute && !e.repeat) setMuted(!settings.muted).catch(() => {})
      return
    }
    e.preventDefault()
    // A repeat is a key held since before the game opened, or held already.
    if (!e.repeat) byKey |= button
  }

  function onkeyup(e: KeyboardEvent) {
    byKey &= ~buttonFor(e.code)
    if (e.code === settings.keys['Fast-forward']) fastKey = false
  }

  // Only a button pressed now counts, not one held since a menu was open.
  function padChanged(pressed: string[], released: string[]) {
    for (const name of released) delete byPad[name]
    if (problem) return
    for (const name of pressed) {
      const action = padAction(name)
      if (action === 'Pause menu') {
        // Unless the menu itself uses that button.
        if (menu === 'pause' && !navOf(name)) menu = null
        else if (!menu) openMenu()
      } else if (!menu) byPad[name] = action
    }
  }

  let message = $state<HTMLElement>()

  /** Closes the message about a problem. */
  const closeProblem = () => (problem?.kind === 'crashed' ? leave() : (problem = null))

  /** Works the buttons of the message. */
  function padOnProblem(nav: Nav | undefined) {
    if (!problem || !message) return
    const buttons = [...message.querySelectorAll('button')]
    const at = Math.max(buttons.indexOf(document.activeElement as HTMLButtonElement), 0)
    if (nav === 'ok') buttons[at].click()
    if (nav === 'back') closeProblem()
    if (nav === 'left' || nav === 'up') buttons[at - 1]?.focus()
    if (nav === 'right' || nav === 'down') buttons[at + 1]?.focus()
  }

  function onblur() {
    release()
    away = true
  }

  /** Holds `button` while the mouse is down on the element. */
  function press(button: number): Attachment<Element> {
    return (element) => {
      const down = (e: Event) => {
        if ((e as PointerEvent).button === 0) byMouse |= button
      }
      const up = () => (byMouse &= ~button)
      element.addEventListener('pointerdown', down)
      for (const end of ['pointerup', 'pointerleave', 'pointercancel']) element.addEventListener(end, up)
    }
  }

  const focus: Attachment<HTMLElement> = (element) => element.focus()

  /** The window's size in real screen pixels: CSS ones are rounded. */
  function measure(entry: ResizeObserverEntry) {
    const { inlineSize, blockSize } = entry.devicePixelContentBoxSize[0]
    inside = { width: inlineSize, height: blockSize, ratio: devicePixelRatio }
  }

  /** The newest frame and the one before it, as whole pixels. */
  let frame: Uint32Array | null = null
  let before: Uint32Array | null = null
  let drawing = false

  /** Draws the newest frame, once per screen refresh. */
  function draw() {
    if (drawing) return
    drawing = true
    requestAnimationFrame(() => {
      drawing = false
      if (!frame) return
      let pixels = frame
      if (settings.look === 'smooth' && before) {
        const last = before
        // The average of each colour of the two, all four bytes at once.
        pixels = frame.map((p, i) => (p & last[i]) + (((p ^ last[i]) & 0xfefefefe) >>> 1))
      }
      const image = new ImageData(new Uint8ClampedArray(pixels.buffer as ArrayBuffer), 240, 160)
      canvas.getContext('2d')!.putImageData(image, 0, 0)
    })
  }
  // A new look changes the picture at once, also while paused.
  $effect(() => {
    void settings.look
    draw()
  })

  /** Real screen pixels per GBA pixel. */
  const step = $derived(Math.round(pixel * inside.ratio))

  /** A thin dark line at the right and bottom of every GBA pixel. */
  const grid =
    (step: number): Attachment<HTMLCanvasElement> =>
    (element) => {
      element.width = 240 * step
      element.height = 160 * step
      const context = element.getContext('2d')!
      context.fillStyle = getComputedStyle(element).color
      for (let x = step - 1; x < element.width; x += step) context.fillRect(x, 0, 1, element.height)
      // Not over the other lines again: that would make darker dots.
      for (let y = step - 1; y < element.height; y += step)
        for (let x = 0; x < element.width; x += step) context.fillRect(x, y, step - 1, 1)
    }

  onMount(() => {
    screen.onmessage = (data) => {
      if (!(data instanceof ArrayBuffer)) {
        if (data.kind === 'saved') savedNow = Date.now()
        else if (data.kind === 'theyPaused') theyPaused = data.message
        else {
          if (data.kind === 'unlinked') linked = null
          show(data)
        }
        return
      }
      before = frame
      frame = new Uint32Array(data)
      draw()
    }

    let settled: ReturnType<typeof setTimeout>
    const sizes = new ResizeObserver(([entry]) => {
      measure(entry)
      // After dragging an edge: go to the nearest size with sharp pixels.
      clearTimeout(settled)
      settled = setTimeout(() => !leaving && fitWindow(), 200)
    })
    sizes.observe(handheld, { box: 'device-pixel-content-box' })
    fitWindow().then(() => (visible = !leaving))

    // In this order, so a press that closes the message doesn't reach the game.
    const padStops = [onPad(padChanged), onNav(padOnProblem)]

    return () => {
      for (const stop of padStops) stop()
      clearTimeout(settled)
      sizes.disconnect()
      screen.onmessage = () => {}
    }
  })

  const arms = [
    { button: Button.Up, shape: '24,0 48,0 48,24 36,36 24,24' },
    { button: Button.Right, shape: '72,24 72,48 48,48 36,36 48,24' },
    { button: Button.Down, shape: '48,72 24,72 24,48 36,36 48,48' },
    { button: Button.Left, shape: '0,48 0,24 24,24 36,36 24,48' },
  ]
  const speaker = Array.from({ length: 25 }, (_, i) => ({ x: 2 + 8 * (i % 5), y: 2 + 8 * Math.floor(i / 5) }))

  const items = $derived([
    { name: 'Continue', icon: IconContinue, key: 'Esc', run: () => (menu = null) },
    { name: 'Save states', icon: IconStates, run: () => (menu = 'states') },
    { name: 'Screen look', icon: IconLook, run: () => (menu = 'look') },
    { name: 'Link cable', icon: IconLink, run: () => (menu = 'link') },
    {
      name: fullScreen ? 'Leave full screen' : 'Full screen',
      icon: fullScreen ? IconLeave : IconFullScreen,
      key: 'F11',
      run: () => {
        menu = null
        toggleFullScreen()
      },
    },
    { name: 'Settings', icon: IconSettings, run: openSettings },
    { name: 'Back to Library', icon: IconBack, run: () => leave() },
  ])
</script>

<svelte:window {onkeydown} {onkeyup} {onblur} onfocus={() => (away = false)} onpointermove={stir} />

<main
  bind:this={handheld}
  class:visible
  class:full={fullScreen}
  class:hinted={pad.inUse}
  class:resting={fullScreen && still && !paused}
  style:--p="{pixel}px"
>
  {#if !fullScreen}
    <Bar inGame>
      <IconButton icon={IconBack} name="Back to Library" tabindex={-1} onclick={() => leave()} />
      <span class="name">{title}</span>
      {#if saved !== null && !isCompact(inside.width / inside.ratio)}
        {@const on = day(saved)}
        <span class="fact" data-tip="Saved in the game {on} at {clock(saved)}">
          <IconSaved size={18} />{on === 'today' ? clock(saved) : on}
        </span>
      {/if}
      {#if fast}<span class="fact" data-tip="Fast-forward"><IconFast size={18} />{settings.fast_forward}×</span>{/if}
      {#if settings.muted}<span class="fact" data-tip="Muted" role="img" aria-label="Muted"><IconMuted size={18} /></span>{/if}
      {#if linked}
        <span class="fact" data-tip="Linked with {linked}" role="img" aria-label="Linked"><IconLink size={18} /></span>
      {/if}
      <IconButton
        icon={IconPause}
        name="Menu"
        key="Esc"
        on={menu !== null}
        tabindex={-1}
        onclick={() => (menu ? (menu = null) : openMenu())}
      />
      <IconButton icon={IconSettings} name="Settings" tabindex={-1} onclick={openSettings} />
    </Bar>
  {/if}
  <div class="stage">
    <div class="body">
      {#if !fullScreen}
        <div class="power"><span class="light"></span><span class="label">Power</span></div>
      {/if}
      <div class="frame">
        <div class="screen">
          <canvas bind:this={canvas} class:pale={settings.look === 'gba'} width="240" height="160"></canvas>
          {#if settings.look === 'gba' && step > 1}<canvas class="grid" {@attach grid(step)}></canvas>{/if}
          {#if away && !linked && !problem && !menu}<div class="veil"></div>{/if}
        </div>
      </div>
      {#if !fullScreen}
        <div class="logo"><Logo /></div>
        <div class="middle">
          <div class="cross">
            <svg viewBox="0 0 72 72" aria-hidden="true">
              <clipPath id="cross">
                <path
                  d="M29 0h14a5 5 0 0 1 5 5v19h19a5 5 0 0 1 5 5v14a5 5 0 0 1 -5 5h-19v19a5 5 0 0 1 -5 5h-14a5 5 0 0 1 -5 -5v-19h-19a5 5 0 0 1 -5 -5v-14a5 5 0 0 1 5 -5h19v-19a5 5 0 0 1 5 -5z"
                />
              </clipPath>
              <g clip-path="url(#cross)">
                <rect class="arm" width="72" height="72" />
                {#each arms as { button, shape } (button)}
                  <polygon class="arm" class:held={held & button} points={shape} {@attach press(button)} />
                {/each}
              </g>
            </svg>
            <span class="up"><IconUp size="100%" /></span>
            <span class="down"><IconDown size="100%" /></span>
            <span class="left"><IconLeft size="100%" /></span>
            <span class="right"><IconRight size="100%" /></span>
          </div>
          <div class="round b" class:held={held & Button.B} {@attach press(Button.B)}><IconB size="50%" stroke={2.5} /></div>
          <div class="round a" class:held={held & Button.A} {@attach press(Button.A)}><IconA size="50%" stroke={2.5} /></div>
        </div>
        <div class="bottom">
          <div class="pill" class:held={held & Button.Select} {@attach press(Button.Select)}>
            <span></span><span class="label">Select</span>
          </div>
          <div class="pill" class:held={held & Button.Start} {@attach press(Button.Start)}>
            <span></span><span class="label">Start</span>
          </div>
          <svg class="speaker" viewBox="0 0 36 36" aria-hidden="true">
            {#each speaker as { x, y } (`${x} ${y}`)}<circle cx={x} cy={y} r="2" />{/each}
          </svg>
        </div>
      {/if}
    </div>
    {#if problem}
      <div class="veil">
        <div class="menu message" bind:this={message} role="alertdialog" aria-label="Problem">
          {#if problem.kind === 'crashed'}
            <p>The game has stopped because of a fault in Dpad. What you saved in the game is safe.</p>
            <div class="choices">
              <button class="button main" {@attach focus} onclick={() => leave()}>Back to Library</button>
            </div>
          {:else if problem.kind === 'unlinked'}
            <p>{problem.message} The game goes on alone.</p>
            <div class="choices">
              <button class="button main" {@attach focus} onclick={() => (problem = null)}>Continue</button>
            </div>
          {:else}
            <p>{problem.message}</p>
            <div class="choices">
              <button class="button main" {@attach focus} onclick={() => (problem = null)}>Continue</button>
              <button class="button" onclick={() => leave(true)}>Leave without saving</button>
            </div>
          {/if}
        </div>
      </div>
    {:else if menu === 'look'}
      <div class="low"><ScreenLook onback={() => (menu = 'pause')} /></div>
    {:else if menu && menu !== 'settings'}
      <div class="veil">
        {#if menu === 'states'}
          <SaveStates onback={() => (menu = 'pause')} onloaded={() => (menu = null)} />
        {:else if menu === 'link'}
          <Link
            {title}
            {linked}
            onlinked={(what) => {
              linked = what
              menu = null
            }}
            onunplugged={() => {
              linked = null
              theyPaused = false
              menu = null
            }}
            onback={() => (menu = 'pause')}
          />
        {:else}
          <Menu {items} label="Paused" onclose={() => (menu = null)} />
        {/if}
      </div>
    {:else if theyPaused}
      <div class="veil">
        <div class="menu message" role="status"><p>The other player has paused.</p></div>
      </div>
    {/if}
    {#if problem || (menu && menu !== 'settings')}
      <div class="hints">
        <Hints
          does={problem
            ? { ok: 'Choose' }
            : menu === 'look'
              ? { back: 'Back' }
              : { ok: 'Choose', back: menu === 'pause' ? 'Continue' : 'Back' }}
        />
      </div>
    {/if}
  </div>
  {#if menu === 'settings'}
    <Settings inGame onback={() => (menu = menuBehind)} />
  {/if}
</main>

<style>
  main {
    position: relative;
    height: 100%;
    display: flex;
    flex-direction: column;
    overflow: hidden;
    background: var(--surface);
    opacity: 0;
  }

  .visible {
    opacity: 1;
    transition: opacity 150ms;
  }

  @media (prefers-reduced-motion: reduce) {
    .visible {
      transition: none;
    }
  }

  .name {
    flex: 1;
    min-width: 0;
    padding-left: 4px;
    font-size: var(--name, 17px);
    font-weight: 600;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  .fact {
    flex: none;
    display: flex;
    align-items: center;
    gap: 6px;
    font-size: 14px;
    color: var(--text-quiet);
    white-space: nowrap;
  }

  /* Below the bar. */
  .stage {
    position: relative;
    flex: 1;
    min-height: 0;
    display: grid;
    place-content: center;
  }

  .body {
    width: calc(292 * var(--p));
    height: calc(410 * var(--p));
    display: flex;
    flex-direction: column;
    padding: calc(14 * var(--p)) calc(16 * var(--p)) calc(16 * var(--p));
  }

  .full {
    background: var(--surround);
  }

  .full .body {
    width: auto;
    height: auto;
    padding: 0;
  }

  .power {
    display: flex;
    align-items: center;
    gap: calc(4 * var(--p));
    padding: 0 calc(4 * var(--p)) calc(7 * var(--p));
  }

  .light {
    width: calc(5 * var(--p));
    height: calc(5 * var(--p));
    border-radius: 50%;
    background: var(--accent);
  }

  .label {
    font-size: calc(6 * var(--p));
    font-weight: 700;
    letter-spacing: 0.08em;
    line-height: 1;
    text-transform: uppercase;
    color: var(--text-quiet);
  }

  .frame {
    padding: calc(10 * var(--p));
    border-radius: calc(12 * var(--p));
    background: var(--frame);
  }

  .full .frame {
    padding: 0;
    border-radius: 0;
  }

  .resting {
    cursor: none;
  }

  .screen {
    position: relative;
    height: calc(160 * var(--p));
    border-radius: calc(2 * var(--p));
    overflow: hidden;
    background: var(--screen);
  }

  .full .screen {
    width: calc(240 * var(--p));
    border-radius: 0;
  }

  canvas {
    display: block;
    width: 100%;
    height: 100%;
    image-rendering: pixelated;
  }

  .grid {
    position: absolute;
    inset: 0;
    color: var(--grid);
  }

  /* Below the game's picture, which stays clear to show the look. */
  .low {
    position: absolute;
    inset: auto 0 12px;
    display: grid;
    justify-content: center;
  }

  .veil {
    position: absolute;
    inset: 0;
    background: var(--veil);
  }

  .stage > .veil {
    display: grid;
    grid-template-columns: minmax(0, 1fr);
    place-items: center;
    padding: 8px;
  }

  .hints {
    position: absolute;
    inset: auto 0 0;
  }

  /* Above the hints. */
  .hinted .stage > .veil {
    padding-bottom: 52px;
  }

  .hinted .low {
    bottom: 56px;
  }

  .message {
    width: 400px;
    padding: 24px;
    overflow-wrap: anywhere;
  }

  p {
    margin: 0 0 20px;
  }

  .choices {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  .logo {
    display: grid;
    justify-content: center;
    padding-top: calc(9 * var(--p));
    font-size: calc(13 * var(--p));
  }

  .middle {
    display: flex;
    align-items: flex-start;
    gap: calc(6 * var(--p));
    padding: calc(18 * var(--p)) calc(8 * var(--p)) 0;
  }

  .cross {
    position: relative;
    width: calc(72 * var(--p));
    height: calc(72 * var(--p));
    margin-right: auto;
    color: var(--arrow);
  }

  .cross > svg {
    display: block;
  }

  .arm {
    fill: var(--button);
  }

  .arm.held {
    fill: var(--button-held);
  }

  /* An arrow, in the middle; each then goes to its own arm. */
  .cross > span {
    position: absolute;
    left: calc(28.5 * var(--p));
    top: calc(28.5 * var(--p));
    width: calc(15 * var(--p));
    height: calc(15 * var(--p));
    display: grid;
    pointer-events: none;
  }

  .cross > .up {
    top: calc(4.5 * var(--p));
  }

  .cross > .down {
    top: calc(52.5 * var(--p));
  }

  .cross > .left {
    left: calc(4.5 * var(--p));
  }

  .cross > .right {
    left: calc(52.5 * var(--p));
  }

  .round {
    width: calc(36 * var(--p));
    height: calc(36 * var(--p));
    display: grid;
    place-items: center;
    border-radius: 50%;
    background: var(--button);
    color: var(--on-button);
  }

  .b {
    margin-top: calc(20 * var(--p));
  }

  .b.held {
    background: var(--button-held);
  }

  .a {
    background: var(--accent);
    color: var(--on-accent);
  }

  .a.held {
    background: var(--accent-held);
  }

  .bottom {
    position: relative;
    margin-top: auto;
    height: calc(36 * var(--p));
    display: flex;
    justify-content: center;
    align-items: flex-end;
    gap: calc(14 * var(--p));
  }

  .pill {
    display: grid;
    justify-items: center;
    gap: calc(5 * var(--p));
  }

  .pill > :first-child {
    width: calc(30 * var(--p));
    height: calc(10 * var(--p));
    border-radius: calc(5 * var(--p));
    background: var(--pill);
  }

  .pill.held > :first-child {
    background: var(--button-held);
  }

  .speaker {
    position: absolute;
    right: calc(8 * var(--p));
    bottom: 0;
    width: calc(36 * var(--p));
    fill: var(--speaker);
  }
</style>
