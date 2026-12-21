<!--
  A question over the dimmed window, with two buttons. Enter presses the one
  that has the focus, Escape is `no`.
-->
<script lang="ts">
  import { onMount, type Snippet } from 'svelte'
  import { onNav } from './pad.svelte'

  interface Props {
    title: string
    yes: string
    no: string
    /** `yes` can't simply be undone: `no` is the main button. */
    careful?: boolean
    onyes: () => void
    onno: () => void
    children: Snippet
  }

  let { title, yes, no, careful = false, onyes, onno, children }: Props = $props()

  let dialog: HTMLDialogElement

  function submit(e: SubmitEvent) {
    e.preventDefault()
    onyes()
  }

  onMount(() => {
    dialog.showModal()
    const field = dialog.querySelector('input')
    if (field) field.select()
    else dialog.querySelector<HTMLElement>('.main')?.focus()
    return onNav((nav) => {
      const buttons = [...dialog.querySelectorAll('button')]
      const at = document.activeElement
      if (nav === 'back') onno()
      else if (nav === 'ok') (buttons.find((button) => button === at) ?? buttons[0]).click()
      else if (nav === 'left' || nav === 'up') buttons[0].focus()
      else if (nav === 'right' || nav === 'down') buttons[1].focus()
    })
  })
</script>

<dialog
  class="menu"
  bind:this={dialog}
  aria-label={title}
  oncancel={(e) => {
    e.preventDefault()
    onno()
  }}
>
  <form onsubmit={submit}>
    <h1>{title}</h1>
    {@render children()}
    <div>
      <button type="submit" class="button" class:main={!careful}>{yes}</button>
      <button type="button" class="button" class:main={careful} onclick={onno}>{no}</button>
    </div>
  </form>
</dialog>

<style>
  dialog {
    width: 420px;
    padding: 24px;
    border: 0;
    color: var(--text);
  }

  dialog::backdrop {
    background: var(--veil);
  }

  form {
    display: grid;
    gap: 14px;
  }

  div {
    display: flex;
    gap: 8px;
    margin-top: 6px;
  }
</style>
