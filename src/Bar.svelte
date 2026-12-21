<!--
  The bar at the top of every screen: the screen's own part, then the window's
  buttons. It takes the place of Windows' title bar.
-->
<script lang="ts">
  import IconClose from '@tabler/icons-svelte-runes/icons/x'
  import IconMaximise from '@tabler/icons-svelte-runes/icons/square'
  import IconMinimise from '@tabler/icons-svelte-runes/icons/minus'
  import IconRestore from '@tabler/icons-svelte-runes/icons/squares'
  import type { Snippet } from 'svelte'
  import { barHeight, close, drags, frame, isCompact, minimise, toggleMaximise } from './window.svelte'

  interface Props {
    /** Over a game, whose window is never maximised. */
    inGame?: boolean
    children?: Snippet
  }

  let { inGame = false, children }: Props = $props()

  let width = $state(innerWidth)
  const compact = $derived(isCompact(width))
  const size = $derived(compact ? 16 : 18)
</script>

<svelte:window bind:innerWidth={width} />

<header class:compact style:height="{barHeight(width)}px" {@attach drags(!inGame)}>
  {@render children?.()}
  <!-- In full screen the way out is the Full screen button. -->
  {#if !frame.fullScreen}
    <div class="window">
      <button tabindex="-1" data-tip="Minimise" aria-label="Minimise" onclick={minimise}><IconMinimise {size} /></button>
      {#if !inGame}
        {@const Icon = frame.maximised ? IconRestore : IconMaximise}
        {@const name = frame.maximised ? 'Restore' : 'Maximise'}
        <button tabindex="-1" data-tip={name} aria-label={name} onclick={toggleMaximise}><Icon size={16} /></button>
      {/if}
      <button tabindex="-1" data-tip="Close" aria-label="Close" onclick={close}><IconClose {size} /></button>
    </div>
  {/if}
</header>

<style>
  header {
    --round: 42px;
    flex: none;
    display: flex;
    align-items: center;
    gap: 8px;
    padding: 0 12px;
    border-bottom: 1px solid var(--line);
    background: var(--background);
  }

  .compact {
    --round: 34px;
    --name: 15px;
    gap: 6px;
    padding: 0 8px;
  }

  .window {
    display: flex;
    gap: 8px;
    margin-left: auto;
    color: var(--icon);
  }

  .compact .window {
    gap: 2px;
  }

  /* A line between the screen's own buttons and the window's. */
  :global(.icon-button) + .window::before {
    content: '';
    width: 1px;
    height: 24px;
    margin: auto 2px;
    background: var(--line);
  }

  button {
    width: 32px;
    height: 32px;
    display: grid;
    place-items: center;
    border-radius: 8px;
  }

  .compact button {
    width: 28px;
    height: 28px;
  }

  button:hover {
    background: var(--control);
  }
</style>
