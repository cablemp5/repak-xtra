import { useEffect, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { ArrowRight, Info, TriangleAlert } from 'lucide-react'
import InstallRows, { type Install, LAUNCHERS } from './InstallPicker'
import { LoadoutExamples } from './WelcomeIntro'
import { cue } from './sounds'
import { refreshPreviewsAvailable, usePreviewsAvailable } from './previews'
import { LOADER_NAME, LOADER_PAK } from './edition'

const bypassAction = (s?: Bypass['state']) => s === 'disabled' ? 'enable' : s === 'outdated' ? 'update' : 'install'
type Bypass = { state: 'installed' | 'disabled' | 'outdated' | 'partial' | 'other' | 'missing' }
type Galacta = { installed: string | null; disabled: boolean; up_to_date?: boolean | null }

type Stage = 'idle' | 'running' | 'game' | 'missing' | 'choose' | 'error' | 'done'
type Props = {
  gamePath: string
  onAutoDetect: () => Promise<string | undefined>
  onPickInstall: (i: Install) => Promise<string[] | null | undefined>
  onBrowse: () => Promise<string | undefined>
  onBusy: (busy: boolean) => void
  onBack: () => void
  onNext: () => void
  onSkip: () => void
  complete: boolean
}

export default function ModSetup({ gamePath, onAutoDetect, onPickInstall, onBrowse, onBusy, onBack, onNext, onSkip, complete }: Props) {
  const [stage, setStage] = useState<Stage>(complete ? 'done' : 'idle')
  const [installs, setInstalls] = useState<Install[]>([])
  const [game, setGame] = useState<Install>()
  const [error, setError] = useState('')
  const [details, showDetails] = useState(false)
  const [completed, setCompleted] = useState(0)
  const [shown, setShown] = useState(complete ? 4 : 0)
  const previews = usePreviewsAvailable()
  const [kept, setKept] = useState(false)
  const ready = stage === 'done'
  const running = stage === 'running'
  const launcher = game && LAUNCHERS[game.launcher]

  // Work never waits for animation. A row can only advance after its operation succeeds.
  useEffect(() => {
    if (!running || shown >= completed) return
    const delay = document.documentElement.dataset.motion === 'off' ? 0 : 900
    // oxlint-disable-next-line no-restricted-globals -- minimum reading time for a completed checklist row
    const timer = setTimeout(() => {
      setShown(shown + 1)
      if (shown === 3) { setStage('done'); onBusy(false); cue('success') }
    }, delay)
    return () => clearTimeout(timer)
  }, [running, shown, completed, onBusy])

  async function start(choice?: Install | 'browse') {
    if (running) return
    onBusy(true)
    setStage('running')
    setError('')
    showDetails(false)
    setShown(0)
    setCompleted(0)
    setGame(undefined)
    const stop = (state: Stage) => { setStage(state); onBusy(false) }
    try {
      if (await invoke<boolean>('check_game_running')) return stop('game')
      const list = choice ? installs : await invoke<Install[]>('xtra_game_installs')
      setInstalls(list)
      const saved = list.find(i => i.current)
      if (!choice && list.length > 1) return stop('choose')
      const picked = choice === 'browse' ? undefined : choice ?? saved ?? (!gamePath ? list[0] : undefined)
      if (choice === 'browse') {
        if (!await onBrowse()) return stop('missing')
      } else if (picked && !picked.current) {
        if (await onPickInstall(picked) === undefined) return stop('missing')
      } else if (!gamePath && !await onAutoDetect()) return stop('missing')
      if (!picked && gamePath && choice !== 'browse') {
        const build = await invoke<{ updated: number }>('xtra_game_build')
        if (!build?.updated) return stop('missing')
      }
      setGame(picked)
      setCompleted(1)
      if (await invoke<boolean>('check_game_running')) return stop('game')
      let b = await invoke<Bypass>('setup_bypass_status')
      setKept(b.state === 'other')
      if (b.state !== 'installed' && b.state !== 'other') {
        b = await invoke<Bypass>('setup_bypass', { action: bypassAction(b.state) })
        if (b.state === 'disabled') b = await invoke<Bypass>('setup_bypass', { action: 'enable' })
        window.dispatchEvent(new Event('bypass-changed'))
        if (b.state !== 'installed') throw Error('Mod support could not be enabled. Check Setup for details.')
      }
      setCompleted(2)
      const status = (online: boolean) => invoke<Galacta>('setup_galacta_status', { online })
      let loader = await status(true).catch(() => status(false))
      if (!loader.installed || (!loader.disabled && loader.up_to_date === false)) {
        loader = await invoke<Galacta>('setup_galacta_install', { folder: null })
        window.dispatchEvent(new Event('bypass-changed'))
      }
      if (!loader.installed || loader.disabled) throw Error(`Turn on ${LOADER_NAME} in Setup, then try again.`)
      setCompleted(3)
      await refreshPreviewsAvailable()
      setCompleted(4)
    } catch (e) {
      setError(e instanceof Error ? e.message : String(e))
      stop('error')
    }
  }

  const heading = {
    idle: 'Set up mods', running: 'Setting up mods', done: 'Mod setup complete',
    choose: 'Which copy do you play?', game: 'Close Marvel Rivals', missing: 'Find Marvel Rivals', error: 'Setup paused',
  }[stage]
  const rows = [
    shown > 0 ? 'Marvel Rivals' : 'Find Marvel Rivals',
    shown > 1 ? (kept ? 'Existing support kept' : 'Mod support ready') : 'Check mod support',
    shown > 2 ? 'Mods enabled' : 'Enable mods',
    ready ? (previews ? 'Previews available' : 'Previews unavailable') : 'Check previews',
  ] as const
  return (
    <>
      {(stage === 'idle' || ready) && <button className="fr-info" aria-expanded={details} aria-controls={details ? 'fr-details' : undefined} aria-label="Setup details" title="Setup details" onClick={() => showDetails(!details)}><Info size={16} /></button>}
      <div className="fr-cover fr-setup">
        <div className="fr-copy" aria-live="polite">
          <h2 id="fr-setup-title">{heading}</h2>
          {stage === 'idle' && <p>We’ll find Marvel Rivals and add mod support to your game folder.</p>}
          {(running || ready) && <ol className="fr-checks">
            {rows.map((label, n) => <li key={n} aria-current={shown === n ? 'step' : undefined} className={shown > n ? 'checked' : shown === n ? 'active' : ''}>
              <span aria-hidden="true">{n + 1}</span>
              {label}
              {!n && shown > 0 && launcher && <small>{launcher[1]}{launcher[0]}</small>}
            </li>)}
          </ol>}
          {running && <progress aria-label="Mod setup" max={4} value={Math.min(completed, shown + 1)} />}
          {stage === 'choose' && <InstallRows installs={installs.map(i => ({ ...i, current: false }))} busy={null} onPick={i => void start(i)} />}
          {stage === 'game' && <p>Close the game so setup can finish safely, then try again.</p>}
          {stage === 'missing' && <p>We couldn’t find the game. Choose the folder where you installed Marvel Rivals.</p>}
          {error && <p role="alert">{error}</p>}
        </div>
        {details ? <aside id="fr-details" className="fr-files">
          <strong>What changes?</strong>
          <p>Setup adds files to the game folder so Marvel Rivals can load mods. Your downloaded mods stay in place.</p>
          <p>Using mods can lead to an account ban. To stop loading mods, open Setup and turn off Loader and bypass.</p>
          <details><summary>Setup files</summary><code>{kept ? 'Existing mod support kept' : <>dsound.dll<br />MarvelRivalsUTOCSignatureBypass.asi</>}<br />{LOADER_PAK}</code></details>
        </aside> : <LoadoutExamples />}
      </div>
      <div className="modal-footer fr-nav">
        {!running && <button className="lo-text-btn" onClick={() => { showDetails(false); onBack() }}>Back</button>}
        {stage === 'idle' && <button className="fr-risk" aria-expanded={details} aria-controls={details ? 'fr-details' : undefined} onClick={() => showDetails(!details)}><TriangleAlert size={14} /> Using mods can lead to an account ban.</button>}
        {ready && <button className="lo-text-btn" onClick={onSkip}>Skip to mods</button>}
        {stage === 'missing' && <button className="lo-text-btn" onClick={() => void start()}>Try again</button>}
        {!running && stage !== 'choose' && <button className="btn-primary" onClick={() => {
          if (ready) { showDetails(false); onNext() }
          else void start(stage === 'missing' ? 'browse' : undefined)
        }}>
          {ready ? 'Make it yours' : stage === 'idle' ? 'Set up mods' : stage === 'missing' ? 'Choose folder' : 'Try again'} <ArrowRight size={15} />
        </button>}
        {running && <span role="status">Step {shown + 1} of 4</span>}
      </div>
    </>
  )
}
