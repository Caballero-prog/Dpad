<!--
  What the gamepad's buttons do here: a line at the bottom, only while a gamepad
  is in use (docs/plan.md, "Layout").
-->
<script lang="ts">
  import { navName, pad, type Nav } from './pad.svelte'

  interface Props {
    does: Partial<Record<Nav | 'more', string>>
  }

  let { does }: Props = $props()
</script>

{#if pad.inUse}
  <footer>
    {#each Object.entries(does) as [button, what] (button)}
      <span><b>{navName(button as Nav | 'more')}</b> {what}</span>
    {/each}
  </footer>
{/if}

<style>
  footer {
    flex: none;
    height: 44px;
    display: flex;
    align-items: center;
    justify-content: flex-end;
    gap: 24px;
    padding: 0 32px;
    border-top: 1px solid var(--line);
    background: var(--background);
    color: var(--text-quiet);
    font-size: 14px;
    white-space: nowrap;
  }
</style>
