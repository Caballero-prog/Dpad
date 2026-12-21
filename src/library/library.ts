import { invoke } from '@tauri-apps/api/core'

/** One game (src-tauri/src/library.rs). */
export interface Game {
  id: string
  title: string
  /** The title it has without a name from the user. */
  file_title: string
  /** When its cover was made; null without one. */
  cover: number | null
  /** The cover is a picture the user chose. */
  own_cover: boolean
  /** When it was last played; null if never. */
  played: number | null
}

// Each fails with a sentence to show.

/** The games, by name; null if no folder is chosen yet. */
export const loadGames = () => invoke<Game[] | null>('library')
/** Asks for a folder; null if cancelled. */
export const pickFolder = () => invoke<Game[] | null>('pick_folder')
export const useFolder = (folder: string) => invoke<Game[]>('use_folder', { folder })
/** Shows the games folder in Explorer. */
export const openGamesFolder = () => invoke('open_games_folder')

/** A game's cover: a picture file. */
export const loadCover = (id: string) => invoke<ArrayBuffer>('cover', { id })
/** Asks for a picture to be the cover. */
export const pickCover = (id: string) => invoke('pick_cover', { id })
/** Goes back to the picture from the game. */
export const resetCover = (id: string) => invoke('reset_cover', { id })

/** Changes only the name shown; an empty one is the file's again. */
export const renameGame = (id: string, name: string) => invoke('rename_game', { id, name })
/** When the game was last saved, in milliseconds since 1970; null if never. */
export const lastSaved = (id: string) => invoke<number | null>('saved', { id })
export const openSaveFolder = (id: string) => invoke('open_save_folder', { id })
export const showGameFile = (id: string) => invoke('show_game_file', { id })
/** Moves the save to the Recycle Bin. */
export const deleteSave = (id: string) => invoke('delete_save', { id })

/** A save as it was before a play (src-tauri/src/backups.rs). */
export interface Earlier {
  name: string
  /** When the game wrote it, in milliseconds since 1970. */
  time: number
}

/** The game's earlier saves, newest first. */
export const earlierSaves = (id: string) => invoke<Earlier[]>('earlier_saves', { id })
/** Makes an earlier save the game's save; the one it replaces is kept too. */
export const restoreSave = (id: string, name: string) => invoke('restore_save', { id, name })

export type Direction = 'up' | 'down' | 'left' | 'right'

/** Where a move goes from game `from`, in a grid of `count` games. */
export function move(from: number, direction: Direction, columns: number, count: number): number {
  switch (direction) {
    case 'left':
      return Math.max(from - 1, 0)
    case 'right':
      return Math.min(from + 1, count - 1)
    case 'up':
      return from < columns ? from : from - columns
    case 'down': {
      const lastRow = Math.floor((count - 1) / columns)
      // Above a gap in the last row: go to its last game.
      return Math.floor(from / columns) === lastRow ? from : Math.min(from + columns, count - 1)
    }
  }
}
