// repakxtra: drag Library mods onto a folder in the sidebar's folder tree to move them (upstream v2.4.0's
// useModDragToFolder, in pointer events). The browser's own drag and drop cannot work here: Tauri keeps WebView2's file
// drop for installs (cardDrag.ts says why). A press on a mod becomes a drag after a short move. In the list views only a
// first move up or down starts it, because a sideways one is SwipeDelete's swipe to delete. A checked mod moves the
// whole selection. A small copy with the name (or "N mods") lifts and follows the pointer, the mods that move dim, the
// folder row under the pointer takes the drop look, and resting on a closed folder opens it. Esc cancels. Motion and
// sounds are the loadout card drag's (theme.css, cardDrag.ts cues).
import type React from 'react'
import { useEffect, useRef } from 'react'
import { cue } from './sounds'

const START = 6        // px a card press moves before it becomes a drag (less stays a click)
const SWIPE = 10       // SwipeDelete's own start: past this sideways first, the press is its swipe
const RELEASED = ['pointerup', 'pointercancel', 'pointerdown'] // what ends the wait for a held button's release (a new press: it was missed)
const OPEN_AFTER = 600 // ms resting on a closed folder before it opens
// Controls on a row keep their own job (SwipeDelete's list, plus the Library's own fields and hold buttons)
const NO_DRAG = 'input, textarea, select, a, [role="switch"], [role="checkbox"], button:not(.mod-name-button), [contenteditable="true"], .mod-checkbox-wrapper, .mod-switch-wrapper, .hold-delete, .number-input-container'

/** Whether a press that has moved dx, dy px (absolute) is a drag now: true, not yet: false, never (it is a swipe): null.
 *  List rows follow SwipeDelete's rule: up or down past 10px first lets the swipe go, sideways past 10px first is the swipe. */
export const dragStart = (dx: number, dy: number, swipeRow: boolean): boolean | null =>
  swipeRow ? (dy > SWIPE && dy >= dx ? true : dx >= SWIPE ? null : false) : Math.hypot(dx, dy) >= START

if (import.meta.env.DEV) {
  console.assert(dragStart(0, 11, true) === true && dragStart(11, 11, true) === true, 'modDrag: a list row drags on an up or down first move')
  console.assert(dragStart(10, 4, true) === null && dragStart(12, 11, true) === null, 'modDrag: a sideways first move on a list row is the swipe')
  console.assert(dragStart(3, 9, true) === false, 'modDrag: a list row waits until a move picks a side')
  console.assert(dragStart(5, 0, false) === false && dragStart(6, 0, false) === true, 'modDrag: a card drags after 6px any way')
}

/** countFor: how many mods a drag from this one moves (0: it cannot be dragged, a built-in row). */
export function useModDrag(onDrop: (path: string, folderId: string) => void, countFor: (path: string) => number) {
  const live = useRef({ onDrop, countFor })
  live.current = { onDrop, countFor }
  const presses = useRef(new Set<() => void>()) // ends each press or drag still going
  useEffect(() => () => presses.current.forEach(stop => stop()), []) // the list is gone: no copy stays on screen

  const onPointerDown = (e: React.PointerEvent<HTMLElement>) => {
    if (e.button !== 0 || !e.isPrimary || e.pointerType === 'touch') return // touch scrolls the list
    const t = e.target as HTMLElement
    if (t.closest(NO_DRAG)) return
    const card = t.closest<HTMLElement>('.mod-card[data-mod-path]')
    const path = card?.dataset.modPath
    if (!card || !path || !live.current.countFor(path) || card.querySelector('.mod-rename-input')) return // a rename in progress keeps the row
    const list = e.currentTarget
    const swipeRow = Boolean(card.closest('.view-list, .view-list-compact'))
    const sx = e.clientX, sy = e.clientY, pointerId = e.pointerId
    let x = sx, y = sy, frame = 0, openTimer = 0, buttons = 1
    let ghost: HTMLDivElement | null = null, target: HTMLElement | null = null, moving = -1
    // every row of the mod: in the loadout sections it can have several (librarySections.tsx)
    const same = () => [...list.querySelectorAll<HTMLElement>(`.mod-card[data-mod-path="${CSS.escape(path)}"]`)]
    const name = card.querySelector('.mod-name-inner')?.textContent?.trim() || 'Mod'
    const under = () => document.elementFromPoint(x, y)?.closest<HTMLElement>('.folder-tree :is([data-folder-id], [data-can-open])') ?? null

    // The folder row under the pointer: a real folder takes the drop, a closed one (a virtual group too) opens.
    // data attributes, not classes: React rewrites className when a row or folder re-renders mid-drag
    const setTarget = (el: HTMLElement | null) => {
      if (el === target) return
      target?.removeAttribute('data-drop')
      clearTimeout(openTimer)
      target = el
      if (!el) return
      if (el.dataset.folderId) { el.setAttribute('data-drop', ''); cue('select', { emphasis: 'subtle', volume: 0.6 }) }
      if (el.hasAttribute('data-can-open')) openTimer = window.setTimeout(() => el.querySelector<HTMLElement>('.node-toggle-icon')?.click(), OPEN_AFTER)
    }
    /** The copy's words and what dims say what a drop moves now (a mod checked mid-drag joins it) */
    const label = () => {
      const n = live.current.countFor(path)
      if (!ghost || n === moving) return
      moving = n
      ghost.firstElementChild!.textContent = n > 1 ? `${n.toLocaleString()} mods` : name
      if (n > 1) { document.documentElement.dataset.dragSet = 'selection'; same().forEach(c => c.removeAttribute('data-drag-source')) }
      else { delete document.documentElement.dataset.dragSet; same().forEach(c => c.setAttribute('data-drag-source', '')) }
    }
    // every frame, not only on a move: rows that shift under a still pointer (a list that scrolls or reloads) must never
    // leave one folder highlighted while a release would drop on another
    const tick = () => {
      if (!ghost) return
      if (!list.getClientRects().length) { lost(); return } // another view took the list's place mid-drag (L, Ctrl+1)
      frame = requestAnimationFrame(tick)
      ghost.style.transform = `translate(${x + 14}px, ${y + 10}px)`
      label()
      setTarget(under())
    }
    const begin = () => {
      ghost = document.createElement('div')
      ghost.className = 'mod-drag-ghost'
      const inner = document.createElement('div')
      inner.className = 'mod-drag-ghost-inner'
      ghost.appendChild(inner)
      document.body.appendChild(ghost)
      document.documentElement.classList.add('is-dragging-mods')
      window.getSelection()?.removeAllRanges()
      try { card.setPointerCapture(pointerId) } catch { /* the row scrolled out of the list */ } // the release still arrives off the window
      tick()
      requestAnimationFrame(() => ghost?.classList.add('is-lifted')) // the lift plays from its small size
      cue('open', { emphasis: 'subtle' })
    }
    const detach = () => {
      presses.current.delete(lost)
      window.removeEventListener('pointermove', move)
      window.removeEventListener('pointerup', up)
      window.removeEventListener('pointercancel', cancel)
      window.removeEventListener('blur', lost)
      window.removeEventListener('keydown', esc, true)
    }
    /** held: the button is still down (Esc, focus lost), so the click its later release makes is swallowed too */
    const end = (drop: boolean, held = false) => {
      detach()
      cancelAnimationFrame(frame)
      if (!ghost) return
      try { card.releasePointerCapture(pointerId) } catch { /* already released */ }
      label()
      // the folder under the pointer at release: a folder list scrolled by the wheel moves another one under it
      const folderId = drop ? under()?.dataset.folderId : undefined
      setTarget(null)
      ghost.remove()
      ghost = null
      document.documentElement.classList.remove('is-dragging-mods')
      delete document.documentElement.dataset.dragSet
      card.removeAttribute('data-drag-source')
      same().forEach(c => c.removeAttribute('data-drag-source'))
      // The release would land as a click: on the row (select it) or on the folder (open it)
      const swallow = (c: MouseEvent) => {
        if (c instanceof PointerEvent && c.pointerId !== pointerId) return // only the drag's own release: a touch tap or a key's click (-1) keeps its click
        window.removeEventListener('click', swallow, { capture: true })
        c.stopPropagation(); c.preventDefault()
      }
      window.addEventListener('click', swallow, { capture: true })
      const unswallow = (ev?: Event) => {
        if (ev instanceof PointerEvent && ev.pointerId !== pointerId) return // a finger's cancel is not this button's release
        for (const type of RELEASED) window.removeEventListener(type, unswallow, true)
        if (ev?.type === 'pointerdown') window.removeEventListener('click', swallow, { capture: true }) // the release never came: this press keeps its click
        else setTimeout(() => window.removeEventListener('click', swallow, { capture: true }), 0)
      }
      if (held) for (const type of RELEASED) window.addEventListener(type, unswallow, true)
      else unswallow()
      if (folderId) { cue('close', { emphasis: 'subtle' }); live.current.onDrop(path, folderId) }
      else cue('navigate', { direction: 'back', emphasis: 'subtle' })
    }
    const move = (ev: PointerEvent) => {
      if (ev.pointerId !== pointerId) return // a finger on a touch screen is another pointer
      buttons = ev.buttons
      x = ev.clientX
      y = ev.clientY
      if (!(buttons & 1)) { end(true); return } // left let go while another button is held: a move, no pointerup
      if (!ghost) {
        const go = dragStart(Math.abs(x - sx), Math.abs(y - sy), swipeRow)
        if (go === null) detach()
        if (!go) return
        begin()
      }
    }
    const up = (ev: PointerEvent) => { if (ev.pointerId === pointerId) { x = ev.clientX; y = ev.clientY; end(true) } }
    const cancel = (ev: PointerEvent) => { if (ev.pointerId === pointerId) end(false) }
    const lost = () => end(false, (buttons & 1) === 1)
    const esc = (ev: KeyboardEvent) => { if (ev.key === 'Escape' && ghost) { ev.stopPropagation(); ev.preventDefault(); end(false, (buttons & 1) === 1) } }
    presses.current.add(lost)
    window.addEventListener('pointermove', move)
    window.addEventListener('pointerup', up)
    window.addEventListener('pointercancel', cancel)
    window.addEventListener('blur', lost)
    window.addEventListener('keydown', esc, true)
  }

  // Hero icons are <img>, which start the browser's own drag that Tauri then takes as a file drop
  return { onPointerDown, onDragStart: (e: React.DragEvent) => e.preventDefault() }
}
