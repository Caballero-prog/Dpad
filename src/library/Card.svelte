<!-- One game in the Library: its picture, name, when it was played, More and Play. -->
<script lang="ts">
  import IconMore from '@tabler/icons-svelte-runes/icons/dots'
  import IconPlay from '@tabler/icons-svelte-runes/icons/player-play-filled'
  import { day } from '../day'
  import IconButton from '../IconButton.svelte'
  import Cover from './Cover.svelte'
  import type { Game } from './library'

  interface Props {
    game: Game
    chosen: boolean
    /** Its More menu is open. */
    open: boolean
    onchoose: () => void
    onplay: () => void
    /** Opens the More menu, at the mouse if it was the right button. */
    onmore: (mouse?: { x: number; y: number }) => void
  }

  let { game, chosen, open, onchoose, onplay, onmore }: Props = $props()

  const played = $derived(game.played === null ? 'Not played yet' : `Played ${day(game.played, true)}`)

  function oncontextmenu(e: MouseEvent) {
    e.preventDefault()
    // The keyboard's menu key comes here too.
    const byMouse = (e as PointerEvent).pointerType === 'mouse'
    onmore(byMouse ? { x: e.clientX, y: e.clientY } : undefined)
  }
</script>

<!-- The keys are the Library's. Its buttons need no Tab stop: Enter plays, the menu key opens More. -->
<!-- svelte-ignore a11y_no_noninteractive_tabindex, a11y_no_noninteractive_element_interactions -->
<article class:chosen tabindex={chosen ? 0 : -1} aria-label={game.title} onfocusin={onchoose} {oncontextmenu}>
  <button tabindex="-1" aria-label="Play {game.title}" onclick={onplay}>
    <Cover id={game.id} made={game.cover} />
  </button>
  <h3 data-tip={game.title}>{game.title}</h3>
  <div>
    <span data-tip={played}>{played}</span>
    <IconButton icon={IconMore} name="More for {game.title}" on={open} tabindex={-1} onclick={() => onmore()} />
    <IconButton icon={IconPlay} name="Play {game.title}" tabindex={-1} onclick={onplay} />
  </div>
</article>

<style>
  article {
    --cover-radius: 6px;
    min-width: 0;
    display: flex;
    flex-direction: column;
    gap: 10px;
    padding: 10px;
    border: 1px solid var(--line);
    border-radius: calc(var(--cover-radius) + 10px + 1px);
    outline: none;
    scroll-margin: 24px;
  }

  .chosen {
    border-color: var(--accent);
    /* With the border, a line of 3 px. */
    box-shadow: inset 0 0 0 2px var(--accent);
  }

  button {
    display: block;
    outline: none;
  }

  h3 {
    margin: 0;
    font-size: 16px;
    font-weight: 600;
    line-height: 22px;
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }

  div {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-top: -6px;
  }

  span {
    flex: 1;
    min-width: 0;
    font-size: 14px;
    line-height: 20px;
    color: var(--text-quiet);
    white-space: nowrap;
    overflow: hidden;
    text-overflow: ellipsis;
  }
</style>
