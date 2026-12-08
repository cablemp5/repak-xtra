// repakxtra: Dismiss update notice on one mod (its right-click menu and its details panel), and the way back. It asks first
// in the app's one in-place confirm (ConfirmRow, nothing is removed so no red), saying in plain words which warning goes
// and what it means. Shown only while the mod has a notice to dismiss (Needs update or May crash) or one dismissed
// (updateDismiss.ts). Its callers key it by the mod's path, so a confirm left open never carries over to another mod.
import { useState, type KeyboardEvent } from 'react'
import { BellOff, BellRing } from 'lucide-react'
import ConfirmRow from './ConfirmRow'
import { dismissible, dismissUpdateNotice, restoreUpdateNotice, useNotice } from './brokenMods'

/** The confirm's words for the warning it hides: what goes, what it means, and how it comes back. */
export const dismissAsk = (kind?: string) => kind === 'risky'
  ? 'Hide the May crash warning on this mod? The game can still crash with it on. The warning comes back when the mod or the game changes, or with Show update notice again.'
  : 'Hide the Needs update notice on this mod? It leaves the update banner and Needs an update until the mod or the game changes. The mod is not changed, and Show update notice again brings it back.'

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
  if (!dismissed && !dismissible(verdict)) return null
  const label = dismissed ? 'Show update notice again' : 'Dismiss update notice'
  const act = () => {
    if (dismissed) { restoreUpdateNotice(path); onDone?.(); return }
    setAsking(true)
  }
  const confirm = asking && !dismissed && (
    <ConfirmRow className="un-confirm" danger={false} text={dismissAsk(verdict?.kind)} yes="Dismiss"
      onYes={() => { dismissUpdateNotice(path); setAsking(false); onDone?.() }} onNo={() => setAsking(false)} />
  )
  if (variant === 'menu') {
    return (
      <>
        {!asking && <div className="context-menu-item" onClick={e => { e.stopPropagation(); act() }}>{label}</div>}
        {confirm && <div className="un-menu-confirm" onClick={e => e.stopPropagation()} onKeyDown={confirmKeys}>{confirm}</div>}
      </>
    )
  }
  const Icon = dismissed ? BellRing : BellOff
  return (
    <>
      {!asking && <button type="button" className="lo-text-btn why-btn" onClick={act}><Icon size={14} aria-hidden="true" /> {label}</button>}
      {confirm}
    </>
  )
}
