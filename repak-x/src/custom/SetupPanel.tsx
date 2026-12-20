import ConfirmRow from './ConfirmRow'
import { blenderPreviews, useUiPref } from './uiPrefs'
import { PreviewWarning, RendererOptions, useBlenderCheck } from './PreviewEngine'
import { LOADER_NAME, LOADER_PAK, APP_NAME } from './edition'
// repakxtra: Setup, what the game needs to load mods. The signature bypass ships inside the app; Galacta comes from GitHub
import { useEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { createPortal } from 'react-dom'
import { motion } from 'framer-motion'
import { Check, ChevronRight, ExternalLink, ListChecks, ShieldCheck, TriangleAlert, Wrench } from 'lucide-react'
import { open as pickFile } from '@tauri-apps/plugin-dialog'
import { type Doctor, isNewerKit, usePreviewKit } from './previewKit'
import { usePreviewsAvailable } from './previews'
import { BypassTrack, GalactaTrack, KitTrack, useFinished } from './installTrack'
import Checkbox from '../components/ui/Checkbox'
import CustomDropdown from '../components/CustomDropdown'
import type { useAlert } from '../components/AlertHandler'
import { savedItem } from './storageCarryOver'
import CopySetupReport from './CopySetupReport'
import { noteGalactaCheck } from './setupReport'
import { useDialogFocus } from './dialogFocus'
import { SHOW_LOG } from './toastLog'
import { offerUndoDelete } from './undoDelete'
import { SnapshotCard, checkSnapshotLoss } from './SnapshotCard'
import { SafetyCard, checkBannedPlugins } from './safetyScan'
import InstallRows, { type Install, useInstalls } from './InstallPicker'

type Alert = ReturnType<typeof useAlert>
type FileCheck = { name: string; place: string; size: number; sha256: string; found: 'missing' | 'same' | 'old' | 'other' | 'blocked' }
type Bypass = { state: 'installed' | 'disabled' | 'outdated' | 'partial' | 'other' | 'missing'; files: FileCheck[] }
type Galacta = { installed: string | null; disabled: boolean; latest: string | null; published: string | null; notes: string | null; url: string | null; up_to_date: boolean | null; other_loader: string | null }
/** What is wrong with the loader, for Setup's warning and the header dot: missing, off, or another loader on too. */
const loaderProblem = (g: Galacta) => g.other_loader ? `${g.other_loader} is on too. Two loaders load the same mods twice, so turn one off in the Library.`
  : !g.installed ? `${LOADER_NAME} is not installed. Galacta versions of mods and in-game skin swapping need it.`
  : g.disabled ? `${LOADER_NAME} is off. Galacta versions of mods do not load until it is on.` : null

const AUTO_KEY = 'repakxtra.setup.autoCheck'
const autoCheck = () => savedItem(AUTO_KEY) !== '0'
const FOLDER_KEY = 'repakxtra.setup.galactaFolder'
const HERE = '__here'   // install where Galacta already is, or the mods folder itself
const GALACTA = 'https://github.com/0xSaturno/ProjectGalacta'
const GALACTA_PAK = LOADER_PAK

const open = (url: string) => import('@tauri-apps/plugin-shell').then(m => m.open(url)).catch(() => window.open(url, '_blank'))
const BYPASS_LABEL: Record<Bypass['state'], string> = {
  installed: 'Installed', disabled: 'Off', outdated: 'Update available', partial: 'Incomplete', other: 'Different version', missing: 'Not installed',
}
/** Update keeps the loader off when it was off, so the words follow the state it left */
const updated = (s?: string) => s === 'disabled' ? 'Updated. It is still off, so turn it on to load mods.' : 'Updated. Mods load in the base game and the performance DLC from the next launch.'
const date = (iso: string | null) => (iso ? new Date(iso).toLocaleDateString(undefined, { year: 'numeric', month: 'short', day: 'numeric' }) : '')

/** Release notes are short Markdown: headings, bullets and paragraphs, drawn as such (no HTML from the web). */
function Notes({ text }: { text: string }) {
  return (
    <div className="su-notes">
      {text.split(/\r?\n/).map((raw, i) => {
        const l = raw.trim().replace(/\*\*(.+?)\*\*/g, '$1').replace(/`([^`]+)`/g, '$1')
        if (!l) return null
        const h = l.match(/^(#{1,6})\s+(.*)$/)
        if (h) return h[1].length <= 2 ? <h4 key={i}>{h[2]}</h4> : <h5 key={i}>{h[2]}</h5>
        const b = l.match(/^[-*]\s+(.*)$/)
        return b ? <p key={i} className="su-bullet">{b[1]}</p> : <p key={i}>{l}</p>
      })}
    </div>
  )
}

function Changelog({ g, title, onClose, product = `${LOADER_NAME}` }: {
  g: Pick<Galacta, 'latest' | 'published' | 'notes' | 'url'>; title: string; onClose: () => void; product?: string
}) {
  const focus = useDialogFocus(true, onClose) // above Setup: its Esc closes only this
  return (
    <div className="modal-overlay su-changelog-overlay" onClick={e => { e.stopPropagation(); onClose() }}>
      <motion.div className="modal-content su-changelog" ref={focus.ref} onKeyDown={focus.onKeyDown} tabIndex={-1} role="dialog" aria-modal="true" aria-label={title} onClick={e => e.stopPropagation()}
        initial={{ opacity: 0, y: 8 }} animate={{ opacity: 1, y: 0 }} transition={{ duration: 0.15 }}>
        <div className="modal-header">
          <div><h2>{title}</h2><p className="su-sub">{product} {g.latest} · {date(g.published)}</p></div>
          <button className="modal-close" onClick={onClose} aria-label="Close">×</button>
        </div>
        <div className="modal-body">{g.notes?.trim() ? <Notes text={g.notes} /> : <p className="su-sub">This release has no notes.</p>}</div>
        <div className="modal-footer su-footer">
          {g.url && <button type="button" className="lo-text-btn" onClick={() => open(g.url!)}><ExternalLink size={14} /> On GitHub</button>}
          <button type="button" className="btn-primary" onClick={onClose}>Done</button>
        </div>
      </motion.div>
    </div>
  )
}

const BLENDER = 'https://www.blender.org/download/'

/** repakxtra: a click, not a hover, opens the Blender safety note, so it works from the keyboard and stays put */
export function BlenderTrust() {
  const [shown, setShown] = useState(false)
  return (
    <div className="su-trust">
      <button type="button" className="su-trust-btn" aria-expanded={shown} onClick={() => setShown(v => !v)}>
        <ShieldCheck size={13} aria-hidden="true" /> Is Blender safe? <ChevronRight size={13} className="su-caret" aria-hidden="true" />
      </button>
      <div className="t-acc-panel" data-open={shown} ref={el => el?.toggleAttribute('inert', !shown)}>
        <div className="t-acc-panel-inner">
          <p>Blender is free, open-source 3D software from the Blender Foundation. {APP_NAME} installs the official release
            through winget, Windows' own package manager, and Windows asks for admin rights once. <a href={BLENDER} onClick={e => { e.preventDefault(); open(BLENDER) }}>blender.org/download</a></p>
        </div>
      </div>
    </div>
  )
}

/** What the generator's check says is missing on this PC, one sentence each. */
export function DoctorProblems({ d }: { d: Doctor | null }) {
  if (!d || d.ok || !d.problems.length) return null
  return <ul className="su-problems">{d.problems.map(x => <li key={x}>{x}</li>)}</ul>
}

/** A card's main button: solid blue only for Setup's one next step, quiet otherwise. */
const mainBtn = (primary: boolean) => (primary ? 'btn-primary su-main' : 'lo-text-btn su-main')

/** A part's state beside its name: a green check when it is there, an empty ring when not. */
const PartMark = ({ ok }: { ok: boolean }) => (
  <span className={`su-part-mark${ok ? ' is-ok' : ''}`} role="img" aria-label={ok ? 'Installed' : 'Not installed'}>{ok && <Check size={14} strokeWidth={2.5} />}</span>
)


/** repakxtra: the preview kit's two parts (kit and Blender) are one row each; one main button sets up what is missing */
function PreviewKitCard({ alert, primary, onNeedsAction, onDone }: { alert: Alert; primary: boolean; onNeedsAction?: (needs: boolean) => void; onDone?: () => void }) {
  const k = usePreviewKit(alert)
  const { checking, choose, error, clearError } = useBlenderCheck(onDone)
  const selected = useUiPref('blender-previews')
  const [requested, setRequested] = useState(Boolean(onDone))
  const showBlender = selected || requested
  const { kit, latest, update } = k
  const busy = checking ? 'doctor' : k.busy
  const [notes, setNotes] = useState<string | null>(null)
  const [asking, setAsking] = useState(false)
  useEffect(() => { if (showBlender) k.peek() }, [showBlender])
  const fromFile = async () => {
    const f = await pickFile({ title: 'The preview kit zip', filters: [{ name: 'Preview kit', extensions: ['zip'] }] }).catch(() => null)
    if (typeof f === 'string') k.install(f)
  }
  const pickBlender = async () => {
    const f = await pickFile({ title: 'blender.exe', filters: [{ name: 'Blender', extensions: ['exe'] }] }).catch(() => null)
    if (typeof f === 'string') k.pickBlender(f)
  }
  const ready = Boolean(kit?.version && kit?.blender)
  const readerHere = usePreviewsAvailable()
  const missing = kit && !ready
  const failed = !!error || k.doctor?.ok === false
  const chip = !kit || checking ? 'Checking…' : missing ? 'Needs setup'
    : failed ? 'Check failed' : update ? 'Update available' : selected ? 'In use' : 'Installed'
  useEffect(() => { onNeedsAction?.(selected && Boolean(missing || update)) }, [selected, missing, update, onNeedsAction])
  const kitOk = Boolean(kit?.version)
  const from = kit?.source === 'github' ? 'Downloaded from GitHub' : kit?.source === 'file' ? 'Loaded from a file' : null
  const size = latest?.size ? Math.round(latest.size / 1048576) : null
  // Its version like the kit's (v5.2), from the "Blender 5.2" folder; a hand-picked blender.exe elsewhere shows its path
  const blenderVersion = kit?.blender?.match(/Blender\s*(\d+(?:\.\d+)*)[\\/]blender\.exe$/i)?.[1]
  const blenderLine = blenderVersion ? `v${blenderVersion}` : kit?.blender
  const installingBlender = busy === 'blender' || k.progress?.stage === 'blender'
  return (
    <section className="su-card su-previews">
      <div className="su-card-head">
        <div>
          <h3>Preview renderer</h3>
          <p>{showBlender && !selected ? 'Three.js stays active until Blender passes its check.' :
            `${selected ? 'Blender' : 'Built-in Three.js'} creates new previews. Both versions are kept.`}</p>
        </div>
      </div>
      {!selected && !readerHere && <PreviewWarning>The preview reader that comes with {APP_NAME} is missing, so new previews cannot be made. An antivirus may have removed it. To put it back, open Settings &gt; Help &amp; Community &gt; Troubleshooting, press Check app files, then Repair.</PreviewWarning>}
      <RendererOptions blender={showBlender} checking={Boolean(busy)} ready={ready}
        onThree={() => { setRequested(false); setAsking(false); clearError() }}
        choose={() => { setRequested(true); if (ready) void choose() }} />
      {showBlender && <>
      <div className="su-card-head">
        <div><h3>Blender setup</h3><p>Only Blender needs the two parts below.</p></div>
        <span className={`su-chip ${failed ? 'is-warn' : update ? 'is-update' : ready ? (latest ? 'is-current' : 'is-installed') : 'is-missing'}`}>{chip}</span>
      </div>
      <ul className="su-parts">
        <li className="su-part">
          <PartMark ok={kitOk} />
          <div className="su-part-text">
            <b>Preview kit</b>
            <span>
              {!kit ? 'Checking…' : kit.version ? [`v${kit.version}`, from].filter(Boolean).join(' · ') : `Not installed${size ? ` · ${size} MB on GitHub` : ''}`}
              {latest && <> · <button type="button" className="su-link" onClick={() => setNotes("What's new")}>{update ? `v${latest.version} on GitHub` : `What's new in v${latest.version}`}</button></>}
              {/* After Check for updates: what GitHub has, here rather than in a toast (Minimal toasts would hide that) */}
              {k.checked && busy !== 'check' && (latest === null ? ' · No kit on GitHub yet' : kit?.version && latest && !update ? <> · <span className="su-ok">Up to date</span></> : null)}
            </span>
          </div>
          <span className="su-part-links">
            <button type="button" className="su-link" disabled={Boolean(busy)} onClick={() => k.check()} title="Ask GitHub for the newest preview kit">
              {busy === 'check' ? 'Checking…' : 'Check for updates'}
            </button>
            <button type="button" className="su-link" disabled={Boolean(busy)} onClick={fromFile} title="Install a preview kit zip (or drop one on the window)">Install from file…</button>
            {kit?.version && <button type="button" className="su-link is-remove" disabled={Boolean(busy)} onClick={() => setAsking(true)}
              title="Deletes the kit. It downloads again from here.">Remove</button>}
          </span>
        </li>
        <li className="su-part">
          <PartMark ok={Boolean(kit?.blender)} />
          <div className="su-part-text">
            <b>Blender</b>
            <span>{kit?.blender ? blenderLine : 'Not installed'}</span>
          </div>
          <span className="su-part-links">
            {kit && !kit.blender && <button type="button" className="su-link" disabled={Boolean(busy)} onClick={() => k.installBlender()} title="Installs Blender with winget">Install</button>}
            <button type="button" className="su-link" disabled={Boolean(busy)} onClick={pickBlender} title="Choose the blender.exe previews use">{kit?.blender ? 'Change…' : 'Choose blender.exe…'}</button>
          </span>
        </li>
      </ul>
      {asking && kit?.version && <ConfirmRow text="Remove the preview kit? It downloads again from here." yes="Remove"
        onYes={() => { setAsking(false); k.remove() }} onNo={() => setAsking(false)} />}
      {(kit && !kit.blender || installingBlender) && <BlenderTrust />}
      <KitTrack plan={k.plan} p={k.progress} done={k.finished ?? undefined} />
      {k.beside && <KitTrack plan={['Blender']} p={k.beside} />}
      {error ? <PreviewWarning>{error}</PreviewWarning> : <DoctorProblems d={k.doctor} />}
      <div className="su-actions">
        {ready && !selected && !checking && <button type="button" className={mainBtn(primary)} disabled={Boolean(busy)} onClick={choose}>Use Blender</button>}
        {(missing || update) && (
          <button type="button" className={mainBtn(primary)} disabled={Boolean(busy) || (!kit?.version && latest === null)} onClick={() => k.setUp()}
            title={update ? 'Downloads the newest kit from GitHub' : 'Installs what is missing: the kit (from GitHub) and Blender (with winget), then checks this PC'}>
            {busy === 'setup' ? (k.beside ? 'Installing kit and Blender…' : installingBlender ? 'Installing Blender…' : k.progress ? 'Installing kit…' : 'Setting up…') : busy === 'blender' ? 'Installing Blender…'
              : !kit?.blender ? (!kitOk ? 'Install kit and Blender' : update ? 'Update kit and install Blender' : 'Install Blender')
              : update ? `Update to v${latest!.version}` : 'Install preview kit'}
          </button>
        )}
      </div>
      {notes && latest && <Changelog product="Preview kit" g={{ latest: `v${latest.version}`, published: latest.published, notes: latest.notes, url: latest.url }}
        title={notes} onClose={() => setNotes(null)} />}
      </>}
    </section>
  )
}

let lastCheck: Galacta | null = null // the newest online Galacta check this run: Setup opens knowing it
const remember = (g: Galacta) => { if (g.latest) { lastCheck = g; noteGalactaCheck(g) } return g }
/** The offline status with the last online check's release info, while Galacta is still where that check found it. */
const withLastCheck = (g: Galacta): Galacta => lastCheck && !g.latest && lastCheck.installed === g.installed
  ? { ...g, latest: lastCheck.latest, published: lastCheck.published, notes: lastCheck.notes, url: lastCheck.url, up_to_date: lastCheck.up_to_date }
  : g

export function SetupPanel({ alert, onClose, focus, gamePath, onPickInstall }: {
  alert: Alert; onClose: () => void; focus?: string | null; gamePath: string; onPickInstall: (i: Install) => Promise<unknown>
}) {
  const [installs] = useInstalls(gamePath)
  const [picking, setPicking] = useState<string | null>(null)
  const [bypass, setBypass] = useState<Bypass | null>(null)
  const [galacta, setGalacta] = useState<Galacta | null>(lastCheck)
  const [galactaError, setGalactaError] = useState<string | null>(null) // repakxtra: its state could not be read
  const [bypassError, setBypassError] = useState(false) // repakxtra: the same for the bypass
  const [again, setAgain] = useState(0)
  const [folders, setFolders] = useState<string[] | null>(null) // null: not read yet, so an install waits for it
  const [folder, setFolder] = useState(HERE) // the saved one, once this install's folders show it has it
  const [auto, setAuto] = useState(autoCheck())
  const [busy, setBusy] = useState<string | null>(null)
  const [confirmOff, setConfirmOff] = useState<'disable' | 'remove' | null>(null)
  const [advanced, setAdvanced] = useState(focus === 'snapshots' || focus === 'safety') // a startup toast opens it at its card
  const trap = useDialogFocus(true, onClose) // focus inside, Tab stays inside, Esc closes (an open changelog first), back to the opener
  useEffect(() => { // a toast's Details: Logs is under this dialog
    window.addEventListener(SHOW_LOG, onClose)
    return () => window.removeEventListener(SHOW_LOG, onClose)
  }, [onClose])
  const [notes, setNotes] = useState<string | null>(null)
  const [askGalacta, setAskGalacta] = useState(false)
  const [previewNext, setPreviewNext] = useState(false) // Mod previews has an install or update action
  const { finished, finish } = useFinished() // an install that just finished, said in its card for a moment
  const acted = useRef(0) // bumped by every action: a quiet check that started before one is out of date

  // repakxtra: opening from a grayed Generate or a startup toast scrolls to that card's top, so it can still grow as it loads
  useEffect(() => { const card = focus && ({ previews: '.su-previews', snapshots: '.su-snapshots', safety: '.su-safety-card', installs: '.su-installs', galacta: '.su-galacta' } as Record<string, string>)[focus]; if (card) document.querySelector(card)?.scrollIntoView({ block: 'start' }) }, [focus])
  useEffect(() => { // again when another install was picked: the bypass, Galacta, and the folders are each install's own
    let live = true // an answer about the install before never lands here
    invoke<Bypass>('setup_bypass_status').then(b => { if (live) setBypass(b) }).catch(e => { if (!live) return; setBypassError(true); alert.warning('Signature bypass not checked', String(e)) }) // repakxtra: the card says so too
    // Its version, What's new and Up to date from the start: without a check this run, a quiet one now (offline: none)
    const at = acted.current // an action from here on makes the quiet check out of date
    invoke<Galacta>('setup_galacta_status', { online: false }).then(g => {
      if (!live) return
      const known = withLastCheck(g)
      setGalacta(known)
      if (!known.latest && autoCheck()) invoke<Galacta>('setup_galacta_status', { online: true }).then(o => { if (live && acted.current === at) setGalacta(remember(o)) }).catch(() => {})
    }).catch(e => { if (live) setGalactaError(String(e)) }) // repakxtra: never Checking… for ever
    invoke<{ id: string; depth: number }[]>('get_folders')   // subfolders by their path below ~mods ("A/B")
      .then(fs => {
        if (!live) return
        const there = (fs ?? []).filter(f => f.depth > 0).map(f => f.id), saved = savedItem(FOLDER_KEY)
        setFolders(there)
        setFolder(saved && there.includes(saved) ? saved : HERE) // a folder picked for another install is none of this one's
      }).catch(() => { if (live) { setFolders([]); setFolder(HERE) } })
    return () => { live = false; setFolders(null); setFolder(HERE); setBypass(null); setBypassError(false); setGalacta(null); setGalactaError(null) }
  }, [gamePath, again])
  const pick = async (i: Install) => {
    setPicking(i.paks); setBusy('pick') // every card's buttons wait: they act on the install in use
    setConfirmOff(null); setAskGalacta(false) // a question asked about the other one
    acted.current++
    try { await onPickInstall(i) } finally { setPicking(null); setBusy(null) }
  }

  const run = async <T,>(what: string, f: () => Promise<T>) => {
    setBusy(what)
    acted.current++
    try { return await f() } catch (e) { alert.warning('Setup', String(e)) } finally { setBusy(null) }
  }
  const act = (action: 'install' | 'update' | 'enable' | 'disable' | 'remove') => run(action, async () => {
    setConfirmOff(null)
    // a failed one still shows where the files stand, so Repair is never left saying nothing
    const s = await invoke<Bypass>('setup_bypass', { action }).catch(e => { invoke<Bypass>('setup_bypass_status').then(setBypass).catch(() => {}); throw e })
    setBypass(s)
    if (action === 'install' || action === 'update' || action === 'enable') finish(action)
    alert.success('Signature bypass', { install: 'Installed. Mods load from the next game launch.', update: updated(s.state), enable: 'On again.',
      disable: 'Off. Mods that need it will not load.', remove: 'Removed.' }[action])
  })
  const check = () => run('check', async () => {
    const g = remember(await invoke<Galacta>('setup_galacta_status', { online: true }))
    setGalacta(g)
    if (g.up_to_date === true) alert.success(`${LOADER_NAME}`, `Up to date (${g.latest}).`)
  })
  const install = () => run('install-galacta', async () => {
    const wasInstalled = Boolean(galacta?.installed)
    const g = remember(await invoke<Galacta>('setup_galacta_install', { folder: folder === HERE ? null : folder }))
    setGalacta(g)
    finish('install-galacta')
    setNotes(wasInstalled ? `Updated to ${g.latest}` : `Installed ${g.latest}`)
  })
  // repakxtra: Galacta on and off here (.pak to .bak_repak and back), shown at once, the status read after has the truth
  const flippingGalacta = useRef(false)
  const toggleGalacta = async (on: boolean) => {
    if (flippingGalacta.current || !galacta?.installed) return
    flippingGalacta.current = true
    acted.current++
    const pak = `${galacta.installed}\\${GALACTA_PAK}`
    setGalacta(g => g && { ...g, disabled: !on })
    try {
      await invoke('toggle_mod', { modPath: on ? pak.replace(/\.pak$/i, '.bak_repak') : pak })
      alert.success(LOADER_NAME, on ? 'On again. Mods that need it load from the next game launch.' : 'Off. Mods that need it will not load.')
    } catch (e) {
      setGalacta(g => g && { ...g, disabled: on })
      alert.warning('Setup', String(e))
    } finally {
      flippingGalacta.current = false
      await invoke<Galacta>('setup_galacta_status', { online: false }).then(setGalacta).catch(() => {})
    }
  }
  // The Library's undoable delete: the .pak with its .ucas and .utoc (or the switched-off .bak_repak) go to the trash
  const removeGalacta = () => run('remove-galacta', async () => {
    setAskGalacta(false)
    const path = `${galacta!.installed}\\${GALACTA_PAK}`, trashId = crypto.randomUUID()
    await invoke('delete_mod', { path, trashId })
    const refresh = () => invoke<Galacta>('setup_galacta_status', { online: false }).then(setGalacta)
    await refresh()
    // Setup does not track the game; restore_trashed_mods refuses on its own while it runs
    offerUndoDelete(alert, [{ id: trashId, path }], refresh, () => false)
  })

  const b = bypass
  const g = galacta
  const bypassOn = b?.state === 'installed' || b?.state === 'disabled' || b?.state === 'outdated'
  const bypassLine = !b ? (bypassError ? 'Could not check it.' : 'Checking…') : {
    missing: 'Not installed', outdated: 'An older version that does not work with the performance DLC', installed: `Performance DLC compatible · in ${b.files[0]?.place ?? 'the game folder'}`, disabled: 'Off, its files stay in place',
    partial: b.files.filter(f => f.found !== 'same').map(f => `${f.name} is ${({ blocked: 'blocked', old: 'an older version' } as Record<string, string>)[f.found] ?? 'missing'}`).join(', '), other: 'A different loader or bypass is there',
  }[b.state]
  const galactaState = !g?.installed ? 'Not installed' : g.up_to_date === false ? 'Update available' : g.up_to_date ? 'Up to date' : g.disabled ? 'Installed, off' : 'Installed'
  const where = g?.installed?.replace(/^.*[\\/]~mods/i, '~mods') ?? ''
  // one blue button in Setup: the first card that needs something, top down (mods load only with the bypass)
  const bypassNext = !bypassOn || b?.state === 'disabled' || b?.state === 'outdated'
  const galactaNext = !bypassNext && Boolean(g) && (!g!.installed || g!.disabled || g!.up_to_date === false)

  // repakxtra: a portal out of the header's stacking, styled in .app as Settings is: focus ring, scrollbars, fields
  return createPortal(
    <div className="modal-overlay su-overlay" onClick={onClose}>
      <motion.div ref={trap.ref} onKeyDown={trap.onKeyDown} tabIndex={-1} className="modal-content su-modal" role="dialog" aria-modal="true" aria-label="Mod setup" onClick={e => e.stopPropagation()}
        initial={{ opacity: 0, scale: 0.97 }} animate={{ opacity: 1, scale: 1 }} transition={{ duration: 0.15 }}>
        <div className="modal-header">
          <h2>Mod setup</h2>
          <button type="button" className="lo-text-btn su-guided" onClick={() => { onClose(); window.dispatchEvent(new Event('repakxtra-first-run')) }}
            title={`The first-launch setup: game folder, bypass, ${LOADER_NAME}, previews, and your first mods, one screen`}><ListChecks size={14} /> Guided setup</button>
          <CopySetupReport alert={alert} className="lo-text-btn su-report" />
          <button className="modal-close" onClick={onClose} aria-label="Close">×</button>
          {/* its own line under the title row, so the header buttons never squeeze it */}
          <p className="su-sub">What Marvel Rivals needs to load mods.</p>
        </div>

        <div className="modal-body su-body">
          {installs.length > 0 && (
            <section className="su-card su-installs">
              <div className="su-card-head">
                <div>
                  <h3>Game install</h3>
                  <p>Marvel Rivals is installed more than once. Mods go in the one in use. Your tags and loadouts stay when you switch.</p>
                </div>
              </div>
              <InstallRows installs={installs} busy={picking} disabled={Boolean(busy)} onPick={i => void pick(i)} />
            </section>
          )}
          <section className="su-card su-bypass-card">
            <div className="su-card-head">
              <div>
                <h3>Signature bypass</h3>
                <p>Lets the game load mods that replace its files. Every mod needs it. Comes with {APP_NAME}.</p>
              </div>
              <span className={`su-chip is-${b?.state === 'outdated' ? 'update' : b?.state === 'partial' ? 'warn' : b?.state ?? 'missing'}`}>{b ? BYPASS_LABEL[b.state] : bypassError ? 'Not read' : 'Checking…'}</span>
            </div>
            {b?.state === 'partial' && <p className="su-note">Repair puts it back. If it goes missing again, an antivirus removed it. Allow it in Windows Security &gt; Virus &amp; threat protection &gt; Protection history, then press Repair.</p>}
            {b?.state === 'other' && <p className="su-note">A different loader or bypass is installed. Installing keeps it next to the new one as a .repakxtra-backup file.</p>}
            {/* One part row like Galacta's and the preview kit's: its state, Turn off and Remove as links on the right */}
            <ul className="su-parts">
              <li className="su-part">
                <PartMark ok={b?.state === 'installed'} />
                <div className="su-part-text">
                  <b>Loader and bypass</b>
                  <span>{bypassLine}{!b && bypassError && <> <button type="button" className="su-link" onClick={() => setAgain(n => n + 1)}>Check again</button></>}</span>
                </div>
                {bypassOn && <span className="su-part-links">
                  {(b.state === 'installed' || (b.state === 'outdated' && b.files[0]?.found !== 'missing')) && <button type="button" className="su-link" disabled={Boolean(busy)}
                    onClick={() => act('disable')}>Turn off</button>}
                  <button type="button" className="su-link is-remove" disabled={Boolean(busy)} onClick={() => setConfirmOff('remove')}>Remove</button>
                </span>}
              </li>
            </ul>
            {confirmOff && <ConfirmRow yes={confirmOff === 'remove' ? 'Remove' : 'Turn off anyway'} onYes={() => act(confirmOff)} onNo={() => setConfirmOff(null)}
              text="Remove the loader and bypass? Mods stop loading." />}
            {/* its progress above the buttons, like Galacta's and the preview kit's */}
            <BypassTrack on={busy === 'install' || busy === 'update' || busy === 'enable'}
              done={finished === 'install' ? 'Installed. Mods load from the next game launch.' : finished === 'update' ? updated(b?.state) : finished === 'enable' ? 'On again. Mods load from the next game launch.' : undefined} />
            {/* only with a button in it: an empty row left a gap under the part row */}
            {(!bypassOn || b?.state === 'disabled' || b?.state === 'outdated') && <div className="su-actions">
              {!bypassOn && (
                <button type="button" className="btn-primary su-main" disabled={!b || Boolean(busy)} onClick={() => act('install')}>
                  {busy === 'install' ? 'Installing…' : b?.state === 'missing' ? 'Install' : 'Repair'}
                </button>
              )}
              {b?.state === 'outdated' && <button type="button" className="btn-primary su-main" disabled={Boolean(busy)} onClick={() => act('update')}>
                {busy === 'update' ? 'Updating…' : 'Update'}
              </button>}
              {b?.state === 'disabled' && <button type="button" className="btn-primary su-main" disabled={Boolean(busy)} onClick={() => act('enable')}>Turn on</button>}
            </div>}
          </section>

          <section className="su-card su-galacta">
            <div className="su-card-head">
              <div>
                <h3>{LOADER_NAME}</h3>
                <p>{<>Loads more types of mods and lets you toggle mods in game. By <a onClick={() => open(GALACTA)}>0xSaturno</a>.</>}</p>
              </div>
              <span className={`su-chip ${g?.up_to_date === false ? 'is-update' : g?.up_to_date && !g.disabled ? 'is-current' : g?.installed ? 'is-installed' : 'is-missing'}`}>{g ? galactaState : galactaError ? 'Not read' : 'Checking…'}</span>
            </div>
            {/* One part row, the same as the preview kit's: state, where it is and the newest release, links on the right */}
            <ul className="su-parts">
              <li className="su-part">
                <PartMark ok={Boolean(g?.installed && !g.disabled)} />
                <div className="su-part-text">
                  <b>{GALACTA_PAK}</b>
                  {/* like the preview kit's line: its version (known once a check finds it matches), where, then What's new */}
                  <span>
                    {!g ? (galactaError ? 'Could not read it. Close and reopen Setup to check again.' : 'Checking…') : [g.installed && g.up_to_date && g.latest, g.installed ? `in ${where}${g.disabled ? ', switched off' : ''}` : 'Not installed'].filter(Boolean).join(' · ')}
                    {g?.latest && <> · <button type="button" className="su-link" onClick={() => setNotes("What's new")}>{g.up_to_date === false ? `${g.latest} on GitHub` : `What's new in ${g.latest}`}</button></>}
                  </span>
                </div>
                <span className="su-part-links">
                  <button type="button" className="su-link" disabled={Boolean(busy)} onClick={check} title={`Ask GitHub for the newest ${LOADER_NAME}`}>
                    {busy === 'check' ? 'Checking…' : 'Check for updates'}
                  </button>
                  {g?.installed && !g.disabled && <button type="button" className="su-link" disabled={Boolean(busy)} onClick={() => toggleGalacta(false)}
                    title="Mods that need it stop loading. Turn it on again here">Turn off</button>}
                  {g?.installed && <button type="button" className="su-link is-remove" disabled={Boolean(busy)} onClick={() => setAskGalacta(true)}
                    title="Moves it to Recently deleted for 7 days">Remove</button>}
                </span>
              </li>
            </ul>
            {g && loaderProblem(g) && <p className="setting-warn su-warn" role="status"><TriangleAlert size={14} aria-hidden="true" /><span>{loaderProblem(g)}</span></p>}
            {askGalacta && g?.installed && <ConfirmRow text={`Remove ${LOADER_NAME}? It goes to Recently deleted for 7 days.`} yes="Remove"
              onYes={removeGalacta} onNo={() => setAskGalacta(false)} />}
            <GalactaTrack on={busy === 'install-galacta'} done={finished === 'install-galacta' ? `${LOADER_NAME} ${galacta?.latest ?? ''} is in your mods folder`.replace('  ', ' ') : undefined} />
            {/* Install or update shows only when one is offered; a switched-off loader gets Turn on as its main button */}
            {g?.installed && g.disabled && (
              <div className="su-actions">
                <button type="button" className={mainBtn(galactaNext)} disabled={Boolean(busy)} onClick={() => toggleGalacta(true)}>
                  Turn on
                </button>
              </div>
            )}
            {(!g?.installed || g.up_to_date === false) && (
              <div className="su-actions">
                <button type="button" className={mainBtn(galactaNext && !g?.disabled)} disabled={Boolean(busy) || !folders} onClick={install}>
                  {busy === 'install-galacta' ? 'Installing…' : g?.installed ? `Update${g.latest ? ` to ${g.latest}` : ''}` : 'Install'}
                </button>
                <span className="su-option">
                  <span>into</span>
                  <CustomDropdown value={folder} onChange={v => { setFolder(v); localStorage.setItem(FOLDER_KEY, v) }}
                    options={[{ value: HERE, label: g?.installed ? 'Where it is now' : 'Mods folder' }, ...(folders ?? []).map(f => ({ value: f, label: `~mods/${f}` }))]} />
                </span>
              </div>
            )}
          </section>

          <PreviewKitCard alert={alert} primary={previewNext && !bypassNext && !galactaNext} onNeedsAction={setPreviewNext} />

          {/* repakxtra: optional tools under what every player needs, folded away (Progressive Disclosure) */}
          <button type="button" className="su-group" aria-expanded={advanced} onClick={() => setAdvanced(v => !v)}>
            Advanced <ChevronRight size={14} className="su-caret" aria-hidden="true" />
          </button>
          <div className="t-acc-panel" data-open={advanced} ref={el => el?.toggleAttribute('inert', !advanced || Boolean(picking))}>
            <div className="t-acc-panel-inner su-group-inner">
              <SnapshotCard key={`s${gamePath}`} alert={alert} primary={!bypassNext && !galactaNext && !previewNext} />
              <SafetyCard key={`p${gamePath}`} alert={alert} />
            </div>
          </div>
        </div>
        {/* One switch for both startup checks (SetupButton: Project Galacta and the preview kit), so it lives under all the cards */}
        <div className="su-modal-foot">
          <Checkbox checked={auto} onChange={(v: boolean) => { setAuto(v); localStorage.setItem(AUTO_KEY, v ? '1' : '0') }}>
            Check for {LOADER_NAME} and preview kit updates when {APP_NAME} starts
          </Checkbox>
        </div>
        {notes && g && <Changelog g={g} title={notes} onClose={() => setNotes(null)} />}
      </motion.div>
    </div>, document.querySelector('.app') ?? document.body,
  )
}

let startupChecked = false
function BlenderDialog({ alert, onClose }: { alert: Alert; onClose: () => void }) {
  const trap = useDialogFocus(true, onClose)
  return createPortal(
    <div className="modal-overlay su-changelog-overlay" onClick={onClose}>
      <motion.div ref={trap.ref} onKeyDown={trap.onKeyDown} tabIndex={-1} className="modal-content su-modal" role="dialog" aria-modal="true" aria-label="Mod setup" onClick={e => e.stopPropagation()}
        initial={{ opacity: 0, scale: 0.97 }} animate={{ opacity: 1, scale: 1 }} transition={{ duration: 0.15 }}>
        <div className="modal-header">
          <h2>Mod setup</h2>
          <button className="modal-close" onClick={onClose} aria-label="Close">×</button>
        </div>
        <div className="modal-body su-body"><PreviewKitCard alert={alert} primary onDone={onClose} /></div>
      </motion.div>
    </div>, document.querySelector('.app') ?? document.body,
  )
}

let bypassToastShown = false

/** Header button. Shows a dot when the bypass is missing or Galacta has an update, and checks once at start. */
export default function SetupButton({ alert, gamePath, onPickInstall }: { alert: Alert; gamePath: string; onPickInstall: (i: Install) => Promise<unknown> }) {
  const [open, setOpen] = useState(false)
  const [focus, setFocus] = useState<string | null>(null)
  const [attention, setAttention] = useState(false)
  const [warn, setWarn] = useState(false) // the loader is missing, off, or another one is on too: a yellow dot
  const checkLoader = () => invoke<Galacta>('setup_galacta_status', { online: false }).then(g => setWarn(Boolean(loaderProblem(g)))).catch(() => {})
  useEffect(() => {
    checkLoader()
    const un = listen('mods_dir_changed', checkLoader) // turned on or off in the Library
    return () => { void un.then(off => off()) }
  }, [])
  useEffect(() => { // openPreviewSetup (previews.tsx): a Generate button on a PC without the preview kit
    const show = (e: Event) => { setFocus((e as CustomEvent<string>).detail ?? null); setOpen(true) }
    window.addEventListener('repakxtra-open-setup', show)
    return () => window.removeEventListener('repakxtra-open-setup', show)
  }, [])

  const recheck = () => { checkLoader(); invoke<Bypass>('setup_bypass_status').then(b => setAttention(b.state !== 'installed')).catch(() => {}) }
  useEffect(() => {
    window.addEventListener('bypass-changed', recheck)
    return () => window.removeEventListener('bypass-changed', recheck)
  }, [])
  useEffect(() => {
    invoke<Bypass>('setup_bypass_status').then(b => {
      if (b.state !== 'installed') setAttention(true)
      if (b.state !== 'outdated' || bypassToastShown) return
      bypassToastShown = true   // once per app start, like the update toasts below
      const id = alert.info('Signature bypass update', 'A newer version is out. It also works with the performance DLC launcher.', {
        duration: 12000,
        action: { label: 'Update', onClick: () => { alert.dismissAlert(id); setOpen(true) } },
      })
    }).catch(() => {})
    checkSnapshotLoss(alert, () => { setFocus('snapshots'); setOpen(true) }) // repakxtra: files gone since the newest snapshot
    checkBannedPlugins(alert, () => { setFocus('safety'); setOpen(true) }) // repakxtra: a plugin the anti-cheat notice names
    if (!autoCheck() || startupChecked) return
    startupChecked = true   // once per app start, even when React mounts this twice
    invoke<Galacta>('setup_galacta_status', { online: true }).then(g => {
      remember(g)
      if (!g.installed || g.up_to_date !== false) return
      setAttention(true)
      const id = alert.info(`${LOADER_NAME} update`, `${g.latest} is out.`, {
        duration: 12000,
        action: { label: 'Update', onClick: () => { alert.dismissAlert(id); setOpen(true) } },
      })
    }).catch(() => {})   // offline: no update check, no noise
    // An installed preview kit with a newer release: the same kind of toast, opening Setup at its card
    if (!blenderPreviews()) return
    Promise.all([invoke<{ version: string | null }>('preview_kit_status'), invoke<{ version: string } | null>('preview_kit_latest')]).then(([k, r]) => {
      if (!blenderPreviews() || !k.version || !r || !isNewerKit(r.version, k.version)) return
      setAttention(true)
      const id = alert.info('Preview kit update', `Kit v${r.version} is out (you have v${k.version}).`, {
        duration: 12000,
        action: { label: 'Update', onClick: () => { alert.dismissAlert(id); setOpen(true) } },
      })
    }).catch(() => {})
  }, [])

  return (
    <>
      <button type="button" className="btn-settings su-btn" data-tour="setup-btn" data-hotkey="Ctrl+S" onClick={() => setOpen(true)} title="What the game needs to load mods" aria-label={attention || warn ? "Setup, needs attention" : "Setup"}>
        <Wrench size={16} /> <span className="hdr-label">Setup</span> {(attention || warn) && <i className={`su-dot${warn ? ' is-warn' : ''}`} aria-label="Needs attention" />}
      </button>
      {open && (focus === 'blender'
        ? <BlenderDialog alert={alert} onClose={() => { setOpen(false); setFocus(null) }} />
        : <SetupPanel alert={alert} focus={focus} gamePath={gamePath} onPickInstall={onPickInstall} onClose={() => { setOpen(false); setFocus(null); recheck(); checkLoader() }} />)}
    </>
  )
}
