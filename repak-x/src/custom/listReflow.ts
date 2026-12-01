import { useLayoutEffect, useRef, type RefObject } from 'react'

/** Open or close row gaps with transforms, without animating heights that the virtual list measures. `fold`: the sections
 *  that are open (librarySections.tsx, null without sections): when one folds or opens, the lines under it slide to their
 *  new place and the ones it brings fade in, in every view. */
export function useListReflow(wrap: RefObject<HTMLElement | null>, paths: string[], viewMode: string, animated: boolean, context = '', fold: string | null = null) {
  // a new search, filter, or folder hides rows without deleting them: it starts a fresh history instead of animating
  const mode = `${viewMode}|${context}`
  const previous = useRef({ paths, mode, fold, tops: new Map<string, number>() })
  const running = useRef(new Set<Animation>())
  useLayoutEffect(() => {
    const list = wrap.current?.firstElementChild
    const motion = animated && document.documentElement.dataset.motion !== 'off'
    if (!motion || previous.current.mode !== mode) {
      for (const run of running.current) run.cancel()
      running.current.clear()
    }
    // Nothing can animate here or on the next change from here: skip the row reads
    if (!motion || !list || (fold === null && viewMode !== 'list' && viewMode !== 'list-compact')) {
      previous.current = { paths, mode, fold, tops: new Map() }
      return
    }
    const before = previous.current
    const rows = [...list.querySelectorAll<HTMLElement>(fold === null ? ':scope > .mod-swipe' : ':scope > :is(.mod-swipe, .mod-card, .lib-head)')].map(row => ({
      row, key: fold === null ? row.querySelector<HTMLElement>('[data-mod-path]')?.dataset.modPath ?? '' : lineKey(row), top: row.offsetTop,
    }))
    previous.current = { paths, mode, fold, tops: new Map(rows.map(({ key, top }) => [key, top])) }
    const play = (row: HTMLElement, frames: Keyframe[], id: string, duration: number, easing: string) => {
      const run = row.animate(frames, { id, duration, easing })
      running.current.add(run)
      void run.finished.catch(() => {}).finally(() => running.current.delete(run))
    }
    if (fold !== null && before.fold !== null && before.fold !== fold && before.mode === mode && before.tops.size) {
      for (const run of running.current) run.cancel()
      for (const { row, key, top } of rows) {
        const oldTop = before.tops.get(key)
        if (oldTop === top) continue
        // transitions.dev: Accordion (theme.css --acc-expand, --acc-ease)
        play(row, oldTop === undefined ? [{ opacity: 0 }, { opacity: 1 }] : [{ transform: `translateY(${oldTop - top}px)` }, { transform: 'translateY(0)' }], 'list-fold', 250, 'cubic-bezier(0.22, 1, 0.36, 1)')
      }
      return
    }
    if (viewMode !== 'list' && viewMode !== 'list-compact') return // in the grid views only a fold moves cards
    if (before.mode !== mode || !before.tops.size || !smallChange(before.paths, paths)) return
    const had = new Set(before.paths)
    for (const { row, key, top } of rows) {
      const oldTop = before.tops.get(key)
      // A virtual row mounting while scrolling is not a restored mod.
      const inserted = !had.has(key)
      if (!inserted && (oldTop === undefined || oldTop === top)) continue
      const frames = inserted
        ? [{ transform: `translateX(${-row.offsetWidth}px)`, opacity: 0 }, { transform: 'translateX(0)', opacity: 1 }]
        : [{ transform: `translateY(${(oldTop ?? top) - top}px)` }, { transform: 'translateY(0)' }]
      play(row, frames, inserted ? 'list-insert' : 'list-reflow', 180, 'cubic-bezier(0.23, 1, 0.32, 1)')
    }
  })
  useLayoutEffect(() => () => { for (const run of running.current) run.cancel() }, [])
}

/** A line of the sectioned list: a heading by its section, a row by its section and mod (ModsList.tsx names them the same). */
const lineKey = (el: HTMLElement) => {
  const card = el.matches('.lib-head') ? null : el.matches('.mod-card') ? el : el.querySelector<HTMLElement>('.mod-card')
  return card ? `${card.dataset.section}\n${card.dataset.modPath}` : `${el.dataset.section}\n`
}

/** A few rows deleted or restored, not a folder switch, search, or filter that swaps the list. */
export function smallChange(before: string[], after: string[]) {
  const [few, many] = before.length < after.length ? [before, after] : [after, before]
  if (many.length - few.length < 1 || many.length - few.length > 3) return false
  const all = new Set(many)
  return few.every(path => all.has(path))
}

if (import.meta.env.DEV) {
  console.assert(smallChange(['a', 'b', 'c'], ['a', 'c']) && smallChange(['a', 'c'], ['a', 'b', 'c']), 'reflow: one row deleted or restored animates')
  console.assert(!smallChange(['a', 'b'], ['a', 'b']) && !smallChange(['a', 'b', 'c'], ['d']) && !smallChange(['a', 'b'], ['c', 'd', 'e']), 'reflow: same count or a swapped list does not')
  console.assert(!smallChange(['a', 'b', 'c', 'd', 'e'], ['a']), 'reflow: more than three rows at once does not')
}
