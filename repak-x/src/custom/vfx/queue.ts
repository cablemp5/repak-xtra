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

/** The rows whose notice is dismissed now, by `key` (a row's .utoc), each with the dismissal it is under, matched to
 *  each row's own path (`rows`): an on and an off copy share one .utoc key. Old rule: by the verdicts' paths. */
export const dismissedRows = (rows: { path: string }[], verdicts: Notice[], saved: Dismissals, same: (p: string) => string, key: (path: string) => string) => {
  const out = new Map<string, string>()
  for (const r of rows) {
    const v = verdicts.find(x => same(x.path) === same(r.path))
    if (v && leavesUpdater(saved, { ...v, path: r.path })) out.set(key(r.path), dismissalId(saved[noticeKey(r.path)]))
  }
  return out
}

/** What a handoff ticks, and which of those count as ticked by hand (`byHand`). A Send by the user is their own choice,
 *  dismissed or not. The banner's list (`banner`) is the app's: a mod dismissed since it was listed stays out, and
 *  nothing of it counts as ticked by hand. */
export const handoffPicks = (keys: string[], banner: boolean, dismissed: Map<string, string>) =>
  banner ? { pick: keys.filter(k => !dismissed.has(k)), byHand: [] as string[] } : { pick: keys, byHand: keys.filter(k => dismissed.has(k)) }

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
 *  never what Update does). */
export const riskyRowVerdicts = <V extends Notice>(verdicts: V[], inList: Set<string>, norm: (p: string) => string) =>
  verdicts.filter(v => v.kind === 'risky' && !inList.has(norm(v.path)))

/** Rows added to the list (a handoff, Add .utoc), never twice for one .utoc. Old rule: all of them. */
export const addRows = <M extends { utoc: string }>(rows: M[], fresh: M[], norm: (p: string) => string) => {
  const seen = new Set(rows.map(r => norm(r.utoc)))
  return [...rows, ...fresh.filter(f => !seen.has(norm(f.utoc)) && seen.add(norm(f.utoc)))]
}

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
  // an off copy dismissed: the on copy beside it (one .utoc, one row key) keeps its notice and its ticks
  {
    const on = 'C:/m/Glow_9999999_P.pak', off = 'C:/m/Glow_9999999_P.bak_repak'
    const saved = { [noticeKey(off)]: { stamp: 's', kind: 'vfx', reason: reasonHash('x') } }
    const key = (p: string) => p.toLowerCase().replace(/\.(pak|bak_repak)$/, '.utoc')
    const base = (p: string) => p.toLowerCase().replace(/\.(pak|bak_repak)$/, '')
    console.assert(dismissedRows([{ path: on }], [{ path: off, kind: 'vfx', reason: 'x', stamp: 's' }], saved, base, key).size === 0, 'dismissing an off copy never takes the on copy out')
  }
  // the banner's handoff: a mod dismissed since the banner listed it stays out, and nothing counts as ticked by hand
  console.assert(JSON.stringify(handoffPicks(['glow', 'mesh'], true, new Map([['glow', 'A']]))) === JSON.stringify({ pick: ['mesh'], byHand: [] }), 'a banner handoff never ticks a dismissed mod')
  console.assert(handoffPicks(['glow'], false, new Map([['glow', 'A']])).byHand.length === 1, 'a Send by the user does')
  // two handoffs in a row (the second before the first's rows were in): one row a mod
  console.assert(addRows([{ utoc: 'A.utoc' }], [{ utoc: 'a.UTOC' }, { utoc: 'B.utoc' }], p => p.toLowerCase()).length === 2, 'a mod sent twice is one row')
  // a dismissed May crash mod keeps its row: what Update does with it (turn it off) never changes with a dismissal
  console.assert(riskyRowVerdicts([{ path: 'm', kind: 'risky', reason: 'x' }], new Set(), p => p).length === 1, 'a dismissal never changes what Update does')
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
