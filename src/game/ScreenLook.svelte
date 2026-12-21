<!--
  Screen look, from the pause menu: a low panel under the game's picture, which
  changes at once.
-->
<script lang="ts">
  import IconBack from '@tabler/icons-svelte-runes/icons/arrow-left'
  import { onMount } from 'svelte'
  import IconButton from '../IconButton.svelte'
  import { onNav } from '../pad.svelte'
  import { setLook, type Look } from '../settings/kept.svelte'
  import Looks from '../settings/Looks.svelte'

  interface Props {
    onback: () => void
  }

  let { onback }: Props = $props()

  let problem = $state('')
  let panel: HTMLElement
  let looks: Looks

  async function choose(look: Look) {
    problem = ''
    try {
      await setLook(look)
    } catch (e) {
      problem = String(e)
    }
  }

  function onkeydown(e: KeyboardEvent) {
    if (e.key !== 'Escape' && e.key !== 'Enter') return
    e.preventDefault()
    if (!e.repeat) onback()
  }

  onMount(() => {
    panel.querySelector<HTMLElement>('[aria-checked=true]')?.focus()
    return onNav((nav) => {
      if (nav === 'left') looks.step(-1)
      if (nav === 'right') looks.step(1)
      if (nav === 'ok' || nav === 'back') onback()
    })
  })
</script>

<svelte:window {onkeydown} />

<div class="menu" role="dialog" aria-label="Screen look" bind:this={panel}>
  <header>
    <IconButton icon={IconBack} name="Back" key="Esc" onclick={onback} tabindex={-1} />
    <h1>Screen look</h1>
  </header>
  {#if problem}<p role="alert">{problem}</p>{/if}
  <Looks bind:this={looks} small onchoose={choose} />
</div>

<style>
  .menu {
    display: grid;
    gap: 10px;
    padding: 12px;
    border: 1px solid var(--line);
    /* The looks' own 13 px, and the space around them. */
    border-radius: calc(13px + 12px + 1px);
  }

  p {
    margin: 0;
  }
</style>
