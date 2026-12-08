// repakxtra: Dismiss update notice on one mod (its right-click menu and its details panel), and the way back. It asks first
// in the app's one in-place confirm (ConfirmRow, nothing is removed so no red), saying what it means in plain words.
// Shown only while the mod has a notice to dismiss (Needs update or May crash) or one dismissed (updateDismiss.ts).
import { useState } from 'react'
import { BellOff, BellRing } from 'lucide-react'
import ConfirmRow from './ConfirmRow'
import { dismissible, dismissUpdateNotice, restoreUpdateNotice, useVerdict } from './brokenMods'
import { useDismissed } from './updateDismiss'

export const DISMISS_ASK = 'Stop telling you this mod may need an update for this game version? The mod is not changed, and you can show the notice again here.'

/** `menu`: a right-click menu item, the confirm opening under it. `panel`: a text button in the mod's details. */
export function UpdateNoticeAction({ path, variant, onDone }: { path: string; variant: 'menu' | 'panel'; onDone?: () => void }) {
  const verdict = useVerdict(path)
  const dismissed = useDismissed(path)
  const [asking, setAsking] = useState(false)
  if (!dismissed && !dismissible(verdict)) return null
  const label = dismissed ? 'Show update notice again' : 'Dismiss update notice'
  const act = () => {
    if (dismissed) { restoreUpdateNotice(path); onDone?.(); return }
    setAsking(true)
  }
  const confirm = asking && !dismissed && (
    <ConfirmRow className="un-confirm" danger={false} text={DISMISS_ASK} yes="Dismiss"
      onYes={() => { dismissUpdateNotice(path); setAsking(false); onDone?.() }} onNo={() => setAsking(false)} />
  )
  if (variant === 'menu') {
    return (
      <>
        {!asking && <div className="context-menu-item" onClick={e => { e.stopPropagation(); act() }}>{label}</div>}
        {confirm && <div className="un-menu-confirm" onClick={e => e.stopPropagation()}>{confirm}</div>}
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
