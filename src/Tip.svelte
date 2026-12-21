<!--
  The hint under what the mouse rests on, in place of Windows' own: its name
  (`data-tip`) and the key that does the same (`data-key`). One for the whole app.
-->
<script lang="ts">
  import { tick } from 'svelte'

  let tip = $state.raw<{ text: string; key?: string } | null>(null)
  let box = $state<HTMLElement>()
  let over: HTMLElement | null = null
  let waiting: ReturnType<typeof setTimeout>

  function hide() {
    clearTimeout(waiting)
    tip = null
  }

  async function show(element: HTMLElement) {
    const { tip: text, key } = element.dataset
    if (!text || !element.isConnected) return
    // A name that is there in full needs no hint.
    const cut = element.scrollWidth > element.clientWidth || element.scrollHeight > element.clientHeight
    if (!cut && element.textContent?.trim() === text) return
    tip = { text, key }
    await tick()
    if (!box) return
    const at = element.getBoundingClientRect()
    const { width, height } = box.getBoundingClientRect()
    const left = at.left + (at.width - width) / 2
    box.style.left = `${Math.max(8, Math.min(left, innerWidth - width - 8))}px`
    // Above if there is no room below.
    box.style.top = `${at.bottom + 8 + height > innerHeight ? at.top - 8 - height : at.bottom + 8}px`
  }

  function onpointerover(e: PointerEvent) {
    const element = (e.target as Element).closest<HTMLElement>('[data-tip]')
    if (element === over) return
    over = element
    hide()
    if (element) waiting = setTimeout(() => show(element), 500)
  }
</script>

<svelte:window {onpointerover} onpointerdown={hide} onkeydown={hide} onblur={hide} onwheel={hide} />
<svelte:document onpointerleave={() => ((over = null), hide())} />

{#if tip}
  <!-- Screen readers have the names from the buttons themselves. -->
  <div aria-hidden="true" bind:this={box}>
    {tip.text}{#if tip.key}<kbd>{tip.key}</kbd>{/if}
  </div>
{/if}

<style>
  div {
    position: fixed;
    z-index: 1;
    display: flex;
    gap: 8px;
    max-width: calc(100vw - 16px);
    padding: 6px 12px;
    border-radius: 8px;
    background: var(--set);
    color: var(--on-set);
    font-size: 13px;
    line-height: 18px;
    pointer-events: none;
    animation: show 100ms;
  }

  kbd {
    font: inherit;
    color: var(--on-set-quiet);
  }

  @keyframes show {
    from {
      opacity: 0;
    }
  }

  @media (prefers-reduced-motion: reduce) {
    div {
      animation: none;
    }
  }
</style>
