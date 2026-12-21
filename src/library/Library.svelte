<!--
  The Library (docs/plan.md, "Layout"; docs/sketches): the last game large at
  the top, then all of them. One game is always chosen.
-->
<script lang="ts">
  import IconCover from '@tabler/icons-svelte-runes/icons/photo'
  import IconDelete from '@tabler/icons-svelte-runes/icons/trash'
  import IconFile from '@tabler/icons-svelte-runes/icons/file-search'
  import IconFolder from '@tabler/icons-svelte-runes/icons/folder'
  import IconEarlier from '@tabler/icons-svelte-runes/icons/history'
  import IconFullScreen from '@tabler/icons-svelte-runes/icons/maximize'
  import IconLeave from '@tabler/icons-svelte-runes/icons/minimize'
  import IconOwnPicture from '@tabler/icons-svelte-runes/icons/arrow-back-up'
  import IconPlay from '@tabler/icons-svelte-runes/icons/player-play-filled'
  import IconRename from '@tabler/icons-svelte-runes/icons/pencil'
  import IconSearch from '@tabler/icons-svelte-runes/icons/search'
  import IconUpdate from '@tabler/icons-svelte-runes/icons/download'
  import IconSettings from '@tabler/icons-svelte-runes/icons/adjustments-horizontal'
  import IconSort from '@tabler/icons-svelte-runes/icons/arrows-sort'
  import { getCurrentWebview } from '@tauri-apps/api/webview'
  import { onMount, tick } from 'svelte'
  import type { Attachment } from 'svelte/attachments'
  import Bar from '../Bar.svelte'
  import Dialog from '../Dialog.svelte'
  import Hints from '../Hints.svelte'
  import IconButton from '../IconButton.svelte'
  import Logo from '../Logo.svelte'
  import Menu from '../Menu.svelte'
  import { moreButton, onNav, type Nav } from '../pad.svelte'
  import { findUpdate, installUpdate, setSort, settings } from '../settings/kept.svelte'
  import { frame, toggleFullScreen } from '../window.svelte'
  import Card from './Card.svelte'
  import Continue from './Continue.svelte'
  import { clock, day } from '../day'
  import {
    deleteSave,
    earlierSaves,
    lastSaved,
    loadGames,
    move,
    openSaveFolder,
    pickCover,
    pickFolder,
    renameGame,
    resetCover,
    restoreSave,
    showGameFile,
    useFolder,
    type Direction,
    type Earlier,
    type Game,
  } from './library'

  interface Props {
    onsettings: () => void
    /** Opens a game; fails with a sentence to show. */
    onplay: (game: Game) => Promise<void>
    /** The games and their covers are drawn. */
    onready: () => void
  }

  let { onsettings, onplay, onready }: Props = $props()

  /** By name. undefined: not read yet; null: no folder chosen. */
  let games = $state.raw<Game[] | null>()
  /** When the last game played was saved; null if never. */
  let saved = $state<number | null>(null)
  let problem = $state('')
  let chosenId = $state('')
  let query = $state('')
  let dropping = $state(false)
  /** The game whose More menu is open, whether it has a save, its earlier saves, whether the
      menu shows those, and where it goes. */
  let more = $state.raw<{
    game: Game
    hasSave: boolean
    earlier: Earlier[]
    showEarlier: boolean
    place: Attachment<HTMLElement>
  } | null>(null)
  let asking = $state.raw<
    { what: 'rename' | 'delete'; game: Game } | { what: 'restore'; game: Game; earlier: Earlier } | null
  >(null)
  let newName = $state('')
  /** A newer Dpad, e.g. "1.3.0"; null if none. */
  let update = $state<string | null>(null)
  let updating = $state(false)

  let main: HTMLElement
  let grid = $state<HTMLElement>()
  let searchBox = $state<HTMLInputElement>()

  /** The last one played. */
  const last = $derived(
    (games ?? []).reduce<Game | null>((last, g) => (g.played !== null && g.played > (last?.played ?? 0) ? g : last), null),
  )
  const shown = $derived.by(() => {
    const words = query.toLowerCase().split(/\s+/).filter(Boolean)
    const found = (games ?? []).filter((g) => words.every((w) => g.title.toLowerCase().includes(w)))
    // Those never played stay in order, after the rest.
    return settings.sort === 'name' ? found : found.sort((a, b) => (b.played ?? 0) - (a.played ?? 0))
  })
  /** The chosen game's place; the first one if it isn't shown. */
  const chosen = $derived(Math.max(shown.findIndex((g) => g.id === chosenId), 0))

  /** Goes up with each new folder or problem, so an older answer is not used. */
  let changes = 0

  async function load() {
    const before = changes
    let found: Game[] | null | undefined
    let error = ''
    try {
      found = await loadGames()
    } catch (e) {
      error = String(e)
    }
    if (before !== changes) return
    games = found ?? (error ? [] : null)
    problem = error
    const game = last
    if (!game) return
    const time = await lastSaved(game.id).catch(() => null)
    if (last?.id === game.id) saved = time
  }

  /** Waits for the covers, but no longer than a second. */
  async function coversLoaded() {
    await tick()
    const covers = [...main.querySelectorAll('img')].filter((img) => !img.naturalWidth)
    const loaded = covers.map((img) => new Promise((done) => img.addEventListener('load', done)))
    await Promise.race([Promise.all(loaded), new Promise((done) => setTimeout(done, 1000))])
  }

  function show(e: unknown) {
    changes++
    problem = String(e)
  }

  async function changeFolder(ask: Promise<Game[] | null>) {
    try {
      if (!(await ask)) return
      chosenId = ''
      query = ''
      changes++
      await load()
    } catch (e) {
      show(e)
    }
  }

  /** Does something to a game and reads the games again. */
  async function change(action: Promise<unknown>) {
    try {
      await action
      changes++
      await load()
    } catch (e) {
      show(e)
    }
  }

  async function focusChosen() {
    await tick()
    grid?.querySelector<HTMLElement>('.chosen')?.focus()
  }

  function choose(index: number) {
    chosenId = shown[index].id
    focusChosen()
  }

  const play = (game: Game) => onplay(game).catch(show)
  const openFolder = (game: Game) => openSaveFolder(game.id).catch(show)

  /** Opens the More menu of a game: at the mouse, or at its button. */
  async function openMore(game: Game, mouse?: { x: number; y: number }) {
    chosenId = game.id
    const [saved, earlier] = await Promise.all([
      lastSaved(game.id).catch(() => null),
      earlierSaves(game.id).catch(() => []),
    ])
    const hasSave = saved !== null
    const button = grid?.querySelector('.chosen .icon-button')?.getBoundingClientRect()
    if (!button) return
    const at = mouse ?? { x: button.left, y: button.bottom + 4 }
    /** Below; above if there is no room; always inside the window. */
    const place: Attachment<HTMLElement> = (element) => {
      const { width, height } = element.getBoundingClientRect()
      const above = (mouse ? at.y : button.top - 4) - height
      const top = at.y + height > innerHeight - 8 ? above : at.y
      element.style.left = `${Math.min(at.x, innerWidth - width - 8)}px`
      element.style.top = `${Math.max(top, 8)}px`
    }
    more = { game, hasSave, earlier, showEarlier: false, place }
  }

  function closeMore() {
    more = null
    focusChosen()
  }

  function ask(what: 'rename' | 'delete', game: Game) {
    newName = game.title
    asking = { what, game }
  }

  /** "Today 21:14". */
  function when(time: number) {
    const then = day(time)
    return `${then[0].toUpperCase()}${then.slice(1)} ${clock(time)}`
  }

  function closeDialog() {
    asking = null
    focusChosen()
  }

  function rename(game: Game) {
    closeDialog()
    change(renameGame(game.id, newName))
  }

  function remove(game: Game) {
    closeDialog()
    change(deleteSave(game.id))
  }

  function restore(game: Game, earlier: Earlier) {
    closeDialog()
    change(restoreSave(game.id, earlier.name))
  }

  const items = $derived.by(() => {
    if (!more) return []
    const { game, hasSave, earlier, showEarlier } = more
    if (showEarlier) {
      // Two in the same minute get a number, so each name is its own.
      const seen = new Map<string, number>()
      return earlier.map((one) => {
        const name = when(one.time)
        const count = (seen.get(name) ?? 0) + 1
        seen.set(name, count)
        return {
          name: count > 1 ? `${name} (${count})` : name,
          icon: IconEarlier,
          run: () => {
            closeMore()
            asking = { what: 'restore', game, earlier: one }
          },
        }
      })
    }
    const all = [
      { name: 'Play', icon: IconPlay, key: 'Enter', run: () => play(game) },
      { name: 'Rename', icon: IconRename, key: 'F2', run: () => ask('rename', game) },
      { name: 'Change cover', icon: IconCover, run: () => change(pickCover(game.id)) },
      ...(game.own_cover
        ? [{ name: 'Use picture from game', icon: IconOwnPicture, run: () => change(resetCover(game.id)) }]
        : []),
      { name: 'Open save folder', icon: IconFolder, run: () => openFolder(game) },
      { name: 'Show game file', icon: IconFile, run: () => showGameFile(game.id).catch(show) },
      { name: 'Delete save', icon: IconDelete, disabled: !hasSave, run: () => ask('delete', game) },
    ]
    const toEarlier = {
      name: 'Earlier saves…',
      icon: IconEarlier,
      disabled: !earlier.length,
      run: () => more && (more = { ...more, showEarlier: true }),
    }
    return [...all.slice(0, -1).map(closing), toEarlier, closing(all[all.length - 1])]
  })

  /** The item, closing the menu first. */
  function closing<T extends { run: () => void }>(item: T): T {
    return {
      ...item,
      run: () => {
        closeMore()
        item.run()
      },
    }
  }

  async function install() {
    updating = true
    try {
      await installUpdate()
    } catch (e) {
      updating = false
      show(e)
    }
  }

  const changeOrder = () => setSort(settings.sort === 'name' ? 'played' : 'name').catch(show)

  /** Moves the choice, or between the buttons above the games, row by row. */
  function go(direction: Direction) {
    const rows = ['header .icon-button', '.continue .button', '.tools button']
      .map((buttons) => [...main.querySelectorAll<HTMLElement>(buttons)])
      .filter((row) => row.length)
    const row = rows.findIndex((row) => row.includes(document.activeElement as HTMLElement))
    if (row >= 0) {
      const at = rows[row].indexOf(document.activeElement as HTMLElement)
      if (direction === 'left') rows[row][at - 1]?.focus()
      else if (direction === 'right') rows[row][at + 1]?.focus()
      else if (direction === 'up') rows[row - 1]?.[0].focus()
      else if (rows[row + 1]) rows[row + 1][0].focus()
      else if (shown.length) choose(chosen)
      return
    }
    if (!grid) return
    const columns = getComputedStyle(grid).gridTemplateColumns.split(' ').length
    if (direction === 'up' && chosen < columns) rows[rows.length - 1][0].focus()
    else choose(move(chosen, direction, columns, shown.length))
  }

  function clearSearch() {
    query = ''
    focusChosen()
  }

  /** The focus is on one of the buttons above the games. */
  const onButton = () => {
    const at = document.activeElement
    return at instanceof HTMLButtonElement && !grid?.contains(at) ? at : null
  }

  function padPressed(nav: Nav | undefined, button: string) {
    if (more || asking) return // they have their own
    if (!games?.length) {
      if (nav === 'ok' && games !== undefined) changeFolder(pickFolder())
      return
    }
    if (nav === 'menu') onsettings()
    else if (nav === 'back') {
      if (query) clearSearch()
    } else if (nav === 'ok') {
      const at = onButton()
      if (at) at.click()
      else if (shown.length) play(shown[chosen])
    } else if (nav) go(nav)
    else if (button === moreButton && shown.length && !onButton()) openMore(shown[chosen])
  }

  function onkeydown(e: KeyboardEvent) {
    if (!games?.length || more || asking) return
    if (e.ctrlKey && e.key.toLowerCase() === 'f') {
      e.preventDefault()
      searchBox?.select()
      return
    }
    if (e.key === 'Escape' && (query || e.target === searchBox)) {
      clearSearch()
      return
    }
    if (e.key === 'F2' && shown.length) {
      e.preventDefault()
      ask('rename', shown[chosen])
      return
    }
    if (e.key === 'Enter') {
      // On a button above the games, Enter presses that.
      if (onButton()) return
      e.preventDefault()
      if (!e.repeat && shown.length) play(shown[chosen])
      return
    }
    if (!e.key.startsWith('Arrow') || e.ctrlKey || e.altKey || e.shiftKey) return
    const direction = e.key.slice(5).toLowerCase() as Direction
    if (e.target === searchBox) {
      // Left and right move in the text; down goes to the games.
      if (direction !== 'down') return
      e.preventDefault()
      if (shown.length) choose(chosen)
      return
    }
    e.preventDefault()
    go(direction)
  }

  onMount(() => {
    load().then(coversLoaded).then(onready)
    findUpdate().then((version) => (update = version))
    const drops = getCurrentWebview().onDragDropEvent(({ payload }) => {
      dropping = payload.type === 'enter' || payload.type === 'over'
      if (payload.type === 'drop' && payload.paths.length) changeFolder(useFolder(payload.paths[0]))
    })
    const padStop = onNav(padPressed)
    return () => {
      padStop()
      drops.then((stop) => stop())
    }
  })
</script>

<!-- Coming back to Dpad looks again, so a game just copied in shows up. -->
<svelte:window {onkeydown} onfocus={load} onresize={() => (more = null)} />

<main class:dropping bind:this={main}>
  <Bar>
    <h1><Logo /></h1>
    {#if update}
      <button class="button main update" disabled={updating} onclick={install}>
        <IconUpdate size={18} />{updating ? 'Updating…' : `Update to ${update}`}
      </button>
    {/if}
    {#if games?.length}
      <IconButton
        icon={frame.fullScreen ? IconLeave : IconFullScreen}
        name={frame.fullScreen ? 'Leave full screen' : 'Full screen'}
        key="F11"
        onclick={toggleFullScreen}
      />
    {/if}
    <IconButton icon={IconSettings} name="Settings" onclick={onsettings} />
  </Bar>
  {#if games?.length}
    {#if problem}<p class="problem" role="alert">{problem}</p>{/if}
    <div class="scroll">
      {#if last}
        {@const game = last}
        <Continue {game} {saved} onplay={() => play(game)} onfolder={() => openFolder(game)} />
      {/if}
      <div class="tools">
        <h2>All games</h2>
        <span class="count">{shown.length} {shown.length === 1 ? 'game' : 'games'}</span>
        <label data-tip="Search" data-key="Ctrl+F">
          <IconSearch size={20} />
          <input
            bind:this={searchBox}
            bind:value={query}
            type="text"
            aria-label="Search games"
            placeholder="Search"
            spellcheck="false"
          />
        </label>
        <button class="button" data-tip="Change the order" onclick={changeOrder}>
          <IconSort size={20} />{settings.sort === 'name' ? 'A–Z' : 'Last played'}
        </button>
      </div>
      {#if shown.length}
        <div class="grid" role="group" aria-label="Games" bind:this={grid}>
          {#each shown as game, i (game.id)}
            <Card
              {game}
              chosen={i === chosen}
              open={more?.game.id === game.id}
              onchoose={() => (chosenId = game.id)}
              onplay={() => play(game)}
              onmore={(mouse) => openMore(game, mouse)}
            />
          {/each}
        </div>
      {:else}
        <p class="none">No game has “{query.trim()}” in its name.</p>
      {/if}
    </div>
  {:else if games !== undefined}
    <div class="start">
      <span class="picture"><IconFolder size={44} stroke={1.5} /></span>
      <h1>{games ? 'No games here' : 'Where are your games?'}</h1>
      <p role="alert">
        {#if problem}
          {problem}
        {:else if games}
          There are no .gba files in this folder.<br />Choose another one, or drag it into this window.
        {:else}
          Choose the folder with your .gba files,<br />or drag it into this window.
        {/if}
      </p>
      <button class="button main big" onclick={() => changeFolder(pickFolder())}>
        <IconFolder size={20} />Choose games folder
      </button>
    </div>
  {/if}
  {#if games?.length}
    <Hints does={{ ok: 'Play', more: 'More', ...(query && { back: 'Clear search' }), menu: 'Settings' }} />
  {:else if games !== undefined}
    <Hints does={{ ok: 'Choose games folder' }} />
  {/if}
</main>

{#if more}
  <!-- A click anywhere else only closes the menu. -->
  <div
    class="behind"
    onpointerdown={closeMore}
    oncontextmenu={(e) => e.preventDefault()}
    role="presentation"
  ></div>
  {#key more.showEarlier}
    <div class="more" {@attach more.place}>
      <Menu
        {items}
        label={more.showEarlier ? `Earlier saves of ${more.game.title}` : `More for ${more.game.title}`}
        small
        onclose={closeMore}
      />
    </div>
  {/key}
{/if}

{#if asking}
  {@const { what, game } = asking}
  {#if what === 'rename'}
    <Dialog title="Rename" yes="Rename" no="Cancel" onyes={() => rename(game)} onno={closeDialog}>
      <p>Only the name Dpad shows. The file keeps its own; leave this empty to go back to that.</p>
      <input class="name" type="text" aria-label="Name" bind:value={newName} placeholder={game.file_title} spellcheck="false" />
    </Dialog>
  {:else if what === 'restore'}
    {@const earlier = asking.earlier}
    <Dialog title="Go back to this save?" yes="Go back" no="Cancel" onyes={() => restore(game, earlier)} onno={closeDialog}>
      <p>
        {game.title} goes back to how it was saved {day(earlier.time, true)} at {clock(earlier.time)}. The save it has now
        is kept in Earlier saves, so you can come back to it.
      </p>
    </Dialog>
  {:else}
    <Dialog title="Delete this save?" yes="Delete save" no="Keep it" careful onyes={() => remove(game)} onno={closeDialog}>
      <p>{game.title} then starts from the beginning. The save goes to the Recycle Bin. Your save states stay.</p>
    </Dialog>
  {/if}
{/if}

<style>
  main {
    height: 100%;
    display: flex;
    flex-direction: column;
  }

  .dropping {
    outline: 3px solid var(--set);
    outline-offset: -3px;
  }

  .update {
    height: 34px;
    padding: 0 14px;
    margin-right: 8px;
  }

  h1 {
    flex: 1;
    margin: 0 0 0 12px;
    font-size: 22px;
  }

  p {
    margin: 0;
    overflow-wrap: anywhere;
  }

  .problem {
    padding: 16px 32px 0;
  }

  .scroll {
    flex: 1;
    min-height: 0;
    display: flex;
    flex-direction: column;
    gap: 28px;
    overflow-y: auto;
    /* Nothing moves when a search needs no scrollbar. */
    scrollbar-gutter: stable;
    padding: 28px 32px;
  }

  .scroll > :global(*) {
    flex: none;
  }

  .tools {
    display: flex;
    align-items: center;
    gap: 12px;
  }

  h2 {
    margin: 0;
    font-size: 22px;
    font-weight: 600;
    white-space: nowrap;
  }

  .count {
    flex: 1;
    padding-top: 5px;
    color: var(--text-quiet);
    white-space: nowrap;
  }

  label {
    flex: 0 1 240px;
    min-width: 0;
    height: 42px;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 0 16px;
    border: 1px solid var(--outline);
    border-radius: 99px;
    color: var(--text-quiet);
  }

  label:focus-within {
    outline: 2px solid var(--set);
  }

  label > :global(svg) {
    flex: none;
  }

  input {
    border: 0;
    background: none;
    color: var(--text);
    font: inherit;
  }

  label input {
    flex: 1;
    min-width: 0;
    padding: 0;
    outline: none;
  }

  input::placeholder {
    color: var(--text-quiet);
    opacity: 1;
  }

  .grid {
    display: grid;
    grid-template-columns: repeat(auto-fill, minmax(250px, 1fr));
    gap: 20px;
  }

  .tools .button {
    font-weight: 400;
  }

  .none {
    padding: 40px 0;
    font-size: 17px;
    text-align: center;
  }

  .start {
    flex: 1;
    display: grid;
    place-content: center;
    justify-items: center;
    gap: 20px;
    padding: 32px;
    text-align: center;
  }

  .picture {
    width: 96px;
    height: 96px;
    display: grid;
    place-items: center;
    border-radius: 50%;
    background: var(--control);
    color: var(--icon);
  }

  .start h1 {
    margin: 4px 0 0;
    font-size: 32px;
    line-height: 1.3;
  }

  .start p {
    max-width: 440px;
    font-size: 17px;
    line-height: 26px;
    color: var(--text-quiet);
  }

  .start .button {
    margin-top: 8px;
  }

  .behind {
    position: fixed;
    inset: 0;
  }

  .more {
    position: fixed;
    width: 260px;
  }

  .name {
    width: 100%;
    height: 42px;
    padding: 0 14px;
    border: 1px solid var(--outline);
    border-radius: 10px;
  }
</style>
