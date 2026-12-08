// repakxtra: what the Mod Updater window lists, ticks, and runs, with the user's dismissed notices (updateDismiss.ts).
// A dismissal changes what is shown and what gets ticked for the user, never the facts an update acts on.
import { needsUpdater } from '../brokenMods'
import { leavesUpdater, noticeKey, reasonHash, type Dismissals } from '../updateDismiss'

type Notice = { path: string; kind: string; reason: string; stamp?: string; guarded?: boolean }

/** Needs an update as the window shows it: a mod's main file (norm) -> why, never one whose notice is dismissed. */
export const shownNeeds = (verdicts: Notice[], saved: Dismissals, norm: (p: string) => string = noticeKey) =>
  new Map(verdicts.filter(v => needsUpdater(v.path, v) && !leavesUpdater(saved, v)).map(v => [norm(v.path), v.reason]))

/** The same facts for what a run does (turn off a mod it proves unsafe, decrypt only): every one, dismissed or not. */
export const actionNeeds = (verdicts: Notice[], _saved: Dismissals, norm: (p: string) => string = noticeKey) =>
  new Map(verdicts.filter(v => needsUpdater(v.path, v)).map(v => [norm(v.path), v.reason]))

/** The ticked mods a run takes: never one whose notice is dismissed now (`dismissed`, read as the run starts, so a reload
 *  still on its way changes nothing), unless the user ticked it by hand after the dismissal (`byHand`). */
export const queueOf = (picked: string[], dismissed: Set<string>, byHand: Set<string>) => picked.filter(k => !dismissed.has(k) || byHand.has(k))

/** What Select all ticks in a group: never a mod whose notice is dismissed (a tick by hand still can). */
export const bulkPick = (keys: string[], dismissed: Set<string>) => keys.filter(k => !dismissed.has(k))

if (import.meta.env.DEV) {
  // a tick from before the dismissal, and Update pressed while the reload that unticks it is still on its way
  const dismissed = new Set(['glow']), none = new Set<string>()
  console.assert(JSON.stringify(queueOf(['glow', 'mesh'], dismissed, none)) === '["mesh"]', 'a tick inherited from before a dismissal never runs, even before the reload')
  console.assert(queueOf(['glow'], dismissed, new Set(['glow'])).length === 1, 'a mod ticked by hand after its dismissal runs')
  console.assert(JSON.stringify(bulkPick(['glow', 'mesh'], dismissed)) === '["mesh"]', 'Select all skips a dismissed mod')
  // what a run does reads the verdict itself
  const glow = { path: 'C:/m/Glow_9999999_P.pak', kind: 'vfx', reason: 'Encrypted: x', stamp: 's' }
  const v = [glow]
  const saved = { [noticeKey(glow.path)]: { stamp: 's', kind: 'vfx', reason: reasonHash('Encrypted: x') } }
  console.assert(shownNeeds(v, saved).size === 0 && actionNeeds(v, saved).size === 1, 'a dismissed mod leaves Needs an update, its safety and decrypt-only facts stay')
}
