import { useEffect, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { ArrowRight, Check, Info, Minus } from 'lucide-react'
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
}

export default function ModSetup({ gamePath, onAutoDetect, onPickInstall, onBrowse, onBusy, onBack, onNext }: Props) {
  const [stage, setStage] = useState<Stage>('idle')
  const [installs, setInstalls] = useState<Install[]>([])
  const [game, setGame] = useState<Install>()
  const [error, setError] = useState('')
  const [details, showDetails] = useState(false)
  const [completed, setCompleted] = useState(0)
  const [shown, setShown] = useState(0)
  const previews = usePreviewsAvailable()
  const [files, setFiles] = useState<Bypass['state']>()
  const [loaderAction, setLoaderAction] = useState<'check' | 'install' | 'update' | 'keep'>('check')
  const ready = stage === 'done'
  const running = stage === 'running'
  const launcher = game && LAUNCHERS[game.launcher]

  // Work never waits for animation. A step can only advance after its operation succeeds.
  const canAdvance = running && shown < completed
  useEffect(() => {
    if (!canAdvance) return
    const delay = document.documentElement.dataset.motion === 'off' || window.matchMedia('(prefers-reduced-motion: reduce)').matches ? 0 : 1350
    // oxlint-disable-next-line no-restricted-globals -- minimum reading time for each step
    const timer = setTimeout(() => {
      setShown(shown + 1)
      if (shown === 3) { setStage('done'); onBusy(false); cue('success') }
      else if (delay) cue('select')
    }, delay)
    return () => clearTimeout(timer)
  }, [canAdvance, shown, onBusy])

  async function start(choice?: Install | 'browse') {
    if (running) return
    onBusy(true)
    setStage('running')
    setError('')
    showDetails(false)
    setShown(0)
    setCompleted(0)
    setGame(undefined)
    setFiles(undefined)
    setLoaderAction('check')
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
      setFiles(b.state)
      if (b.state !== 'installed' && b.state !== 'other') {
        b = await invoke<Bypass>('setup_bypass', { action: bypassAction(b.state) })
        if (b.state === 'disabled') b = await invoke<Bypass>('setup_bypass', { action: 'enable' })
        window.dispatchEvent(new Event('bypass-changed'))
        if (b.state !== 'installed') throw Error('Couldn’t prepare the modding files. Check Setup for details.')
      }
      setCompleted(2)
      const status = (online: boolean) => invoke<Galacta>('setup_galacta_status', { online })
      let loader = await status(true).catch(() => status(false))
      if (!loader.installed || (!loader.disabled && loader.up_to_date === false)) {
        setLoaderAction(loader.installed ? 'update' : 'install')
        loader = await invoke<Galacta>('setup_galacta_install', { folder: null })
        window.dispatchEvent(new Event('bypass-changed'))
      }
      if (!loader.installed || loader.disabled) throw Error(`Turn on ${LOADER_NAME} in Setup, then try again.`)
      setLoaderAction(action => action === 'check' ? 'keep' : action)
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
  const fileAction = !files || files === 'installed' || files === 'other' ? 'keep' : bypassAction(files)
  const fileStep = {
    install: ['Preparing the game for mods', 'We’re adding support for mods like custom skins, sounds and effects.', 'Game ready to read your mods'],
    update: ['Updating your setup', 'We found an older version of the files that let the game read mods.', 'Updated support for custom mods'],
    enable: ['Turning mods back on', 'We found your setup and can use it again without reinstalling your mods.', 'Turned mod support back on'],
    keep: ['Checking your setup', 'We’re checking what’s already in your game folder so we can reuse it.', 'Kept your existing setup'],
  }[fileAction]
  const loaderStep = {
    check: ['Checking how mods load', 'We’re checking what loads your mods when the game starts.', ''],
    keep: ['Checking how mods load', 'You already have the tool that loads your enabled mods when the game starts.', 'Kept your current mod loader'],
    install: ['Setting up mods for launch', 'Choose which mods to turn on in Library. The game will load them at launch.', 'Enabled mods will load at launch'],
    update: ['Updating how mods load', 'We’re updating the tool that loads your enabled mods when the game starts.', 'Updated how mods load at launch'],
  }[loaderAction]
  const steps = [
    ['Finding Marvel Rivals', 'We’re checking where the game is installed so your mods go in the right folder.', 'Found Marvel Rivals'],
    fileStep, loaderStep,
    ['Checking skin previews', 'We’re checking if this PC can create 3D previews for Loadouts.', previews ? 'Skin previews available in Loadouts' : 'Previews unavailable. Mods still work.'],
  ]
  const progress = Math.min(completed, shown + 1)
  const source = launcher && <small>{launcher[1]}{launcher[0]}</small>
  return (
    <>
      {(stage === 'idle' || ready) && <button className="fr-info" aria-expanded={details} aria-controls={details ? 'fr-details' : undefined} aria-label="Setup details" title="Setup details" onClick={() => showDetails(!details)}><Info size={16} /></button>}
      <div className="fr-cover fr-setup">
        <div className={running ? 'fr-copy fr-current' : 'fr-copy'} aria-live="polite" aria-atomic="true">
          {running && <div><span>Step <b key={shown}>{shown + 1}</b> of {steps.length}</span> {shown > 0 && source}</div>}
          <h2 id="fr-setup-title" key={running ? shown : stage}>{running ? steps[shown]?.[0] ?? heading : heading}</h2>
          {running && <>
            <p key={shown}>{steps[shown]?.[1]}</p>
            <div className="fr-progress" role="progressbar" aria-label="Mod setup" aria-valuenow={progress} aria-valuemax={steps.length}>
              <span style={{ transform: `scaleX(${progress / steps.length})` }} />
            </div>
          </>}
          {stage === 'idle' && <p>We’ll find Marvel Rivals and set it up to load the mods you turn on in Library. Your existing mods and loadouts stay in place.</p>}
          {ready && <ul className="fr-results">
            {steps.map(([, , label], n) => <li key={n} style={{ animationDelay: `calc(${n} * var(--stagger-stagger))` }}>
              {n === 3 && !previews ? <Minus aria-hidden="true" /> : <Check aria-hidden="true" strokeWidth={2.75} />}
              {label}{n === 0 && source}
            </li>)}
          </ul>}
          {stage === 'choose' && <p>Choose the installation you usually launch. We’ll set up mods only in that game folder.</p>}
          {stage === 'choose' && <InstallRows installs={installs.map(i => ({ ...i, current: false }))} busy={null} onPick={i => void start(i)} />}
          {stage === 'game' && <p>Marvel Rivals is using files we need to update. Close the game, then click Try again.</p>}
          {stage === 'missing' && <p>We couldn’t find the game automatically. Click Choose folder and select your Marvel Rivals installation.</p>}
          {error && <p role="alert">{error}</p>}
        </div>
        {details ? <aside id="fr-details" className="fr-files">
          <strong>Your game folder</strong>
          <p>Setup finds Marvel Rivals and adds any missing files the game needs to read mods. It updates older versions and keeps your mods and loadouts.</p>
          <strong>When you start the game</strong>
          <p>The game loads the mods you turn on in Library. You can switch them off individually or turn off Loader and bypass in Setup to stop them all.</p>
          <strong>Skin previews</strong>
          <p>Setup checks whether this PC can make pictures for Loadouts. You can install mods even if previews aren’t available.</p>
          <details><summary>Setup files</summary><code>{files === 'other' ? 'Existing modding files kept' : <>dsound.dll<br />MarvelRivalsUTOCSignatureBypass.asi</>}<br />{LOADER_PAK}</code></details>
        </aside> : <LoadoutExamples revealed={running ? shown : steps.length} />}
      </div>
      {!running && <div className="modal-footer fr-nav">
        <button className="lo-text-btn" onClick={() => { showDetails(false); onBack() }}>Back</button>
        {stage === 'missing' && <button className="lo-text-btn" onClick={() => void start()}>Try again</button>}
        {stage !== 'choose' && <button className="btn-primary" onClick={() => {
          if (ready) { showDetails(false); onNext() }
          else void start(stage === 'missing' ? 'browse' : undefined)
        }}>
          {ready ? 'Continue' : stage === 'idle' ? 'Set up mods' : stage === 'missing' ? 'Choose folder' : 'Try again'} <ArrowRight size={15} />
        </button>}
      </div>}
    </>
  )
}
