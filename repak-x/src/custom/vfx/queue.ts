// repakxtra: what the Mod Updater lists, ticks and runs; a dismissal changes only what is shown and ticked, never what an update acts on
import { needsUpdater } from '../brokenMods'
import { dismissalId, leavesUpdater, noticeKey, reasonHash, type Dismissals } from '../updateDismiss'

type Notice = { path: string; kind: string; reason: string; stamp?: string; usmapWait?: number }

/** Needs an update as the window shows it, excluding dismissed notices and mods waiting for mappings. */
export const shownNeeds = (verdicts: Notice[], saved: Dismissals, norm: (p: string) => string = noticeKey) =>
  new Map(verdicts.filter(v => !v.usmapWait && needsUpdater(v.path, v) && !leavesUpdater(saved, v)).map(v => [norm(v.path), v.reason]))

/** The same facts for what a run does (turn off a mod it proves unsafe, decrypt only): every one, dismissed or not. */
export const actionNeeds = (verdicts: Notice[], _saved: Dismissals, norm: (p: string) => string = noticeKey) =>
  new Map(verdicts.filter(v => needsUpdater(v.path, v)).map(v => [norm(v.path), v.reason]))

/** Each dismissed main file and the dismissal that hides it. */
export const dismissedKeys = (verdicts: Notice[], saved: Dismissals) =>
  new Map(verdicts.filter(v => leavesUpdater(saved, v)).map(v => [noticeKey(v.path), dismissalId(saved[noticeKey(v.path)])]))

/** the app's own list never takes a mod whose notice is dismissed; a Send by the user and a mod's own retry stay as asked */
export const keepAsked = (keys: string[], ownList: boolean, dismissed: { has: (k: string) => boolean }) => (ownList ? keys.filter(k => !dismissed.has(k)) : keys)

/** a dismissed May crash mod keeps its row, so Update can still turn it off; a dismissal changes display, not Update */
export const riskyRowVerdicts = <V extends Notice>(verdicts: V[], inList: Set<string>, norm: (p: string) => string) =>
  verdicts.filter(v => v.kind === 'risky' && !inList.has(norm(v.path)))

/** Whether two answers judged the same files at `path`: a stamp is the game and those files. */
export const sameFiles = (was: Notice[], now: Notice[], path: string) => {
  const at = (vs: Notice[]) => vs.find(v => noticeKey(v.path) === noticeKey(path))?.stamp
  return Boolean(at(was)) && at(was) === at(now)
}

/** rows keyed by exact mod copy, so an on and an off copy stay two rows and a repeated handoff never shows one twice */
export const addRows = <M>(rows: M[], fresh: M[], key: (m: M) => string) => {
  const seen = new Set(rows.map(key))
  return [...rows, ...fresh.filter(f => !seen.has(key(f)) && seen.add(key(f)))]
}

/** Updates a mod row's path in place when a batch renames or toggles it before the end-of-batch reload. */
export function moveModRow<M extends { path: string; utoc: string; enabled: boolean }>(rows: M[], key: string, file: string, rowKey: (m: M) => string): M[] {
  const moved = noticeKey(file)
  if (moved === key) return rows
  if (rows.some(m => rowKey(m) === moved)) return rows.filter(m => rowKey(m) !== key)
  const utoc = file.replace(/\.(pak|bak_repak)$/i, '.utoc')
  return rows.map(m => (rowKey(m) === key ? { ...m, path: file, utoc, enabled: /\.pak$/i.test(file) } : m))
}

if (import.meta.env.DEV) {
  const dismissed = new Map([['glow', 'A']])
  console.assert(keepAsked(['glow', 'mesh'], true, dismissed).join() === 'mesh', 'Update never takes a mod dismissed since it was listed')
  console.assert(keepAsked(['glow'], false, dismissed).length === 1, 'a Send by the user takes a dismissed mod')
  {
    const on = 'C:/m/Glow_9999999_P.pak', off = 'C:/m/Glow_9999999_P.bak_repak'
    const rows = [on, off].map(path => ({ path, kind: 'vfx', reason: 'encrypted', stamp: 's' }))
    const hidden = dismissedKeys(rows, { [noticeKey(off)]: { stamp: 's', kind: 'vfx', reason: reasonHash('encrypted') } })
    console.assert(keepAsked(rows.map(v => noticeKey(v.path)), true, hidden).join() === noticeKey(on), 'Update keeps the on copy beside a dismissed off copy')
  }
  // two handoffs in a row (the second before the first's rows were in): one row a mod
  console.assert(addRows([{ path: 'A.pak' }], [{ path: 'a.PAK' }, { path: 'B.pak' }, { path: 'B.pak' }], r => r.path.toLowerCase()).length === 2, 'a mod sent twice is one row')
  // a dismissed May crash mod keeps its row: what Update does with it (turn it off) never changes with a dismissal
  console.assert(riskyRowVerdicts([{ path: 'm', kind: 'risky', reason: 'x' }], new Set(), p => p).length === 1, 'a dismissal never changes what Update does')
  const old = [{ path: 'C:/m/D.pak', kind: 'risky', reason: 'x', stamp: 'v1' }]
  console.assert(sameFiles(old, [{ ...old[0]!, path: 'c:/M/d.pak' }], 'C:/m/D.pak') && !sameFiles(old, [{ ...old[0]!, stamp: 'v2' }], 'C:/m/D.pak') && !sameFiles(old, [], 'C:/m/D.pak'), 'a warning about older files never counts for the copy that replaced them')
  // what a run does reads the verdict itself
  const glow = { path: 'C:/m/Glow_9999999_P.pak', kind: 'vfx', reason: 'Encrypted: x', stamp: 's' }
  const v = [glow]
  const saved = { [noticeKey(glow.path)]: { stamp: 's', kind: 'vfx', reason: reasonHash('Encrypted: x') } }
  console.assert(shownNeeds(v, saved).size === 0 && actionNeeds(v, saved).size === 1, 'a dismissed mod leaves Needs an update, its safety and decrypt-only facts stay')
  const waiting = { ...glow, reason: 'Waiting for mappings', usmapWait: 1 }
  console.assert(shownNeeds([waiting], {}).size === 0 && actionNeeds([waiting], {}).size === 1, 'a scan can report a mapping wait before the updater reloads its waiting rows')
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
