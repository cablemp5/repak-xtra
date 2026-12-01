// repakxtra: the In <loadout> tag on a Library row and a Conflicts row (Settings > On each mod, on by default), the VFX Updater's tag:
// the first loadout that turns the mod on, and +N, whose menu lists the rest. A click opens that loadout's page.
import { useCallback, useEffect, useLayoutEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { openLoadout, useLoadoutsHolding } from './loadoutStore'
import { useMenuKeys } from './menuKeys'
import { useUiPref } from './uiPrefs'

type Held = { id: string; name: string }

/** `except`: the loadout whose section the row is in (librarySections.tsx), which its heading names already. `onOpen`: runs before the loadout opens, so a screen over it (Conflicts) can close. */
export function LoadoutTag({ path, onOpen, except }: { path: string; onOpen?: () => void; except?: string }) {
  const on = useUiPref('loadout-tag')
  const held = useLoadoutsHolding(path).filter(l => l.id !== except)
  if (!on || !held.length) return null
  return <InLoadouts className="mod-type-badge loadout-badge" held={held} open={id => { onOpen?.(); openLoadout(id) }} />
}

/** The tag itself: a button for the first loadout, and one for the menu of the rest. */
export function InLoadouts({ className, held, open }: { className: string; held: Held[]; open: (id: string) => void }) {
  const [first, ...rest] = held
  const [anchor, setAnchor] = useState<HTMLElement | null>(null)
  const close = useCallback(() => setAnchor(null), [])
  return (
    <span className={`${className} lt-tag`}>
      <button type="button" className="lt-open" onClick={e => { e.stopPropagation(); open(first.id) }} title={`In ${first.name}. Click to open it`}>
        <i>In</i><span>{first.name}</span>
      </button>
      {rest.length > 0 && (
        <button type="button" className="lt-more" aria-haspopup="menu" aria-expanded={Boolean(anchor)}
          onClick={e => { e.stopPropagation(); const b = e.currentTarget; setAnchor(a => (a ? null : b)) }}
          title={`Also in ${rest.map(l => l.name).join(', ')}`} aria-label={`${rest.length} more ${rest.length === 1 ? 'loadout' : 'loadouts'}`}><b>+{rest.length}</b></button>
      )}
      {anchor && <RestMenu anchor={anchor} held={rest} open={open} close={close} />}
    </span>
  )
}

function RestMenu({ anchor, held, open, close }: { anchor: HTMLElement; held: Held[]; open: (id: string) => void; close: () => void }) {
  const menu = useRef<HTMLDivElement>(null)
  const [pos, setPos] = useState<{ top: number; left: number } | null>(null)
  const back = useCallback(() => { close(); anchor.focus({ preventScroll: true }) }, [anchor, close])
  useLayoutEffect(() => {
    const a = anchor.getBoundingClientRect(), el = menu.current!
    const below = a.bottom + 6, fits = below + el.offsetHeight <= innerHeight - 8
    setPos({ top: Math.max(40, fits ? below : a.top - 6 - el.offsetHeight), left: Math.max(8, a.right - el.offsetWidth) })
  }, [anchor])
  useEffect(() => {
    const away = (e: Event) => { const t = e.target as Node; if (!menu.current?.contains(t) && !(e.type === 'pointerdown' && anchor.contains(t))) close() }
    const esc = (e: KeyboardEvent) => { if (e.key === 'Escape') { e.stopPropagation(); back() } }
    window.addEventListener('pointerdown', away)
    window.addEventListener('scroll', away, true) // the tag moves away from the menu
    window.addEventListener('resize', close)
    window.addEventListener('keydown', esc, true)
    return () => { window.removeEventListener('pointerdown', away); window.removeEventListener('scroll', away, true); window.removeEventListener('resize', close); window.removeEventListener('keydown', esc, true) }
  }, [anchor, back, close])
  const onKeyDown = useMenuKeys(menu, back, undefined, { item: '.xtra-item', clicked: true })
  // a portal's events still bubble to the row it is in, which would select, drag, rename, or open its own menu
  const stop = (e: React.SyntheticEvent) => e.stopPropagation()
  // the focused item scrolls into the menu. Never scrollIntoView: it scrolls the page behind too
  const show = (e: React.FocusEvent<HTMLElement>) => {
    const r = e.target.getBoundingClientRect(), m = e.currentTarget.getBoundingClientRect()
    e.currentTarget.scrollTop += Math.min(0, r.top - m.top - 5) || Math.max(0, r.bottom - m.bottom + 5)
  }
  return createPortal(
    <div ref={menu} className="xtra-menu lt-menu" role="menu" aria-label="More loadouts" onKeyDown={onKeyDown} onFocus={show} style={{ position: 'fixed', right: 'auto', top: pos?.top ?? -9999, left: pos?.left ?? 0 }}
      onClick={stop} onDoubleClick={stop} onPointerDown={stop} onMouseDown={stop} onContextMenu={stop}>
      {held.map(l => <button key={l.id} type="button" role="menuitem" className="xtra-item" title={`Open ${l.name}`} onClick={() => { close(); open(l.id) }}><span>{l.name}</span></button>)}
    </div>, document.body)
}
