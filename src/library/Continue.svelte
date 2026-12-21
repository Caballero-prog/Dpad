<!-- "Continue playing": the last game, large at the top of the Library. -->
<script lang="ts">
  import IconFolder from '@tabler/icons-svelte-runes/icons/folder'
  import IconPlay from '@tabler/icons-svelte-runes/icons/player-play-filled'
  import IconSaved from '@tabler/icons-svelte-runes/icons/device-floppy'
  import { clock, day } from '../day'
  import Cover from './Cover.svelte'
  import type { Game } from './library'

  interface Props {
    game: Game
    /** When it was last saved; null if never. */
    saved: number | null
    onplay: () => void
    onfolder: () => void
  }

  let { game, saved, onplay, onfolder }: Props = $props()
</script>

<section class="continue" aria-label="Continue playing">
  <button class="screen" tabindex="-1" aria-label="Continue {game.title}" onclick={onplay}>
    <Cover id={game.id} made={game.cover} />
  </button>
  <div>
    <span class="label">Continue playing</span>
    <h1 data-tip={game.title}>{game.title}</h1>
    <span class="saved">
      <IconSaved size={18} />{saved === null ? 'Not saved yet' : `Game saved ${day(saved, true)} ${clock(saved)}`}
    </span>
    <div class="buttons">
      <button class="button main big" onclick={onplay}><IconPlay size={20} />Play</button>
      <button class="button big folder" onclick={onfolder}><IconFolder size={20} />Open save folder</button>
    </div>
  </div>
</section>

<style>
  .continue {
    --cover-radius: 10px;
    display: flex;
    align-items: center;
    gap: 36px;
    padding: 20px;
    border-radius: calc(var(--cover-radius) + 20px);
    background: var(--surface);
  }

  .continue > div {
    flex: 1;
    min-width: 0;
  }

  .screen {
    --cover-empty: var(--background);
    flex: none;
    width: clamp(200px, 31%, 318px);
    border-radius: var(--cover-radius);
  }

  .label {
    font-size: 13px;
    font-weight: 700;
    letter-spacing: 0.08em;
    line-height: 1;
    text-transform: uppercase;
    color: var(--text-quiet);
  }

  h1 {
    display: -webkit-box;
    -webkit-box-orient: vertical;
    -webkit-line-clamp: 2;
    line-clamp: 2;
    overflow: hidden;
    margin: 8px 0;
    font-size: 32px;
    line-height: 40px;
    font-weight: 700;
    overflow-wrap: anywhere;
  }

  .saved {
    display: flex;
    align-items: center;
    gap: 8px;
    color: var(--text-quiet);
  }

  .buttons {
    display: flex;
    flex-wrap: wrap;
    gap: 12px;
    margin-top: 22px;
  }

  .button.folder {
    background: var(--background);
    font-size: 15px;
    font-weight: 400;
  }

  @media (max-width: 900px) {
    .continue {
      gap: 24px;
    }

    h1 {
      font-size: 24px;
      line-height: 30px;
    }
  }
</style>
