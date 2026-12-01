// repakxtra: keyboard focus in the Library list. Arrow keys move focus with the viewed mod (App.tsx calls focusRow), so
// Enter, Space and Shift+F10 act on the row on show and the ring shows where you are. When a list change takes the
// focused row away (a filter, a sort, a delete, a view switch remounts the list) focus goes back to the same mod, else
// to the next one still listed, else the empty state's button or the search. relink keeps checked and viewed mods
// pointing at their files after an on/off switch or a change made from Home.
import { useLayoutEffect, useRef } from 'react'
import { quietFocus } from './keyboardClickables'
import { flippedPath, modBase } from './loadoutIdentity'

/** A mod's identity across an on/off switch: the file is renamed, its stem stays (ModsList keys its cards the same way). */
export const rowKey = modBase

/** Pure: the mod to focus once `lost` may be gone: itself when still listed, else the next one after it in the old order
 *  that is still listed, else the nearest one before it, else null (nothing left: the search takes focus). */
export function survivor(prev: string[], next: string[], lost: string): string | null {
  const still = new Set(next)
  if (still.has(lost)) return lost
  const at = prev.indexOf(lost)
  if (at < 0) return null
  for (let i = at + 1; i < prev.length; i++) if (still.has(prev[i])) return prev[i]
  for (let i = at - 1; i >= 0; i--) if (still.has(prev[i])) return prev[i]
  return null
}

/** Pure: `paths` moved to the files they are now (same stem), the ones no longer installed dropped. Null when unchanged. */
export function relink(paths: Iterable<string>, current: string[]): string[] | null {
  const byKey = new Map(current.map(p => [rowKey(p), p])), here = new Set(current)
  const was = [...paths]
  // the file itself, where its switch puts it, then any copy of it (two copies of one mod share a stem)
  const at = (p: string) => (here.has(p) ? p : here.has(flippedPath(p)) ? flippedPath(p) : byKey.get(rowKey(p)))
  const now = was.flatMap(p => at(p) ?? [])
  return now.length === was.length && now.every((p, i) => p === was[i]) ? null : now
}

/** A row of the sectioned list (librarySections.tsx): `key` is its section and its mod's rowKey. */
export type Spot<M> = { key: string; section: string; mod: M }
let focusedIn: string | undefined // the section of the focused row
let focused: string | null = null // the row focus is in, or was in when it fell to the page (cleared once anything else takes it)
let wanted: string | null = null // a row to focus as soon as it is in the page (a long list mounts it once scrolled to)
let wantedIn: string | undefined // the section of the wanted row, where a mod has several (librarySections.tsx)
let wantedHead: string | null = null // a section's heading to focus as soon as it is in the page
let quiet = false // the wanted row is focus coming back after a list change (no ring), not an arrow key's
if (typeof document !== 'undefined' && typeof document.addEventListener === 'function') {
  document.addEventListener('focusin', e => {
    const card = e.target instanceof Element ? e.target.closest('.center-panel .mod-card') : null
    focusedIn = card?.getAttribute('data-section') ?? undefined
    focused = card ? rowKey(card.getAttribute('data-mod-path') ?? '') : null
    wantedHead = null
    wanted = null // focus went somewhere: a row still waiting to mount no longer takes it
  })
}

const shown = (el: Element | null | undefined): el is HTMLElement => el instanceof HTMLElement && el.getClientRects().length > 0

/** Moves focus to this mod's row (its name button): now when it is in the page, else once it is rendered. */
export function focusRow(path: string, section?: string) {
  wanted = rowKey(path)
  wantedIn = section
  wantedHead = null
  quiet = false
  focusPending()
}
/** Moves focus to this section's heading, the same way. */
export function focusHead(id: string) {
  wanted = null
  wantedHead = id
  focusPending()
}
/** The mod's row in the list: the one under `section` when it is given (a mod in several loadouts has several). */
export const rowElement = (list: Element, path: string, section?: string) =>
  list.querySelector<HTMLElement>(`[data-mod-path="${CSS.escape(path)}"]${section === undefined ? '' : `[data-section="${CSS.escape(section)}"]`}`)

/** Focuses the row waiting for focus once it is mounted. The list calls it after its own renders (virtualRows.ts). */
export function focusPending() {
  if (wantedHead !== null) {
    const head = document.querySelector(`.center-panel .lib-head[data-section="${CSS.escape(wantedHead)}"] button`)
    if (shown(head)) { wantedHead = null; head.focus({ preventScroll: true }) }
    return
  }
  if (!wanted) return
  const card = [...document.querySelectorAll('.center-panel .mod-card')].find(c => rowKey(c.getAttribute('data-mod-path') ?? '') === wanted && (wantedIn === undefined || c.getAttribute('data-section') === wantedIn))
  const button = card?.querySelector('.mod-name-button')
  if (shown(button)) { wanted = null; if (quiet) quietFocus(button); else button.focus({ preventScroll: true }) }
}

/** Runs after every Library render. `view` makes the row that takes focus the viewed one when the viewed mod left.
 *  `sections`: the list is in sections, so it goes by rows: a mod that is still listed keeps the focus, on its own row, on
 *  another of its rows, or on the heading it is folded under, and only a mod that left hands it on: to the row after its own
 *  in that section, and when none is left there to a heading, never to a mod of another loadout (Delete pressed again). */
export function useLibraryFocus<M extends { path: string }>(mods: M[], viewMode: string, viewed: string | null, view: (mod: M) => void,
  sections?: { spots: Spot<M>[]; headOf: (path: string) => string; bring: (section: string, path?: string) => void; setSection: (section: string) => void } | null) {
  const last = useRef<{ keys: string[]; mode: string }>({ keys: [], mode: viewMode })
  useLayoutEffect(() => {
    const spots = sections?.spots
    const keys = spots ? spots.map(s => s.key) : mods.map(m => rowKey(m.path))
    const was = last.current
    last.current = { keys, mode: viewMode }
    const grid = document.querySelector('.center-panel .mod-list-grid')
    if (!shown(grid)) return // Home is showing
    const nameButton = (key: string) => {
      const i = keys.indexOf(key), mod = spots ? spots[i]?.mod : mods[i]
      return mod ? rowElement(grid, mod.path, spots?.[i].section)?.querySelector<HTMLElement>('.mod-name-button') : null
    }
    if (wanted) {
      if (!(spots ? spots.some(s => rowKey(s.mod.path) === wanted) : keys.includes(wanted))) wanted = null
      focusPending()
      return
    }
    const lost = document.activeElement === null || document.activeElement === document.body
    if (!focused || !lost) return
    if (was.mode === viewMode && was.keys.length === keys.length && was.keys.every((k, i) => k === keys[i])) return
    const own = spots ? `${focusedIn}\n${focused}` : focused
    const here = spots ? mods.find(m => rowKey(m.path) === focused) : undefined
    const ofOwn = (k: string) => k.startsWith(`${focusedIn}\n`)
    const to = !here ? (spots ? survivor(was.keys.filter(ofOwn), keys.filter(ofOwn), own) : survivor(was.keys, keys, own)) : keys.includes(own) ? own : spots!.find(s => rowKey(s.mod.path) === focused)?.key
    if (here && !to) { const head = sections!.headOf(here.path); sections!.bring(head); focusHead(head); return }
    if (!to) {
      const next = spots?.[keys.indexOf(survivor(was.keys, keys, own) ?? '')]?.section
      if (next !== undefined) { sections!.bring(next); focusHead(next); return }
      const head = spots && [...grid.querySelectorAll('.lib-head')].sort((a, b) => Number(b.getAttribute('data-section') === focusedIn) - Number(a.getAttribute('data-section') === focusedIn))[0]?.querySelector('button')
      if (shown(head)) { quietFocus(head); return } // no row left, every other section is folded: a heading
      // never the search box: typing there turns off the one-key shortcuts (1 to show every mod again, say)
      const button = [...document.querySelectorAll('.center-panel .empty-state button')].find(shown)
      if (button) quietFocus(button)
      return
    }
    const spot = spots?.[keys.indexOf(to)]
    if (spot) sections!.setSection(spot.section)
    if (!here && to !== focused && (!viewed || rowKey(viewed) === focused)) view(spot?.mod ?? mods[keys.indexOf(to)])
    const button = nameButton(to)
    // after a view switch a long list's first render still holds the last view's slice: its rows move away next render
    const stale = was.mode !== viewMode && grid.querySelector(':scope > .mod-list-spacer')
    // quiet: focus coming back after a delete, filter or sort shows no ring until an arrow key or Tab
    if (shown(button) && !stale) {
      quietFocus(button)
      button.scrollIntoView({ block: 'nearest' })
    } else { wanted = spot ? rowKey(spot.mod.path) : to; wantedIn = spot?.section; quiet = true; if (spot) sections!.bring(spot.section, spot.mod.path) } // not mounted (a long list, or a view switch started it at the top): focused once it is
  })
}

if (import.meta.env.DEV) {
  const prev = ['a', 'b', 'c', 'd']
  console.assert(survivor(prev, ['d', 'c', 'b', 'a'], 'b') === 'b', 'survivor: a sort keeps focus on the same mod')
  console.assert(survivor(prev, ['a', 'c', 'd'], 'b') === 'c', 'survivor: a deleted row hands focus to the next one')
  console.assert(survivor(prev, ['a', 'd'], 'b') === 'd', 'survivor: the next one still listed, skipping filtered ones')
  console.assert(survivor(prev, ['a', 'b'], 'd') === 'b', 'survivor: the last row gone, the one before it')
  console.assert(survivor(prev, [], 'b') === null, 'survivor: nothing left, the search takes focus')
  console.assert(rowKey('C:/m/Foo_9999999_P.pak_disabled') === rowKey('C:/m/Foo_9999999_P.pak'), 'rowKey: an on/off switch keeps the identity')
  console.assert(relink(['x/A.pak', 'x/B.pak'], ['x/A.pak', 'x/B.pak']) === null, 'relink: nothing changed')
  console.assert(relink(['x/A.bak_repak', 'x/A.pak.bak_repak'], ['x/A.pak', 'x/A.pak.bak_repak'])?.join() === 'x/A.pak,x/A.pak.bak_repak' && relink(['x/A.bak_repak', 'x/A.pak.bak_repak'], ['x/A.bak_repak', 'x/A.pak.bak_repak']) === null, 'relink: two copies of one mod stay two')
  console.assert(relink(['x/A.pak', 'x/B.pak'], ['x/A.pak_disabled'])?.join() === 'x/A.pak_disabled', 'relink: renamed kept, removed dropped')
}
