// repakxtra: installs and updates pressed while another runs wait in line, one at a time; a failed one never holds the line
let tail: Promise<void> = Promise.resolve()
let ahead = 0

/** How many are running or waiting now: nonzero means the next one waits. */
export const inLine = () => ahead

/** Runs `run` once every earlier one has ended, however it ended. `onTurn` runs just before `run`, never inside this call. */
export function takeTurn<T>(run: () => Promise<T>, onTurn?: () => void): Promise<T> {
  ahead++
  const mine = tail.then(() => { onTurn?.(); return run() })
  tail = mine.then(() => undefined, () => undefined).then(() => { ahead-- })
  return mine
}

/** runs `f` once nothing runs or waits, after the line ends: the next turn has begun and keeps what it set */
export const whenIdle = (f: () => void) => { void tail.then(() => { if (!ahead) f() }) }
