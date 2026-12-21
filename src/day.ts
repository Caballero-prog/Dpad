const date = new Intl.DateTimeFormat('en-GB', { day: 'numeric', month: 'short' })
const longDate = new Intl.DateTimeFormat('en-GB', { day: 'numeric', month: 'long' })
const dateAndYear = new Intl.DateTimeFormat('en-GB', { day: 'numeric', month: 'short', year: 'numeric' })

const hours = new Intl.DateTimeFormat('en-GB', { hour: '2-digit', minute: '2-digit' })

/** The time of day: "21:14". */
export const clock = (time: number) => hours.format(time)

/** The day of `time`: "today", "yesterday", "12 Dec" ("12 December" if `long`)
    or "12 Dec 2025". */
export function day(time: number, long = false) {
  const then = new Date(time)
  const now = new Date()
  const thisYear = now.getFullYear()
  if (then.toDateString() === now.toDateString()) return 'today'
  now.setDate(now.getDate() - 1)
  if (then.toDateString() === now.toDateString()) return 'yesterday'
  return (then.getFullYear() !== thisYear ? dateAndYear : long ? longDate : date).format(then)
}
