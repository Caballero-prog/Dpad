<!-- A round button with only an icon; pointing at it shows its name and key. -->
<script lang="ts">
  import type { Component } from 'svelte'
  import type { Attachment } from 'svelte/attachments'

  interface Props {
    icon: Component<{ size?: number | string }>
    name: string
    /** The key that does the same. */
    key?: string
    /** What it opens is open. */
    on?: boolean
    onclick: () => void
    /** For the element itself, e.g. to give it the focus. */
    attach?: Attachment<HTMLButtonElement>
    tabindex?: number
  }

  let { icon: Icon, name, key, on = false, onclick, attach, tabindex }: Props = $props()
</script>

<button
  class="icon-button"
  class:on
  {tabindex}
  data-tip={name}
  data-key={key}
  aria-label={name}
  {onclick}
  {@attach attach}
>
  <Icon size="52%" />
</button>

<style>
  /* The bar makes it smaller in a narrow window (--round). */
  button {
    flex: none;
    width: var(--round, 42px);
    height: var(--round, 42px);
    display: grid;
    place-items: center;
    border-radius: 50%;
    background: var(--control);
    color: var(--icon);
  }

  button:hover {
    background: var(--control-hover);
  }

  .on,
  .on:hover {
    background: var(--set);
    color: var(--on-set);
  }
</style>
