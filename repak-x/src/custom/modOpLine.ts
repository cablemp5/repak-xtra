// repakxtra: installs and updates pressed while another one runs wait in line and run one at a time, in the order they
// were pressed, so two never write the same files or read each other's progress. A failed one never holds the line.
// Only the install itself is in line: its tags, loadout and source steps after it run beside the next one.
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

/** Runs `f` once nothing runs or waits: after everything now in line has ended, so the next one's turn has begun and
 *  keeps what it set (the Library's bar, the Discord status). */
export const whenIdle = (f: () => void) => { void tail.then(() => { if (!ahead) f() }) }
