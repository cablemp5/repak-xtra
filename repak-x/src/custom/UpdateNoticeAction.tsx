// repakxtra: dismisses every notice on one mod after an in-place confirm that names which warning goes
import { useEffect, useRef, useState, type KeyboardEvent } from 'react'
import { BellOff, BellRing } from 'lucide-react'
import ConfirmRow from './ConfirmRow'
import { dismissible, dismissUpdateNotice, restoreUpdateNotice, useNotice, useUpdating, verdictLabel, type Verdict } from './brokenMods'
import { noticeKey } from './updateDismiss'

/** The confirm's words for the notice it hides: what goes, what it means, and how it comes back. */
export const dismissAsk = (kind: Verdict['kind'] = 'vfx', usmapWait?: number) => {
  const label = verdictLabel(kind, usmapWait)
  switch (kind) {
    case 'risky': return `Hide the ${label} warning on this mod? The game can still crash with it on. The warning comes back when the mod's files or the game change, or with Show notices again.`
    case 'broken': return `Hide the ${label} notice on this mod? The mod may still not work. The notice comes back when the mod's files or the game change, or with Show notices again.`
    case 'unknown': return `Hide the ${label} notice on this mod? The mod may still not work, and the game may still crash with it on. The notice comes back when the mod's files or the game change, or with Show notices again.`
    case 'vfx': return usmapWait
      ? `Hide the ${label} notice on this mod? The Mod Updater still waits for the new game mappings. Show notices again brings it back.`
      : `Hide the ${label} notice on this mod? The update banner and the Mod Updater leave it out until the mod's files or the game change. The mod is not changed, and Show notices again brings it back.`
  }
}

/** inside the menu, Tab and the arrows move between Cancel and Dismiss, and Esc closes only the confirm */
const confirmKeys = (e: KeyboardEvent<HTMLDivElement>) => {
  if (e.key === 'Escape') return
  e.stopPropagation()
  if (e.defaultPrevented) return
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
  const updating = useUpdating(path)
  const [asking, setAsking] = useState(false)
  // Cancel puts focus back on Dismiss notice, where the keyboard user was (the confirm that had it is gone)
  const item = useRef<HTMLElement | null>(null)
  const [back, setBack] = useState(false)
  useEffect(() => { if (back && !asking) { item.current?.focus({ preventScroll: true }); setBack(false) } }, [back, asking])
  // only on the copy the verdict is about: an on and an off copy share one verdict entry, each with its own dismissal
  if (!dismissed && (updating || !dismissible(verdict) || noticeKey(verdict!.path) !== noticeKey(path))) return null
  const label = dismissed ? 'Show notices again' : 'Dismiss notice'
  const act = () => {
    if (dismissed) { restoreUpdateNotice(path); onDone?.(); return }
    setAsking(true)
  }
  const confirm = asking && !dismissed && (
    <ConfirmRow text={dismissAsk(verdict?.kind, verdict?.usmapWait)} yes="Dismiss"
      onYes={() => { dismissUpdateNotice(path); setAsking(false); onDone?.() }} onNo={() => { setAsking(false); setBack(true) }} />
  )
  if (variant === 'menu') {
    return (
      <>
        <div ref={el => { item.current = el }} role="menuitem" tabIndex={-1} className="context-menu-item" onClick={e => { e.stopPropagation(); act() }}>{label}</div>
        {confirm && <div onClick={e => e.stopPropagation()} onKeyDown={confirmKeys}>{confirm}</div>}
      </>
    )
  }
  const Icon = dismissed ? BellRing : BellOff
  return (
    <>
      <button ref={el => { item.current = el }} type="button" className="lo-text-btn why-btn" onClick={act}><Icon size={14} aria-hidden="true" /> {label}</button>
      {confirm}
    </>
  )
}
