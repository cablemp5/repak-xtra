// repakxtra: Create desktop shortcut, offered in setup and Settings; a shortcut already on the desktop is never replaced
import { useEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { Check, Monitor } from 'lucide-react'
import { useAlert } from '../components/AlertHandler'
import { APP_NAME } from './edition'

/** shortcut_status: 'taken' is a desktop link with this copy's own name that does not open this copy (it stays). */
type Status = { state: 'here' | 'none' | 'taken'; name: string }
const status = () => invoke<Status>('shortcut_status')

/** asks once while the row shows and again on each focus back, since each ask can start a hidden PowerShell */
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

/** a slow answer that lands late never undoes a newer answer or a Create that worked */
export function newestOnly() {
  let n = 0
  return { ticket: () => ++n, drop: () => { n++ }, fresh: (t: number) => t === n }
}

if (import.meta.env.DEV) {
  const l = newestOnly()
  let shown = 'none'
  const held = l.ticket() // a 'none' answer asked before Create
  l.drop()
  shown = 'here'
  if (l.fresh(held)) shown = 'none' // the held answer lands late
  const slow = l.ticket(), fast = l.ticket() // a slow ask (it read a link) and a later fast one
  console.assert(shown === 'here' && l.fresh(fast) && !l.fresh(slow),
    `newestOnly: a late answer never brings Create back or beats a newer one (shown ${shown}, slow fresh ${l.fresh(slow)})`)
}

/** asked only while the row is on screen; an answer older than the newest ask or a made shortcut is dropped */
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

/** `s` is the caller's useShortcut, so a step that shows the shortcut done updates when it is made */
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
