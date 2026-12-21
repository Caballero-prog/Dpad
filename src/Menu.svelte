<!--
  A menu: the pause menu, and `small` More on a game (docs/plan.md, "Layout";
  docs/sketches). One row is always chosen: it has the focus.
-->
<script lang="ts">
  import { onMount, type Component } from 'svelte'
  import { onNav } from './pad.svelte'

  interface Props {
    items: {
      name: string
      icon: Component<{ size?: number | string }>
      /** Does the same without the menu. */
      key?: string
      disabled?: boolean
      run: () => void
    }[]
    label: string
    small?: boolean
    onclose: () => void
  }

  let { items, label, small = false, onclose }: Props = $props()

  let chosen = $state(0)
  let menu: HTMLElement

  function choose(index: number) {
    chosen = index
    ;(menu.children[index] as HTMLElement).focus()
  }

  function step(by: number) {
    let to = chosen
    do to = (to + by + items.length) % items.length
    while (items[to].disabled)
    choose(to)
  }

  // On the window, so the keys still work after a click beside the menu.
  function onkeydown(e: KeyboardEvent) {
    if (e.key === 'ArrowUp') step(-1)
    else if (e.key === 'ArrowDown') step(1)
    else if (e.key === 'Escape' && !e.repeat) onclose()
    else if (e.key === 'Enter' && !e.repeat) items[chosen].run()
    else if (e.key !== 'Enter' && e.key !== 'Tab') return
    e.preventDefault()
  }

  /** The mouse chooses only when it really moves, not when a row appears under it. */
  function onpointermove(e: PointerEvent, index: number) {
    if ((e.movementX || e.movementY) && index !== chosen) choose(index)
  }

  onMount(() => {
    choose(0)
    return onNav((nav) => {
      if (nav === 'up') step(-1)
      if (nav === 'down') step(1)
      if (nav === 'ok') items[chosen].run()
      if (nav === 'back') onclose()
    })
  })
</script>

<svelte:window {onkeydown} />

<div class="menu" class:small role="menu" aria-label={label} bind:this={menu}>
  {#each items as { name, icon: Icon, key, disabled, run }, i (name)}
    <button
      role="menuitem"
      class:chosen={i === chosen}
      {disabled}
      tabindex={i === chosen ? 0 : -1}
      onpointermove={(e) => onpointermove(e, i)}
      onclick={run}
    >
      <Icon size={small ? 18 : 22} />
      <span>{name}</span>
      {#if key}<kbd>{key}</kbd>{/if}
    </button>
  {/each}
</div>

<style>
  .menu {
    display: flex;
    flex-direction: column;
    gap: 2px;
    width: 340px;
    padding: 10px;
    border-radius: calc(8px + 10px);
  }

  button {
    height: 52px;
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 0 16px;
    border-radius: 8px;
    font-size: 17px;
    text-align: left;
    outline: none;
  }

  span {
    flex: 1;
  }

  kbd {
    font: inherit;
    font-size: 13px;
    color: var(--text-quiet);
  }

  .chosen {
    background: var(--accent);
    color: var(--on-accent);
    font-weight: 600;
  }

  .chosen kbd {
    color: inherit;
  }

  :disabled {
    opacity: 0.5;
  }

  .small {
    gap: 0;
    width: 260px;
    padding: 7px;
    border: 1px solid var(--outline);
    border-radius: calc(8px + 7px + 1px);
  }

  .small button {
    height: 44px;
    gap: 12px;
    padding: 0 12px;
    font-size: 15px;
  }

  .small .chosen {
    background: var(--control);
    color: inherit;
  }
</style>
