<!--
  Save states, over the dimmed handheld (docs/plan.md, "Layout";
  docs/sketches): choose a slot, then Load or Save here. One slot is always
  chosen; the focus is on it or on a button below.
-->
<script lang="ts">
  import IconBack from '@tabler/icons-svelte-runes/icons/arrow-left'
  import { onMount, tick } from 'svelte'
  import type { Attachment } from 'svelte/attachments'
  import { clock, day } from '../day'
  import IconButton from '../IconButton.svelte'
  import type { Direction } from '../library/library'
  import { onNav } from '../pad.svelte'
  import { loadState, loadStates, saveState, statePicture } from './game'

  interface Props {
    onback: () => void
    onloaded: () => void
  }

  let { onback, onloaded }: Props = $props()

  interface Slot {
    /** When it was saved. */
    time: number
    /** null: its file can't be used. */
    picture: ImageData | null
  }

  /** null: an empty slot; undefined: not read yet. */
  let slots = $state.raw<(Slot | null)[]>()
  let chosen = $state(0)
  /** Asking whether to save over the chosen slot. */
  let asking = $state(false)
  let problem = $state('')
  let busy = false

  let panel: HTMLElement

  const slot = $derived(slots?.[chosen])

  async function read() {
    const times = await loadStates()
    slots = await Promise.all(
      times.map(async (time, i) => {
        if (time === null) return null
        const picture = await statePicture(i).then(
          (data) => new ImageData(new Uint8ClampedArray(data), 240, 160),
          () => null,
        )
        return { time, picture }
      }),
    )
  }

  /** Runs `action` unless one is running; shows the sentence it fails with. */
  async function run(action: () => Promise<unknown>) {
    if (busy) return
    busy = true
    problem = ''
    try {
      await action()
    } catch (e) {
      problem = String(e)
    } finally {
      busy = false
    }
  }

  const load = () =>
    run(async () => {
      await loadState(chosen)
      onloaded()
    })

  function save() {
    if (slot && !asking) {
      asking = true
      focus('.main')
      return
    }
    asking = false
    run(async () => {
      try {
        await saveState(chosen)
        await read()
      } finally {
        focusSlot()
      }
    })
  }

  function cancel() {
    asking = false
    focusSlot()
  }

  async function focus(selector: string) {
    await tick()
    panel.querySelector<HTMLElement>(selector)?.focus()
  }
  const focusSlot = () => focus('[aria-checked=true]')

  function choose(index: number) {
    if (index !== chosen) problem = ''
    chosen = index
    asking = false
    focusSlot()
  }

  function go(direction: Direction) {
    const buttons = [...panel.querySelectorAll<HTMLButtonElement>('.buttons button:enabled')]
    const at = buttons.indexOf(document.activeElement as HTMLButtonElement)
    if (at >= 0) {
      if (direction === 'up') focusSlot()
      if (direction === 'left') buttons[at - 1]?.focus()
      if (direction === 'right') buttons[at + 1]?.focus()
      return
    }
    if (direction === 'down' && chosen >= 2) buttons[0].focus()
    else if (direction === 'down') choose(chosen + 2)
    else if (direction === 'up') choose(chosen % 2)
    else choose(chosen - (chosen % 2) + (direction === 'right' ? 1 : 0))
  }

  /** Presses the button that has the focus; from a slot, goes to the main one. */
  function ok() {
    const button = document.activeElement
    if (button instanceof HTMLButtonElement && button.closest('.buttons')) button.click()
    else focus('.main')
  }

  const back = () => (asking ? cancel() : onback())

  // On the window, so the keys still work after a click beside the panel.
  function onkeydown(e: KeyboardEvent) {
    if (!slots) return
    if (e.key.startsWith('Arrow')) go(e.key.slice(5).toLowerCase() as Direction)
    else if (e.key === 'Escape') {
      if (!e.repeat) back()
    } else if (e.key === 'Enter') {
      if (!e.repeat) ok()
    } else return
    e.preventDefault()
  }

  function when(time: number) {
    const then = day(time)
    return `${then[0].toUpperCase()}${then.slice(1)} ${clock(time)}`
  }

  const draw =
    (picture: ImageData): Attachment<HTMLCanvasElement> =>
    (canvas) =>
      canvas.getContext('2d')!.putImageData(picture, 0, 0)

  onMount(() => {
    run(async () => {
      await read()
      // The newest one; the first slot if all are empty.
      const times = slots!.map((slot) => slot?.time ?? 0)
      chosen = times.indexOf(Math.max(...times))
      focusSlot()
    })
    return onNav((nav) => {
      if (nav === 'back') back()
      else if (!slots || !nav || nav === 'menu') return
      else if (nav === 'ok') ok()
      else go(nav)
    })
  })
</script>

<svelte:window {onkeydown} />

<div class="menu" role="dialog" aria-label="Save states" bind:this={panel}>
  <header>
    <IconButton icon={IconBack} name="Back" key="Esc" onclick={back} tabindex={-1} />
    <h1>Save states</h1>
  </header>
  {#if slots}
    <div class="slots" role="radiogroup" aria-label="Slots">
      {#each slots as slot, i (i)}
        <button
          class="slot"
          role="radio"
          aria-checked={i === chosen}
          tabindex={i === chosen ? 0 : -1}
          onclick={() => choose(i)}
        >
          <span class="picture" class:empty={!slot}>
            {#if slot?.picture}
              <canvas width="240" height="160" {@attach draw(slot.picture)}></canvas>
            {:else if !slot}
              Empty
            {/if}
          </span>
          <span>{i + 1} · {!slot ? 'Save here' : slot.picture ? when(slot.time) : 'Can’t be used'}</span>
        </button>
      {/each}
    </div>
    {#if problem}<p role="alert">{problem}</p>{/if}
    <div class="buttons">
      {#if asking}
        <span>Save over this one?</span>
        <button class="button main" onclick={save}>Save</button>
        <button class="button" onclick={cancel}>Cancel</button>
      {:else}
        <button class="button" class:main={slot?.picture} disabled={!slot?.picture} onclick={load}>Load</button>
        <button class="button" class:main={!slot?.picture} onclick={save}>Save here</button>
      {/if}
    </div>
  {/if}
</div>

<style>
  .menu {
    --picture: 6px;
    --slot: calc(var(--picture) + 8px + 1px);
    display: flex;
    flex-direction: column;
    gap: 14px;
    width: 372px;
    min-height: 408px;
    padding: 13px;
    border-radius: calc(var(--slot) + 13px);
  }

  .slots {
    display: grid;
    grid-template-columns: repeat(2, minmax(0, 1fr));
    gap: 12px;
  }

  .slot {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 8px;
    border: 1px solid var(--line);
    border-radius: var(--slot);
    font-size: 14px;
    line-height: 20px;
    text-align: left;
    white-space: nowrap;
    color: var(--text-quiet);
    outline: none;
  }

  .slot[aria-checked='true'] {
    border-color: var(--accent);
    box-shadow: inset 0 0 0 2px var(--accent);
  }

  .picture {
    aspect-ratio: 3 / 2;
    display: grid;
    place-items: center;
    border-radius: var(--picture);
    overflow: hidden;
    background: var(--surface);
  }

  .empty {
    border: 2px dashed var(--outline);
    background: none;
  }

  canvas {
    display: block;
    width: 100%;
    height: 100%;
  }

  p {
    margin: 0;
    overflow-wrap: anywhere;
  }

  .buttons {
    display: flex;
    align-items: center;
    gap: 10px;
  }

  .buttons span {
    margin-right: auto;
  }

  :disabled {
    opacity: 0.5;
    pointer-events: none;
  }
</style>
