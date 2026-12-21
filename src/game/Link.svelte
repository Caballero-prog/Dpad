<!--
  Link cable, from the pause menu (docs/plan.md, "Link"): one PC hosts, the
  other finds it on the home network and joins. While linked: unplug.
-->
<script lang="ts">
  import IconBack from '@tabler/icons-svelte-runes/icons/arrow-left'
  import { onMount, tick } from 'svelte'
  import IconButton from '../IconButton.svelte'
  import { onNav } from '../pad.svelte'
  import { linkCancel, linkHost, linkJoin, linkLook, unplug, type Waiting } from './game'

  interface Props {
    /** The game. */
    title: string
    /** What it is linked with; null if it isn't. */
    linked: string | null
    onlinked: (what: string) => void
    onunplugged: () => void
    onback: () => void
  }

  let { title, linked, onlinked, onunplugged, onback }: Props = $props()

  let step = $state<'choose' | 'hosting' | 'joining' | 'linking'>('choose')
  let problem = $state('')
  /** The Dpads found waiting; undefined until first looked. */
  let found = $state<Waiting[]>()

  let panel: HTMLElement

  async function go(to: typeof step) {
    step = to
    await tick()
    panel.querySelector<HTMLElement>('.choices button')?.focus()
  }

  async function host() {
    problem = ''
    go('hosting')
    try {
      const other = await linkHost()
      step = 'choose'
      // The one who joins is Player 2.
      onlinked(`Player 2 – ${other}`)
    } catch (e) {
      // '' after Cancel.
      if (e) problem = String(e)
      go('choose')
    }
  }

  function cancel() {
    linkCancel()
  }

  /** Looks for waiting Dpads every few seconds while Join is open. */
  async function look() {
    problem = ''
    found = undefined
    go('joining')
    while (step === 'joining') {
      try {
        const now = await linkLook()
        if (step !== 'joining') return
        const before = found === undefined
        found = now
        if (before) go('joining')
      } catch (e) {
        problem = String(e)
        found = []
      }
      await new Promise((done) => setTimeout(done, 1500))
    }
  }

  async function join(other: Waiting) {
    problem = ''
    go('linking')
    try {
      await linkJoin(other.address)
      step = 'choose'
      onlinked(`${other.name} – ${other.title}`)
    } catch (e) {
      problem = String(e)
      go('choose')
    }
  }

  async function unplugged() {
    await unplug()
    onunplugged()
  }

  function back() {
    if (step === 'hosting') cancel()
    else if (step === 'joining') go('choose')
    else if (step === 'choose') onback()
  }

  /** Moves the focus among the buttons, as an arrow says. */
  function move(by: number) {
    const buttons = [...panel.querySelectorAll<HTMLButtonElement>('.choices button')]
    const at = buttons.indexOf(document.activeElement as HTMLButtonElement)
    buttons[Math.min(Math.max(at + by, 0), buttons.length - 1)]?.focus()
  }

  // On the window, so the keys still work after a click beside the panel.
  function onkeydown(e: KeyboardEvent) {
    if (e.key === 'ArrowUp' || e.key === 'ArrowLeft') move(-1)
    else if (e.key === 'ArrowDown' || e.key === 'ArrowRight') move(1)
    else if (e.key === 'Escape') {
      if (!e.repeat) back()
    } else if (e.key === 'Enter') {
      if (!e.repeat) (document.activeElement as HTMLElement | null)?.click()
    } else return
    e.preventDefault()
  }

  onMount(() => {
    go('choose')
    const stop = onNav((nav) => {
      if (nav === 'back') back()
      else if (nav === 'ok') (document.activeElement as HTMLElement | null)?.click()
      else if (nav === 'up' || nav === 'left') move(-1)
      else if (nav === 'down' || nav === 'right') move(1)
    })
    return () => {
      stop()
      // Closed while waiting: stop waiting.
      if (step === 'hosting') cancel()
      step = 'choose'
    }
  })
</script>

<svelte:window {onkeydown} />

<div class="menu" role="dialog" aria-label="Link cable" bind:this={panel}>
  <header>
    <IconButton icon={IconBack} name="Back" key="Esc" onclick={back} tabindex={-1} />
    <h1>Link cable</h1>
  </header>
  {#if step === 'choose' && linked}
    <p>Linked with {linked}.</p>
    <div class="choices">
      <button class="button main" onclick={unplugged}>Unplug</button>
    </div>
  {:else if step === 'choose'}
    <p>Play together with another PC on the same home network. One chooses Host, the other Join.</p>
    {#if problem}<p role="alert">{problem}</p>{/if}
    <div class="choices">
      <button class="button main" onclick={host}>Host</button>
      <button class="button" onclick={look}>Join</button>
    </div>
  {:else if step === 'hosting'}
    <p>Waiting for the other player. On their PC: Link cable, Join, then <b>Player 1 – {title}</b>.</p>
    <div class="choices">
      <button class="button" onclick={cancel}>Cancel</button>
    </div>
  {:else if step === 'joining'}
    {#if problem}<p role="alert">{problem}</p>{/if}
    <p>
      {#if !found?.length}
        Looking for the other player… On their PC: Link cable, then Host.
      {:else}
        Choose the other player:
      {/if}
    </p>
    <div class="choices list">
      {#each found ?? [] as other (other.address)}
        <button class="button main" onclick={() => join(other)}>{other.name} – {other.title}</button>
      {/each}
      <button class="button" onclick={() => go('choose')}>Cancel</button>
    </div>
  {:else}
    <p>Linking…</p>
  {/if}
</div>

<style>
  .menu {
    display: flex;
    flex-direction: column;
    gap: 14px;
    width: 372px;
    padding: 13px;
  }

  p {
    margin: 0 4px;
    overflow-wrap: anywhere;
  }

  .choices {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
  }

  .list {
    flex-direction: column;
  }

  .list .button {
    overflow: hidden;
    text-overflow: ellipsis;
  }
</style>
