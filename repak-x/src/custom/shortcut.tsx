// repakxtra: "Create desktop shortcut" (backend: xtra_shortcut.rs), offered on the first-launch setup and kept in
// Settings > General. A shortcut already on the desktop is never replaced, so the button then says it is there.
import { useEffect, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { Check, Monitor } from 'lucide-react'
import { useAlert } from '../components/AlertHandler'
import { APP_NAME } from './edition'

/** shortcut_status: 'taken' is a desktop link with this copy's own name that opens something else (it stays). */
type Status = { state: 'here' | 'none' | 'taken'; name: string }
const status = () => invoke<Status>('shortcut_status')

/** Whether repakxtra.lnk is on the desktop (null while asking), the name a link that opens something else holds
 *  (no Create then: the name is taken), and the button that makes it. */
export function useShortcut() {
  const alert = useAlert()
  const [exists, setExists] = useState<boolean | null>(null)
  const [taken, setTaken] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const show = (s: Status) => { setExists(s.state === 'here'); setTaken(s.state === 'taken' ? s.name : null) }
  useEffect(() => { status().then(show).catch(() => setExists(false)) }, [])
  const create = async () => {
    setBusy(true)
    try {
      await invoke('shortcut_create')
      setExists(true)
      alert.success('Desktop shortcut', `${APP_NAME} is on your desktop.`)
    } catch (e) {
      alert.warning('Shortcut not made', String(e))
      status().then(show).catch(() => undefined)
    } finally {
      setBusy(false)
    }
  }
  return { exists, taken, busy, create }
}

/** The button: Create desktop shortcut, a quiet "On the desktop" once there is one, or a note when the name is taken by
 *  a link that opens something else. `s` is the caller's useShortcut, so a step that shows it done updates when the
 *  shortcut is made. */
export function ShortcutButton({ s, className = 'lo-text-btn' }: { s: ReturnType<typeof useShortcut>; className?: string }) {
  return s.exists
    ? <span className="shortcut-done"><Check size={14} /> On the desktop</span>
    : s.taken ? <span className="shortcut-done">A desktop shortcut named {s.taken} already exists and opens something else. It stays as it is.</span>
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
