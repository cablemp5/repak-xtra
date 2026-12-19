import { APP_NAME } from './edition'
import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { listen } from '@tauri-apps/api/event'
import { motion } from 'framer-motion'
import { ArrowRight, Bell, Check, CircleAlert, Lock, MousePointerClick, ToggleRight, VolumeX, ExternalLink, Upload } from 'lucide-react'
import type { useAlert } from '../components/AlertHandler'
import Switch from '../components/ui/Switch'
import { expectMods, kitDrop } from './previewKit'
import WelcomeIntro, { MiniCard } from './WelcomeIntro'
import ModSetup from './ModSetup'
import { ShortcutButton, useShortcut } from './shortcut'
import { useDialogFocus } from './dialogFocus'
import { setView, type Mod, memberName, modKey, loadoutable, useLoadouts } from './loadoutStore'
import type { Install } from './InstallPicker'
import { SOUND_PACKS, type SoundName, cue, tryCue } from './sounds'
import { PACK_ICON, holdToasts, previewChoice, setPref, setSoundChoice, upgradePreviewRenderer, useSoundChoice, useUiPref } from './uiPrefs'
import { open as pick } from '@tauri-apps/plugin-dialog'
import { OFF_EXT } from './offFiles'
import esuBlack from './covers/welcome/esu-black.webp'
import phoenix from './covers/welcome/momiji-phoenix.webp'
import pjMagik from './covers/welcome/pj-magik.webp'
import silhouette from './covers/silhouettes/1011.webp'
import { isBuiltin } from './builtinRows'
import { freeMods, smartRules } from './SmartLoadouts'
import { type Proposal, propose } from './smartGroups'
import { silhouetteOf } from './silhouettes'
import { usePreviewUrl, hasPreview, usePreviewVersion, generatePreviews, usePreviewsAvailable } from './previews'
import { nameKey } from './loadoutIdentity'
import { plural } from './modName'
import './onboarding.css'

type Alert = ReturnType<typeof useAlert>
const ONBOARDED = 'repakxtra.onboarded2'
export const firstLaunch = () => !localStorage.getItem(ONBOARDED)

// A returning player may already have a saved path. Leave it alone until setup starts or is dismissed.
let resumeStartup: () => void
const startup = new Promise<void>(resolve => { resumeStartup = resolve })
export const waitForSetup = () => firstLaunch() ? startup : Promise.resolve()

/** One numbered step (or an icon's row): its number (a check once done), title, text and its action on the right. */
export function Step({ n, icon, done, title, optional, children, action }: {
  n?: number; icon?: React.ReactNode; done: boolean; title: string; optional?: boolean; children: React.ReactNode; action?: React.ReactNode
}) {
  return (
    <li className={`fr-step${done ? ' is-done' : ''}${icon ? ' is-icon' : ''}`}>
      <span className="fr-num" aria-hidden="true">{done ? <Check size={14} strokeWidth={2.75} /> : icon ?? n}</span>
      <div className="fr-text">
        <h3>{title}{optional && <span className="fr-optional">Optional</span>}</h3>
        {children}
      </div>
      {action && <div className="fr-action">{action}</div>}
    </li>
  )
}

const NEXUS = 'https://www.nexusmods.com/marvelrivals/mods'
/** Mods a person installed: not the loader pak or built-ins. */
const realMods = (mods: Mod[]) => mods.filter(m => loadoutable(modKey(m.path)) && !isBuiltin(m.path))
const openUrl = (url: string) => import('@tauri-apps/plugin-shell').then(m => m.open(url)).catch(() => window.open(url, '_blank'))

type Flow = { smart: Proposal[]; shots: { l: Proposal; path: string }[] }
export function Choice({ stage, title, text, icon, onClick, disabled, hint }: { stage: React.ReactNode; title: string; text: string; icon?: React.ReactNode; onClick: () => void; disabled?: boolean; hint?: string }) {
  return (
    <button type="button" className="ob-choice" onClick={onClick} disabled={disabled} title={hint}>
      <span className="wi-stage ob-stage" aria-hidden="true">{stage}</span>
      <span className="ob-choice-text"><b>{icon}{title}</b><span>{text}</span></span>
    </button>
  )
}
/** Smart loadouts in miniature: loose mods, each dot the color of the look it belongs to, sorted into two loadouts. */
const SMART_ROWS: [string, string, number][] = [['EsuFistMesh', 'Mesh', 0], ['MagikPjMesh', 'Mesh', 1], ['EsuFistVFX', 'VFX', 0], ['MagikPjIcons', 'UI', 1]]
/** repakxtra: a miniature of the Smart loadouts card: two mods from each of the first two loadouts it would make */
function Smart({ f }: { f: Flow }) {
  const two = pickTwo(f)
  if (!two.length) return <SampleSmart />
  // each loadout's rows lead with the mod its picture shows
  const rows = two.flatMap((l, g) => {
    const shown = f.shots[g] ? modKey(f.shots[g].path) : undefined
    return (shown ? [shown, ...l.keys.filter(k => k !== shown)] : l.keys).slice(0, 2).map(k => [memberName(k), g] as const)
  })
  return (
    <span className="ob-smart">
      <span className="ob-smart-mods">{rows.map(([name, g]) => <span key={`${g}${name}`} className={`is-g${g}`}><i /><em>{name}</em></span>)}</span>
      <ArrowRight size={16} className="ob-smart-arrow" />
      <span className="ob-smart-out">{two.map((l, g) => <SmartCard key={l.id} name={l.name} hero={l.hero} path={f.shots[g]?.path} g={g} />)}</span>
    </span>
  )
}
/** repakxtra: a suggested loadout shows its mod's preview, or the hero's silhouette while that preview renders */
function SmartCard({ name, hero, path, g }: { name: string; hero: string; path?: string; g: number }) {
  const url = usePreviewUrl(path ? nameKey(path) : undefined)
  const shape = `url(${silhouetteOf(hero) ?? silhouette})`
  return (
    <span className={`wi-card is-g${g}`}>
      <span className="wi-card-img">{url ? <img className="wi-shot ob-pop pv-kit" src={url} alt="" /> : <span className="lo-skel-shape" style={{ maskImage: shape, WebkitMaskImage: shape }} />}</span>
      <span className="wi-card-body"><b title={name}>{name}</b></span>{/* the name Smart loadouts gives it */}
    </span>
  )
}
/** The two suggestions the Smart loadouts card pictures: the ones with a preview-able mod first, then the next ones found. */
const pickTwo = (f: Pick<Flow, 'shots' | 'smart'>) => [...new Set([...f.shots.map(s => s.l), ...f.smart])].slice(0, 2)
const VISUAL = ['Mesh', 'Static Mesh', 'Texture'] // what a preview can show (CapturePreview.tsx's list), best first
type Details = { character_name?: string | null; category?: string | null; mod_type?: string; additional_categories?: string[] }
/** repakxtra: picks the mod each suggestion previews: a mesh before a static mesh before a texture; a mod with a preview wins */
export function smartShots(smart: Proposal[], mods: { path: string }[], details: Record<string, Details | undefined> | undefined) {
  const pathOf = new Map(mods.map(m => [modKey(m.path), m.path]))
  const rank = (path: string) => VISUAL.indexOf(details?.[path]?.category ?? '')
  const seen = (path: string) => (hasPreview(nameKey(path)) ? 0 : 1)
  const picks = smart.flatMap(l => {
    const path = l.keys.flatMap(k => pathOf.get(k) ?? []).filter(p => rank(p) >= 0).sort((a, b) => seen(a) - seen(b) || rank(a) - rank(b))[0]
    return path ? [{ l, path }] : []
  }).sort((a, b) => rank(a.path) - rank(b.path))
  const first = picks[0]
  const second = picks.find(x => x !== first && x.l.hero && x.l.hero !== first?.l.hero) ?? picks[1]
  return first ? second ? [first, second] : [first] : []
}
const SampleSmart = () => (
  <span className="ob-smart">
    <span className="ob-smart-mods">{SMART_ROWS.map(([name, type, g], i) => <span key={name} className={`is-g${g}`} style={{ '--i': i } as React.CSSProperties}><i />{name}<small>{type}</small></span>)}</span>
    <ArrowRight size={16} className="ob-smart-arrow" />
    <span className="ob-smart-out"><MiniCard name="ESU Black" src={esuBlack} className="is-g0" /><MiniCard name="PJ Magik" src={pjMagik} className="is-g1" /></span>
  </span>
)

function FirstMod({ mods, details, addFiles, finish }: { mods: Mod[]; details?: Record<string, Details | undefined>; addFiles: () => void; finish: () => void }) {
  const loadouts = useLoadouts()
  const count = realMods(mods).length
  const smart = useMemo(() => propose(freeMods(mods, details, loadouts), loadouts.map(l => l.name), smartRules()), [mods, details, loadouts])
  const previews = usePreviewVersion()
  const shots = useMemo(() => smartShots(smart, mods, details), [smart, mods, details, previews])
  const available = usePreviewsAvailable()
  const auto = useUiPref('automatic-previews')
  const paths = JSON.stringify(shots.map(s => s.path).filter(p => !hasPreview(nameKey(p))))
  useEffect(() => {
    if (auto && available && paths !== '[]') void generatePreviews({ paths: JSON.parse(paths), name: 'Smart loadouts', quiet: true })
  }, [auto, available, paths])
  const sort = () => {
    finish()
    sessionStorage.setItem('repakxtra.smartPending', '1')
    window.dispatchEvent(new Event('repakxtra-smart-loadouts'))
  }
  return (
    <>
      <div className="wi-head">
        <h2 className="wi-title" id="fr-title">{count ? `${plural(count, 'mod')} found` : 'Add your first mod'}</h2>
        <p className="wi-lede">{count ? 'Group your mods into loadouts or add another mod.' : 'Drop a mod anywhere here. Review it, then click Install.'}</p>
      </div>
      <div className="modal-body fr-body ob-choices">
        {count ? <Choice onClick={sort} stage={<Smart f={{ smart, shots }} />} title="Smart loadouts" text="Review suggested groups and keep the ones you want." />
          : <Choice onClick={() => void openUrl(NEXUS)} stage={<span className="ob-fan"><MiniCard name="PJ Magik" src={pjMagik} /><MiniCard name="ESU Black" src={esuBlack} /><MiniCard name="Momiji" src={phoenix} /></span>} title="Browse Nexus Mods" icon={<ExternalLink size={15} />} text="Download a mod, then come back here with the file." />}
        <Choice onClick={addFiles} stage={<span className="ob-fan ob-ghosts"><i>.zip</i><i><Upload size={22} /></i><i>.pak</i></span>}
          title="Choose a file" icon={<Upload size={15} />} text="Pick a .zip, .rar, .7z or .pak file. No need to unzip it." />
        <p className="fr-hint">After installation, supported previews appear in Loadouts.</p>
      </div>
    </>
  )
}

function Sounds() {
  const choice = useSoundChoice()
  const off = choice === 'off'
  return (
    <section className="ob-pref ob-sound-band sound-pack">
      <div className="ob-sound-pick">
        <h3>App sounds</h3>
        <p>Small sounds on clicks, switches, and alerts.</p>
        <div className="ob-sound-list" role="radiogroup" aria-label="Sound pack">
          {(['off', ...SOUND_PACKS] as const).map(pack => { const [name, about, Icon] = PACK[pack]; return (
            <button key={pack} type="button" role="radio" aria-checked={choice === pack}
              onClick={() => { setSoundChoice(pack); if (pack !== 'off') cue('select') }}>
              <span><Icon size={15} aria-hidden="true" />{name}</span><small>{about}</small>
            </button>
          ) })}
        </div>
      </div>
      <div className="ob-sound-keys">
        <div>
          {TRY.map(([cueName, label, Icon]) => (
            <button key={cueName} type="button" className="ob-key" disabled={off} onClick={() => tryCue(cueName, choice as typeof SOUND_PACKS[number])}>
              {off ? <Lock size={16} aria-hidden="true" /> : <Icon size={16} aria-hidden="true" />}<span>{label}</span>
            </button>
          ))}
        </div>
        <p>{off ? 'Sounds are off' : `Press a key to hear what ${PACK[choice][0]} sounds like`}</p>
      </div>
    </section>
  )
}
const PACK: Record<string, [string, string, typeof Bell]> = { off: ['Off', 'Quiet', VolumeX], default: ['Bell', 'Soft chimes', PACK_ICON.default], mech: ['Mech', 'Keyboard clicks', PACK_ICON.mech],
  bubble: ['Bubble', 'Round pops', PACK_ICON.bubble], press: ['Press', 'Instrumental hums', PACK_ICON.press] }
const TRY: [SoundName, string, typeof Bell][] = [['tap', 'Click', MousePointerClick], ['toggle', 'Switch', ToggleRight], ['success', 'Done', Check], ['error', 'Oops', CircleAlert]]
function Pref({ title, children, action }: { title: string; children: React.ReactNode; action?: React.ReactNode }) {
  return (
    <section className="ob-pref">
      <div className="ob-pref-text"><h3>{title}</h3>{children}</div>
      {action && <div className="ob-pref-action">{action}</div>}
    </section>
  )
}

function Yours({ enableDrp, onSetDrp }: { enableDrp: boolean; onSetDrp: (on: boolean) => void }) {
  const shortcut = useShortcut(true)
  const previews = useUiPref('automatic-previews')
  return (
    <div className="ob-prefs">
      <Pref title="Automatic previews" action={<Switch size="sm" checked={previews} onChange={on => setPref('automatic-previews', on)} aria-label="Automatic previews" />}>
        <p>Show supported looks in Loadouts after install.</p>
      </Pref>
      <Pref title="Discord status" action={<Switch size="sm" checked={enableDrp} onChange={onSetDrp} aria-label="Discord status" />}>
        <p>Show friends when you’re using {APP_NAME}.</p>
      </Pref>
      <Pref title="Desktop shortcut" action={shortcut.exists ? <span className="ob-ok"><Check size={14} /> On your desktop</span> : <ShortcutButton s={shortcut} />}>
        <p>Launch {APP_NAME} from your desktop.</p>
      </Pref>

      <Sounds />
    </div>
  )
}

type Page = 'welcome' | 'setup' | 'yours' | 'loadout'
export default function FirstRun({ alert, gamePath, installing, enableDrp, onSetDrp, onAutoDetect, onPickInstall, onBrowse, mods, details, onAddFiles }: {
  alert: Alert
  gamePath: string
  installing: boolean
  enableDrp: boolean
  onSetDrp: (on: boolean) => void
  onAutoDetect: () => Promise<string | undefined>
  onPickInstall: (i: Install) => Promise<string[] | null | undefined>
  onBrowse: () => Promise<string | undefined>
  mods: Mod[]
  details?: Record<string, Details | undefined>
  onAddFiles: (paths: string[], asMods?: boolean) => Promise<void>
}) {
  const [open, setOpen] = useState(firstLaunch)
  const [at, setAt] = useState<Page>('welcome')
  const [busy, setBusy] = useState(false)
  const setupBusy = useCallback((working: boolean) => {
    if (working) resumeStartup()
    setBusy(working)
  }, [])
  const [complete, setComplete] = useState(false)
  const [note, setNote] = useState<string | null>(null)
  const close = () => {
    if (busy) return
    resumeStartup()
    if (firstLaunch() && previewChoice() === null) setPref('blender-previews', false)
    localStorage.setItem(ONBOARDED, '1')
    setOpen(false)
  }
  const finish = () => { close(); setView('home') }
  const focus = useDialogFocus(open && (!installing || busy), close)
  const atNow = useRef(at)
  atNow.current = at
  useEffect(() => {
    if (!firstLaunch()) void upgradePreviewRenderer()
    const show = () => { setComplete(false); setAt('setup'); setOpen(true) }
    window.addEventListener('repakxtra-first-run', show)
    return () => window.removeEventListener('repakxtra-first-run', show)
  }, [])
  useEffect(() => {
    if (!open) return
    // repakxtra: a toast with its own button shows after the flow; an everyday one (an Undo) is dropped, its moment passed
    const later: Parameters<typeof alert.showAlert>[0][] = []
    holdToasts(t => {
      if (t.color !== 'warning' && t.color !== 'danger') return
      if (t.action || t.link) later.push(t as Parameters<typeof alert.showAlert>[0])
      else setNote(String(t.description || t.title))
    })
    return () => { holdToasts(null); later.forEach(t => alert.showAlert(t)) }
  }, [open])
  useEffect(() => setNote(null), [at])

  useEffect(() => {
    if (!open || at !== 'loadout') return
    expectMods(true)
    const off = listen<{ paths?: string[] } | string[]>('tauri://drag-drop', e => {
      const paths = Array.isArray(e.payload) ? e.payload : e.payload?.paths ?? []
      if (atNow.current === 'loadout' && !kitDrop(paths, installing)) finish()
    })
    return () => { expectMods(false); void off.then(f => f()).catch(() => undefined) }
  }, [open, at, installing])
  const addFiles = async () => {
    const got = await pick({ multiple: true, title: 'Mods to install', filters: [{ name: 'Mod files', extensions: ['pak', 'zip', 'rar', '7z', OFF_EXT] }] }).catch(() => null)
    const paths = Array.isArray(got) ? got : got ? [got] : []
    if (paths.length) { finish(); await onAddFiles(paths, true) }
  }
  useEffect(() => { if (open) focus.ref.current?.focus() }, [at, open])
  if (!open || (installing && !busy)) return null
  return (
    <div className="modal-overlay fr-overlay">
      <motion.div ref={focus.ref} onKeyDown={focus.onKeyDown} tabIndex={-1} className="modal-content fr-modal" role="dialog" aria-modal="true"
        {...(at === 'welcome' ? { 'aria-label': `Set up ${APP_NAME}` } : { 'aria-labelledby': at === 'setup' ? 'fr-setup-title' : 'fr-title' })}
        initial={{ opacity: 0, y: 10 }} animate={{ opacity: 1, y: 0 }} transition={{ duration: 0.18 }}>
        {!busy && <button className="modal-close fr-intro-close" onClick={close} title="Close" aria-label="Close">×</button>}
        {at === 'welcome' && <WelcomeIntro onNext={() => setAt('setup')} onSkip={close} />}
        <div hidden={at !== 'setup'} className="fr-setup-slot">{(at === 'setup' || complete) && <ModSetup gamePath={gamePath} onAutoDetect={onAutoDetect} onPickInstall={onPickInstall} onBrowse={onBrowse}
          complete={complete} onBusy={setupBusy} onBack={() => { setComplete(false); setAt('welcome') }} onNext={() => { setComplete(true); setAt('yours') }}
          onSkip={() => { setComplete(true); setAt('loadout') }} />}
        </div>
        {at === 'yours' && <>
          <div className="wi-head"><h2 className="wi-title" id="fr-title">Make it yours</h2><p className="wi-lede">All optional. You can change these later in Settings.</p></div>
          <div className="modal-body fr-body"><Yours enableDrp={enableDrp} onSetDrp={onSetDrp} /></div>
        </>}
        {at === 'loadout' && <FirstMod mods={mods} details={details} addFiles={addFiles} finish={finish} />}
        {note && <p className="ob-note" role="alert">{note}</p>}
        {(at === 'yours' || at === 'loadout') && <div className="modal-footer fr-nav">
          <button className="lo-text-btn" disabled={busy} onClick={() => setAt(at === 'loadout' ? 'yours' : 'setup')}>Back</button>
          {at === 'loadout' ? <button className="lo-text-btn" onClick={finish}>Go to Loadouts</button>
            : <button className="btn-primary" onClick={() => setAt('loadout')}>Continue <ArrowRight size={15} /></button>}
        </div>}
      </motion.div>
    </div>
  )
}

if (import.meta.env.DEV) {
  {
    const mods = ['C:/m/HulkUi_P.pak', 'C:/m/HulkMesh_P.pak', 'C:/m/HulkTex_P.pak', 'C:/m/StormTex_P.pak'].map(path => ({ path }))
    const [ui, mesh, tex, storm] = mods.map(m => m.path)
    const k = (path: string) => modKey(path)
    const why = {} as Proposal['why']
    const smart: Proposal[] = [{ id: 'a', name: 'A', named: true, hero: 'Hulk', keys: [k(ui), k(mesh)], why }, { id: 'b', name: 'B', named: true, hero: 'Hulk', keys: [k(tex)], why },
      { id: 'c', name: 'C', named: true, hero: 'Storm', keys: [k(storm)], why }]
    const details = { [ui]: { category: 'UI', additional_categories: ['Texture'] }, [mesh]: { category: 'Mesh' }, [tex]: { category: 'Texture' }, [storm]: { category: 'Texture' } }
    const got = smartShots(smart, mods, details).map(x => `${x.l.id}:${x.path}`).join()
    console.assert(got === `a:${mesh},c:${storm}`, 'smartShots: a mesh or texture mod, then another hero', got)
    const one = smartShots(smart, mods, details).slice(0, 1)
    console.assert(pickTwo({ shots: one, smart }).map(x => x.id).join() === 'a,b', 'pickTwo: the pictured one, then the next suggestion, never twice')
  }
}
