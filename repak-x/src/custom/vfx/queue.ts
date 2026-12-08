// repakxtra: what the Mod Updater window lists, ticks, and runs, with the user's dismissed notices (updateDismiss.ts).
// A dismissal changes what is shown and what gets ticked for the user, never the facts an update acts on.
import { needsUpdater } from '../brokenMods'
import { dismissalId, leavesUpdater, noticeKey, reasonHash, type Dismissals } from '../updateDismiss'

type Notice = { path: string; kind: string; reason: string; stamp?: string }

/** Needs an update as the window shows it: a mod's main file (norm) -> why, never one whose notice is dismissed. */
export const shownNeeds = (verdicts: Notice[], saved: Dismissals, norm: (p: string) => string = noticeKey) =>
  new Map(verdicts.filter(v => needsUpdater(v.path, v) && !leavesUpdater(saved, v)).map(v => [norm(v.path), v.reason]))

/** The same facts for what a run does (turn off a mod it proves unsafe, decrypt only): every one, dismissed or not. */
export const actionNeeds = (verdicts: Notice[], _saved: Dismissals, norm: (p: string) => string = noticeKey) =>
  new Map(verdicts.filter(v => needsUpdater(v.path, v)).map(v => [norm(v.path), v.reason]))

/** The rows whose notice is dismissed now, by `key` (a row's .utoc), each with the dismissal it is under. */
export const dismissedKeys = (verdicts: Notice[], saved: Dismissals, key: (path: string) => string) =>
  new Map(verdicts.filter(v => leavesUpdater(saved, v)).map(v => [key(v.path), dismissalId(saved[noticeKey(v.path)])]))

/** The ticked mods a run takes: never one whose notice is dismissed now (`dismissed`: key -> that dismissal, read as the
 *  run starts, so a reload still on its way changes nothing), unless the user ticked it by hand after the dismissal
 *  (`byHand`: key -> the dismissal it was ticked under). */
export const queueOf = (picked: string[], dismissed: Map<string, string>, byHand: Map<string, string>) => picked.filter(k => !dismissed.has(k) || byHand.get(k) === dismissed.get(k))

/** The queue once the readiness dialog closes (a notice may have been dismissed while it was up): the ticks, and a
 *  handoff from the Library's banner, are filtered again. A mod's own retry stays as asked. */
export const afterDialog = (todo: string[], keyed: boolean, handoff: boolean, dismissed: Map<string, string>, byHand: Map<string, string>) =>
  keyed && !handoff ? todo : queueOf(todo, dismissed, byHand)

/** The ticks a reload drops for a dismissal made since the last one: never one ticked by hand under that dismissal. */
export const droppedOnReload = (newlyHidden: string[], dismissed: Map<string, string>, byHand: Map<string, string>) =>
  newlyHidden.filter(k => byHand.get(k) === undefined || byHand.get(k) !== dismissed.get(k))

/** The May crash verdicts the window makes rows of (mods it does not list otherwise), by `inList` (norm keys). A row is
 *  what lets Update turn such a mod off, so a dismissed one keeps its row (a dismissal changes what is shown and ticked,
 *  never what Update does). `_hidden` is the dismissed ones, which still get theirs. */
export const riskyRowVerdicts = <V extends Notice>(verdicts: V[], inList: Set<string>, _hidden: Set<string>, norm: (p: string) => string) =>
  verdicts.filter(v => v.kind === 'risky' && !inList.has(norm(v.path)))

/** What Select all ticks in a group: never a mod whose notice is dismissed (a tick by hand still can). */
export const bulkPick = (keys: string[], dismissed: { has: (k: string) => boolean }) => keys.filter(k => !dismissed.has(k))

/** Whether a group has nothing left for Select all to tick (its Select all then shows done). */
export const allPicked = (keys: string[], picked: Set<string>, dismissed: { has: (k: string) => boolean }) => keys.length > 0 && bulkPick(keys, dismissed).every(k => picked.has(k))

if (import.meta.env.DEV) {
  // a tick from before the dismissal, and Update pressed while the reload that unticks it is still on its way
  const dismissed = new Map([['glow', 'A']]), none = new Map<string, string>()
  console.assert(JSON.stringify(queueOf(['glow', 'mesh'], dismissed, none)) === '["mesh"]', 'a tick inherited from before a dismissal never runs, even before the reload')
  console.assert(queueOf(['glow'], dismissed, new Map([['glow', 'A']])).length === 1, 'a mod ticked by hand after its dismissal runs')
  // ticked by hand under one dismissal, then shown again and dismissed again before any reload: that tick is not this one's
  console.assert(queueOf(['glow'], new Map([['glow', 'B']]), new Map([['glow', 'A']])).length === 0, 'a tick by hand holds for the one dismissal it was made under')
  console.assert(allPicked(['glow', 'mesh'], new Set(['mesh']), dismissed) && allPicked(['glow'], new Set(), dismissed), 'Select all is done once every row it would tick is ticked')
  console.assert(!allPicked(['glow', 'mesh'], new Set(), dismissed), 'Select all still has a row to tick')
  // a dismissed May crash mod keeps its row: what Update does with it (turn it off) never changes with a dismissal
  console.assert(riskyRowVerdicts([{ path: 'm', kind: 'risky', reason: 'x' }], new Set(), new Set(['m']), p => p).length === 1, 'a dismissal never changes what Update does')
  // a banner handoff only ever loses a mod the user dismissed
  console.assert(afterDialog(['glow', 'mesh'], true, true, new Map([['glow', 'A']]), none).join() === 'mesh', 'a handoff keeps every mod the user did not dismiss')
  // the Library's banner hands mods over by name: a notice dismissed while the dialog was up still leaves them. A mod's own
  // retry (also by name) stays as asked
  console.assert(afterDialog(['glow'], true, true, dismissed, none).length === 0 && afterDialog(['glow'], true, false, dismissed, none).length === 1, 'a banner handoff is checked again after the dialog')
  // a reload keeps a tick by hand made under the dismissal it sees
  console.assert(JSON.stringify(droppedOnReload(['glow', 'mesh'], new Map([['glow', 'A'], ['mesh', 'A']]), new Map([['glow', 'A']]))) === '["mesh"]', 'a reload keeps a tick by hand made under that dismissal')
  console.assert(JSON.stringify(bulkPick(['glow', 'mesh'], dismissed)) === '["mesh"]', 'Select all skips a dismissed mod')
  // what a run does reads the verdict itself
  const glow = { path: 'C:/m/Glow_9999999_P.pak', kind: 'vfx', reason: 'Encrypted: x', stamp: 's' }
  const v = [glow]
  const saved = { [noticeKey(glow.path)]: { stamp: 's', kind: 'vfx', reason: reasonHash('Encrypted: x') } }
  console.assert(shownNeeds(v, saved).size === 0 && actionNeeds(v, saved).size === 1, 'a dismissed mod leaves Needs an update, its safety and decrypt-only facts stay')
}
