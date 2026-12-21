import { invoke, type Channel } from '@tauri-apps/api/core'

// The commands in src-tauri/src/game.rs and window.rs.

export type Problem =
  | { kind: 'unsaved'; message: string }
  | { kind: 'crashed' }
  /** The link has ended, and why; the game goes on alone. */
  | { kind: 'unlinked'; message: string }
/** What a game sends: a frame (240×160, RGBA), that it was saved just now,
    that the other player of a link has paused or gone on, or what is wrong. */
export type Output = ArrayBuffer | { kind: 'saved' } | { kind: 'theyPaused'; message: boolean } | Problem

/** Opens a game, paused, and tells when it was last saved, in milliseconds
    since 1970; fails with a sentence to show. */
export const openGame = (id: string, screen: Channel<Output>) => invoke<number | null>('open_game', { id, screen })
/** Saves and leaves the game; fails with a `Problem`, unless `anyway`. */
export const closeGame = (anyway: boolean) => invoke('close_game', { anyway })
export const setButtons = (held: number) => invoke('set_buttons', { held })
export const setPaused = (paused: boolean) => invoke('set_paused', { paused })
/** How many times as fast as a GBA the game runs, 1 to 4; its sound speeds up too. */
export const setSpeed = (speed: number) => invoke('set_speed', { speed })
/** Makes the window fit the bar and the handheld. */
export const fitWindow = () => invoke('fit_window')
/** Afterwards the window is as it should be for the Library or the handheld. */
export const setFullScreen = (on: boolean) => invoke('set_full_screen', { on })

// The link cable to another PC (src-tauri/src/link.rs). These fail with a
// sentence to show.

/** Another Dpad waiting for someone to link with. */
export interface Waiting {
  address: string
  /** The PC's name. */
  name: string
  /** Its game. */
  title: string
}

/** This PC's name, as the other one sees it. */
/** Waits for another Dpad to join, links, and tells its game; fails with ''
    after `linkCancel`. */
export const linkHost = () => invoke<string>('link_host')
export const linkCancel = () => invoke('link_cancel')
/** The Dpads waiting on the home network; takes a moment. */
export const linkLook = () => invoke<Waiting[]>('link_look')
export const linkJoin = (address: string) => invoke('link_join', { address })
export const unplug = () => invoke('unplug')

// Save states: slots 0 to 3 of the open game (src-tauri/src/states.rs).

/** When each slot was saved, in milliseconds since 1970; null if empty. */
export const loadStates = () => invoke<(number | null)[]>('states')
/** A slot's picture (240×160, RGBA); fails if its state can't be used. */
export const statePicture = (slot: number) => invoke<ArrayBuffer>('state_picture', { slot })
/** These fail with a sentence to show. */
export const saveState = (slot: number) => invoke('save_state', { slot })
export const loadState = (slot: number) => invoke('load_state', { slot })

/** The buttons, as bits (crates/core/src/lib.rs, `buttons`). */
export const Button = {
  A: 1 << 0,
  B: 1 << 1,
  Select: 1 << 2,
  Start: 1 << 3,
  Right: 1 << 4,
  Left: 1 << 5,
  Up: 1 << 6,
  Down: 1 << 7,
  R: 1 << 8,
  L: 1 << 9,
}
