// repakxtra: "Create desktop shortcut" (backend: xtra_shortcut.rs), offered on the first-launch setup and kept in
// Settings > General. A shortcut already on the desktop is never replaced, so the button then says it is there.
import { useEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { Check, Monitor } from 'lucide-react'
import { useAlert } from '../components/AlertHandler'
import { APP_NAME } from './edition'

/** shortcut_status: 'taken' is a desktop link with this copy's own name that does not open this copy (it stays). */
type Status = { state: 'here' | 'none' | 'taken'; name: string }
const status = () => invoke<Status>('shortcut_status')

/** While `active` (the shortcut's row is on screen): asks once now and again each time `target` (the window) gets focus
 *  back, so a shortcut made, removed, or renamed outside the app shows when the user returns. Inactive, it asks nothing
 *  (each ask can start a hidden PowerShell). Gives back the cleanup. */
export function askOnFocus(target: EventTarget, active: boolean, ask: () => void): () => void {
  if (!active) return () => undefined
  ask()
  target.addEventListener('focus', ask)
  return () => target.removeEventListener('focus', ask)
}

if (import.meta.env.DEV) {
  const win = new EventTarget()
  let asked = 0
  const off = askOnFocus(win, false, () => { asked++ })
  win.dispatchEvent(new Event('focus'))
  off()
  const offAsked = asked
  const stop = askOnFocus(win, true, () => { asked++ })
  const onAsked = asked
  win.dispatchEvent(new Event('focus'))
  stop()
  win.dispatchEvent(new Event('focus'))
  console.assert(offAsked === 0 && onAsked === 1 && asked === 2,
    `askOnFocus: inactive asks 0 times, active asks once and once per focus, cleanup stops it (${offAsked}, ${onAsked}, ${asked})`)
}

/** Status answers in order: each ticket (one per ask) and each drop (a shortcut just made) makes every earlier ticket
 *  stale, so a slow answer that lands late never undoes a newer answer or a Create that worked. */
export function newestOnly() {
  let n = 0
  return { ticket: () => ++n, drop: () => { n++ }, fresh: (t: number) => t === n }
}

if (import.meta.env.DEV) {
  const l = newestOnly()
  let shown = 'none'
  const held = l.ticket() // a 'none' answer asked before Create
  l.drop() // Create worked
  shown = 'here'
  if (l.fresh(held)) shown = 'none' // the held answer lands late
  const slow = l.ticket(), fast = l.ticket() // a slow ask (it read a link) and a later fast one
  console.assert(shown === 'here' && l.fresh(fast) && !l.fresh(slow),
    `newestOnly: a late answer never brings Create back or beats a newer one (shown ${shown}, slow fresh ${l.fresh(slow)})`)
}

/** Whether repakxtra.lnk is on the desktop (null while asking), the name a link that does not open this copy holds
 *  (no Create then: the name is taken), and the button that makes it. Asked only while `active` (its row on screen):
 *  once when it turns active and again when the window gets focus back. An answer older than the newest ask or a made
 *  shortcut is dropped. */
export function useShortcut(active = true) {
  const alert = useAlert()
  const [exists, setExists] = useState<boolean | null>(null)
  const [taken, setTaken] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const asks = useRef(newestOnly()).current
  const show = (s: Status) => { setExists(s.state === 'here'); setTaken(s.state === 'taken' ? s.name : null) }
  const refresh = () => {
    const t = asks.ticket()
    status().then(s => { if (asks.fresh(t)) show(s) }).catch(() => setExists(e => e ?? false))
  }
  useEffect(() => askOnFocus(window, active, refresh), [active])
  const create = async () => {
    setBusy(true)
    try {
      await invoke('shortcut_create')
      asks.drop() // an answer asked before the shortcut was made would bring Create back
      setExists(true)
      alert.success('Desktop shortcut', `${APP_NAME} is on your desktop.`)
    } catch (e) {
      alert.warning('Shortcut not made', String(e))
    } finally {
      setBusy(false)
      refresh() // once Create settles, the desktop's state as it is now
    }
  }
  return { exists, taken, busy, create }
}

/** The button: Create desktop shortcut, a quiet "On the desktop" once there is one, or a note when the name is taken by
 *  a link that does not open this copy. `s` is the caller's useShortcut, so a step that shows it done updates when the
 *  shortcut is made. */
export function ShortcutButton({ s, className = 'lo-text-btn' }: { s: ReturnType<typeof useShortcut>; className?: string }) {
  return s.exists
    ? <span className="shortcut-done"><Check size={14} /> On the desktop</span>
    : s.taken ? <span className="shortcut-done">A desktop shortcut named {s.taken} already exists and was left as it is. Remove it to make a new one.</span>
    : <button type="button" className={`${className}${s.busy ? ' is-working' : ''}`} disabled={s.exists === null || s.busy} onClick={s.create} aria-busy={s.busy}
        title={`Puts a ${APP_NAME} shortcut on your desktop (an existing one is never replaced)`}>
        {s.busy ? <span className="t-shimmer">Creating</span> : 'Create desktop shortcut'}
      </button>
}

/** Settings > General: the same button, in a section of its own. */
export function ShortcutSetting() {
  const s = useShortcut()
  return (
    <div className="setting-section">
      <h3 className="setting-icon-label"><Monitor size={18} aria-hidden="true" />Desktop shortcut</h3>
      <div className="setting-group shortcut-setting">
        <p className="setting-hint">Start {APP_NAME} from your desktop. An existing {APP_NAME} shortcut stays as it is.</p>
        <ShortcutButton s={s} className="action-btn" />
      </div>
    </div>
  )
}
