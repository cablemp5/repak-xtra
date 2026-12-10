// repakxtra: mounts only the Loadouts cards near the viewport once there are many; an empty card keeps its last height and cell
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { holdCovers, releaseCovers } from './idlePause'

/** below this many cards every card is mounted */
export const NEAR_FROM = 40
const FIRST = 16 // cards mounted before the first measurement (the rest wait one pre-paint pass)
const REST_MS = 1500 // how long the grid rests after a scroll before the cards far from view are taken out
const KEEP = 150 // a list of up to this many cards ends up with every card mounted
const STEP = 2 // new cards put in per scrolled frame: those beyond the view, and those in view too while it scrolls hard
const HARD = 3 // px per ms: a scroll this fast is a hard one (a wheel notch at a time runs near 1)
const HOLD_MS = 250 // how long after the last hard frame a scroll still counts as hard (new cards wait their turn)
const COVER_MS = 80 // how long after the last hard frame the held covers play again

/** Pure: the ids of the cards whose box comes within `margin` px of the viewport [top, bottom). */
export function nearIds(boxes: { id: string; top: number; bottom: number }[], top: number, bottom: number, margin: number) {
  return new Set(boxes.filter(b => b.bottom > top - margin && b.top < bottom + margin).map(b => b.id))
}

const same = (a: Set<string> | null, b: Set<string>) => Boolean(a && a.size === b.size && [...b].every(x => a.has(x)))
let lastHeight = 0 // a card's height, kept across opens so the first placeholders already have it

/** the card ids to mount (null: all) and each placeholder's height; `layout` changes when cards move, so the set is picked again */
export function useNearCards(root: HTMLElement | null, ids: string[], pins: (string | null)[], layout = '') {
  const on = ids.length >= NEAR_FROM
  const [near, setNear] = useState<Set<string> | null>(() => (on ? new Set(ids.slice(0, FIRST)) : null))
  const heights = useRef(new Map<string, number>())
  const width = useRef(0)
  const mountedNow = useRef(new Set<string>()) // the cards mounted as of the last render, for the idle fill
  mountedNow.current = near ?? new Set(ids)
  const key = `${ids.join('|')}#${layout}`
  useLayoutEffect(() => {
    if (!on || !root) { setNear(null); return }
    heights.current.clear() // a new layout (card size, folds): the cards measured from now on set every placeholder's height
    // card positions are read only when the layout can change; reading every card on each scrolled frame relaid the grid twice
    let boxes: { id: string; top: number; bottom: number }[] = []
    const measure = () => {
      const view = root.getBoundingClientRect(), at = root.scrollTop
      // a new width changes every card's height (the pictures keep their shape): heights measured before it are stale
      if (root.clientWidth !== width.current) { width.current = root.clientWidth; heights.current.clear() }
      boxes = []
      for (const el of root.querySelectorAll<HTMLElement>('.lo-card[data-loadout]')) {
        const id = el.dataset.loadout!
        const b = el.getBoundingClientRect()
        if (!el.hasAttribute('data-away') && el.offsetHeight) { heights.current.set(id, el.offsetHeight); lastHeight = el.offsetHeight }
        boxes.push({ id, top: b.top - view.top + at, bottom: b.bottom - view.top + at })
      }
    }
    // near cards stay mounted and far ones come in a few a frame. shortcut: a long scroll keeps every card it passed, cap it if that shows
    const keepAll = ids.length <= KEEP
    let rest = 0, idle = 0, queued = 0, lastTop = root.scrollTop, lastAt = performance.now(), hardUntil = 0
    const choose = (was: number, scrolled = false, moved = scrolled) => {
      const at = root.scrollTop, h = root.clientHeight
      const next = nearIds(boxes, at, at + h, scrolled ? 0 : h) // one screen above and below
      if (scrolled) {
        // a hard scroll lasts HOLD_MS past its last fast frame; a frame with no scroll event would read as gentle and mount a screen at once
        const now = performance.now()
        if (moved) {
          if (Math.abs(at - lastTop) / Math.min(Math.max(now - lastAt, 1), 50) >= HARD) hardUntil = now + HOLD_MS
          lastTop = at; lastAt = now
        }
        const hard = now < hardUntil
        const have = mountedNow.current, mid = at + h / 2, inView = next
        const around = boxes.filter(b => b.bottom > at - h && b.top < at + 2 * h)
        const fresh = around.filter(b => !have.has(b.id) && (hard || !inView.has(b.id)))
          .sort((a, b) => Math.abs((a.top + a.bottom) / 2 - mid) - Math.abs((b.top + b.bottom) / 2 - mid))
        if (hard) for (const id of [...inView]) if (!have.has(id)) inView.delete(id) // they wait their turn with the rest
        for (const b of around) if (have.has(b.id)) next.add(b.id)
        for (const b of fresh.slice(0, STEP)) next.add(b.id)
        if (fresh.length > STEP && !queued) queued = requestAnimationFrame(() => { queued = 0; choose(lastHeight, true) }) // the rest, next frame
      }
      setNear(prev => {
        if ((keepAll || rest) && prev) for (const id of prev) next.add(id)
        return same(prev, next) && lastHeight === was ? prev : next // a new card height re-renders the placeholders
      })
    }
    const pick = () => { const was = lastHeight; measure(); choose(was) }
    pick()
    let full = false // every card is in and stays in (keepAll): a scroll has nothing left to pick
    const fill = () => {
      idle = 0
      if (ids.every(id => mountedNow.current.has(id))) { full = true; return } // all in: done
      setNear(prev => {
        if (!prev) return prev
        const next = new Set(prev)
        for (const id of ids) { if (next.size > prev.size) break; next.add(id) } // one card: a short task a scroll can start behind
        return next.size === prev.size ? prev : next
      })
      idle = requestIdleCallback(fill, { timeout: 1000 })
    }
    if (keepAll) idle = requestIdleCallback(fill, { timeout: 1000 })
    const later = () => {
      if (full) return
      clearTimeout(rest)
      rest = window.setTimeout(() => { rest = 0; choose(lastHeight) }, REST_MS)
      if (!queued) queued = requestAnimationFrame(() => { queued = 0; choose(lastHeight, true) })
    }
    root.addEventListener('scroll', later, { passive: true })
    // a card taller than its placeholder moves the cards below it: measure again, and let new cards in at the scroll's pace
    const ro = new ResizeObserver(() => { const was = lastHeight; measure(); choose(was, true, false) })
    ro.observe(root)
    for (const child of root.children) ro.observe(child)
    return () => { root.removeEventListener('scroll', later); ro.disconnect(); cancelAnimationFrame(queued); clearTimeout(rest); cancelIdleCallback(idle) }
  }, [on, root, key])
  // any length of list: the animated covers in view cost a hard scroll the same frames in a short one
  useEffect(() => {
    if (!root) return
    // speed is read once a frame: reading it in the scroll event made the browser lay the grid out again
    let top = root.scrollTop, at = performance.now(), holding = false, release = 0, queued = 0, swept = 0
    const check = (now: number) => {
      queued = 0
      const y = root.scrollTop, speed = Math.abs(y - top) / Math.min(Math.max(now - at, 1), 50) // 50: the first frame after a rest
      top = y; at = now
      if (speed < HARD) return // a slow frame never extends the hold: the covers play again COVER_MS after the last hard one
      if (!holding || now - swept > 100) { swept = now; holdCovers(root) } // again now and then, for cards put in since
      holding = true
      clearTimeout(release)
      release = window.setTimeout(() => { holding = false; releaseCovers() }, COVER_MS)
    }
    const onScroll = () => { if (!queued) queued = requestAnimationFrame(check) }
    root.addEventListener('scroll', onScroll, { passive: true })
    return () => { root.removeEventListener('scroll', onScroll); cancelAnimationFrame(queued); clearTimeout(release); releaseCovers() }
  }, [root])
  const mounted = (id: string) => !near || near.has(id) || pins.includes(id)
  const height = (id: string) => heights.current.get(id) ?? lastHeight
  return { mounted, height }
}

if (import.meta.env.DEV) {
  const boxes = [0, 1, 2, 3, 4, 5].map(i => ({ id: String(i), top: i * 400, bottom: i * 400 + 380 }))
  console.assert([...nearIds(boxes, 0, 800, 0)].join() === '0,1', 'nearIds: only the cards in view without a margin')
  console.assert([...nearIds(boxes, 800, 1600, 800)].join() === '0,1,2,3,4,5', 'nearIds: one screen above and below')
  console.assert(nearIds(boxes, 3000, 3800, 100).size === 0, 'nearIds: nothing near a viewport past the last card')
}
