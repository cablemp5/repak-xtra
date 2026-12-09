// repakxtra: the Library's loadout sections (Settings > Library, or G, off by default): the built-in mods first under
// their own heading, then one heading per loadout that has a mod in the list, in the order of the Loadouts screen, and
// "Not in a loadout" last. A heading folds and opens its rows,
// remembered per loadout id. A mod in several loadouts has a row under each of them and is still one mod: everything
// that acts goes by its path. What needs one row of them (focus, a rename, a range, the scroll to it) goes to the one
// the user touched last (`at`), else to the first one shown. A search opens every heading for as long as it lasts.
import { useEffect, useLayoutEffect, useMemo, useState, useSyncExternalStore } from 'react'
import { ChevronRight } from 'lucide-react'
import { OTHER, OTHER_LABEL, groupKey, modKey, readLoadouts, screenOrder, useScreenOrder, type Loadout } from './loadoutStore'
import { canonKey } from './loadoutIdentity'
import { focusHead, focusRow, rowKey, type Spot } from './libraryFocus'
import { isBuiltin } from './builtinRows'
import { savedItem } from './storageCarryOver'
import { cue } from './sounds'
import { SwapText } from './motion'
import { plural } from './modName'
import { prefOn, useUiPref } from './uiPrefs'

type HasPath = { path: string }
export type Head = { id: string; name: string; label: string; count: number; open: boolean }
/** One line of the sectioned list: a heading, or a mod under it. */
export type Item<M> = { section: string; head: Head; mod?: undefined } | { section: string; head?: undefined; mod: M }

const NONE = 'none' // the section of the mods in no loadout (loadout ids are UUIDs)
const BUILTIN = 'builtin' // the built-in mods' section: a loadout never holds them
const CLOSED = 'repakxtra.library.closed' // the sections folded shut, by loadout id, kept between runs

/** The list's lines: `mods` in their order under each loadout that holds them. A loadout none of them is in has no heading. Pure. */
export function sectionItems<M extends HasPath>(mods: M[], loadouts: Pick<Loadout, 'id' | 'name' | 'label' | 'on'>[], isOpen: (id: string) => boolean): Item<M>[] {
  const holders = new Map<string, number[]>()
  loadouts.forEach((l, i) => { for (const k of new Set(l.on.map(canonKey))) { const in_ = holders.get(k); if (in_) in_.push(i); else holders.set(k, [i]) } })
  const under: M[][] = loadouts.map(() => [])
  const none: M[] = [], builtin: M[] = []
  for (const m of mods) {
    if (isBuiltin(m.path)) { builtin.push(m); continue }
    const held = holders.get(modKey(m.path))
    if (held) for (const i of held) under[i].push(m)
    else none.push(m)
  }
  const out: Item<M>[] = []
  const add = (id: string, name: string, label: string, list: M[]) => {
    if (!list.length) return
    const open = isOpen(id)
    out.push({ section: id, head: { id, name, label, count: list.length, open } })
    if (open) for (const mod of list) out.push({ section: id, mod })
  }
  add(BUILTIN, 'Built-in', OTHER, builtin)
  loadouts.forEach((l, i) => add(l.id, l.name, l.label, under[i]))
  add(NONE, 'Not in a loadout', OTHER, none)
  return out
}

/** The paths of every mod under each section, folded or not: what a heading's Select all takes. Pure. */
export function sectionMembers<M extends HasPath>(items: Item<M>[]): Map<string, string[]> {
  const by = new Map<string, string[]>()
  for (const it of items) if (it.mod) { const list = by.get(it.section); if (list) list.push(it.mod.path); else by.set(it.section, [it.mod.path]) }
  return by
}

/** Every one of these is checked (a group of none is not). Pure. */
export const allPicked = (paths: string[], picked: Set<string>) => paths.length > 0 && paths.every(p => picked.has(p))

/** The checked set after a heading's Select all: they all become checked, or all unchecked when they all were. Pure. */
export function toggleGroup(picked: Set<string>, paths: string[]): Set<string> {
  const next = new Set(picked)
  const off = allPicked(paths, picked)
  for (const p of paths) { if (off) next.delete(p); else next.add(p) }
  return next
}

/** Where an arrow key leads from line `i` (-1: nowhere yet): one line up or down, and in the grid views (cols > 1) one
 *  visual row, the headings being rows of their own. Pure. */
export function stepItem(heads: boolean[], i: number, key: string, cols: number): number {
  const last = heads.length - 1
  if (i < 0) return 0
  const clamp = (n: number) => Math.max(0, Math.min(last, n))
  if (key === 'arrowleft') return cols > 1 && !heads[i] && !heads[i - 1] ? i - 1 : i
  if (key === 'arrowright') return cols > 1 && !heads[i] && i < last && !heads[i + 1] ? i + 1 : i
  if (cols <= 1 || heads[i]) {
    if (key === 'arrowdown') return clamp(i + 1)
    if (cols <= 1 || i === 0 || heads[i - 1]) return clamp(i - 1)
    // up from a heading lands on the first card of the row above it
    let head = i - 1
    while (!heads[head]) head--
    return i - 1 - ((i - 2 - head) % cols)
  }
  let head = i
  while (!heads[head]) head--
  let end = i
  while (end < last && !heads[end + 1]) end++
  const n = i - head - 1
  if (key === 'arrowup') return n < cols ? head : i - cols
  if (i + cols <= end) return i + cols
  // the last row of cards may be shorter than the column
  return Math.floor(n / cols) < Math.floor((end - head - 1) / cols) ? end : end < last ? end + 1 : i
}

// The folded sections, shared so a reveal from elsewhere can open one
const readClosed = (): Set<string> => { try { const v = JSON.parse(savedItem(CLOSED) || '[]'); return new Set(Array.isArray(v) ? v : []) } catch { return new Set() } }
let closed = readClosed()
const listeners = new Set<() => void>()
const subscribe = (l: () => void) => { listeners.add(l); return () => { listeners.delete(l) } }
/** Remembers it, without the sections of loadouts that are gone. */
const setClosed = (next: Set<string>) => {
  const live = new Set(readLoadouts().map(l => l.id))
  closed = new Set([...next].filter(id => id === NONE || id === BUILTIN || live.has(id)))
  localStorage.setItem(CLOSED, JSON.stringify([...closed]))
  listeners.forEach(l => l())
}
const toggled = (set: Set<string>, id: string) => { const next = new Set(set); if (!next.delete(id)) next.add(id); return next }

/** Opens the first section of this mod when all of its sections are folded, so showing it from elsewhere shows it. */
export function revealSection(path: string) {
  if (!prefOn('library-sections')) return
  const key = modKey(path)
  const held = isBuiltin(path) ? [BUILTIN] : screenOrder(readLoadouts()).filter(l => l.on.some(k => canonKey(k) === key)).map(l => l.id)
  if (!held.length) held.push(NONE)
  if (held.every(id => closed.has(id))) setClosed(toggled(closed, held[0]))
}

let at = '' // the section of the row the user touched last
export const setSection = (section: string) => { at = section }
/** The list calls it for each press and focus in a row. */
export const touchSection = (el: EventTarget | null) => {
  const section = el instanceof Element ? el.closest<HTMLElement>('.mod-card[data-section]')?.dataset.section : undefined
  if (section !== undefined) at = section
}

export type Sections<M> = {
  items: Item<M>[]
  /** Which items are headings. */
  heads: boolean[]
  /** The mods of the rows shown, in order: a mod once per row of it. */
  rows: M[]
  /** The same rows without the built-ins, as the focus goes by them (libraryFocus.ts). */
  spots: Spot<M>[]
  /** The heading this listed mod is under when it has no row (folded). */
  headOf: (path: string) => string
  /** Scrolls to a section's heading, or to a mod's row in it. */
  bring: (section: string, path?: string) => void
  /** The mod's row is wanted: a fold made in this search opens again, else its first section does (remembered). */
  reveal: (path: string) => void
  fold: (id: string) => void
  /** The mods of a section, whether it is folded or not. */
  members: (id: string) => string[]
  /** The section of this mod's one row that takes focus, a rename, and the scroll. */
  sectionOf: (path: string) => string | undefined
  /** This mod's row under that section among `rows`, -1 without one. */
  rowAt: (path: string, section: string | undefined) => number
  /** The line of this mod's one row (sectionOf), -1 without one. */
  itemAt: (path: string | null | undefined) => number
  step: (key: string, cols: number, viewed: string | null, view: (mod: M) => void) => void
}
const NO_FOLDS: Set<string> = new Set()
const asKey = (section: string, path: string) => `${section}\n${path}`

/** The list in sections, or null while the option is off (nothing is worked out then). */
export function useLibrarySections<M extends HasPath>(mods: M[], query: string): Sections<M> | null {
  const on = useUiPref('library-sections')
  const order = useScreenOrder(on)
  const saved = useSyncExternalStore(subscribe, () => closed)
  const q = query.trim()
  const [inSearch, setInSearch] = useState({ q, closed: NO_FOLDS }) // folded while this search lasts
  if (inSearch.q !== q) setInSearch({ q, closed: NO_FOLDS })
  const shut = !q ? saved : inSearch.q === q ? inSearch.closed : NO_FOLDS
  // a deleted loadout's fold is forgotten with it
  useEffect(() => { if (on && [...closed].some(id => id !== NONE && id !== BUILTIN && !order.some(l => l.id === id))) setClosed(closed) }, [on, order])
  return useMemo(() => {
    if (!on) return null
    const items = sectionItems(mods, order, id => !shut.has(id))
    const held = sectionMembers(sectionItems(mods, order, () => true))
    const rows: M[] = [], spots: Spot<M>[] = []
    const rowIndex = new Map<string, number>(), itemIndex = new Map<string, number>(), first = new Map<string, string>()
    items.forEach((it, i) => {
      if (!it.mod) return
      const p = it.mod.path
      rowIndex.set(asKey(it.section, p), rows.length)
      itemIndex.set(asKey(it.section, p), i)
      if (!first.has(p)) first.set(p, it.section)
      rows.push(it.mod)
      if (!isBuiltin(p)) spots.push({ key: asKey(it.section, rowKey(p)), section: it.section, mod: it.mod })
    })
    const heads = items.map(it => Boolean(it.head))
    const fold = (id: string) => { if (q) setInSearch(s => ({ q, closed: toggled(s.q === q ? s.closed : NO_FOLDS, id) })); else setClosed(toggled(closed, id)) }
    const sectionOf = (path: string) => (rowIndex.has(asKey(at, path)) ? at : first.get(path))
    const itemAt = (path: string | null | undefined) => (path ? itemIndex.get(asKey(sectionOf(path) ?? '', path)) ?? -1 : -1)
    const step: Sections<M>['step'] = (key, cols, viewed, view) => {
      if (!items.length) return
      const headId = document.activeElement?.closest<HTMLElement>('.lib-head')?.dataset.section
      const head = headId === undefined ? -1 : items.findIndex(it => it.head && it.section === headId)
      if (head >= 0 && document.activeElement?.closest('.vf-grp-fold') && (key === 'arrowleft' || key === 'arrowright')) { // from Select all, sideways does nothing
        if (items[head].head!.open === (key === 'arrowleft')) { cue('tap', { emphasis: 'subtle' }); fold(headId!) }
        return
      }
      const from = head >= 0 ? head : itemAt(viewed)
      let to = stepItem(heads, from, key, cols)
      // never a built-in: on to the line beside it, the same way (sideways never to a heading)
      const way = key === 'arrowdown' || key === 'arrowright' ? 1 : -1
      while (items[to]?.mod && isBuiltin(items[to].mod!.path)) to += way
      const it = items[to]
      if (!it || to === from || (it.head && (key === 'arrowleft' || key === 'arrowright') && from >= 0)) return
      cue('select')
      showItem(to)
      if (it.head) { focusHead(it.section); return }
      at = it.section
      if (it.mod.path !== viewed) view(it.mod)
      focusRow(it.mod.path, it.section)
    }
    const headOf = (path: string) => { if (isBuiltin(path)) return BUILTIN; const k = modKey(path); return order.find(l => l.on.some(x => canonKey(x) === k))?.id ?? NONE }
    const reveal = (path: string) => { if (first.has(path)) return; if (q) setInSearch({ q, closed: NO_FOLDS }); else revealSection(path) }
    const bring = (section: string, path?: string) => showItem(path === undefined ? items.findIndex(it => it.head && it.section === section) : itemIndex.get(asKey(section, path)) ?? -1)
    return { items, heads, rows, spots, headOf, bring, reveal, fold, members: (id: string) => held.get(id) ?? [], sectionOf, itemAt, rowAt: (path: string, section: string | undefined) => rowIndex.get(asKey(section ?? '', path)) ?? -1, step }
  }, [on, mods, order, shut, q])
}

let showItem: (i: number) => void = () => undefined
/** ModsList gives this: brings a line of the list into view (a long list mounts it then). */
export const useShowItem = (show: (i: number) => void) => useLayoutEffect(() => { showItem = show }) // before App's own layout effects use it

/** A section's heading: the Mod Updater's group heading (vfx.css .vf-grp-fold), as a line of the list. */
export function SectionHead({ head, picked, onFold, onPick }: { head: Head; picked: boolean; onFold: (id: string) => void; onPick: (id: string) => void }) {
  const where = head.id === NONE || head.id === BUILTIN ? '' : `, in ${groupKey(head.label) === groupKey(OTHER) ? OTHER_LABEL : head.label.trim()}`
  // its own keys: Enter and Space press the button, instead of opening or switching the mod on show
  const own = (e: React.KeyboardEvent) => { if (e.key === 'Enter' || e.key === ' ') e.stopPropagation() }
  return (
    <h3 className="lib-head vf-grp-title" data-section={head.id}>
      <button type="button" className="vf-grp-fold" aria-expanded={head.open} onClick={() => onFold(head.id)} onKeyDown={own}
        title={`${head.name}${where} (click to ${head.open ? 'collapse' : 'show'})`}>
        <ChevronRight size={15} className="vf-grp-caret" aria-hidden="true" />
        <span className="vf-grp-name">{head.name}</span>
        <span className="vf-grp-count">{head.count}</span>
      </button>
      <button type="button" className="lib-head-pick" data-picked={picked} aria-label={`${picked ? 'Deselect' : 'Select'} all mods in ${head.name}`} onClick={() => onPick(head.id)} onKeyDown={own}
        title={picked ? `Uncheck the ${plural(head.count, 'mod')} in ${head.name}` : `Check all ${plural(head.count, 'mod')} in ${head.name}`}>
        <SwapText text={picked ? 'Deselect all' : 'Select all'} />
      </button>
    </h3>
  )
}

if (import.meta.env.DEV) {
  const m = (name: string) => ({ path: `C:/g/~mods/${name}.pak` })
  const l = (id: string, label: string, ...on: string[]) => ({ id, name: id.toUpperCase(), label, on: on.map(n => `|${n}`) })
  const show = (items: Item<{ path: string }>[]) => items.map(i => (i.head ? `[${i.head.name} ${i.head.count}]` : modKey(i.mod.path).slice(1))).join(' ')
  const mods = [m('b'), m('a'), m('c')]
  const all = [l('x', OTHER, 'a', 'b', 'a'), l('y', OTHER, 'gone'), l('z', OTHER, 'a')]
  console.assert(show(sectionItems(mods, all, () => true)) === '[X 2] b a [Z 1] a [Not in a loadout 1] c', `sections: the list's order under each loadout, a mod under each of its own, an empty one left out: ${show(sectionItems(mods, all, () => true))}`)
  console.assert(show(sectionItems(mods, all, id => id !== 'x')) === '[X 2] [Z 1] a [Not in a loadout 1] c', 'sections: a folded one keeps its heading and count')
  const skip = { path: 'C:/g/~mods/.repakxtra-builtin/repakxtra-skip-intro-movies_9999999_P.pak' }
  console.assert(show(sectionItems([...mods, skip], all, () => true)).startsWith('[Built-in 1] '), `sections: the built-ins first, under their own heading: ${show(sectionItems([...mods, skip], all, () => true))}`)
  console.assert(show(sectionItems(mods, [], () => true)) === '[Not in a loadout 3] b a c' && sectionItems([], all, () => true).length === 0, 'sections: no loadouts, and no mods')
  const held = sectionMembers(sectionItems(mods, all, () => false)) // folded: no mod rows, so nothing to take
  const open = sectionMembers(sectionItems(mods, all, () => true))
  console.assert(held.size === 0 && [...open].map(([id, p]) => `${id}:${p.map(x => x.slice(-5, -4)).join('')}`).join(' ') === 'x:ba z:a none:c', `sections: members by section: ${[...open].map(([id, p]) => `${id}:${p.length}`).join(' ')}`)
  const sel = new Set(['C:/g/~mods/a.pak'])
  const grp = ['C:/g/~mods/a.pak', 'C:/g/~mods/b.pak']
  console.assert(toggleGroup(sel, grp).size === 2 && toggleGroup(toggleGroup(sel, grp), grp).size === 0 && toggleGroup(sel, []).size === 1, 'sections: Select all checks the group, then unchecks it, and an empty group changes nothing')
  console.assert(toggleGroup(new Set(['z', ...grp]), grp).has('z') && !allPicked([], sel), 'sections: Deselect all keeps checked mods outside the group')
  const H = true, r = false
  const heads = [H, r, r, r, r, H, H, r] // a section of 4, one folded, one of 1
  const walk = (from: number[], key: string, cols: number) => from.map(i => stepItem(heads, i, key, cols)).join()
  console.assert(walk([0, 1, 4, 5, 6, 7], 'arrowdown', 1) === '1,2,5,6,7,7' && walk([7, 6, 5, 1, 0], 'arrowup', 1) === '6,5,4,0,0', 'arrows in a list: every line, headings too')
  console.assert(walk([0, 1, 2, 3, 4, 5], 'arrowdown', 3) === '1,4,4,4,5,6', 'arrows in a grid: down a visual row, into a shorter last one, then the next heading')
  console.assert(walk([4, 3, 2, 5, 6, 7], 'arrowup', 3) === '1,0,0,4,5,6', 'arrows in a grid: up a visual row, to the heading from the first one')
  console.assert(walk([1, 2, 4, 5, 7], 'arrowleft', 3) === '1,1,3,5,7' && walk([1, 4, 5, 7], 'arrowright', 3) === '2,4,5,7', `arrows in a grid: sideways inside the section: ${walk([1, 2, 4, 5, 7], 'arrowleft', 3)}`)
  console.assert(stepItem(heads, -1, 'arrowdown', 1) === 0, 'arrows: from nowhere to the first line')
}
