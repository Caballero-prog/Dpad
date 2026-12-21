let context: AudioContext | undefined
let last: OscillatorNode | undefined

/** A short tone as loud as a game at this volume: while Settings is open, no game plays. */
export function blip(volume: number) {
  context ??= new AudioContext()
  last?.stop()
  const now = context.currentTime
  const gain = context.createGain()
  // The same curve as in src-tauri/src/game.rs.
  gain.gain.setValueAtTime(0.3 * (volume / 100) ** 2, now)
  gain.gain.linearRampToValueAtTime(0, now + 0.15)
  last = context.createOscillator()
  last.frequency.value = 660
  last.connect(gain).connect(context.destination)
  last.start(now)
  last.stop(now + 0.15)
}
