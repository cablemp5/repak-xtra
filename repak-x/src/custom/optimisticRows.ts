// repakxtra: rows change on click, a failure puts back only what it changed, and a list read meanwhile keeps the change
import { flippedPath, modBase } from './loadoutIdentity'
import { markMoved, markOwn } from './ownChanges'

export type Row = { path: string; [k: string]: any }
/** a row by its path, and the fields it gets (path too: a rename or a switch) */
export type RowChange = { path: string; set: Record<string, unknown> }
/** one change as made: from the path it had, at the path it has now, what it set and what was there before */
export type Applied = { from: string; at: string; set: Record<string, unknown>; prev: Record<string, unknown> }
/** a row taken out of the list (a delete), with the place it had */
export type Dropped<T extends Row = Row> = { row: T; index: number }

const same = (a: unknown, b: unknown) => a === b || JSON.stringify(a) === JSON.stringify(b)

/** each change against the rows now, leaving out a missing path or a move onto another row's path (undoing it would change that row) */
export function planRows(rows: readonly Row[], changes: RowChange[]): Applied[] {
  const out: Applied[] = []
  const taken = new Set<string>()
  const byPath = new Map<string, Row>()
  for (const row of rows) {
    taken.add(row.path.toLowerCase())
    if (changes.length > 1 && !byPath.has(row.path)) byPath.set(row.path, row)
  }
  for (const c of changes) {
    const r = changes.length > 1 ? byPath.get(c.path) : rows.find(x => x.path === c.path)
    if (!r) continue
    const at = typeof c.set.path === 'string' ? c.set.path : c.path
    if (at !== c.path && taken.has(at.toLowerCase())) continue
    taken.add(at.toLowerCase())
    const prev: Record<string, unknown> = {}
    for (const k of Object.keys(c.set)) prev[k] = r[k]
    out.push({ from: c.path, at, set: c.set, prev })
  }
  return out
}

const isList = (v: unknown): v is unknown[] => Array.isArray(v)
/** a list field (tags) changes by what it added and removed, so another change to the same list neither undoes it nor is undone by it */
const listField = (a: Applied, k: string) => isList(a.set[k]) && isList(a.prev[k])
const listDelta = (a: Applied, k: string) => {
  const to = a.set[k] as unknown[], was = a.prev[k] as unknown[]
  return { add: to.filter(x => !was.includes(x)), del: was.filter(x => !to.includes(x)) }
}
const patchList = (key: string, cur: unknown, drop: unknown[], put: unknown[]) => {
  const have = isList(cur) ? cur : []
  const merged = [...have.filter(x => !drop.includes(x)), ...put.filter(x => !have.includes(x))]
  return key === 'custom_tags' ? merged.sort() : merged
}

/** the rows with each change made (the row still at its old path; one already moved is left as it is, and a move onto a path another row has now is left out) */
export function applyRows<T extends Row>(rows: T[], applied: readonly Applied[], done = false): T[] {
  if (!applied.length) return rows
  const by = new Map(applied.map(a => [a.from, a]))
  const taken = new Set(rows.filter(r => !by.has(r.path) || by.get(r.path)!.at.toLowerCase() === r.path.toLowerCase()).map(r => r.path.toLowerCase()))
  const replaced = new Set<string>()
  let changed = false
  const next = rows.map(r => {
    const a = by.get(r.path)
    if (!a) return r
    const to = a.at.toLowerCase()
    if (to !== r.path.toLowerCase()) {
      if (taken.has(to)) {
        if (!done) return r
        replaced.add(to)
      }
      taken.add(to)
    }
    changed = true
    const out: Row = { ...r, ...a.set }
    for (const k of Object.keys(a.set)) if (listField(a, k)) { const d = listDelta(a, k); out[k] = patchList(k, r[k], d.del, d.add) }
    return out as T
  })
  if (!changed) return rows
  return replaced.size ? next.filter((r, i) => rows[i] !== r || !replaced.has(r.path.toLowerCase())) : next
}

/** puts back each change whose row still shows it (a list field gives back only its own part, a path another row has now is not taken back) */
export function revertRows<T extends Row>(rows: T[], applied: readonly Applied[]): T[] {
  if (!applied.length) return rows
  const by = new Map(applied.map(a => [a.at, a]))
  const has = new Set(rows.map(r => r.path.toLowerCase()))
  let changed = false
  const next = rows.map(r => {
    const a = by.get(r.path)
    if (!a || !Object.keys(a.set).every(k => (listField(a, k) ? isList(r[k]) : same(r[k], a.set[k])))) return r
    const back = typeof a.prev.path === 'string' ? a.prev.path.toLowerCase() : null
    if (back && back !== r.path.toLowerCase() && has.has(back)) return r
    changed = true
    const out: Row = { ...r, ...a.prev }
    for (const k of Object.keys(a.set)) if (listField(a, k)) { const d = listDelta(a, k); out[k] = patchList(k, r[k], d.add, d.del) }
    return out as T
  })
  return changed ? next : rows
}

/** the rows at these paths, with their places, before they are taken out */
export const planDrop = <T extends Row>(rows: readonly T[], paths: Iterable<string>): Dropped<T>[] => {
  const gone = new Set(paths)
  return rows.flatMap((row, index) => (gone.has(row.path) ? [{ row, index }] : []))
}
export const applyDrop = <T extends Row>(rows: T[], dropped: readonly Dropped[]): T[] => {
  if (!dropped.length) return rows
  const gone = new Set(dropped.map(d => d.row.path))
  const next = rows.filter(r => !gone.has(r.path))
  return next.length === rows.length ? rows : next
}
/** puts taken-out rows back at their places, unless a row with that path is already there (a list read since) */
export function restoreDropped<T extends Row>(rows: T[], dropped: readonly Dropped<T>[]): T[] {
  const have = new Set(rows.map(r => r.path))
  const back = dropped.filter(d => !have.has(d.row.path)).sort((a, b) => a.index - b.index)
  if (!back.length) return rows
  const next = [...rows]
  for (const d of back) next.splice(Math.min(d.index, next.length), 0, d.row)
  return next
}

/** where a mod file lands when its folder changes: fromRel and toRel are folder paths under the mods folder ("A/B"), null for the mods folder itself; null when the path does not end in fromRel */
export function movedPath(path: string, fromRel: string | null, toRel: string | null): string | null {
  const cut = Math.max(path.lastIndexOf('\\'), path.lastIndexOf('/'))
  if (cut < 0) return null
  const sep = path[cut], dir = path.slice(0, cut), file = path.slice(cut + 1)
  const rel = (fromRel ?? '').split('/').filter(Boolean).join(sep)
  if (rel && !dir.toLowerCase().endsWith(sep + rel.toLowerCase())) return null
  const root = rel ? dir.slice(0, dir.length - rel.length - 1) : dir
  const to = (toRel ?? '').split('/').filter(Boolean).join(sep)
  return `${root}${to ? sep + to : ''}${sep}${file}`
}

/** a folder id ("A/B") after a folder it is in, or it itself, became newId; null when it is not under oldId */
export const underFolder = (id: string | null | undefined, oldId: string, newId: string) =>
  !id ? null : id === oldId ? newId : id.startsWith(oldId + '/') ? newId + id.slice(oldId.length) : null

type Folder = { id: string; name: string; depth?: number; parent_id?: string | null; is_root?: boolean; [k: string]: any }
/** the folder list after a folder (and everything in it) became newId: a rename or a move. rootId: the mods folder's own id */
export function moveFolderTree<T extends Folder>(folders: T[], oldId: string, newId: string, rootId: string): T[] {
  return folders.map(f => {
    const id = f.is_root ? null : underFolder(f.id, oldId, newId)
    if (id === null) return f
    const cut = id.lastIndexOf('/')
    return { ...f, id, name: id.slice(cut + 1), depth: id.split('/').length, parent_id: cut < 0 ? rootId : id.slice(0, cut) }
  })
}

/** where a rename puts a mod: the new name, its priority ending (_9999999_P when it had none), and its on or off ending (rename_mod) */
export function renamedPath(path: string, newName: string): string {
  const cut = Math.max(path.lastIndexOf('\\'), path.lastIndexOf('/'))
  const dir = path.slice(0, cut + 1), file = path.slice(cut + 1)
  const ext = /\.bak_repak$/i.test(file) ? '.bak_repak' : /\.pak$/i.test(file) ? '.pak' : (file.match(/\.[^.]*$/)?.[0] ?? '')
  const stem = /\.bak_repak$/i.test(file) ? modBase(file) : file.slice(0, file.length - ext.length)
  const PRIORITY = /(_\d+_P)+$/
  const suffix = PRIORITY.test(newName) ? '' : stem.match(PRIORITY)?.[0] || '_9999999_P'
  return `${dir}${newName}${suffix}${ext}`
}

/** the file with a leading ! (Special) set or cleared */
export function specialPath(path: string, special: boolean): string {
  const cut = Math.max(path.lastIndexOf('\\'), path.lastIndexOf('/'))
  const file = path.slice(cut + 1).replace(/^!+/, '')
  return `${path.slice(0, cut + 1)}${special ? '!' : ''}${file}`
}

/** a mod's switch as a row change: where the switch puts its file, and the other state (enabled missing counts as on) */
export const flipChange = (m: { path: string; enabled?: boolean }): RowChange => ({ path: m.path, set: { path: flippedPath(m.path), enabled: m.enabled === false } })

/** a refused multi-mod switch that left some mods switched (xtra_toggle.rs: the game loaded them meanwhile): only a listing knows which */
export const someStayed = (reason?: string | null) => /These stayed switched/.test(reason ?? '')

// ---- the live list (App registers it), so Home and loadouts change the Library's rows too ----

type Patch = (f: (rows: Row[]) => Row[]) => void
type Hooks = { rows: Patch; move?: (from: string, to: string) => void }
let hooks: Hooks | null = null
/** doneAt: the stamp when the backend finished it. A listing started before then may predate it, so it keeps it too */
type Pending = { set?: Applied[]; drop?: Dropped[]; doneAt?: number }
const pending = new Set<Pending>()
let clock = 0
const listings = new WeakMap<object, number>()
let waiters: (() => void)[] = []
const working = () => [...pending].some(p => p.doneAt === undefined)
/** Resolves once the backend finished every change shown so far. */
export const settled = () => new Promise<void>(ok => { if (working()) waiters.push(ok); else ok() })
const finished = () => { if (working()) return; const go = waiters; waiters = []; go.forEach(f => f()) }

/** App: how rows change, and how a row's other state (its details) follows a new path */
export const setRowHooks = (h: Hooks | null) => { hooks = h }

/** App: when a listing of the mods folder was asked for (the earliest ask, for one shared by several callers) */
export const markListing = (listing: object) => { if (!listings.has(listing)) listings.set(listing, ++clock) }

/** a change to this row (by its old or its new path) is still out: the details panel stays on the file that is there */
export const isPending = (path: string) => [...pending].some(p => p.doneAt === undefined && p.set?.some(a => a.from === path || a.at === path))

export type ConfirmedToggle = { from: string; path: string; enabled: boolean; listing: number; retire: () => boolean }

/** Only a lone rename of the confirmed row can stand in for a fresh listing. */
export function acceptRename(change: ConfirmedToggle | null, rename: string[] | undefined, rows: Row[], listing: number) {
  if (!change || change.listing !== listing || rename?.length !== 2) return false
  const { from, path, enabled } = change
  return rename[0] === from && rename[1] === path && modBase(from) === modBase(path)
    && !rows.some(m => m.path === from) && rows.some(m => m.path === path && m.enabled === enabled)
    && change.retire()
}

/** a list keeps the changes still out, and those done after the listing was asked for (it may have read the folder before) */
export function withPending<T extends Row>(rows: T[], listing?: object): T[] {
  const asked = (listing && listings.get(listing)) ?? Infinity
  let r = rows
  for (const p of pending) {
    if (p.doneAt !== undefined && asked > p.doneAt) { pending.delete(p); continue } // read after the change: it shows it
    if (p.set) r = applyRows(r, p.set, p.doneAt !== undefined)
    if (p.drop) r = applyDrop(r, p.drop)
  }
  return r
}

/** a change went through: the row at `at` takes the backend's path and `also`, and a row already there (Replace) goes */
export function settleRow(at: string, path: string, also: Record<string, unknown> = {}) {
  if (at === path && !Object.keys(also).length) return
  if (at !== path) for (const p of pending) for (const a of p.set ?? []) { // a list read later replays the real path, and a change made on the predicted one follows it
    if (a.at === at) { a.at = path; if (typeof a.set.path === 'string') a.set = { ...a.set, path } }
    if (a.from === at) a.from = path
  }
  hooks?.rows(r => {
    const moving = r.find(x => x.path === at)
    if (!moving) return r
    return r.filter(x => x === moving || x.path.toLowerCase() !== path.toLowerCase() || at.toLowerCase() === path.toLowerCase())
      .map(x => (x === moving ? { ...x, ...also, path } : x))
  })
  if (at !== path) hooks?.move?.(at, path)
}

/** changes rows now: done() when the backend did it, undo(only?) puts back, settleSkipped(only?) shows a left-out change that went through */
export function changeRows(rows: readonly Row[], changes: RowChange[]) {
  const applied = planRows(rows, changes)
  const appliedPaths = new Set(applied.map(a => a.from))
  const skipped = changes.filter(c => !appliedPaths.has(c.path))
  const entry: Pending = { set: applied }
  pending.add(entry)
  if (applied.some(a => a.at !== a.from)) {
    const files = new Map(rows.map(r => [r.path, r]))
    for (const a of applied) if (a.at !== a.from) markMoved(files.get(a.from)!, a.at)
  }
  hooks?.rows(r => applyRows(r, applied))
  for (const a of applied) if (a.at !== a.from) hooks?.move?.(a.from, a.at)
  return {
    applied,
    done: () => { entry.doneAt = ++clock; finished() },
    // No older listing can still need the replay when the watcher confirms this one change.
    retire: () => entry.doneAt !== undefined && pending.size === 1 && pending.delete(entry),
    undo: (only?: (from: string) => boolean) => {
      const back = only ? applied.filter(a => only(a.from)) : applied
      const undoing = new Set(back)
      entry.set = entry.set?.filter(a => !undoing.has(a))
      if (!entry.set?.length) { pending.delete(entry); finished() }
      hooks?.rows(r => revertRows(r, back))
      for (const a of back) if (a.at !== a.from) hooks?.move?.(a.at, a.from)
      return back
    },
    settleSkipped: (only?: (from: string) => boolean) => {
      for (const c of skipped) {
        if (only && !only(c.path)) continue
        const { path, ...also } = c.set
        settleRow(c.path, typeof path === 'string' ? path : c.path, also)
      }
    },
  }
}

/** takes these rows out now. undo(only?): puts them back, or those `only` picks */
export function dropRows<T extends Row>(rows: readonly T[], paths: Iterable<string>) {
  const dropped = planDrop(rows, paths)
  const entry: Pending = { drop: dropped }
  pending.add(entry)
  markOwn(dropped.map(d => d.row.path))
  hooks?.rows(r => applyDrop(r, dropped))
  return {
    dropped,
    done: () => { entry.doneAt = ++clock; finished() },
    undo: (only?: (path: string) => boolean) => {
      const back = only ? dropped.filter(d => only(d.row.path)) : dropped
      entry.drop = entry.drop?.filter(d => !(back as Dropped[]).includes(d))
      if (!entry.drop?.length) { pending.delete(entry); finished() }
      hooks?.rows(r => restoreDropped(r, back))
      return back
    },
  }
}

if (import.meta.env.DEV) {
  const rows = [{ path: 'M\\A.pak', enabled: true }, { path: 'M\\B.bak_repak', enabled: false }, { path: 'M\\C.pak', enabled: true, tags: ['x'] }]
  const plan = planRows(rows, [{ path: 'M\\A.pak', set: { path: 'M\\A.bak_repak', enabled: false } }, { path: 'M\\C.pak', set: { tags: ['x', 'y'] } }, { path: 'M\\Gone.pak', set: { enabled: false } }])
  console.assert(plan.length === 2 && plan[0]?.at === 'M\\A.bak_repak' && plan[0]?.prev.enabled === true, 'a plan keeps what was there, and skips a row that is not')
  const on = applyRows(rows, plan)
  console.assert(on[0]?.path === 'M\\A.bak_repak' && on[0]?.enabled === false && on[1] === rows[1] && same(on[2]?.tags, ['x', 'y']), 'changes land on their rows, others keep their identity')
  console.assert(same(revertRows(on, plan), rows), 'a revert puts back exactly what was changed')
  console.assert(same(revertRows(on, plan.slice(1)), [on[0], rows[1], rows[2]]), 'a partial revert leaves the change that went through')
  const since = on.map(r => (r.path === 'M\\C.pak' ? { ...r, tags: ['z'] } : r))
  console.assert(revertRows(since, plan)[2]?.tags?.[0] === 'z', 'a row something else changed since is left alone')
  console.assert(same(applyRows(on, plan), on), 'a change already made is not made twice')
  const dropped = planDrop(rows, ['M\\A.pak', 'M\\C.pak'])
  const left = applyDrop(rows, dropped)
  console.assert(left.length === 1 && same(restoreDropped(left, dropped), rows), 'dropped rows come back at their places')
  console.assert(restoreDropped(rows, dropped) === rows, 'a row a list read since has is not added twice')
  console.assert(movedPath('C:\\M\\~mods\\A\\x.pak', 'A', 'B/C') === 'C:\\M\\~mods\\B\\C\\x.pak' && movedPath('C:\\M\\~mods\\x.pak', null, 'A') === 'C:\\M\\~mods\\A\\x.pak'
    && movedPath('C:\\M\\~mods\\A\\B\\x.pak', 'A/B', null) === 'C:\\M\\~mods\\x.pak' && movedPath('C:\\M\\~mods\\Q\\x.pak', 'A', null) === null, 'a move keeps the file name under the new folder')
  console.assert(underFolder('A/B', 'A', 'Z') === 'Z/B' && underFolder('AB', 'A', 'Z') === null && underFolder('A', 'A', 'P/A') === 'P/A', 'folder ids follow their folder')
  const tree = moveFolderTree([{ id: '~mods', name: '~mods', is_root: true, depth: 0 }, { id: 'A', name: 'A', depth: 1, parent_id: '~mods' }, { id: 'A/B', name: 'B', depth: 2, parent_id: 'A' }], 'A', 'P/A2', '~mods')
  console.assert(tree[1]?.id === 'P/A2' && tree[1]?.name === 'A2' && tree[1]?.parent_id === 'P' && tree[2]?.id === 'P/A2/B' && tree[2]?.depth === 3 && tree[2]?.parent_id === 'P/A2', 'a folder move carries its subfolders')
  console.assert(renamedPath('C:\\M\\Old_9999999_P.pak', 'New') === 'C:\\M\\New_9999999_P.pak' && renamedPath('C:\\M\\Old.bak_repak', 'New') === 'C:\\M\\New_9999999_P.bak_repak'
    && renamedPath('C:\\M\\Old_99_P.pak.bak_repak', 'New_9_P') === 'C:\\M\\New_9_P.bak_repak'
    && renamedPath('C:\\M\\Old_99_P.pak_disabled', 'New') === 'C:\\M\\New_99_P.pak_disabled', 'a rename keeps the priority and the on or off ending')
  console.assert(specialPath('C:\\M\\x.pak', true) === 'C:\\M\\!x.pak' && specialPath('C:\\M\\!x.pak', false) === 'C:\\M\\x.pak', 'Special sets or clears the leading !')
  console.assert(planRows([{ path: 'M\\X.pak' }, { path: 'M\\X.bak_repak' }], [{ path: 'M\\X.pak', set: { path: 'M\\X.bak_repak' } }]).length === 0, 'a move onto a path another row has is left out')
  {
    // a listing asked before a change finished keeps it, and one asked after ends it
    const older = {}, newer = {}
    markListing(older)
    const h = changeRows([{ path: 'M\\T.pak', tags: [] }], [{ path: 'M\\T.pak', set: { tags: ['n'] } }])
    h.done()
    markListing(newer)
    console.assert(same(withPending([{ path: 'M\\T.pak', tags: [] }], older)[0]?.tags, ['n']), 'an older listing keeps a done change')
    console.assert(same(withPending([{ path: 'M\\T.pak', tags: ['n'] }], newer)[0]?.tags, ['n']) && same(withPending([{ path: 'M\\T.pak', tags: [] }], older)[0]?.tags, []), 'a newer listing ends it')
  }
  {
    // two tags added in a row: the first fails, only its tag goes, and a list read later does not bring it back
    const hx = changeRows([{ path: 'M\\O.pak', custom_tags: [] }], [{ path: 'M\\O.pak', set: { custom_tags: ['x'] } }])
    const hy = changeRows([{ path: 'M\\O.pak', custom_tags: ['x'] }], [{ path: 'M\\O.pak', set: { custom_tags: ['x', 'y'] } }])
    const shown = applyRows(applyRows([{ path: 'M\\O.pak', custom_tags: [] as string[] }], hx.applied), hy.applied)
    const afterFail = revertRows(shown, hx.applied)
    console.assert(same(afterFail[0]?.custom_tags, ['y']), 'a failed tag leaves the tag that went through')
    hx.undo()
    console.assert(same(withPending([{ path: 'M\\O.pak', custom_tags: [] }])[0]?.custom_tags, ['y']), 'a list read keeps the later tag only')
    hy.undo()
    console.assert(same(withPending([{ path: 'M\\O.pak', custom_tags: [] }])[0]?.custom_tags, []), 'both failed: nothing stays')
    // out of order: the later tag is done first, the earlier one second
    const early = {}
    markListing(early)
    const ox = changeRows([{ path: 'M\\Q.pak', custom_tags: [] }], [{ path: 'M\\Q.pak', set: { custom_tags: ['x'] } }])
    const oy = changeRows([{ path: 'M\\Q.pak', custom_tags: ['x'] }], [{ path: 'M\\Q.pak', set: { custom_tags: ['x', 'y'] } }])
    oy.done(); ox.done()
    console.assert(same(withPending([{ path: 'M\\Q.pak', custom_tags: [] }], early)[0]?.custom_tags, ['x', 'y']), 'both tags stay for a list read before them')
  }
  {
    // a move replayed over a list that has a different row at the destination adds no second row there
    const h = changeRows([{ path: 'M\\D.pak' }], [{ path: 'M\\D.pak', set: { path: 'M\\E.pak' } }])
    const fresh = withPending([{ path: 'M\\D.pak' }, { path: 'M\\E.pak' }])
    console.assert(fresh.length === 2 && new Set(fresh.map(r => r.path)).size === 2, 'a replayed move does not duplicate the destination row')
    const reused = revertRows([{ path: 'M\\E.pak' }, { path: 'M\\D.pak' }], h.applied)
    console.assert(reused.filter(r => r.path === 'M\\D.pak').length === 1, 'a revert does not take a path another row has')
    h.undo()
  }
  {
    const before = [{ path: 'A' }, { path: 'B' }]
    const moves = before.map(r => ({ path: r.path, set: { path: 'new/' + r.path } }))
    const listing = {}
    markListing(listing)
    const batch = changeRows(before, moves)
    console.assert(same(applyRows(before, batch.applied).map(r => r.path), ['new/A', 'new/B']), 'both moves show before the reply')
    settleRow('new/A', 'new/A', { folder_id: 'new' })
    settleRow('new/B', 'new/B', { folder_id: 'new' })
    batch.done()
    for (const a of ['A', 'new/A']) for (const b of ['B', 'new/B']) {
      const replay = withPending([{ path: a }, { path: b }], listing)
      console.assert(same(replay.map(r => r.path), ['new/A', 'new/B']), 'both moves stay visible', a, b)
    }
    const partial = {}
    markListing(partial)
    const one = changeRows(before, moves)
    settleRow('new/A', 'new/A', { folder_id: 'new' })
    one.undo(p => p === 'B')
    one.done()
    console.assert(same(withPending(before, partial).map(r => r.path), ['new/A', 'B']), 'a failed second move restores only its own path')
  }
  {
    const early = {}
    markListing(early)
    const h = changeRows([{ path: 'M\\P.pak' }], [{ path: 'M\\P.pak', set: { path: 'M\\PQ.pak' } }])
    settleRow('M\\PQ.pak', 'M\\P2.pak') // Replace: the backend put it where another row was
    h.done()
    const replaced = withPending([{ path: 'M\\P.pak', name: 'source' }, { path: 'M\\P2.pak', name: 'old' }], early)
    console.assert(same(replaced, [{ path: 'M\\P2.pak', name: 'source' }]), 'a replace keeps the moved row at the new path')
    const t = changeRows([{ path: 'M\\U.pak', custom_tags: ['b', 'a'] }], [{ path: 'M\\U.pak', set: { custom_tags: ['a', 'b', 'c'] } }])
    console.assert(same(withPending([{ path: 'M\\U.pak', custom_tags: ['b', 'a'] }])[0]?.custom_tags, ['a', 'b', 'c']), 'merged custom tags stay sorted')
    t.undo()
  }
  {
    // the checks after a switch wait for its file to have moved
    const h = changeRows([{ path: 'M\\W.pak' }], [{ path: 'M\\W.pak', set: { path: 'M\\W.bak_repak' } }])
    void settled()
    console.assert(waiters.length === 1, 'a change still out holds the checks')
    h.done()
    console.assert(waiters.length === 0, 'and lets them go when it is done')
  }
  {
    // a rename lands at another path than predicted: an older list read replays the real one, and a later change follows it
    const early = {}
    markListing(early)
    const h = changeRows([{ path: 'M\\R.pak' }], [{ path: 'M\\R.pak', set: { path: 'M\\S.pak' } }])
    settleRow('M\\S.pak', 'M\\S2.pak')
    h.done()
    console.assert(withPending([{ path: 'M\\R.pak' }], early)[0]?.path === 'M\\S2.pak', 'a list read before the rename shows the real path')
  }
}
