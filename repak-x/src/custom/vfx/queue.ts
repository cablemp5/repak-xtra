// repakxtra: what the Mod Updater lists, ticks and runs; a dismissal changes only what is shown and ticked, never what an update acts on
import { needsUpdater } from '../brokenMods'
import { dismissalId, leavesUpdater, noticeKey, reasonHash, type Dismissals } from '../updateDismiss'

type Notice = { path: string; kind: string; reason: string; stamp?: string }

/** Needs an update as the window shows it: a mod's main file (norm) -> why, never one whose notice is dismissed. */
export const shownNeeds = (verdicts: Notice[], saved: Dismissals, norm: (p: string) => string = noticeKey) =>
  new Map(verdicts.filter(v => needsUpdater(v.path, v) && !leavesUpdater(saved, v)).map(v => [norm(v.path), v.reason]))

/** The same facts for what a run does (turn off a mod it proves unsafe, decrypt only): every one, dismissed or not. */
export const actionNeeds = (verdicts: Notice[], _saved: Dismissals, norm: (p: string) => string = noticeKey) =>
  new Map(verdicts.filter(v => needsUpdater(v.path, v)).map(v => [norm(v.path), v.reason]))

/** Each dismissed main file and the dismissal its manual tick must match. */
export const dismissedKeys = (verdicts: Notice[], saved: Dismissals) =>
  new Map(verdicts.filter(v => leavesUpdater(saved, v)).map(v => [noticeKey(v.path), dismissalId(saved[noticeKey(v.path)])]))

/** a banner handoff skips dismissed mods and counts none as ticked by hand; a Send by the user is always ticked */
export const handoffPicks = (keys: string[], banner: boolean, dismissed: Map<string, string>) =>
  banner ? { pick: keys.filter(k => !dismissed.has(k)), byHand: [] as string[] } : { pick: keys, byHand: keys.filter(k => dismissed.has(k)) }

/** a run takes no ticked mod whose notice is dismissed, unless it was ticked by hand after the dismissal */
export const queueOf = (picked: string[], dismissed: Map<string, string>, byHand: Map<string, string>) => picked.filter(k => !dismissed.has(k) || byHand.get(k) === dismissed.get(k))

/** the queue after the readiness dialog: ticks and banner handoffs are filtered again; a mod's own retry stays as asked */
export const afterDialog = (todo: string[], keyed: boolean, handoff: boolean, dismissed: Map<string, string>, byHand: Map<string, string>) =>
  keyed && !handoff ? todo : queueOf(todo, dismissed, byHand)

/** The ticks a reload drops for a dismissal made since the last one: never one ticked by hand under that dismissal. */
export const droppedOnReload = (newlyHidden: string[], dismissed: Map<string, string>, byHand: Map<string, string>) =>
  newlyHidden.filter(k => byHand.get(k) === undefined || byHand.get(k) !== dismissed.get(k))

/** a dismissed May crash mod keeps its row, so Update can still turn it off; a dismissal changes display, not Update */
export const riskyRowVerdicts = <V extends Notice>(verdicts: V[], inList: Set<string>, norm: (p: string) => string) =>
  verdicts.filter(v => v.kind === 'risky' && !inList.has(norm(v.path)))

/** rows keyed by exact mod copy, so an on and an off copy stay two rows and a repeated handoff never shows one twice */
export const addRows = <M>(rows: M[], fresh: M[], key: (m: M) => string) => {
  const seen = new Set(rows.map(key))
  return [...rows, ...fresh.filter(f => !seen.has(key(f)) && seen.add(key(f)))]
}

/** What Select all ticks in a group: never a mod whose notice is dismissed (a tick by hand still can). */
export const bulkPick = (keys: string[], dismissed: { has: (k: string) => boolean }) => keys.filter(k => !dismissed.has(k))

/** Whether a group has nothing left for Select all to tick (its Select all then shows done). */
export const allPicked = (keys: string[], picked: Set<string>, dismissed: { has: (k: string) => boolean }) => keys.length > 0 && bulkPick(keys, dismissed).every(k => picked.has(k))

/** Updates a mod row's path in place when a batch renames or toggles it before the end-of-batch reload. */
export function moveModRow<M extends { path: string; utoc: string; enabled: boolean }>(rows: M[], key: string, file: string, rowKey: (m: M) => string): M[] {
  const moved = noticeKey(file)
  if (moved === key) return rows
  if (rows.some(m => rowKey(m) === moved)) return rows.filter(m => rowKey(m) !== key)
  const utoc = file.replace(/\.(pak|bak_repak)$/i, '.utoc')
  return rows.map(m => (rowKey(m) === key ? { ...m, path: file, utoc, enabled: /\.pak$/i.test(file) } : m))
}

if (import.meta.env.DEV) {
  // a tick from before the dismissal, and Update pressed while the reload that unticks it is still on its way
  const dismissed = new Map([['glow', 'A']]), none = new Map<string, string>()
  console.assert(JSON.stringify(queueOf(['glow', 'mesh'], dismissed, none)) === '["mesh"]', 'a tick inherited from before a dismissal never runs, even before the reload')
  console.assert(queueOf(['glow'], dismissed, new Map([['glow', 'A']])).length === 1, 'a mod ticked by hand after its dismissal runs')
  // ticked by hand under one dismissal, then shown again and dismissed again before any reload: that tick is not this one's
  console.assert(queueOf(['glow'], new Map([['glow', 'B']]), new Map([['glow', 'A']])).length === 0, 'a tick by hand holds for the one dismissal it was made under')
  console.assert(allPicked(['glow', 'mesh'], new Set(['mesh']), dismissed) && allPicked(['glow'], new Set(), dismissed), 'Select all is done once every row it would tick is ticked')
  console.assert(!allPicked(['glow', 'mesh'], new Set(), dismissed), 'Select all still has a row to tick')
  {
    const on = 'C:/m/Glow_9999999_P.pak', off = 'C:/m/Glow_9999999_P.bak_repak'
    const rows = [on, off].map(path => ({ path, kind: 'vfx', reason: 'encrypted', stamp: 's' }))
    const hidden = dismissedKeys(rows, { [noticeKey(off)]: { stamp: 's', kind: 'vfx', reason: reasonHash('encrypted') } })
    const keys = rows.map(v => noticeKey(v.path))
    console.assert(bulkPick(keys, hidden).join() === noticeKey(on) && queueOf(keys, hidden, none).join() === noticeKey(on), 'Select all and Update keep the on copy beside a dismissed off copy')
  }
  // the banner's handoff: a mod dismissed since the banner listed it stays out, and nothing counts as ticked by hand
  console.assert(JSON.stringify(handoffPicks(['glow', 'mesh'], true, new Map([['glow', 'A']]))) === JSON.stringify({ pick: ['mesh'], byHand: [] }), 'a banner handoff never ticks a dismissed mod')
  console.assert(handoffPicks(['glow'], false, new Map([['glow', 'A']])).byHand.length === 1, 'a Send by the user does')
  // two handoffs in a row (the second before the first's rows were in): one row a mod
  console.assert(addRows([{ path: 'A.pak' }], [{ path: 'a.PAK' }, { path: 'B.pak' }, { path: 'B.pak' }], r => r.path.toLowerCase()).length === 2, 'a mod sent twice is one row')
  // a dismissed May crash mod keeps its row: what Update does with it (turn it off) never changes with a dismissal
  console.assert(riskyRowVerdicts([{ path: 'm', kind: 'risky', reason: 'x' }], new Set(), p => p).length === 1, 'a dismissal never changes what Update does')
  // a banner handoff only ever loses a mod the user dismissed
  console.assert(afterDialog(['glow', 'mesh'], true, true, new Map([['glow', 'A']]), none).join() === 'mesh', 'a handoff keeps every mod the user did not dismiss')
  // a banner handoff is checked again after the dialog, and a mod's own retry stays as asked
  console.assert(afterDialog(['glow'], true, true, dismissed, none).length === 0 && afterDialog(['glow'], true, false, dismissed, none).length === 1, 'a banner handoff is checked again after the dialog')
  // a reload keeps a tick by hand made under the dismissal it sees
  console.assert(JSON.stringify(droppedOnReload(['glow', 'mesh'], new Map([['glow', 'A'], ['mesh', 'A']]), new Map([['glow', 'A']]))) === '["mesh"]', 'a reload keeps a tick by hand made under that dismissal')
  console.assert(JSON.stringify(bulkPick(['glow', 'mesh'], dismissed)) === '["mesh"]', 'Select all skips a dismissed mod')
  // what a run does reads the verdict itself
  const glow = { path: 'C:/m/Glow_9999999_P.pak', kind: 'vfx', reason: 'Encrypted: x', stamp: 's' }
  const v = [glow]
  const saved = { [noticeKey(glow.path)]: { stamp: 's', kind: 'vfx', reason: reasonHash('Encrypted: x') } }
  console.assert(shownNeeds(v, saved).size === 0 && actionNeeds(v, saved).size === 1, 'a dismissed mod leaves Needs an update, its safety and decrypt-only facts stay')
  // moveModRow keeps a renamed or re-enabled mod visible under its new path during a batch
  {
    const off = { path: 'C:/m/A_9999999_P.bak_repak', utoc: 'C:/m/A_9999999_P.utoc', enabled: false }
    const moved = moveModRow([off], noticeKey(off.path), 'C:/m/A_UPDATED_9999999_P.pak', m => noticeKey(m.path))
    console.assert(moved.length === 1 && moved[0]?.path === 'C:/m/A_UPDATED_9999999_P.pak' && moved[0]?.utoc === 'C:/m/A_UPDATED_9999999_P.utoc' && moved[0]?.enabled, 'moveModRow rewrites path, utoc and enabled in place')
    const on = { path: 'C:/m/A_9999999_P.pak', utoc: 'C:/m/A_9999999_P.utoc', enabled: true }
    const dedup = moveModRow([off, on], noticeKey(off.path), on.path, m => noticeKey(m.path))
    console.assert(dedup.length === 1 && dedup[0]?.path === on.path, 'moveModRow drops the old row instead of duplicating an existing target row')
  }
}
