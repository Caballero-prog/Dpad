import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import type { Direction } from './library/library'

// Gamepads, read in src-tauri/src/pad.rs. What each button does in a game is
// in settings/kept.svelte.ts.

type Kind = 'xbox' | 'playstation' | 'nintendo'

interface Pad {
  connected: boolean
  /** Of the pad used last, as Windows calls it. */
  name: string
  /** Of the same pad: whose names its buttons go by. */
  kind: Kind
  /** The held buttons, named by their place, and the left stick's directions. */
  held: string[]
}

export const pad = $state<Pad & { inUse: boolean }>({
  connected: false,
  name: '',
  kind: 'xbox',
  held: [],
  /** The gamepad was used last, not the mouse or keyboard. */
  inUse: false,
})

function use(on: boolean) {
  pad.inUse = on
  // For the ring around what has the focus (styles/base.css).
  document.documentElement.classList.toggle('pad', on)
}
addEventListener('keydown', () => use(false))
addEventListener('pointerdown', () => use(false))
// The page moving under a still mouse counts as a move too, but of nothing.
addEventListener('pointermove', (e) => (e.movementX || e.movementY) && use(false))

type Listener = (pressed: string[], released: string[]) => void
const listeners = new Set<Listener>()

/** Calls `listener` when buttons go down or up; returns what stops that. */
export function onPad(listener: Listener) {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

function update(now: Pad) {
  const before = pad.held
  // Another program is in front: the pad is for that one.
  const held = document.hasFocus() ? now.held : []
  Object.assign(pad, now, { held })
  const pressed = held.filter((name) => !before.includes(name))
  const released = before.filter((name) => !held.includes(name))
  if (pressed.length) use(true)
  if (pressed.length || released.length) for (const listener of [...listeners]) listener(pressed, released)
}

listen<Pad>('pad', (e) => update(e.payload)).then(() => invoke<Pad>('pad').then(update))

/** What a button does outside a game, whatever is chosen for games. */
export type Nav = Direction | 'ok' | 'back' | 'menu'

/** A and B are where the pad has them. */
const ok = () => (pad.kind === 'nintendo' ? 'East' : 'South')
const back = () => (pad.kind === 'nintendo' ? 'South' : 'East')

const directions = ['up', 'down', 'left', 'right'] as const

export function navOf(button: string): Nav | undefined {
  if (button === ok()) return 'ok'
  if (button === back()) return 'back'
  if (button === 'Start') return 'menu'
  return directions.find((d) => button.toLowerCase() === `dpad${d}` || button.toLowerCase() === `stick${d}`)
}

/** Calls `listener` for each press, and again and again for a direction held
    down; returns what stops that. */
export function onNav(listener: (nav: Nav | undefined, button: string) => void) {
  let held = ''
  let repeat: ReturnType<typeof setTimeout>
  const stop = onPad((pressed, released) => {
    if (released.includes(held)) clearTimeout(repeat)
    for (const button of pressed) {
      const nav = navOf(button)
      clearTimeout(repeat)
      if (directions.some((d) => d === nav)) {
        held = button
        const again = () => {
          if (!document.hasFocus()) return
          repeat = setTimeout(again, 110)
          listener(nav, button)
        }
        repeat = setTimeout(again, 400)
      }
      listener(nav, button)
    }
  })
  return () => {
    clearTimeout(repeat)
    stop()
  }
}

/** In this order: Xbox, PlayStation, Nintendo. */
const names: Record<string, [string, string, string]> = {
  South: ['A', 'Cross', 'B'],
  East: ['B', 'Circle', 'A'],
  West: ['X', 'Square', 'Y'],
  North: ['Y', 'Triangle', 'X'],
  LeftTrigger: ['LB', 'L1', 'L'],
  RightTrigger: ['RB', 'R1', 'R'],
  LeftTrigger2: ['LT', 'L2', 'ZL'],
  RightTrigger2: ['RT', 'R2', 'ZR'],
  Select: ['View', 'Share', 'Minus'],
  Start: ['Menu', 'Options', 'Plus'],
  LeftThumb: ['Left stick', 'L3', 'Left stick'],
  RightThumb: ['Right stick', 'R3', 'Right stick'],
  DPadUp: ['Up', 'Up', 'Up'],
  DPadDown: ['Down', 'Down', 'Down'],
  DPadLeft: ['Left', 'Left', 'Left'],
  DPadRight: ['Right', 'Right', 'Right'],
}

/** What is printed on the button. */
export const padName = (button: string) =>
  names[button]?.[{ xbox: 0, playstation: 1, nintendo: 2 }[pad.kind]] ?? button

/** Opens More on the chosen game in the Library. */
export const moreButton = 'West'

/** What is printed on the button for `nav`. */
export const navName = (nav: Nav | 'more') =>
  padName(nav === 'ok' ? ok() : nav === 'back' ? back() : nav === 'more' ? moreButton : 'Start')
