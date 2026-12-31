// repakxtra: upstream's clickable divs get Tab focus and Enter or Space, without changing the upstream components
const FOLDER_ROW = '.drop-folder-item, .ext-folder-item, .imp-folder-item'
const SELECTOR = `.filter-section-header, .folder-tree .node-content, ${FOLDER_ROW}`

// Chromium reveals the last mouse-clicked control's focus ring on any letter shortcut, even without moving focus.
let pointerFocus: HTMLElement | null = null
const clearPointerFocus = () => { pointerFocus?.removeAttribute('data-pointer-focus'); pointerFocus = null }
document.addEventListener('pointerdown', e => {
  clearPointerFocus()
  const control = e.target instanceof Element ? e.target.closest<HTMLElement>('button, a[href], [tabindex], [role="button"]') : null
  if (!control || control.matches('input, textarea, select, [contenteditable="true"]')) return
  pointerFocus = control
  control.setAttribute('data-pointer-focus', '')
}, true)
document.addEventListener('focusout', e => { if (e.target === pointerFocus) clearPointerFocus() }, true)
/** Focus the app moves on its own (a deleted row's place goes to the next): no ring until a navigation key, as after a click. */
export function quietFocus(el: HTMLElement) {
  el.focus({ preventScroll: true })
  clearPointerFocus()
  pointerFocus = el
  el.setAttribute('data-pointer-focus', '')
}
document.addEventListener('keydown', e => {
  // clear the pointer's focus ring on Tab only: arrows, Space, Enter and Esc are shortcuts too and would ring the last click
  if (e.key === 'Tab') clearPointerFocus()
}, true)

const fresh = new Set<Element>() // what was added since the last frame: the rest of the page is marked already
const mark = (el: Element) => {
  if (!(el instanceof HTMLElement) || el.hasAttribute('tabindex')) return
  el.tabIndex = 0
  el.setAttribute('role', 'button')
}
const markFresh = () => {
  for (const el of fresh) {
    if (!el.isConnected) continue
    if (el.matches(SELECTOR)) mark(el)
    el.querySelectorAll(SELECTOR).forEach(mark)
  }
  fresh.clear()
}

new MutationObserver(records => {
  const waiting = fresh.size > 0
  for (const r of records) for (const n of r.addedNodes) if (n instanceof Element) fresh.add(n)
  if (!waiting && fresh.size) requestAnimationFrame(markFresh)
}).observe(document.body, { childList: true, subtree: true })
if (document.body.firstElementChild) { fresh.add(document.body); requestAnimationFrame(markFresh) } // what was there before this file loaded

document.addEventListener('keydown', e => {
  const el = e.target as HTMLElement | null
  if ((e.key === 'Enter' || e.key === ' ') && el?.matches?.(SELECTOR)) {
    e.preventDefault()
    e.stopPropagation() // keep App's global Enter (open details) from also firing
    el.click()
  }
  if ((e.key === 'ArrowRight' || e.key === 'ArrowLeft') && el?.matches?.(FOLDER_ROW)) {
    const toggle = el.querySelector<HTMLElement>('.folder-toggle')
    if (!toggle?.querySelector('svg')) return // no subfolders
    const open = Boolean(el.nextElementSibling) // the children list renders right after the row while open
    if (open === (e.key === 'ArrowLeft')) toggle.click()
    e.preventDefault()
  }
})
