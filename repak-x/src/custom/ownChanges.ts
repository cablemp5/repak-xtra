// repakxtra: a change the app made itself is whole on disk when it is reported, so the checks after it need no wait for a copy still being written
import { modBase } from './loadoutIdentity'

type File = { path: string; modified_date?: number; file_size?: number; files_stamp?: string }
const KEEP = 10_000 // a listing later than this waits as for any change
const base = (path: string) => modBase(path.replace(/\//g, '\\').toLowerCase())
const sigOf = (m: File) => `${m.modified_date ?? ''}|${m.file_size ?? ''}|${m.files_stamp ?? ''}`

/** sig: the files the mark stands for, unknown until the new ones are listed */
const marks = new Map<string, { until: number; sig?: string }>()
/** The app changed these mods: installed, restored, updated, or deleted them. */
export const markOwn = (paths: string[], now = Date.now()) => {
  for (const [k, m] of marks) if (m.until < now) marks.delete(k)
  for (const p of paths) if (p) marks.set(base(p), { until: now + KEEP })
}
/** The app gave a mod's same files another path. */
export const markMoved = (file: File, at: string, now = Date.now()) => {
  markOwn([], now)
  for (const p of [file.path, at]) marks.set(base(p), { until: now + KEEP, sig: sigOf(file) })
}

/** Tells one check whether everything that changed since its last look is the app's own. A second change within `wait` is batched as before. */
export function ownStart(wait: number) {
  let was: Set<string> | null = null, last = -Infinity
  /** entries: `path|date|size|stamp` */
  return (entries: string[], now = Date.now()) => {
    const before = was, list = was = new Set(entries)
    if (!before) return false
    const cut = (e: string) => { const i = e.indexOf('|'); return [base(e.slice(0, i)), e.slice(i + 1)] as const }
    const added = entries.filter(e => !before.has(e)).map(cut), removed = [...before].filter(e => !list.has(e)).map(cut)
    if (!added.length && !removed.length) return false
    const live = (k: string) => { const m = marks.get(k); return m && m.until >= now ? m : undefined }
    // every one is looked at, so each mark is tied to the first files listed for it
    const mine = added.map(([k, sig]) => { const m = live(k); return m ? (m.sig ??= sig) === sig : false })
    if (mine.includes(false) || removed.some(([k]) => !live(k)) || now - last < wait) return false
    last = now
    return true
  }
}

/** Runs `go` once: after `wait`, or for the app's own change as soon as `ready` says so, never later than `wait`. Returns the cancel. */
export function startCheck(own: boolean, wait: number, ready: () => Promise<unknown>, go: () => void) {
  let over = false
  const run = () => { if (over) return; over = true; clearTimeout(t); go() }
  // oxlint-disable-next-line no-restricted-globals -- a debounce: several changes in a row get one check
  const t = setTimeout(run, wait)
  if (own) void ready().then(run, run)
  return () => { over = true; clearTimeout(t) }
}

if (import.meta.env.DEV) {
  const A = 'm\\a|1|1|x', A2 = 'm\\a|2|1|x', B = 'm\\b|1|1|x'
  const fresh = () => { marks.clear(); const s = ownStart(600); s([A], 0); return s }
  let s = fresh()
  console.assert(!s([A, B], 1000), 'own changes: a file copied into the folder keeps its wait')
  s = fresh(); markOwn(['M/B.pak'], 1000)
  console.assert(s([A, B], 1000), 'own changes: an install starts its checks at once')
  console.assert(!s([A, 'm\\b|2|1|x'], 5000), 'own changes: other files under an installed name are from outside')
  s = fresh(); markOwn(['M/B.pak'], 1000)
  console.assert(!s([A2, B], 1000), 'own changes: one outside change beside an install keeps the wait')
  s = fresh(); markOwn(['M/B.pak'], 1000)
  console.assert(!s([A, B], 1000 + KEEP + 1), 'own changes: a mark runs out')
  s = fresh(); markOwn(['M\\A.pak'], 1000)
  console.assert(s([], 1000), 'own changes: a delete starts them too')
  s = fresh(); markMoved({ path: 'M\\A.pak', modified_date: 1, file_size: 1, files_stamp: 'x' }, 'M\\C.pak', 1000)
  console.assert(s(['m\\c.pak|1|1|x'], 1000), 'own changes: a rename with the same files')
  markMoved({ path: 'M\\C.pak', modified_date: 1, file_size: 1, files_stamp: 'x' }, 'M\\C.bak_repak', 1200)
  console.assert(!s([], 1200), 'own changes: a second one within the wait is batched')
  s = fresh(); markMoved({ path: 'M\\A.pak', modified_date: 1, file_size: 1, files_stamp: 'x' }, 'M\\A.bak_repak', 1000)
  console.assert(!s([A2], 1000), 'own changes: a switch never vouches for other files')
  marks.clear()
}
