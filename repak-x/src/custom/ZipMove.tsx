// repakxtra: the one screen the app shows while it installs itself, updates at start, or moves a ZIP copy (xtra_zip_move.rs)
import { useEffect, useState, type ReactNode } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { open as openUrl } from '@tauri-apps/plugin-shell'
import { APP_NAME } from './edition'

type Phase = 'waiting' | 'downloading' | 'ready' | 'restarting' | 'failed' | 'complete'
type Kind = 'move' | 'install' | 'update'
type Status = { phase: Phase; restartAt: number | null; kind: Kind; version: string }

const SAME = 'Your mods, loadouts, and settings will stay the same. The app will restart automatically.'
/** Heading and lines while it runs, per kind. Pure. */
export function moveText(kind: Kind, version: string): [string, string, string] {
  if (kind === 'install') return [`Installing ${APP_NAME}`, `${APP_NAME} is installing itself so it updates on its own from now on. Your desktop, taskbar, and Start menu shortcuts will open the installed app.`, SAME]
  if (kind === 'update') return [`Updating to v${version}`, `${APP_NAME} is installing its newest version.`, SAME]
  return ['Finishing your update', `${APP_NAME} is moving to its new install location so future updates will be simpler.`, 'Your mods, loadouts, and settings will stay the same. The app will restart one more time automatically.']
}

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
  // an install or update at start begins after the page loaded
  useEffect(() => {
    const off = listen<Status | null>('zip-move-status', e => setStatus(e.payload))
    return () => { void off.then(f => f()) }
  }, [])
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
      <h2>{status.kind === 'install' ? "Install didn't finish" : 'Update installed'}</h2>
      <p>{status.kind === 'install' ? `${APP_NAME} couldn't install itself this time, so this copy keeps running.` : `${APP_NAME} was updated successfully, but we couldn't move it to its new install location.`}</p>
      <p>You can keep using the app normally. It will try again next time you open it.</p>
      <div className="crash-screen-actions">
        <button type="button" className="btn-primary" onClick={dismiss}>Continue</button>
        {status.kind === 'install' && <button type="button" className="btn-secondary" onClick={() => { void openUrl('https://github.com/cablemp5/repak-xtra/releases/latest') }}>Get the setup file</button>}
      </div>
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
  const [title, what, same] = moveText(status.kind, status.version)
  return (
    <div className="crash-screen zip-move" role="status" aria-live="polite">
      {status.kind === 'move' && <span className="zip-move-step">Step 2 of 2</span>}
      <h2>{title}</h2>
      <p>{what}</p>
      <p>{same}</p>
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
  console.assert(moveText('update', '1.2.2')[0] === 'Updating to v1.2.2' && moveText('install', '1.2.1')[0] === `Installing ${APP_NAME}`, 'each kind says what it does')
}
