<!--
  The three Screen looks, each with a little scene in that look. Choosing one
  works at once. The same in Settings and in the pause menu, there `small`.
-->
<script lang="ts">
  import { settings, type Look } from './kept.svelte'

  interface Props {
    small?: boolean
    onchoose: (look: Look) => void
  }

  let { small = false, onchoose }: Props = $props()

  const looks: { look: Look; name: string }[] = [
    { look: 'sharp', name: 'Sharp' },
    { look: 'gba', name: 'GBA screen' },
    { look: 'smooth', name: 'Smooth motion' },
  ]

  let group: HTMLElement

  function onkeydown(e: KeyboardEvent) {
    const by = { ArrowLeft: -1, ArrowUp: -1, ArrowRight: 1, ArrowDown: 1 }[e.key]
    // In the pause menu the arrows always work here, also after a click beside.
    if (!by || !(small || group.contains(document.activeElement))) return
    e.preventDefault()
    step(by)
  }

  /** Chooses the next look, or with -1 the one before. */
  export function step(by: number) {
    const at = looks.findIndex(({ look }) => look === settings.look) + by
    if (!looks[at]) return
    onchoose(looks[at].look)
    ;(group.children[at] as HTMLElement).focus()
  }
</script>

<svelte:window {onkeydown} />

{#snippet sun(x: number, opacity = 1)}
  <path class="sun" d="M{x} 4h3v1h1v3h-1v1h-3v-1h-1v-3h1z" {opacity} />
{/snippet}

<div class="looks" class:small role="radiogroup" aria-label="Screen look" bind:this={group}>
  {#each looks as { look, name } (look)}
    <button
      role="radio"
      aria-checked={settings.look === look}
      tabindex={settings.look === look ? 0 : -1}
      onclick={() => onchoose(look)}
    >
      <svg viewBox="0 0 36 24" shape-rendering="crispEdges" aria-hidden="true">
        <g class:pale={look === 'gba'}>
          <rect class="sky" width="36" height="24" />
          {#if look === 'smooth'}
            {@render sun(17, 0.35)}
            {@render sun(20, 0.55)}
          {/if}
          {@render sun(23)}
          <path class="hill" d="M0 24V14h1v1h3v1h5v-1h3v-1h2v-1h2v-1h5v1h3v1h2v1h2v1h5v-1h3v9z" />
          <path class="ground" d="M0 24V20h3v-1h2v-1h7v1h3v1h7v-1h2v-1h7v1h3v1h2v4z" />
        </g>
        {#if look === 'gba'}
          <pattern id="lines" width="1" height="1" patternUnits="userSpaceOnUse">
            <path class="line" d="M.85 0h.15v1h-1v-.15h.85z" />
          </pattern>
          <rect width="36" height="24" fill="url(#lines)" />
        {/if}
      </svg>
      {name}
    </button>
  {/each}
</div>

<style>
  .looks {
    --picture: 6px;
    --space: 10px;
    display: flex;
    gap: 16px;
  }

  button {
    flex: 1;
    min-width: 0;
    display: flex;
    flex-direction: column;
    padding: var(--space);
    border: 1px solid var(--line);
    border-radius: calc(var(--picture) + var(--space) + 1px);
    font-weight: 600;
    text-align: left;
  }

  [aria-checked='true'] {
    border-color: var(--accent);
    box-shadow: inset 0 0 0 2px var(--accent);
  }

  svg {
    display: block;
    width: 100%;
    margin-bottom: 10px;
    border-radius: var(--picture);
  }

  .small {
    --picture: 4px;
    --space: 8px;
    gap: 8px;
  }

  .small button {
    flex: 1 0 auto;
    outline: none;
    font-size: 13px;
    line-height: 18px;
    white-space: nowrap;
  }

  .small svg {
    width: 88px;
    margin-bottom: 4px;
  }

  /* In the handheld's window, or a small one. */
  @media (max-width: 800px) {
    .looks:not(.small) {
      gap: 10px;
      font-size: 14px;
    }
  }

  .sky {
    fill: var(--scene-sky);
  }

  .hill {
    fill: var(--scene-hill);
  }

  .ground {
    fill: var(--scene-ground);
  }

  .sun {
    fill: var(--scene-sun);
  }

  .line {
    fill: var(--grid);
  }
</style>
