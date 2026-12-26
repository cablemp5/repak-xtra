import ConfirmRow from './ConfirmRow'
import { blenderPreviews, useUiPref } from './uiPrefs'
import { RendererOptions, useBlenderCheck } from './PreviewEngine'
import { LOADER_NAME, LOADER_PAK, APP_NAME } from './edition'
// repakxtra: Setup, what the game needs to load mods. The signature bypass ships inside the app; Galacta comes from GitHub
import { useEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { createPortal } from 'react-dom'
import { motion } from 'framer-motion'
import { ChevronRight, CircleAlert, Download, ExternalLink, Play, RefreshCw, RotateCw, ShieldCheck, Wrench } from 'lucide-react'
import { open as pickFile } from '@tauri-apps/plugin-dialog'
import { isNewerKit, usePreviewKit } from './previewKit'
import { usePreviewsAvailable } from './previews'
import { BypassTrack, GalactaTrack, KitTrack, useFinished } from './installTrack'
import Switch from '../components/ui/Switch'
import type { useAlert } from '../components/AlertHandler'
import { savedItem } from './storageCarryOver'
import CopySetupReport from './CopySetupReport'
import { noteGalactaCheck } from './setupReport'
import { useDialogFocus } from './dialogFocus'
import { SHOW_LOG } from './toastLog'
import { offerUndoDelete } from './undoDelete'
import { SnapshotCard, checkSnapshotLoss } from './SnapshotCard'
import { SafetyCard, checkBannedPlugins } from './safetyScan'
import { HAS_MODS, type Install, InstallCard, installName, useInstalls } from './InstallPicker'
import { SetupOk, SetupRow, setupBtn } from './SetupRow'
import { type BypassState, setupStatus } from './setupStatus'
import { opText, runOp, silentRefusal } from './opDialogs'

type Alert = ReturnType<typeof useAlert>
type FileCheck = { name: string; place: string; size: number; sha256: string; found: 'missing' | 'same' | 'old' | 'other' | 'blocked' }
type Bypass = { state: BypassState; files: FileCheck[] }
type Galacta = { installed: string | null; file: string | null; disabled: boolean; latest: string | null; published: string | null; notes: string | null; url: string | null; up_to_date: boolean | null; other_loader: string | null }
/** What is wrong with the loader, for Setup's warning and the header dot: missing, off, or another loader on too. Another one on instead is a choice. */
const loaderProblem = (g: Galacta) => g.other_loader ? (g.installed && !g.disabled ? `${g.other_loader} is on too. Two loaders load the same mods twice, so turn one off in the Library.` : null)
  : !g.installed ? `${LOADER_NAME} is not installed. Galacta versions of mods and in-game skin swapping need it.`
  : g.disabled ? `${LOADER_NAME} is off. Galacta versions of mods do not load until it is on.` : null

const AUTO_KEY = 'repakxtra.setup.autoCheck'
const autoCheck = () => savedItem(AUTO_KEY) !== '0'
const GALACTA = 'https://github.com/0xSaturno/ProjectGalacta'
const GALACTA_PAK = LOADER_PAK

const open = (url: string) => import('@tauri-apps/plugin-shell').then(m => m.open(url)).catch(() => window.open(url, '_blank'))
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

/** repakxtra: previews on one line: the renderer, and one button while Blender still needs a part; the rest folds away */
function PreviewKitCard({ alert, primary, onNeedsAction, onDone }: { alert: Alert; primary: boolean; onNeedsAction?: (needs: boolean) => void; onDone?: () => void }) {
  const k = usePreviewKit(alert)
  // a passed check here also clears an older failed one from an install
  const { checking, choose, error, clearError } = useBlenderCheck(onDone, k.clearCheck)
  const selected = useUiPref('blender-previews')
  const [requested, setRequested] = useState(Boolean(onDone))
  const blender = selected || requested
  const { kit, latest, update } = k
  const busy = Boolean(checking || k.busy)
  const [notes, setNotes] = useState(false)
  const [asking, setAsking] = useState(false)
  useEffect(() => { if (blender) k.peek() }, [blender])
  const fromFile = async () => {
    const f = await pickFile({ title: 'The preview kit zip', filters: [{ name: 'Preview kit', extensions: ['zip'] }] }).catch(() => null)
    if (typeof f === 'string') k.install(f)
  }
  const pickBlender = async () => {
    const f = await pickFile({ title: 'blender.exe', filters: [{ name: 'Blender', extensions: ['exe'] }] }).catch(() => null)
    if (typeof f === 'string') k.pickBlender(f)
  }
  const readerHere = usePreviewsAvailable()
  const ready = Boolean(kit?.version && kit?.blender)
  const missing = Boolean(kit && !ready)
  const failed = ready && (Boolean(error) || k.doctor?.ok === false)
  const needs = blender && Boolean(kit) && (missing || update || failed || !selected)
  useEffect(() => { onNeedsAction?.(needs) }, [needs, onNeedsAction])
  const size = latest?.size ? `${Math.round(latest.size / 1048576)} MB ` : ''
  // Its version like the kit's (v5.2), from the "Blender 5.2" folder; a hand-picked blender.exe elsewhere shows its path
  const version = kit?.blender?.match(/Blender\s*(\d+(?:\.\d+)*)[\\/]blender\.exe$/i)?.[1]
  const setUp = (label: string, going: string) => (
    <button type="button" className={setupBtn(primary)} disabled={busy || (!kit?.version && latest === null)} onClick={() => { clearError(); void k.setUp() }}>
      {update ? <RefreshCw size={14} aria-hidden="true" /> : <Download size={14} aria-hidden="true" />}{k.busy === 'setup' ? going : label}
    </button>
  )
  // what Blender needs next, first one that holds: its line, whether that is a warning, and the one button that fixes it
  const [line, warn, button]: [string, boolean, React.ReactNode] = !blender
    ? readerHere ? ['Makes the pictures of your mods. Three.js is ready to use, so you can leave this as it is.', false, null]
      : [`New previews cannot be made. A ${APP_NAME} file is missing, and an antivirus may have removed it.`, true, null]
    : !kit ? ['Checking…', false, null]
    : missing ? [!kit.version && !kit.blender ? 'Blender and its preview kit are not installed. Both are free.'
      : kit.version ? 'Blender is not installed. It is a free download.' : `Blender needs its preview kit, a free ${size}download.`, true, setUp('Install', 'Installing…')]
    : update ? ['A newer preview kit is out.', true, setUp(`Update to v${latest!.version}`, 'Updating…')]
    : checking || k.busy === 'doctor' ? ['Checking Blender…', false, null]
    : failed ? [selected ? 'Blender did not finish its check, so new pictures may fail.' : 'Blender did not finish its check, so Three.js still makes the pictures.', true,
      <button key="again" type="button" className={setupBtn(primary)} disabled={busy} onClick={() => { clearError(); void (k.doctor?.ok === false ? k.checkPc() : choose()) }}><RotateCw size={14} aria-hidden="true" />Check again</button>]
    : !selected ? ['Blender is ready. Three.js makes the pictures until you switch.', false,
      <button key="use" type="button" className={setupBtn(primary)} disabled={busy} onClick={choose}>Use Blender</button>]
    : ['Makes the pictures of your mods. Your Three.js pictures are kept, so you can switch back.', false, null]
  return (
    <section className="su-card is-row su-previews">
      <SetupRow name="Mod previews" line={line} warn={warn} startOpen={Boolean(onDone)}
        note={!blender ? !readerHere && 'To put it back, open Settings > Help & Community > Troubleshooting, press Check app files, then Repair.'
          : failed && (error || k.doctor?.problems.join(' '))}
        right={<>{button}<RendererOptions blender={blender} checking={busy} ready={ready}
          onThree={() => { setRequested(false); setAsking(false); clearError() }}
          choose={() => { setRequested(true); if (ready) void choose() }} /></>}
        more={blender && kit && <>
          <span className="su-meta">
            {kit.blender ? `Blender ${version ? `v${version}` : kit.blender}` : 'No Blender'} · {kit.version ? `Preview kit v${kit.version}` : 'No preview kit'}
          </span>
          <span className="su-part-links">
            {latest && <button type="button" className="su-link" onClick={() => setNotes(true)}>What's new in v{latest.version}</button>}
            <button type="button" className="su-link" disabled={busy} onClick={pickBlender} title="Choose the blender.exe previews use">{kit.blender ? 'Change Blender…' : 'Choose blender.exe…'}</button>
            <button type="button" className="su-link" disabled={busy} onClick={fromFile} title="Install a preview kit zip (or drop one on the window)">Install kit from file…</button>
            {kit.version && <button type="button" className="su-link is-remove" disabled={busy} onClick={() => setAsking(true)}>Remove kit</button>}
          </span>
          {!kit.blender && <BlenderTrust />}
        </>} />
      {asking && kit?.version && <ConfirmRow text="Remove the preview kit? It downloads again from here." yes="Remove"
        onYes={() => { setAsking(false); k.remove() }} onNo={() => setAsking(false)} />}
      <KitTrack plan={k.plan} p={k.progress} done={k.finished ?? undefined} />
      {k.beside && <KitTrack plan={['Blender']} p={k.beside} />}
      {notes && latest && <Changelog product="Preview kit" g={{ latest: `v${latest.version}`, published: latest.published, notes: latest.notes, url: latest.url }}
        title="What's new" onClose={() => setNotes(false)} />}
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
  const [galacta, setGalacta] = useState<Galacta | null>(null)
  const [galactaError, setGalactaError] = useState<string | null>(null) // repakxtra: its state could not be read
  const [bypassError, setBypassError] = useState(false) // repakxtra: the same for the bypass
  const [again, setAgain] = useState(0)
  const [busy, setBusy] = useState<string | null>(null)
  const [askBypass, setAskBypass] = useState(false)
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
  const acted = useRef(0) // bumped when Galacta's files change: a quiet check that started before that is out of date

  // repakxtra: opening from a grayed Generate or a startup toast scrolls to that card's top, so it can still grow as it loads
  useEffect(() => { const card = focus && ({ previews: '.su-previews', snapshots: '.su-snapshots', safety: '.su-safety-card', installs: '.su-installs', galacta: '.su-galacta' } as Record<string, string>)[focus]; if (card) document.querySelector(card)?.scrollIntoView({ block: 'start' }) }, [focus])
  const advancedBtn = useRef<HTMLButtonElement>(null)
  useEffect(() => { // again when another install was picked: the bypass and Galacta are each install's own
    let live = true // an answer about the install before never lands here
    invoke<Bypass>('setup_bypass_status').then(b => { if (live) setBypass(b) }).catch(e => { if (!live) return; setBypassError(true); alert.warning('Signature bypass not checked', String(e)) }) // repakxtra: the card says so too
    // Its version, What's new and Up to date from the start: without a check this run, a quiet one now (offline: none)
    const at = acted.current
    invoke<Galacta>('setup_galacta_status', { online: false }).then(g => {
      if (!live) return
      const known = withLastCheck(g)
      setGalacta(known)
      if (!known.latest) invoke<Galacta>('setup_galacta_status', { online: true }).then(o => { if (!live || acted.current !== at) return; remember(o); setGalacta(cur => cur ? withLastCheck(cur) : o) }).catch(() => {})
    }).catch(e => { if (live) setGalactaError(String(e)) }) // repakxtra: never Checking… for ever
    return () => { live = false; setBypassError(false); setGalactaError(null) }
  }, [gamePath, again])
  useEffect(() => () => { setBypass(null); setGalacta(null) }, [gamePath]) // the other install's never stay on screen
  useEffect(() => { // a restored backup or a removed plugin, both cards below
    const reread = () => { acted.current++; setAgain(n => n + 1) }
    window.addEventListener('bypass-changed', reread)
    return () => window.removeEventListener('bypass-changed', reread)
  }, [])
  const pick = async (i: Install) => {
    setPicking(i.paks); setBusy('pick') // every card's buttons wait: they act on the install in use
    setAskBypass(false); setAskGalacta(false) // a question asked about the other one
    acted.current++
    try { await onPickInstall(i) } finally { setPicking(null); setBusy(null) }
  }

  const run = async <T,>(what: string, f: () => Promise<T>) => {
    setBusy(what)
    try { return await f() } catch (e) { alert.warning('Setup', opText(e)) } finally { setBusy(null) }
  }
  const act = (action: 'install' | 'update' | 'enable' | 'disable' | 'remove') => run(action, async () => {
    setAskBypass(false)
    // a failed one still shows where the files stand, so Repair is never left saying nothing
    const s = await invoke<Bypass>('setup_bypass', { action }).catch(e => { invoke<Bypass>('setup_bypass_status').then(setBypass).catch(() => {}); throw e })
    setBypass(s)
    if (action === 'install' || action === 'update' || action === 'enable') finish(action)
    alert.success('Signature bypass', { install: 'Installed. Mods load from the next game launch.', update: updated(s.state), enable: 'On again.',
      disable: 'Off. Mods that need it will not load.', remove: 'Removed.' }[action])
  })
  const install = () => run('install-galacta', async () => {
    acted.current++
    const wasInstalled = Boolean(galacta?.installed)
    // a failed one still shows where the files stand
    const g = remember(await invoke<Galacta>('setup_galacta_install', { folder: null }).catch(e => { setAgain(n => n + 1); throw e }))
    setGalacta(g)
    finish('install-galacta')
    setNotes(wasInstalled ? `Updated to ${g.latest}` : `Installed ${g.latest}`)
  })
  // repakxtra: Galacta on and off here, shown at once, the status read after has the truth
  const flippingGalacta = useRef(false)
  const toggleGalacta = async (on: boolean) => {
    const file = galacta?.file
    if (flippingGalacta.current || !file) return
    flippingGalacta.current = true
    setBusy('toggle-galacta')
    const show = (disabled: boolean) => setGalacta(g => g && { ...g, disabled })
    show(!on)
    try {
      const done = await runOp(`turn ${LOADER_NAME} ${on ? 'on' : 'off'}`, () => invoke('toggle_mod', { modPath: file }), { modes: false })
      if (done) alert.success(LOADER_NAME, on ? 'On again. Mods that need it load from the next game launch.' : 'Off. Mods that need it will not load.')
      else show(on)
    } catch (e) {
      show(on)
      if (silentRefusal(e)) alert.warning('Setup', opText(e)) // the backend toasts every other failure
    } finally {
      await invoke<Galacta>('setup_galacta_status', { online: false }).then(s => setGalacta(withLastCheck(s))).catch(() => {})
      flippingGalacta.current = false
      setBusy(null)
    }
  }
  // The Library's undoable delete: its main file, on or off, goes to the trash with the .ucas and .utoc
  const removeGalacta = () => run('remove-galacta', async () => {
    setAskGalacta(false)
    acted.current++
    const path = galacta!.file!, trashId = crypto.randomUUID()
    if (!(await runOp(`remove ${LOADER_NAME}`, () => invoke('delete_mod', { path, trashId }), { modes: false }))) return
    const refresh = () => invoke<Galacta>('setup_galacta_status', { online: false }).then(s => setGalacta(withLastCheck(s)))
    await refresh()
    // Setup does not track the game; restore_trashed_mods refuses on its own while it runs
    offerUndoDelete(alert, [{ id: trashId, path }], refresh, () => false)
  })

  const b = bypass
  const g = galacta
  // the older bypass can be off as well: its loader file is then set aside
  const bypassOn = b?.state === 'installed' || (b?.state === 'outdated' && b.files[0]?.found !== 'missing')
  const bypassHere = bypassOn || b?.state === 'disabled' || b?.state === 'outdated'
  const broken = b?.state === 'partial' ? b.files.filter(f => f.found !== 'same').map(f => `${f.name} is ${({ blocked: 'blocked', old: 'an older version' } as Record<string, string>)[f.found] ?? 'missing'}`).join(', ') : ''
  const [bypassLine, bypassWarn]: [string, boolean] = !b ? (bypassError ? ['Could not check it.', true] : ['Checking…', false]) : ({
    installed: ['Lets the game load your mods. Every mod needs it, so keep it installed and on.', false],
    missing: ['Lets the game load your mods. Every mod needs it, so keep it installed and on.', false],
    disabled: ['Off, so none of your mods load. They are all still here, and turning this on brings them back.', true],
    outdated: [`An older version that does not work with the performance DLC.${bypassOn ? '' : ' It is also off, so none of your mods load.'}`, true],
    partial: [`${broken}, so mods may not load.`, true],
    other: ['A different loader or bypass is there.', true],
  } as Record<BypassState, [string, boolean]>)[b.state]
  const bypassNote = b?.state === 'partial' ? 'If it goes missing again, an antivirus removed it. Allow it in Windows Security > Virus & threat protection > Protection history, then press Repair.'
    : b?.state === 'other' ? 'Repair keeps the old one next to the new one as a .repakxtra-backup file.' : undefined
  const where = g?.installed?.replace(/^.*[\\/]~mods/i, '~mods') ?? ''
  const [galactaLine, galactaWarn]: [string, boolean] = !g ? (galactaError ? ['Could not check it.', true] : ['Checking…', false])
    : g.other_loader ? [loaderProblem(g) ?? `${g.other_loader} is on instead. To use ${LOADER_NAME}, turn the other one off in the Library first.`, Boolean(loaderProblem(g))]
    : g.installed && g.disabled ? ['Off, so mods that need it do not load and live swapping does not work.', true]
    : ['Lets every type of mod load, and lets you swap some mods live while you play.', false]
  const galactaOffer = Boolean(g) && !g!.other_loader && (!g!.installed || (g!.up_to_date === false && !g!.disabled)) // Install or Update shows
  // one blue button in Setup: the first card that needs something, top down (mods load only with the bypass)
  const bypassNext = Boolean(b) && b!.state !== 'installed'
  const galactaNext = !bypassNext && Boolean(g) && !g!.other_loader && (galactaOffer || g!.disabled)
  const checkAgain = <button type="button" className={setupBtn()} disabled={Boolean(busy)} onClick={() => setAgain(n => n + 1)}><RotateCw size={14} aria-hidden="true" />Check again</button>

  const inUse = installs.find(i => gamePath.toLowerCase().startsWith(`${i.paks.toLowerCase()}\\`)) ?? installs.find(i => i.current)
  const home = installs.find(i => i.reason === HAS_MODS)
  const status = setupStatus({ bypass: b?.state ?? null, loader: g, loaderName: LOADER_NAME, failed: bypassError || Boolean(galactaError),
    empty: home && inUse && home !== inUse ? { here: installName(inUse, installs), home: installName(home, installs) } : null })

  // repakxtra: a portal out of the header's stacking, styled in .app as Settings is: focus ring, scrollbars, fields
  return createPortal(
    <div className="modal-overlay su-overlay" onClick={onClose}>
      <motion.div ref={trap.ref} onKeyDown={trap.onKeyDown} tabIndex={-1} className="modal-content su-modal" role="dialog" aria-modal="true" aria-label="Mod setup" onClick={e => e.stopPropagation()}
        initial={{ opacity: 0, scale: 0.97 }} animate={{ opacity: 1, scale: 1 }} transition={{ duration: 0.15 }}>
        <div className="modal-header">
          <h2>Mod setup</h2>
          <CopySetupReport alert={alert} className="lo-text-btn su-report" label="Copy troubleshooting report" />
          <button className="modal-close" onClick={onClose} aria-label="Close">×</button>
          {/* its own line under the title row, so the header button never squeezes it */}
          <p className={`su-sub su-status${status.ok === false ? ' is-warn' : ''}`} role="status">
            {status.ok ? <SetupOk>{status.text}</SetupOk> : <>{status.ok === false && <CircleAlert size={14} aria-hidden="true" />}{status.text}</>}
          </p>
        </div>

        <div className="modal-body su-body">
          {installs.length > 0 && <InstallCard installs={installs} inUse={inUse} picking={picking} disabled={Boolean(busy)} onPick={i => void pick(i)} />}
          <section className="su-card is-row su-bypass-card">
            <SetupRow name="Signature bypass" line={bypassLine} warn={bypassWarn} note={bypassNote}
              right={<>
                {!b && bypassError && checkAgain}
                {b && !bypassHere && <button type="button" className={setupBtn(true)} disabled={Boolean(busy)} onClick={() => act('install')}>
                  {b.state === 'missing' ? <Download size={14} aria-hidden="true" /> : <Wrench size={14} aria-hidden="true" />}
                  {b.state === 'missing' ? (busy === 'install' ? 'Installing…' : 'Install') : busy === 'install' ? 'Repairing…' : 'Repair'}
                </button>}
                {b?.state === 'outdated' && <button type="button" className={setupBtn(true)} disabled={Boolean(busy)} onClick={() => act('update')}>
                  <RefreshCw size={14} aria-hidden="true" />{busy === 'update' ? 'Updating…' : 'Update'}
                </button>}
                {bypassHere && <Switch aria-label="Signature bypass" isDisabled={Boolean(busy)}
                  checked={busy === 'enable' || (bypassOn && busy !== 'disable')} onChange={on => void act(on ? 'enable' : 'disable')} />}
              </>}
              more={b && <>
                <span className="su-meta">{b.state === 'installed' ? 'Works with the performance DLC · ' : ''}{bypassHere ? `In ${b.files[0]?.place ?? 'the game folder'}` : `Comes with ${APP_NAME}`}</span>
                {bypassHere && <span className="su-part-links">
                  <button type="button" className="su-link is-remove" disabled={Boolean(busy)} onClick={() => setAskBypass(true)}>Remove</button>
                </span>}
              </>} />
            {askBypass && <ConfirmRow yes="Remove" onYes={() => act('remove')} onNo={() => setAskBypass(false)}
              text="Remove Signature bypass? Mods stop loading." />}
            <BypassTrack on={busy === 'install' || busy === 'update' || busy === 'enable'}
              done={finished === 'install' ? 'Installed. Mods load from the next game launch.' : finished === 'update' ? updated(b?.state) : finished === 'enable' ? 'On again. Mods load from the next game launch.' : undefined} />
          </section>

          <section className="su-card is-row su-galacta">
            <SetupRow name={LOADER_NAME} line={galactaLine} warn={galactaWarn}
              right={<>
                {!g && galactaError && checkAgain}
                {galactaOffer && <button type="button" className={setupBtn(galactaNext)} disabled={Boolean(busy)} onClick={install}>
                  {g!.installed ? <RefreshCw size={14} aria-hidden="true" /> : <Download size={14} aria-hidden="true" />}
                  {g!.installed ? (busy === 'install-galacta' ? 'Updating…' : `Update${g!.latest ? ` to ${g!.latest}` : ''}`) : busy === 'install-galacta' ? 'Installing…' : 'Install'}
                </button>}
                {g?.installed && <Switch aria-label={LOADER_NAME} isDisabled={Boolean(busy)} checked={!g.disabled} onChange={on => void toggleGalacta(on)} />}
              </>}
              more={g && <>
                <span className="su-meta">{g.installed && `${GALACTA_PAK}${/^~mods[\\/]?$/i.test(where) ? '' : ` in ${where}`} · `}By <a href={GALACTA} onClick={e => { e.preventDefault(); void open(GALACTA) }}>0xSaturno</a></span>
                <span className="su-part-links">
                  {g.latest && <button type="button" className="su-link" onClick={() => setNotes("What's new")}>What's new in {g.latest}</button>}
                  {g.installed && <button type="button" className="su-link is-remove" disabled={Boolean(busy)} onClick={() => setAskGalacta(true)}
                    title="Moves it to Recently deleted for 7 days">Remove</button>}
                </span>
              </>} />
            {askGalacta && g?.installed && <ConfirmRow text={`Remove ${LOADER_NAME}? It goes to Recently deleted for 7 days.`} yes="Remove"
              onYes={removeGalacta} onNo={() => setAskGalacta(false)} />}
            <GalactaTrack on={busy === 'install-galacta'} done={finished === 'install-galacta' ? `${LOADER_NAME} ${galacta?.latest ?? ''} is in your mods folder`.replace('  ', ' ') : undefined} />
          </section>

          <PreviewKitCard alert={alert} primary={previewNext && !bypassNext && !galactaNext} onNeedsAction={setPreviewNext} />

          {/* repakxtra: optional tools under what every player needs, folded away (Progressive Disclosure) */}
          <button ref={advancedBtn} type="button" className="su-group" aria-expanded={advanced} onClick={() => setAdvanced(v => !v)}>
            Advanced <ChevronRight size={14} className="su-caret" aria-hidden="true" />
          </button>
          {/* opened by hand: its cards come into view once the fold has its height */}
          <div className="t-acc-panel" data-open={advanced} ref={el => el?.toggleAttribute('inert', !advanced || Boolean(picking))}
            onTransitionEnd={e => { if (advanced && e.target === e.currentTarget) advancedBtn.current?.scrollIntoView({ block: 'start', behavior: 'smooth' }) }}>
            <div className="t-acc-panel-inner su-group-inner">
              <SnapshotCard key={`s${gamePath}`} alert={alert} gamePath={gamePath} />
              <SafetyCard key={`p${gamePath}`} alert={alert} />
              <section className="su-card is-row">
                <SetupRow name="First-time setup" line={`Goes through the game folder, Signature bypass, ${LOADER_NAME}, previews, and your first mods again.`}
                  right={<button type="button" className={setupBtn()} onClick={() => { onClose(); window.dispatchEvent(new Event('repakxtra-first-run')) }}><Play size={14} aria-hidden="true" />Start</button>} />
              </section>
            </div>
          </div>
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
    const changed = () => { lastCheck = null; recheck() } // Galacta can be another version now
    window.addEventListener('bypass-changed', changed)
    return () => window.removeEventListener('bypass-changed', changed)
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
