// repakxtra: the one screen a ZIP copy shows while it moves to the installed app after the old updater's update (xtra_zip_move.rs)
import { useEffect, useState, type ReactNode } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { APP_NAME } from './edition'

type Phase = 'waiting' | 'downloading' | 'ready' | 'restarting' | 'failed' | 'complete'
type Status = { phase: Phase; restartAt: number | null }

/** The line under the bar. Pure. */
export function moveLine(phase: Phase, percent: number, secondsLeft: number): string {
  if (phase === 'ready') return secondsLeft > 0 ? `Restarting in ${secondsLeft} second${secondsLeft === 1 ? '' : 's'}...` : 'Restarting...'
  if (phase === 'restarting') return 'Restarting...'
  if (phase === 'downloading') return percent >= 100 ? 'Verifying...' : `Downloading... ${Math.max(0, Math.floor(percent))}%`
  return 'Getting ready...'
}

/** Shows the move screen in place of the app while the backend moves this copy, else the app. */
export default function ZipMoveGate({ children }: { children: ReactNode }) {
  const [status, setStatus] = useState<Status | null | undefined>('__TAURI_INTERNALS__' in window ? undefined : null)
  const [percent, setPercent] = useState(0)
  const [now, setNow] = useState(Date.now())
  const active = !!status && status.phase !== 'failed' && status.phase !== 'complete'

  useEffect(() => {
    if (status !== undefined) return
    invoke<Status | null>('xtra_zip_move_status').then(setStatus, () => setStatus(null))
  }, [status])
  useEffect(() => {
    if (status) document.getElementById('splash-screen')?.remove()
  }, [status])
  useEffect(() => {
    if (!active) return
    const off = listen<{ percentage: number }>('update_download_progress', e => setPercent(e.payload.percentage))
    // the backend owns the move: a reload or a closed window never starts a second one, this only follows it
    // oxlint-disable-next-line no-restricted-globals -- a poll of the backend's phase, stopped with the screen
    const poll = setInterval(() => {
      setNow(Date.now())
      invoke<Status | null>('xtra_zip_move_status').then(setStatus, () => {})
    }, 250)
    return () => { clearInterval(poll); void off.then(f => f()) }
  }, [active])

  if (status === undefined) return null
  if (!status) return <>{children}</>
  const dismiss = () => { void invoke('xtra_zip_move_dismiss').catch(() => {}).finally(() => setStatus(null)) }
  if (status.phase === 'failed') return (
    <div className="crash-screen zip-move" role="alert">
      <h2>Update installed</h2>
      <p>{APP_NAME} was updated successfully, but we couldn't move it to its new install location.</p>
      <p>You can keep using the app normally. We'll try again with the next update.</p>
      <div className="crash-screen-actions"><button type="button" className="btn-primary" onClick={dismiss}>Continue</button></div>
    </div>
  )
  if (status.phase === 'complete') return (
    <div className="crash-screen zip-move" role="status">
      <h2>Update complete</h2>
      <p>{APP_NAME} is now installed. Your mods and settings are right where you left them.</p>
      <div className="crash-screen-actions"><button type="button" className="btn-primary" onClick={dismiss}>Continue</button></div>
    </div>
  )
  // never above 5: the poll's clock can read a moment before the backend set the restart time
  const secondsLeft = status.restartAt ? Math.min(5, Math.max(0, Math.ceil((status.restartAt - now) / 1000))) : 0
  const fill = status.phase === 'downloading' ? Math.min(100, percent) : status.phase === 'waiting' ? 0 : 100
  return (
    <div className="crash-screen zip-move" role="status" aria-live="polite">
      <span className="zip-move-step">Step 2 of 2</span>
      <h2>Finishing your update</h2>
      <p>{APP_NAME} is moving to its new install location so future updates will be simpler.</p>
      <p>Your mods, loadouts, and settings will stay the same. The app will restart one more time automatically.</p>
      <div className="zip-move-bar" aria-hidden><div style={{ width: `${fill}%` }} /></div>
      <p className="zip-move-line">{moveLine(status.phase, percent, secondsLeft)}</p>
      {status.phase === 'ready' && (
        <div className="crash-screen-actions">
          <button type="button" className="btn-primary" onClick={() => { void invoke('xtra_zip_move_restart').catch(() => {}) }}>Restart now</button>
        </div>
      )}
    </div>
  )
}

if (import.meta.env.DEV) {
  console.assert(moveLine('waiting', 0, 0) === 'Getting ready...' && moveLine('downloading', 42.7, 0) === 'Downloading... 42%', 'waiting, then the real percentage')
  console.assert(moveLine('downloading', 100, 0) === 'Verifying...' && moveLine('ready', 100, 5) === 'Restarting in 5 seconds...', 'verify, then the countdown')
  console.assert(moveLine('ready', 100, 1) === 'Restarting in 1 second...' && moveLine('ready', 100, 0) === 'Restarting...', 'one second, then restarting')
}
