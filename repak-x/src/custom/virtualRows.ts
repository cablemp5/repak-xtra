// repakxtra: the Library list mounts only rows near the viewport once it is long; the rest is two spacers standing in for the rows above and below
import { type RefObject, useLayoutEffect, useReducer, useRef, useState } from 'react'
import { focusPending } from './libraryFocus'

/** Below this many mods every row is mounted, as before (small libraries pay nothing). */
export const WINDOW_FROM = 150
const OVERSCAN = 6 // rows above and below the viewport
const FIRST = 60 // rows mounted before the first measurement

export type Metrics = { pitch: number; gap: number; offset: number; viewport: number }

/** the slice grows to keep every index in `pins` mounted */
export function rowWindow(count: number, m: Metrics, scrollTop: number, pins: number[] = []) {
  let first = Math.max(0, Math.floor((scrollTop - m.offset) / m.pitch) - OVERSCAN)
  let last = Math.min(count, Math.ceil((scrollTop - m.offset + m.viewport) / m.pitch) + OVERSCAN)
  for (const i of pins) {
    if (i < 0 || i >= count) continue
    first = Math.min(first, i)
    last = Math.max(last, i + 1)
  }
  first = Math.min(first, Math.max(0, count - 1)) // scrolled past a list that just got shorter: its last row still mounts
  last = Math.max(last, Math.min(count, first + 1))
  // a spacer is itself an item of the flow: it takes one gap after it, so it is one gap shorter than its rows
  const space = (n: number) => (n > 0 ? n * m.pitch - m.gap : 0)
  return { start: first, end: last, top: space(first), bottom: space(count - last) }
}

/** headings are lines of their own, `row` and `head` include the gap */
export type SectionMetrics = { row: number; head: number; gap: number; offset: number; viewport: number }
const topsOf = new WeakMap<boolean[], { row: number; head: number; top: number[] }>()
/** Pure: the top of each line of a sectioned list (one past the last: the full height). Kept per list, since every scroll asks. */
export function sectionTops(heads: boolean[], m: Pick<SectionMetrics, 'row' | 'head'>) {
  const had = topsOf.get(heads)
  if (had && had.row === m.row && had.head === m.head) return had.top
  const top = [0]
  for (const head of heads) top.push(top[top.length - 1] + (head ? m.head : m.row))
  topsOf.set(heads, { row: m.row, head: m.head, top })
  return top
}
/** The last entry of a rising list that is at most `v`, among its first `n`. */
const lastUpTo = (list: number[], v: number, n: number) => {
  let lo = 0, hi = n - 1
  while (lo < hi) { const mid = (lo + hi + 1) >> 1; if (list[mid] <= v) lo = mid; else hi = mid - 1 }
  return lo
}
/** Pure: rowWindow for a sectioned list. */
export function sectionWindow(heads: boolean[], m: SectionMetrics, scrollTop: number, pins: number[] = []) {
  const top = sectionTops(heads, m), n = heads.length
  if (!n) return { start: 0, end: 0, top: 0, bottom: 0 }
  let a = Math.max(0, lastUpTo(top, scrollTop - m.offset, n) - OVERSCAN)
  let b = Math.min(n - 1, lastUpTo(top, scrollTop - m.offset + m.viewport, n) + OVERSCAN)
  for (const i of pins) if (i >= 0 && i < n) { a = Math.min(a, i); b = Math.max(b, i) }
  const space = (px: number) => (px > 0 ? px - m.gap : 0) // the spacer takes one gap itself
  return { start: a, end: b + 1, top: space(top[a]), bottom: space(top[n] - top[b + 1]) }
}
/** Pure: scrollToShow for a sectioned list. */
export function sectionScrollToShow(heads: boolean[], i: number, m: SectionMetrics, scrollTop: number): number | null {
  const top = sectionTops(heads, m)
  const from = m.offset + top[i], to = m.offset + top[i + 1] - m.gap
  if (from < scrollTop) return from - m.offset
  return to > scrollTop + m.viewport ? to - m.viewport + m.offset : null
}

/** Pure: the scrollTop that brings item `i` fully into view (nearest edge), or null when it is in view already. */
export function scrollToShow(i: number, m: Metrics, scrollTop: number): number | null {
  const top = m.offset + i * m.pitch
  const bottom = top + m.pitch - m.gap
  if (top < scrollTop) return top - m.offset
  if (bottom > scrollTop + m.viewport) return bottom - m.viewport + m.offset
  return null
}

/** reads the layout from the rows on screen: the row step from the first and last mounted card; null while hidden */
function measure(el: HTMLElement): Metrics | null {
  if (!el.clientHeight) return null
  const cards = el.querySelectorAll<HTMLElement>(':scope > .mod-card, :scope > .mod-swipe')
  if (cards.length < 2) return null
  const cs = getComputedStyle(el)
  const a = cards[0], b = cards[cards.length - 1]
  if (b.offsetTop <= a.offsetTop) return null
  const pitch = (b.offsetTop - a.offsetTop) / (cards.length - 1)
  return { pitch, gap: parseFloat(cs.rowGap) || 0, offset: parseFloat(cs.paddingTop) || 0, viewport: el.clientHeight }
}

/** reads a sectioned list's layout: every row has one height, and so has every heading; a folded list keeps the last step */
function measureSections(el: HTMLElement, was: SectionMetrics | null): SectionMetrics | null {
  if (!el.clientHeight) return null
  const cs = getComputedStyle(el)
  const gap = parseFloat(cs.rowGap) || 0
  const card = el.querySelector<HTMLElement>(':scope > .mod-card, :scope > .mod-swipe')
  const head = el.querySelector<HTMLElement>(':scope > .lib-head')
  if (!card && !head) return null
  return {
    row: card ? card.offsetHeight + gap : was?.row ?? 40, head: head ? head.offsetHeight + gap : was?.head ?? 40,
    gap, offset: parseFloat(cs.paddingTop) || 0, viewport: el.clientHeight,
  }
}

const same = (a: Metrics | null, b: Metrics | null) =>
  a === b || Boolean(a && b && Math.abs(a.pitch - b.pitch) < 0.5 && a.gap === b.gap && a.offset === b.offset && a.viewport === b.viewport)
const sameSections = (a: SectionMetrics | null, b: SectionMetrics | null) =>
  a === b || Boolean(a && b && Math.abs(a.row - b.row) < 0.5 && Math.abs(a.head - b.head) < 0.5 && a.gap === b.gap && a.offset === b.offset && a.viewport === b.viewport)

/** Pure: whether two slices mount the same rows (one list, one layout: the spacers follow). */
export const sameRows = (a: { start: number; end: number }, b: { start: number; end: number }) => a.start === b.start && a.end === b.end

/** the mounted slice for the list: the viewed mod is scrolled into it when it changes, never when a filter moves it */
export function useRowWindow(wrap: RefObject<HTMLElement | null>, count: number, viewed: number, viewedId: string, pins: number[], heads: boolean[] | null = null) {
  const on = count >= WINDOW_FROM
  const [sections, setSections] = useState<SectionMetrics | null>(null)
  const [metrics, setMetrics] = useState<Metrics | null>(null)
  const [, render] = useReducer((n: number) => n + 1, 0)
  const scrollTop = useRef(0)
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

  const slice = (top: number) => !on ? { start: 0, end: count, top: 0, bottom: 0 }
    : heads && sections ? sectionWindow(heads, sections, top, pins)
    : heads || !metrics ? { start: 0, end: Math.min(count, Math.max(FIRST, ...pins.map(i => i + 1))), top: 0, bottom: 0 }
    : rowWindow(count, metrics, top, pins)
  const win = slice(scrollTop.current)
  const shown = useRef({ slice, win })
  shown.current = { slice, win }
  /** Renders only when the scroll changes which rows are mounted. */
  const scrolled = (el: HTMLElement) => {
    scrollTop.current = el.scrollTop
    if (!sameRows(shown.current.win, shown.current.slice(el.scrollTop))) render()
  }

  // After every render: the layout may have changed (a resize, the UI scale, the details panel)
  useLayoutEffect(() => {
    focusPending() // a row that was to take focus may be mounted now
    const el = scroller()
    if (!on || !el) return
    read(el)
  })
  useLayoutEffect(() => {
    const el = scroller()
    if (!on || !el) return
    scrolled(el)
    let queued = 0
    const onScroll = () => { if (!queued) queued = requestAnimationFrame(() => { queued = 0; scrolled(el) }) }
    const ro = new ResizeObserver(() => reading.current(el))
    el.addEventListener('scroll', onScroll, { passive: true })
    ro.observe(el)
    return () => { el.removeEventListener('scroll', onScroll); ro.disconnect(); cancelAnimationFrame(queued) }
  }, [on])
  // a viewed mod outside the slice is scrolled to here, measured now, since state may still hold the last layout
  useLayoutEffect(() => {
    const el = scroller()
    if (viewedId === lastViewed.current) return
    if (!on || !el || viewed < 0) { lastViewed.current = viewedId; return }
    const m = heads ? null : measure(el), s = heads ? measureSections(el, sections) : null
    if (!m && !s) return // hidden (Home is showing) or not laid out yet: the next render tries again
    lastViewed.current = viewedId
    const to = s ? sectionScrollToShow(heads!, viewed, s, el.scrollTop) : scrollToShow(viewed, m!, el.scrollTop)
    if (to !== null) { el.scrollTop = to; scrolled(el) }
  })

  /** Brings a line of a sectioned list into view, by its nearest edge: nothing scrolls when it is on screen already. */
  const show = (i: number) => {
    const el = scroller()
    const m = el && heads ? measureSections(el, sections) : null
    const to = m && i >= 0 ? sectionScrollToShow(heads!, i, m, el!.scrollTop) : null
    if (to !== null) el!.scrollTop = to
    if (el) scrolled(el) // also when nothing scrolled: a list that just got other lines has another scrollTop than the last event's
  }
  return { ...win, show }
}

if (import.meta.env.DEV) {
  const list: Metrics = { pitch: 40, gap: 0, offset: 6, viewport: 400 }
  const w = rowWindow(2000, list, 0)
  console.assert(w.start === 0 && w.end === 16 && w.top === 0, 'rowWindow: at the top, the viewport (10 rows) plus overscan below')
  console.assert(w.bottom === (2000 - 16) * 40, 'rowWindow: the bottom spacer stands in for every row below')
  const mid = rowWindow(2000, list, 4006)
  console.assert(mid.start === 94 && mid.end === 116 && mid.top === 94 * 40, 'rowWindow: in the middle, overscan both ways')
  { // 1000 scroll frames of 4 px over 100 rows
    let was = rowWindow(2000, list, 0), renders = 0
    for (let y = 4; y <= 4000; y += 4) { const now = rowWindow(2000, list, y); if (!sameRows(was, now)) { renders++; was = now } }
    console.assert(renders <= 201, `a slow scroll renders once per row that comes or goes, not once per frame (${renders})`)
    const heads = [true, false]
    console.assert(sectionTops(heads, { row: 40, head: 48 }) === sectionTops(heads, { row: 40, head: 48 }) && sectionTops(heads, { row: 41, head: 48 })[2] === 89, 'sectionTops: worked out once per list and layout')
  }
  const gapped: Metrics = { pitch: 128, gap: 8, offset: 12, viewport: 512 }
  const g = rowWindow(500, gapped, 1292)
  console.assert(g.top === g.start * 128 - 8, 'rowWindow: with a gap, the spacer is one gap short')
  console.assert(g.top + 8 + (g.end - g.start) * 128 + g.bottom === 500 * 128 - 8, 'rowWindow: spacers, rows, and gaps add up to the full height')
  console.assert(rowWindow(2000, list, 0, [1500]).end === 1501, 'rowWindow: a pinned row (a rename) stays mounted')
  console.assert(rowWindow(5, list, 9999).end === 5 && rowWindow(5, list, 9999).start === 4, 'rowWindow: scrolled past a shortened list, the last rows still mount')
  console.assert(scrollToShow(3, list, 0) === null, 'scrollToShow: in view, no scroll')
  console.assert(scrollToShow(50, list, 0) === 6 + 51 * 40 - 400 + 6, 'scrollToShow: below, its bottom edge at the viewport bottom')
  console.assert(scrollToShow(2, list, 400) === 80, 'scrollToShow: above, its top at the viewport top')
  { // a sectioned list: a section of 4, a folded one, one of 3
    const heads = [true, false, false, false, false, true, true, false, false, false]
    const one: SectionMetrics = { row: 40, head: 48, gap: 0, offset: 6, viewport: 100 }
    const tops = sectionTops(heads, one)
    console.assert(tops.length === 11 && tops[10] === 3 * 48 + 7 * 40, 'sectionTops: one line per item')
    const g: SectionMetrics = { row: 128, head: 40, gap: 8, offset: 12, viewport: 200 }
    const many = Array.from({ length: 1000 }, (_, i) => i % 10 === 0)
    const full = sectionTops(many, g)
    const all = full[full.length - 1]
    for (const y of [0, 333, 5000, 21000, all]) {
      const w = sectionWindow(many, g, y)
      const inside = sectionTops(many.slice(w.start, w.end), g)
      console.assert((w.top ? w.top + g.gap : 0) + inside[inside.length - 1] + (w.bottom ? w.bottom + g.gap : 0) === all, `sectionWindow: spacers and lines add up to the full height at ${y}`)
      console.assert(w.start < w.end, `sectionWindow: mounts something at ${y}`)
    }
    console.assert(sectionWindow(many, g, 0, [777]).end > 777 && sectionWindow(many, g, 0, [-1]).end < 100, 'sectionWindow: a pinned row stays mounted')
    console.assert(sectionWindow(heads, one, 99999).end === 10 && sectionWindow([], one, 0).end === 0, 'sectionWindow: scrolled past a shorter list, and an empty one')
    console.assert(sectionScrollToShow(heads, 0, one, 0) === null && sectionScrollToShow(heads, 9, one, 0) === 6 + 424 - 100 + 6 && sectionScrollToShow(heads, 0, one, 200) === 0, 'sectionScrollToShow: only as far as needed')
  }
}
