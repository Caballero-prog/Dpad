import { invoke } from '@tauri-apps/api/core'
import { Button } from '../game/game'
import { pad } from '../pad.svelte'

// The commands in src-tauri/src/settings.rs. Each setter fails with a sentence
// to show if the setting can't be kept; it works until Dpad closes anyway.

export type ButtonName = keyof typeof Button
/** What a key can do. */
export type KeyAction = ButtonName | 'Fast-forward' | 'Mute'
/** The key for each action, by its place on the keyboard (`KeyboardEvent.code`). */
export type Keys = Record<KeyAction, string>
/** What a gamepad's button can do. */
export type PadAction = ButtonName | 'Fast-forward' | 'Pause menu'

/** Sharp; the GBA's own screen; each picture blended with the one before. */
export type Look = 'sharp' | 'gba' | 'smooth'

/** The order of the Library's games. */
export type Sort = 'played' | 'name'

interface Settings {
  games_folder: string | null
  /** 0 to 100. */
  volume: number
  muted: boolean
  sort: Sort
  look: Look
  /** The dark look of Dpad itself. */
  dark: boolean
  /** Ask GitHub for a newer Dpad when it starts. */
  updates: boolean
  /** How many times as fast: 2, 3 or 4. */
  fast_forward: number
  keys: Keys
  /** The gamepad's button for each action, where it isn't the usual one. */
  pad: Partial<Record<PadAction, string>>
}

const usualKeys: Keys = {
  Up: 'ArrowUp',
  Down: 'ArrowDown',
  Left: 'ArrowLeft',
  Right: 'ArrowRight',
  Start: 'Enter',
  A: 'KeyX',
  B: 'KeyZ',
  L: 'KeyA',
  R: 'KeyS',
  Select: 'Backspace',
  'Fast-forward': 'Tab',
  Mute: 'KeyM',
}

export const settings = $state<Settings>({
  games_folder: null,
  volume: 100,
  muted: false,
  sort: 'played',
  look: 'sharp',
  dark: false,
  updates: true,
  fast_forward: 2,
  keys: usualKeys,
  pad: {},
})

export async function loadSettings() {
  const kept = await invoke<Settings>('settings')
  Object.assign(settings, kept, { keys: { ...usualKeys, ...kept.keys } })
}

export function setVolume(volume: number) {
  settings.volume = volume
  return invoke('set_volume', { volume })
}

export function setMuted(muted: boolean) {
  settings.muted = muted
  return invoke('set_muted', { muted })
}

export function setSort(sort: Sort) {
  settings.sort = sort
  return invoke('set_sort', { sort })
}

export function setLook(look: Look) {
  settings.look = look
  return invoke('set_look', { look })
}

export function setUpdates(updates: boolean) {
  settings.updates = updates
  return invoke('set_updates', { updates })
}

export function setDark(dark: boolean) {
  settings.dark = dark
  return invoke('set_dark', { dark })
}

export function setFastForward(speed: number) {
  settings.fast_forward = speed
  return invoke('set_fast_forward', { speed })
}

function setKeys(keys: Keys) {
  settings.keys = keys
  return invoke('set_keys', { keys })
}

export const resetKeys = () => setKeys(usualKeys)

/** `all` with `key` for `name`. If another one has that key, the two swap. */
function give<Name extends string>(all: Record<Name, string>, name: Name, key: string) {
  const changed = { ...all }
  const other = (Object.keys(all) as Name[]).find((other) => all[other] === key)
  if (other) changed[other] = all[name]
  changed[name] = key
  return changed
}

export const setKey = (action: KeyAction, key: string) => setKeys(give(settings.keys, action, key))

/** The button a key works, as its bit; 0 if none. */
export function buttonFor(key: string): number {
  const name = (Object.keys(Button) as ButtonName[]).find((name) => settings.keys[name] === key)
  return name ? Button[name] : 0
}

/** The gamepad's button for each action. A and B are where the pad has them. */
export function padButtons(): Record<PadAction, string> {
  const nintendo = pad.kind === 'nintendo'
  return {
    Up: 'DPadUp',
    Down: 'DPadDown',
    Left: 'DPadLeft',
    Right: 'DPadRight',
    Start: 'Start',
    A: nintendo ? 'East' : 'South',
    B: nintendo ? 'South' : 'East',
    L: 'LeftTrigger',
    R: 'RightTrigger',
    Select: 'Select',
    'Fast-forward': 'RightTrigger2',
    'Pause menu': 'North',
    ...settings.pad,
  }
}

function setPad(buttons: Settings['pad']) {
  settings.pad = buttons
  return invoke('set_pad', { pad: buttons })
}

export const resetPad = () => setPad({})
export const setPadButton = (action: PadAction, button: string) => setPad(give(padButtons(), action, button))

/** What a gamepad's button does. The left stick always moves. */
export function padAction(button: string): PadAction | undefined {
  if (button.startsWith('Stick')) return button.slice(5) as PadAction
  const buttons = padButtons()
  return (Object.keys(buttons) as PadAction[]).find((action) => buttons[action] === button)
}

export const openLogs = () => invoke('open_logs')

let looked: Promise<string | null> | undefined
/** A newer Dpad on GitHub, e.g. "1.3.0"; null if none. Asked once while Dpad runs. */
export const findUpdate = () => (looked ??= invoke<string | null>('find_update').catch(() => null))
/** Installs it; Dpad then starts again. Fails with a sentence to show. */
export const installUpdate = () => invoke('install_update')
