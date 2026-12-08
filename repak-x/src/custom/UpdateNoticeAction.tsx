// repakxtra: Dismiss notice on one mod (its right-click menu and its details panel), and the way back (Show notices
// again, in the same two places). It asks first in the app's one in-place confirm (ConfirmRow, nothing is removed so no
// red), saying in plain words which warning goes and what it means. One dismissal hides every notice on the mod (Needs
// update, May crash, Broken, and Safety unknown). Shown only while the mod has a notice or one dismissed
// (updateDismiss.ts). Its callers key it by the mod's path, so a confirm left open never carries over to another mod.
import { useEffect, useRef, useState, type KeyboardEvent } from 'react'
import { BellOff, BellRing } from 'lucide-react'
import ConfirmRow from './ConfirmRow'
import { dismissible, dismissUpdateNotice, restoreUpdateNotice, useNotice } from './brokenMods'
import { noticeKey } from './updateDismiss'

/** The confirm's words for the notice it hides: what goes, what it means, and how it comes back. */
export const dismissAsk = (kind?: string) => {
  switch (kind) {
    case 'risky': return "Hide the May crash warning on this mod? The game can still crash with it on. The warning comes back when the mod's files or the game change, or with Show notices again."
    case 'broken': return "Hide the Broken notice on this mod? The mod may still not work. The notice comes back when the mod's files or the game change, or with Show notices again."
    case 'unknown': return "Hide the Safety unknown notice on this mod? The mod may still not work, and the game may still crash with it on. The notice comes back when the mod's files or the game change, or with Show notices again."
    default: return "Hide the Needs update notice on this mod? It leaves the update banner and Needs an update until the mod's files or the game change. The mod is not changed, and Show notices again brings it back."
  }
}

/** Inside the right-click menu: its keys stay with the confirm (the menu's own take Enter and Space, and Tab closes it),
 *  so Tab and the arrows move between Cancel and Dismiss, and Enter or Space press the one in focus. Esc still closes. */
const confirmKeys = (e: KeyboardEvent<HTMLDivElement>) => {
  if (e.key === 'Escape') return
  e.stopPropagation()
  const back = e.shiftKey || e.key === 'ArrowLeft' || e.key === 'ArrowUp'
  if (!['Tab', 'ArrowLeft', 'ArrowRight', 'ArrowUp', 'ArrowDown'].includes(e.key)) return
  e.preventDefault()
  const buttons = [...e.currentTarget.querySelectorAll<HTMLButtonElement>('button:not(:disabled)')]
  const at = buttons.indexOf(document.activeElement as HTMLButtonElement)
  buttons[(at + (back ? -1 : 1) + buttons.length) % buttons.length]?.focus()
}

/** `menu`: a right-click menu item, the confirm opening under it. `panel`: a text button in the mod's details. */
export function UpdateNoticeAction({ path, variant, onDone }: { path: string; variant: 'menu' | 'panel'; onDone?: () => void }) {
  const { verdict, dismissed } = useNotice(path)
  const [asking, setAsking] = useState(false)
  // Cancel puts focus back on Dismiss notice, where the keyboard user was (the confirm that had it is gone)
  const item = useRef<HTMLElement | null>(null)
  const [back, setBack] = useState(false)
  useEffect(() => { if (back && !asking) { item.current?.focus({ preventScroll: true }); setBack(false) } }, [back, asking])
  // only on the copy the verdict is about: an on and an off copy share one verdict entry, each with its own dismissal
  if (!dismissed && (!dismissible(verdict) || noticeKey(verdict!.path) !== noticeKey(path))) return null
  const label = dismissed ? 'Show notices again' : 'Dismiss notice'
  const act = () => {
    if (dismissed) { restoreUpdateNotice(path); onDone?.(); return }
    setAsking(true)
  }
  const confirm = asking && !dismissed && (
    <ConfirmRow className="un-confirm" danger={false} text={dismissAsk(verdict?.kind)} yes="Dismiss"
      onYes={() => { dismissUpdateNotice(path); setAsking(false); onDone?.() }} onNo={() => { setAsking(false); setBack(true) }} />
  )
  if (variant === 'menu') {
    return (
      <>
        {!asking && <div ref={el => { item.current = el }} role="menuitem" tabIndex={-1} className="context-menu-item" onClick={e => { e.stopPropagation(); act() }}>{label}</div>}
        {confirm && <div className="un-menu-confirm" onClick={e => e.stopPropagation()} onKeyDown={confirmKeys}>{confirm}</div>}
      </>
    )
  }
  const Icon = dismissed ? BellRing : BellOff
  return (
    <>
      {!asking && <button ref={el => { item.current = el }} type="button" className="lo-text-btn why-btn" onClick={act}><Icon size={14} aria-hidden="true" /> {label}</button>}
      {confirm}
    </>
  )
}
