// repakxtra: the Library list mounts only the rows near the viewport once it is long (ModsList.tsx). Measured at 2,000
// mods every row mounted made a search or an on/off switch take 130 to 290 ms. The rest of the list is two spacers
// whose heights stand in for the rows above and below, in the list's own flow (flex column or CSS grid), so the
// cards keep their normal layout. Unlike the Asset Explorer (AssetTree.tsx) no row height is assumed: the step between
// visual rows, the columns and the padding are read from the rows on screen after each render, and grid views count
// visual rows (a whole row of cards at a time). Rows being renamed stay mounted, and the viewed mod is scrolled into
// the mounted slice when it changes (arrow keys, a reveal from the Asset Explorer), so focus can land on it.
import { type RefObject, useLayoutEffect, useRef, useState } from 'react'
import { focusPending } from './libraryFocus'

/** Below this many mods every row is mounted, as before (small libraries pay nothing). */
export const WINDOW_FROM = 150
const OVERSCAN = 6 // visual rows above and below the viewport
const FIRST = 60 // rows mounted before the first measurement

export type Metrics = { cols: number; pitch: number; gap: number; offset: number; viewport: number }

/** Pure: the mounted slice [start, end) of `count` items and the spacer heights above and below it. `pins` are item
 *  indices that must stay mounted (the slice grows to include them). */
export function rowWindow(count: number, m: Metrics, scrollTop: number, pins: number[] = []) {
  const rows = Math.ceil(count / m.cols)
  let first = Math.max(0, Math.floor((scrollTop - m.offset) / m.pitch) - OVERSCAN)
  let last = Math.min(rows, Math.ceil((scrollTop - m.offset + m.viewport) / m.pitch) + OVERSCAN)
  for (const i of pins) {
    if (i < 0 || i >= count) continue
    first = Math.min(first, Math.floor(i / m.cols))
    last = Math.max(last, Math.floor(i / m.cols) + 1)
  }
  first = Math.min(first, Math.max(0, rows - 1)) // scrolled past a list that just got shorter: its last row still mounts
  last = Math.max(last, Math.min(rows, first + 1))
  // a spacer is itself an item of the flow: it takes one gap after it, so it is one gap shorter than its rows
  const space = (n: number) => (n > 0 ? n * m.pitch - m.gap : 0)
  return { start: first * m.cols, end: Math.min(count, last * m.cols), top: space(first), bottom: space(rows - last) }
}

/** The sectioned list (librarySections.tsx): headings are visual rows of their own, and each section's cards start a new
 *  one. `row` and `head` are the steps of each kind, the gap included. */
export type SectionMetrics = { cols: number; row: number; head: number; gap: number; offset: number; viewport: number }
/** Pure: the visual rows of a sectioned list: each one's first item, and its top (one past the last: the full height). */
export function sectionLines(heads: boolean[], m: Pick<SectionMetrics, 'cols' | 'row' | 'head'>) {
  const first: number[] = [], top: number[] = [0]
  for (let i = 0, n = 0; i < heads.length; i++) {
    if (heads[i]) n = 0
    else if (n++ % m.cols) continue
    first.push(i)
    top.push(top[top.length - 1] + (heads[i] ? m.head : m.row))
  }
  return { first, top }
}
/** The last entry of a rising list that is at most `v`, among its first `n`. */
const lastUpTo = (list: number[], v: number, n: number) => {
  let lo = 0, hi = n - 1
  while (lo < hi) { const mid = (lo + hi + 1) >> 1; if (list[mid] <= v) lo = mid; else hi = mid - 1 }
  return lo
}
/** Pure: rowWindow for a sectioned list. */
export function sectionWindow(heads: boolean[], m: SectionMetrics, scrollTop: number, pins: number[] = []) {
  const { first, top } = sectionLines(heads, m)
  const n = first.length
  if (!n) return { start: 0, end: 0, top: 0, bottom: 0 }
  let a = Math.max(0, lastUpTo(top, scrollTop - m.offset, n) - OVERSCAN)
  let b = Math.min(n - 1, lastUpTo(top, scrollTop - m.offset + m.viewport, n) + OVERSCAN)
  for (const i of pins) if (i >= 0 && i < heads.length) { const line = lastUpTo(first, i, n); a = Math.min(a, line); b = Math.max(b, line) }
  const space = (px: number) => (px > 0 ? px - m.gap : 0) // the spacer takes one gap itself
  return { start: first[a], end: first[b + 1] ?? heads.length, top: space(top[a]), bottom: space(top[n] - top[b + 1]) }
}
/** Pure: scrollToShow for a sectioned list. */
export function sectionScrollToShow(heads: boolean[], i: number, m: SectionMetrics, scrollTop: number): number | null {
  const { first, top } = sectionLines(heads, m)
  const line = lastUpTo(first, i, first.length)
  const from = m.offset + top[line], to = m.offset + top[line + 1] - m.gap
  if (from < scrollTop) return from - m.offset
  return to > scrollTop + m.viewport ? to - m.viewport + m.offset : null
}

/** Pure: the scrollTop that brings item `i` fully into view (nearest edge), or null when it is in view already. */
export function scrollToShow(i: number, m: Metrics, scrollTop: number): number | null {
  const top = m.offset + Math.floor(i / m.cols) * m.pitch
  const bottom = top + m.pitch - m.gap
  if (top < scrollTop) return top - m.offset
  if (bottom > scrollTop + m.viewport) return bottom - m.viewport + m.offset
  return null
}

/** Reads the layout from the rows on screen: columns from the grid template, the step between visual rows from the
 *  first and last mounted card. Null while hidden (Home is showing) or with too few rows to tell. */
function measure(el: HTMLElement): Metrics | null {
  if (!el.clientHeight) return null
  const cards = el.querySelectorAll<HTMLElement>(':scope > .mod-card, :scope > .mod-swipe')
  if (cards.length < 2) return null
  const cs = getComputedStyle(el)
  const cols = cs.display === 'grid' ? Math.max(1, cs.gridTemplateColumns.split(' ').filter(Boolean).length) : 1
  const a = cards[0], b = cards[cards.length - 1]
  const rowsBetween = Math.floor((cards.length - 1) / cols) // the slice starts on a whole visual row
  if (rowsBetween < 1 || b.offsetTop <= a.offsetTop) return null
  const pitch = (b.offsetTop - a.offsetTop) / rowsBetween
  return { cols, pitch, gap: parseFloat(cs.rowGap) || 0, offset: parseFloat(cs.paddingTop) || 0, viewport: el.clientHeight }
}

/** Reads a sectioned list's layout: every card of a view has one height, and so has every heading. Without a card on
 *  screen (all folded) the last row step stays. */
function measureSections(el: HTMLElement, was: SectionMetrics | null): SectionMetrics | null {
  if (!el.clientHeight) return null
  const cs = getComputedStyle(el)
  const gap = parseFloat(cs.rowGap) || 0
  const card = el.querySelector<HTMLElement>(':scope > .mod-card, :scope > .mod-swipe')
  const head = el.querySelector<HTMLElement>(':scope > .lib-head')
  if (!card && !head) return null
  return {
    cols: cs.display === 'grid' ? Math.max(1, cs.gridTemplateColumns.split(' ').filter(Boolean).length) : 1,
    row: card ? card.offsetHeight + gap : was?.row ?? 40, head: head ? head.offsetHeight + gap : was?.head ?? 40,
    gap, offset: parseFloat(cs.paddingTop) || 0, viewport: el.clientHeight,
  }
}

const same = (a: Metrics | null, b: Metrics | null) =>
  a === b || Boolean(a && b && a.cols === b.cols && Math.abs(a.pitch - b.pitch) < 0.5 && a.gap === b.gap && a.offset === b.offset && a.viewport === b.viewport)
const sameSections = (a: SectionMetrics | null, b: SectionMetrics | null) =>
  a === b || Boolean(a && b && a.cols === b.cols && Math.abs(a.row - b.row) < 0.5 && Math.abs(a.head - b.head) < 0.5 && a.gap === b.gap && a.offset === b.offset && a.viewport === b.viewport)

/** The mounted slice for the list in `wrap` (its first child scrolls). The viewed mod (`viewedId`, at index `viewed`)
 *  is scrolled into the slice when it changes or the view switches, not when a filter or sort moves it. `pins` stay
 *  mounted. `heads` (which items are headings) makes it a sectioned list: `count` is its lines then. */
export function useRowWindow(wrap: RefObject<HTMLElement | null>, count: number, mode: string, viewed: number, viewedId: string, pins: number[], heads: boolean[] | null = null) {
  const on = count >= WINDOW_FROM
  const [sections, setSections] = useState<SectionMetrics | null>(null)
  const [metrics, setMetrics] = useState<Metrics | null>(null)
  const [scrollTop, setScrollTop] = useState(0)
  const lastViewed = useRef('')
  const scroller = () => wrap.current?.firstElementChild as HTMLElement | null | undefined

  /** Reads the layout, and keeps it when it changed. */
  const read = (el: HTMLElement) => {
    if (heads) { const next = measureSections(el, sections); if (next && !sameSections(sections, next)) setSections(next); return }
    const next = measure(el)
    if (next && !same(next, metrics)) setMetrics(next)
  }
  const reading = useRef(read)
  reading.current = read

  // After every render: the layout may have changed (a resize, the UI scale, the details panel, a view switch)
  useLayoutEffect(() => {
    focusPending() // a row that was to take focus may be mounted now
    const el = scroller()
    if (!on || !el) return
    read(el)
  })
  useLayoutEffect(() => {
    const el = scroller()
    if (!on || !el) return
    setScrollTop(el.scrollTop)
    let queued = 0
    const onScroll = () => { if (!queued) queued = requestAnimationFrame(() => { queued = 0; setScrollTop(el.scrollTop) }) }
    const ro = new ResizeObserver(() => reading.current(el))
    el.addEventListener('scroll', onScroll, { passive: true })
    ro.observe(el)
    return () => { el.removeEventListener('scroll', onScroll); ro.disconnect(); cancelAnimationFrame(queued) }
  }, [on, mode]) // the list element is remounted per view mode
  // A newly viewed mod, or the viewed one after a view switch (the list starts at the top again), outside the slice:
  // scroll to it, the next render mounts it. Measured here: the state may still hold the last view's layout.
  useLayoutEffect(() => {
    const el = scroller()
    const key = `${mode}:${viewedId}`
    if (key === lastViewed.current) return
    if (!on || !el || viewed < 0) { lastViewed.current = key; return }
    const m = heads ? null : measure(el), s = heads ? measureSections(el, sections) : null
    if (!m && !s) return // hidden (Home is showing) or not laid out yet: the next render tries again
    lastViewed.current = key
    const to = s ? sectionScrollToShow(heads!, viewed, s, el.scrollTop) : scrollToShow(viewed, m!, el.scrollTop)
    if (to !== null) { el.scrollTop = to; setScrollTop(el.scrollTop) }
  })

  /** Brings a line of a sectioned list into view, by its nearest edge: nothing scrolls when it is on screen already. */
  const show = (i: number) => {
    const el = scroller()
    const m = el && heads ? measureSections(el, sections) : null
    const to = m && i >= 0 ? sectionScrollToShow(heads!, i, m, el!.scrollTop) : null
    if (to !== null) el!.scrollTop = to
    if (el) setScrollTop(el.scrollTop) // also when nothing scrolled: a list that just got other lines has another scrollTop than the last event's
  }
  const win = !on ? { start: 0, end: count, top: 0, bottom: 0 }
    : heads && sections ? sectionWindow(heads, sections, scrollTop, pins)
    : heads || !metrics ? { start: 0, end: Math.min(count, Math.max(FIRST, ...pins.map(i => i + 1))), top: 0, bottom: 0 }
    : rowWindow(count, metrics, scrollTop, pins)
  return { ...win, show }
}

if (import.meta.env.DEV) {
  const list: Metrics = { cols: 1, pitch: 40, gap: 0, offset: 6, viewport: 400 }
  const w = rowWindow(2000, list, 0)
  console.assert(w.start === 0 && w.end === 16 && w.top === 0, 'rowWindow: at the top, the viewport (10 rows) plus overscan below')
  console.assert(w.bottom === (2000 - 16) * 40, 'rowWindow: the bottom spacer stands in for every row below')
  const mid = rowWindow(2000, list, 4006)
  console.assert(mid.start === 94 && mid.end === 116 && mid.top === 94 * 40, 'rowWindow: in the middle, overscan both ways')
  const grid: Metrics = { cols: 3, pitch: 128, gap: 8, offset: 12, viewport: 512 }
  const g = rowWindow(500, grid, 1292)
  console.assert(g.start % 3 === 0 && g.top === (g.start / 3) * 128 - 8, 'rowWindow: grids slice whole visual rows, spacer one gap short')
  console.assert(g.top + ((g.end - g.start) / 3) * 128 + 8 + g.bottom === Math.ceil(500 / 3) * 128 - 8, 'rowWindow: spacers, rows and gaps add up to the full height')
  console.assert(rowWindow(2000, list, 0, [1500]).end === 1501, 'rowWindow: a pinned row (a rename) stays mounted')
  console.assert(rowWindow(5, list, 9999).end === 5 && rowWindow(5, list, 9999).start === 4, 'rowWindow: scrolled past a shortened list, the last rows still mount')
  console.assert(scrollToShow(3, list, 0) === null, 'scrollToShow: in view, no scroll')
  console.assert(scrollToShow(50, list, 0) === 6 + 51 * 40 - 400 + 6, 'scrollToShow: below, its bottom edge at the viewport bottom')
  console.assert(scrollToShow(2, list, 400) === 80, 'scrollToShow: above, its top at the viewport top')
  { // a sectioned list: a section of 4, a folded one, one of 3
    const heads = [true, false, false, false, false, true, true, false, false, false]
    const one: SectionMetrics = { cols: 1, row: 40, head: 48, gap: 0, offset: 6, viewport: 100 }
    const lines = sectionLines(heads, one)
    console.assert(lines.first.length === 10 && lines.top[10] === 3 * 48 + 7 * 40, 'sectionLines: a list, one line per item')
    const g: SectionMetrics = { cols: 3, row: 128, head: 40, gap: 8, offset: 12, viewport: 200 }
    const grid = sectionLines(heads, g)
    console.assert(grid.first.join() === '0,1,4,5,6,7' && grid.top.join() === '0,40,168,296,336,376,504', `sectionLines: a grid, each section's cards start a new visual row: ${grid.first} / ${grid.top}`)
    const many = Array.from({ length: 1000 }, (_, i) => i % 10 === 0)
    const full = sectionLines(many, g).top
    const all = full[full.length - 1]
    for (const y of [0, 333, 5000, 21000, all]) {
      const w = sectionWindow(many, g, y)
      // the slice as it is laid out: one that starts inside a section has no heading of it
      const inside = sectionLines(many.slice(w.start, w.end), g).top
      console.assert((w.top ? w.top + g.gap : 0) + inside[inside.length - 1] + (w.bottom ? w.bottom + g.gap : 0) === all, `sectionWindow: spacers and lines add up to the full height at ${y}`)
      console.assert(w.start < w.end && (many[w.start] || (w.start % 10 - 1) % 3 === 0), `sectionWindow: starts on a whole visual row at ${y}`)
    }
    console.assert(sectionWindow(many, g, 0, [777]).end > 777 && sectionWindow(many, g, 0, [-1]).end < 100, 'sectionWindow: a pinned row stays mounted')
    console.assert(sectionWindow(heads, one, 99999).end === 10 && sectionWindow([], one, 0).end === 0, 'sectionWindow: scrolled past a shorter list, and an empty one')
    console.assert(sectionScrollToShow(heads, 0, one, 0) === null && sectionScrollToShow(heads, 9, one, 0) === 6 + 424 - 100 + 6 && sectionScrollToShow(heads, 0, one, 200) === 0, 'sectionScrollToShow: only as far as needed')
  }
}
