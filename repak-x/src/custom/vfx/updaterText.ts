// The Mod Updater's plain sentences, kept pure so their wording is checked below: the folder re-read (Try again), and the
// end of a batch (the footer's line and the toast the main window shows).

export const plural = (n: number, word: string, many = `${word}s`) => `${n.toLocaleString()} ${n === 1 ? word : many}`

/** A run's length, read at a glance: 42 s, 1 min 24 s */
export const took = (ms: number) => {
  const sec = Math.max(1, Math.round(ms / 1000)), min = Math.floor(sec / 60), rest = sec % 60
  const unit = (n: number, word: string) => `${n} ${word}${n === 1 ? '' : 's'}`
  return min ? `${unit(min, 'minute')}${rest ? ` ${unit(rest, 'second')}` : ''}` : unit(sec, 'second')
}

/** While Try again reads the mods folder again: how far it is, once the backend says. */
export const readingText = (p?: { done: number; total: number }) =>
  p && p.total ? `Reading the mods folder again: ${p.done.toLocaleString()} of ${p.total.toLocaleString()} ${p.total === 1 ? 'mod' : 'mods'}` : 'Reading the mods folder again…'

/** What that read found: nothing left unread, or how many places still cannot be read. */
export const readResult = (problems: number) =>
  problems ? `Read again. ${plural(problems, 'place')} in the mods folder still could not be read. The Log names ${problems === 1 ? 'it' : 'them'}.` : 'Read again. Every mod in the folder was read.'

export type BatchCounts = { total: number; fixed: number; partial: number; failed: number; refused: number; waiting: number; turnedOff: number; cancelled: number; nothing?: number }
/** The line after a batch: "3 of 5 mods updated (1 partially), 1 failed, in 2 minutes 4 seconds." */
export function batchText(c: BatchCounts, ms: number) {
  const parts = [
    `${c.fixed === c.total ? plural(c.fixed, 'mod') : `${c.fixed} of ${plural(c.total, 'mod')}`} updated${c.partial ? ` (${c.partial === c.fixed ? (c.fixed === 1 ? 'partially' : 'all partially') : `${c.partial} partially`})` : ''}`,
    c.nothing ? `${c.nothing} had nothing to update` : '', c.failed ? `${c.failed} failed` : '', c.refused ? `${c.refused} not updated` : '', c.waiting ? `${c.waiting} waiting for game mappings` : '',
    c.turnedOff ? `${c.turnedOff} taken out of the game so ${c.turnedOff === 1 ? 'it' : 'they'} cannot crash it` : '', c.cancelled ? `${c.cancelled} cancelled` : '',
  ].filter(Boolean)
  return `${parts.join(', ')}${parts.length > 1 ? ',' : ''} in ${took(ms)}.`
}
/** The batch ended with something the user should look at: a failure, a refusal, or a stop. */
export const batchProblem = (c: BatchCounts) => Boolean(c.failed || c.refused || c.cancelled)

if (import.meta.env.DEV) {
  const none = { total: 1, fixed: 1, partial: 0, failed: 0, refused: 0, waiting: 0, turnedOff: 0, cancelled: 0 }
  console.assert(readingText() === 'Reading the mods folder again…' && readingText({ done: 0, total: 0 }) === 'Reading the mods folder again…', 'reading, no count yet')
  console.assert(readingText({ done: 8, total: 1200 }) === 'Reading the mods folder again: 8 of 1,200 mods', 'reading, with the count', readingText({ done: 8, total: 1200 }))
  console.assert(readingText({ done: 1, total: 1 }) === 'Reading the mods folder again: 1 of 1 mod', 'one mod is singular', readingText({ done: 1, total: 1 }))
  console.assert(readResult(0) === 'Read again. Every mod in the folder was read.', 'a clean read says so')
  console.assert(readResult(1) === 'Read again. 1 place in the mods folder still could not be read. The Log names it.', 'one place left', readResult(1))
  console.assert(readResult(3).includes('3 places') && readResult(3).endsWith('names them.'), 'places left')
  console.assert(batchText(none, 42_000) === '1 mod updated in 42 seconds.', 'all updated', batchText(none, 42_000))
  console.assert(batchText({ ...none, total: 5, fixed: 3, partial: 1, failed: 1, refused: 1 }, 124_000) === '3 of 5 mods updated (1 partially), 1 failed, 1 not updated, in 2 minutes 4 seconds.', 'mixed', batchText({ ...none, total: 5, fixed: 3, partial: 1, failed: 1, refused: 1 }, 124_000))
  console.assert(batchText({ ...none, total: 2, fixed: 2, partial: 2 }, 5_000) === '2 mods updated (all partially) in 5 seconds.', 'all partial')
  console.assert(batchText({ ...none, total: 2, nothing: 1 }, 43_000) === '1 of 2 mods updated, 1 had nothing to update, in 43 seconds.', 'nothing to update is named', batchText({ ...none, total: 2, nothing: 1 }, 43_000))
  console.assert(!batchProblem(none) && batchProblem({ ...none, failed: 1 }) && batchProblem({ ...none, cancelled: 1 }) && !batchProblem({ ...none, waiting: 1 }), 'which endings are a problem')
}
