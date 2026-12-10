// repakxtra: rows change on click, before the backend answers. A failed change puts back exactly what it changed (a row
// something else changed since is left alone), and a list read while a change is still out keeps the change.
import { flippedPath, modBase } from './loadoutIdentity'

export type Row = { path: string; [k: string]: any }
/** a row by its path, and the fields it gets (path too: a rename or a switch) */
export type RowChange = { path: string; set: Record<string, unknown> }
/** one change as made: from the path it had, at the path it has now, what it set and what was there before */
export type Applied = { from: string; at: string; set: Record<string, unknown>; prev: Record<string, unknown> }
/** a row taken out of the list (a delete), with the place it had */
export type Dropped<T extends Row = Row> = { row: T; index: number }

const same = (a: unknown, b: unknown) => a === b || JSON.stringify(a) === JSON.stringify(b)

/** what each change will do to the rows as they are now. Left out: a path no row has, and a move onto a path another row
 * already has (an on and an off copy, a name taken), since putting it back would then change that row too */
export function planRows(rows: readonly Row[], changes: RowChange[]): Applied[] {
  const out: Applied[] = []
  const taken = new Set(rows.map(r => r.path.toLowerCase()))
  for (const c of changes) {
    const r = rows.find(x => x.path === c.path)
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

/** the rows with each change made (the row still at its old path; one already moved is left as it is) */
export function applyRows<T extends Row>(rows: T[], applied: readonly Applied[]): T[] {
  if (!applied.length) return rows
  const by = new Map(applied.map(a => [a.from, a]))
  let changed = false
  const next = rows.map(r => {
    const a = by.get(r.path)
    if (!a) return r
    changed = true
    return { ...r, ...a.set }
  })
  return changed ? next : rows
}

/** puts back each change whose row still shows it */
export function revertRows<T extends Row>(rows: T[], applied: readonly Applied[]): T[] {
  if (!applied.length) return rows
  const by = new Map(applied.map(a => [a.at, a]))
  let changed = false
  const next = rows.map(r => {
    const a = by.get(r.path)
    if (!a || !Object.keys(a.set).every(k => same(r[k], a.set[k]))) return r
    changed = true
    return { ...r, ...a.prev }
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

/** App: how rows change, and how a row's other state (its details) follows a new path */
export const setRowHooks = (h: Hooks | null) => { hooks = h }

/** App: when a listing of the mods folder was asked for (the earliest ask, for one shared by several callers) */
export const markListing = (listing: object) => { if (!listings.has(listing)) listings.set(listing, ++clock) }

/** a change to this row (by its old or its new path) is still out: the details panel stays on the file that is there */
export const isPending = (path: string) => [...pending].some(p => p.doneAt === undefined && p.set?.some(a => a.from === path || a.at === path))

/** a list keeps the changes still out, and those done after the listing was asked for (it may have read the folder before) */
export function withPending<T extends Row>(rows: T[], listing?: object): T[] {
  const asked = (listing && listings.get(listing)) ?? Infinity
  let r = rows
  for (const p of pending) {
    if (p.doneAt !== undefined && asked > p.doneAt) { pending.delete(p); continue } // read after the change: it shows it
    if (p.set) r = applyRows(r, p.set)
    if (p.drop) r = applyDrop(r, p.drop)
  }
  return r
}

/** after a change went through: the row at `at` gets the path the backend gave (Keep both adds a number) and `also`. A row
 * already at that path was replaced on disk (Replace), so it goes */
export function settleRow(at: string, path: string, also: Record<string, unknown> = {}) {
  if (at === path && !Object.keys(also).length) return
  hooks?.rows(r => {
    const moving = r.find(x => x.path === at)
    if (!moving) return r
    return r.filter(x => x === moving || x.path.toLowerCase() !== path.toLowerCase() || at.toLowerCase() === path.toLowerCase())
      .map(x => (x === moving ? { ...x, ...also, path } : x))
  })
  if (at !== path) hooks?.move?.(at, path)
}

/** changes these rows now. done(): the backend did it. undo(only?): puts back every change, or those `only` picks (by old
 * path). settleSkipped(only?): a change left out at the start (its path was taken) that went through shows now */
export function changeRows(rows: readonly Row[], changes: RowChange[]) {
  const applied = planRows(rows, changes)
  const skipped = changes.filter(c => !applied.some(a => a.from === c.path))
  const entry: Pending = { set: applied }
  pending.add(entry)
  hooks?.rows(r => applyRows(r, applied))
  for (const a of applied) if (a.at !== a.from) hooks?.move?.(a.from, a.at)
  return {
    applied,
    done: () => { entry.doneAt = ++clock },
    undo: (only?: (from: string) => boolean) => {
      const back = only ? applied.filter(a => only(a.from)) : applied
      entry.set = entry.set?.filter(a => !back.includes(a))
      if (!entry.set?.length) pending.delete(entry)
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
  hooks?.rows(r => applyDrop(r, dropped))
  return {
    dropped,
    done: () => { entry.doneAt = ++clock },
    undo: (only?: (path: string) => boolean) => {
      const back = only ? dropped.filter(d => only(d.row.path)) : dropped
      entry.drop = entry.drop?.filter(d => !(back as Dropped[]).includes(d))
      if (!entry.drop?.length) pending.delete(entry)
      hooks?.rows(r => restoreDropped(r, back))
      return back
    },
  }
}

if (import.meta.env.DEV) {
  const rows = [{ path: 'M\\A.pak', enabled: true }, { path: 'M\\B.bak_repak', enabled: false }, { path: 'M\\C.pak', enabled: true, tags: ['x'] }]
  const plan = planRows(rows, [{ path: 'M\\A.pak', set: { path: 'M\\A.bak_repak', enabled: false } }, { path: 'M\\C.pak', set: { tags: ['x', 'y'] } }, { path: 'M\\Gone.pak', set: { enabled: false } }])
  console.assert(plan.length === 2 && plan[0].at === 'M\\A.bak_repak' && plan[0].prev.enabled === true, 'a plan keeps what was there, and skips a row that is not')
  const on = applyRows(rows, plan)
  console.assert(on[0].path === 'M\\A.bak_repak' && on[0].enabled === false && on[1] === rows[1] && same(on[2].tags, ['x', 'y']), 'changes land on their rows, others keep their identity')
  console.assert(same(revertRows(on, plan), rows), 'a revert puts back exactly what was changed')
  console.assert(same(revertRows(on, plan.slice(1)), [on[0], rows[1], rows[2]]), 'a partial revert leaves the change that went through')
  const since = on.map(r => (r.path === 'M\\C.pak' ? { ...r, tags: ['z'] } : r))
  console.assert(revertRows(since, plan)[2].tags?.[0] === 'z', 'a row something else changed since is left alone')
  console.assert(same(applyRows(on, plan), on), 'a change already made is not made twice')
  const dropped = planDrop(rows, ['M\\A.pak', 'M\\C.pak'])
  const left = applyDrop(rows, dropped)
  console.assert(left.length === 1 && same(restoreDropped(left, dropped), rows), 'dropped rows come back at their places')
  console.assert(restoreDropped(rows, dropped) === rows, 'a row a list read since has is not added twice')
  console.assert(movedPath('C:\\M\\~mods\\A\\x.pak', 'A', 'B/C') === 'C:\\M\\~mods\\B\\C\\x.pak' && movedPath('C:\\M\\~mods\\x.pak', null, 'A') === 'C:\\M\\~mods\\A\\x.pak'
    && movedPath('C:\\M\\~mods\\A\\B\\x.pak', 'A/B', null) === 'C:\\M\\~mods\\x.pak' && movedPath('C:\\M\\~mods\\Q\\x.pak', 'A', null) === null, 'a move keeps the file name under the new folder')
  console.assert(underFolder('A/B', 'A', 'Z') === 'Z/B' && underFolder('AB', 'A', 'Z') === null && underFolder('A', 'A', 'P/A') === 'P/A', 'folder ids follow their folder')
  const tree = moveFolderTree([{ id: '~mods', name: '~mods', is_root: true, depth: 0 }, { id: 'A', name: 'A', depth: 1, parent_id: '~mods' }, { id: 'A/B', name: 'B', depth: 2, parent_id: 'A' }], 'A', 'P/A2', '~mods')
  console.assert(tree[1].id === 'P/A2' && tree[1].name === 'A2' && tree[1].parent_id === 'P' && tree[2].id === 'P/A2/B' && tree[2].depth === 3 && tree[2].parent_id === 'P/A2', 'a folder move carries its subfolders')
  console.assert(renamedPath('C:\\M\\Old_9999999_P.pak', 'New') === 'C:\\M\\New_9999999_P.pak' && renamedPath('C:\\M\\Old.bak_repak', 'New') === 'C:\\M\\New_9999999_P.bak_repak'
    && renamedPath('C:\\M\\Old_99_P.pak.bak_repak', 'New_9_P') === 'C:\\M\\New_9_P.bak_repak', 'a rename keeps the priority and the on or off ending')
  console.assert(specialPath('C:\\M\\x.pak', true) === 'C:\\M\\!x.pak' && specialPath('C:\\M\\!x.pak', false) === 'C:\\M\\x.pak', 'Special sets or clears the leading !')
  console.assert(planRows([{ path: 'M\\X.pak' }, { path: 'M\\X.bak_repak' }], [{ path: 'M\\X.pak', set: { path: 'M\\X.bak_repak' } }]).length === 0, 'a move onto a path another row has is left out')
  {
    // a listing asked before a change finished keeps it, and one asked after ends it
    const older = {}, newer = {}
    markListing(older)
    const h = changeRows([{ path: 'M\\T.pak', tags: [] }], [{ path: 'M\\T.pak', set: { tags: ['n'] } }])
    h.done()
    markListing(newer)
    console.assert(same(withPending([{ path: 'M\\T.pak', tags: [] }], older)[0].tags, ['n']), 'an older listing keeps a done change')
    console.assert(same(withPending([{ path: 'M\\T.pak', tags: ['n'] }], newer)[0].tags, ['n']) && same(withPending([{ path: 'M\\T.pak', tags: [] }], older)[0].tags, []), 'a newer listing ends it')
  }
}