// repakxtra: enabled mods that clash (same priority, same files), checked in the background as the enabled set changes
import { useEffect, useSyncExternalStore } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { settled } from './optimisticRows'
import { ownStart, startCheck } from './ownChanges'

type Clash = { mod_paths: string[] }

/** One spelling per file: the clash check walks the folder itself, so slashes and case may differ from the mod list. */
const norm = (path: string) => path.replace(/\//g, '\\').toLowerCase()

/** Each clashing mod, and the mods it shares a file with. */
let clashing = new Map<string, Set<string>>()
let groups = 0
let version = 0
/** The clashing mods' paths as the check spelled them. */
let spelled = new Map<string, string>()
const listeners = new Set<() => void>()
const subscribe = (l: () => void) => { listeners.add(l); return () => { listeners.delete(l) } }
const set = (next: Map<string, Set<string>>, n = 0) => { clashing = next; groups = n; version++; listeners.forEach(l => l()) }

/** How many groups of mods clash: mods joined by any shared clash are one group (A with B and B with C is one). */
export function countGroups(clashes: Clash[]) {
  const parent = new Map<string, string>()
  const root = (k: string): string => { const p = parent.get(k) ?? k; if (p === k) return k; const r = root(p); parent.set(k, r); return r }
  for (const c of clashes) {
    const [first, ...rest] = c.mod_paths.map(norm)
    if (!first) continue
    parent.set(root(first), root(first))
    for (const k of rest) parent.set(root(k), root(first))
  }
  return new Set([...parent.keys()].map(root)).size
}

/** who clashes with whom, both ways; not the whole group, so A and C stay apart when A clashes with B and B with C */
export function clashPairs(clashes: Clash[]) {
  const pairs = new Map<string, Set<string>>()
  for (const c of clashes) {
    const mods = [...new Set(c.mod_paths.map(norm))]
    for (const a of mods) {
      let of = pairs.get(a)
      if (!of) pairs.set(a, (of = new Set()))
      for (const b of mods) if (b !== a) of.add(b)
    }
  }
  return pairs
}

/** The background check's answer: each enabled mod's path once, and the clashing pairs by their place in that list. */
type Pairs = { paths: string[]; pairs: [number, number][] }
const clashesOf = ({ paths, pairs }: Pairs): Clash[] => pairs.map(pair => ({ mod_paths: pair.flatMap(at => paths[at] ?? []) }))

type Row = { path: string; enabled?: boolean; modified_date?: number; file_size?: number; files_stamp?: string }
/** What the check goes by: the enabled mods, each with all of its files (files_stamp: a new .utoc alone is another file list). */
const watched = (mods: Row[]) => mods.filter(m => m.enabled).map(m => `${norm(m.path)}|${m.modified_date ?? ''}|${m.file_size ?? ''}|${m.files_stamp ?? ''}`).sort().join('\n')

const ownChange = ownStart(600)
/** re-checks after enabled mods change or one is replaced; a loadout switch flips several at once, so one check */
export function useConflictWatch(mods: Row[]) {
  const key = watched(mods)
  useEffect(() => {
    const own = ownChange(key ? key.split('\n') : [])
    if (!key) { if (clashing.size) set(new Map()); return }
    let live = true
    const cancel = startCheck(own, 600, settled, () => {
      invoke<Pairs>('check_mod_clashes', { quiet: true, pairsOnly: true })
        .then(clashesOf)
        .then(r => { if (!live) return; spelled = new Map(r.flatMap(c => c.mod_paths.map(p => [norm(p), p] as const))); set(clashPairs(r), countGroups(r)) })
        .catch(() => { if (live && clashing.size) set(new Map()) }) // no game folder (or the check failed): no stale red marks
    })
    return () => { live = false; cancel() }
  }, [key])
}

export const useConflictCount = () => { useSyncExternalStore(subscribe, () => version); return groups }
/** Whether this mod clashes with another enabled one. */
export const useIsConflicting = (path: string) => useSyncExternalStore(subscribe, () => clashing.has(norm(path)))

const NONE: string[] = []
/** The mods this one clashes with, by name. */
export const useClashesOf = (path: string) => {
  const of = useSyncExternalStore(subscribe, () => clashing.get(norm(path)))
  return of ? [...of].map(k => spelled.get(k) ?? k).sort((a, b) => a.localeCompare(b)) : NONE
}

/** The badges pointed at or focused now (ConflictBadge.tsx), the newest last: its mod's clashes are the rows tinted. */
let pointed: { path: string }[] = []
/** Tints the rows of the mods this one clashes with, until the returned function runs. */
export const pointClash = (path: string) => {
  const mine = { path: norm(path) }
  pointed = [...pointed, mine]
  listeners.forEach(l => l())
  return () => { pointed = pointed.filter(p => p !== mine); listeners.forEach(l => l()) }
}
/** Whether this mod clashes with the one whose Conflict badge is pointed at. */
export const useClashPointed = (path: string) =>
  useSyncExternalStore(subscribe, () => Boolean(pointed.length && clashing.get(pointed[pointed.length - 1].path)?.has(norm(path))))

if (import.meta.env.DEV) {
  console.assert(norm('C:/Games/~mods/A_9999999_P.pak') === norm('c:\\games\\~MODS\\a_9999999_p.pak'), 'conflict paths match across slashes and case')
  const c = (...mod_paths: string[]) => ({ file_path: '', mod_paths })
  console.assert(countGroups([c('a', 'b'), c('b', 'c'), c('d', 'e')]) === 2, 'chained clashes are one group')
  console.assert(countGroups([]) === 0, 'no clashes, no groups')
  const row = { path: 'a.pak', enabled: true, modified_date: 1, file_size: 2 }
  console.assert(watched([{ ...row, files_stamp: '|5.1|9.1' }]) !== watched([{ ...row, files_stamp: '|5.1|9.2' }]), 'a new .utoc alone is checked again')
  console.assert(JSON.stringify(clashesOf({ paths: ['a', 'b', 'c'], pairs: [[0, 2], [1, 2]] })) === '[{"mod_paths":["a","c"]},{"mod_paths":["b","c"]}]', 'pairs by place are the pairs by path')
  const pairs = clashPairs([c('A', 'b'), c('b', 'c'), c('a', 'B', 'b')])
  console.assert([...pairs].map(([k, v]) => `${k}:${[...v].join()}`).join(' ') === 'a:b b:a,c c:b', 'clash pairs: both ways, once, never itself, and not through a third mod')
  console.assert(clashPairs([c('a', 'a')]).get('a')?.size === 0, 'clash pairs: one mod named twice clashes with none')
}
