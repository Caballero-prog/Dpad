import type { Direction } from '../library/library'

/** Moves the focus in `area` to the nearest button or slider in a direction;
    false if there is none. Up and down go to the nearest row first, and leave
    the Screen looks as a whole, also where they take two rows. */
export function moveFocus(area: HTMLElement, direction: Direction): boolean {
  const from = document.activeElement!.getBoundingClientRect()
  const upright = direction === 'up' || direction === 'down'
  const looks = document.activeElement!.closest('[role=radiogroup]')
  let nearest: HTMLElement | undefined
  let least = Infinity
  for (const element of area.querySelectorAll<HTMLElement>('button:enabled, input:enabled')) {
    if (element === document.activeElement || (upright && looks?.contains(element))) continue
    const to = element.getBoundingClientRect()
    const gap = {
      up: from.top - to.bottom,
      down: to.top - from.bottom,
      left: from.left - to.right,
      right: to.left - from.right,
    }[direction]
    if (gap < 0) continue
    // Sideways only within the row.
    if (!upright && (to.bottom <= from.top || to.top >= from.bottom)) continue
    const aside = upright ? Math.abs(to.left + to.right - from.left - from.right) : 0
    const distance = Math.round(gap) * 10000 + aside
    if (distance < least) [nearest, least] = [element, distance]
  }
  nearest?.focus()
  return !!nearest
}
