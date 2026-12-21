import type { Attachment } from 'svelte/attachments'
import { getCurrentWindow } from '@tauri-apps/api/window'
import { setFullScreen } from './game/game'

// Dpad draws its own bar at the top (Bar.svelte), in place of Windows' title
// bar.

const win = getCurrentWindow()

export const frame = $state({ fullScreen: false, maximised: false })

const readMaximised = () => win.isMaximized().then((on) => (frame.maximised = on))
readMaximised()
win.onResized(readMaximised)

let switching = false

export async function toggleFullScreen() {
  if (switching) return
  switching = true
  const on = !frame.fullScreen
  try {
    await setFullScreen(on)
    frame.fullScreen = on
  } finally {
    switching = false
  }
}

export const minimise = () => win.minimize()
export const toggleMaximise = () => win.toggleMaximize()
/** As Windows' own X: an open game is saved first. */
export const close = () => win.close()

/** Whether a window this wide, in CSS pixels, gets the lower bar. */
export const isCompact = (width: number) => width < 520

/** The bar's height in CSS pixels, a whole number of screen pixels. The same
    as in src-tauri/src/window.rs. */
export const barHeight = (width: number) =>
  Math.round((isCompact(width) ? 48 : 64) * devicePixelRatio) / devicePixelRatio

/** Dragging the element moves the window; a double click maximises it. */
export function drags(maximise: boolean): Attachment<HTMLElement> {
  return (element) => {
    const down = (e: MouseEvent) => {
      const control = (e.target as Element).closest<HTMLElement>('button, input')
      // A click there doesn't take the focus, and with it the keys, from the game.
      if (control && control.tabIndex < 0) e.preventDefault()
      if (control || e.button !== 0 || frame.fullScreen) return
      if (e.detail === 1) win.startDragging()
      else if (e.detail === 2 && maximise) toggleMaximise()
    }
    element.addEventListener('mousedown', down)
    return () => element.removeEventListener('mousedown', down)
  }
}
