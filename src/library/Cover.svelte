<!--
  A game's cover: the picture from when it was last left, or one the user chose;
  a box with an icon without either.
-->
<script lang="ts">
  import IconPicture from '@tabler/icons-svelte-runes/icons/photo'
  import { loadCover } from './library'

  interface Props {
    id: string
    /** When the picture was made; null without one. */
    made: number | null
  }

  let { id, made }: Props = $props()

  let picture = $state('')
  /** The picture can't be shown. */
  let broken = $state(false)

  // The list is read again often; only a new value here loads the picture again.
  const game = $derived(id)
  const version = $derived(made)

  $effect(() => {
    if (version === null) return
    let url = ''
    let gone = false
    broken = false
    loadCover(game).then(
      (png) => {
        if (!gone) picture = url = URL.createObjectURL(new Blob([png]))
      },
      () => (broken = true),
    )
    return () => {
      gone = true
      picture = ''
      URL.revokeObjectURL(url)
    }
  })
</script>

<span class="cover">
  {#if made !== null && !broken}
    <img src={picture || undefined} alt="" draggable="false" onerror={() => (broken = true)} />
  {:else}
    <IconPicture size={36} stroke={1.75} />
  {/if}
</span>

<style>
  .cover {
    display: grid;
    place-items: center;
    aspect-ratio: 3 / 2;
    border-radius: var(--cover-radius);
    overflow: hidden;
    background: var(--cover-empty, var(--surface));
    color: var(--outline);
  }

  img {
    display: block;
    width: 100%;
    height: 100%;
    object-fit: cover;
  }
</style>
