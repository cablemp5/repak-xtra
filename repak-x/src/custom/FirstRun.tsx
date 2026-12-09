import { LOADER_NAME, LOADER_PAK, APP_NAME } from './edition'
// repakxtra: the first-launch flow, one page at a time, shown once per user (repakxtra.onboarded2) and again from
// Setup > Guided setup. PAGES is the one ordered list: what loadouts are (WelcomeIntro.tsx), "Got mods already?"
// (always asked, the mods already installed named in it), then either the guided steps (game, bypass, loader) or a
// background setup that installs only what is missing, then Make it yours (previews, Discord, the shortcut, sounds), then
// the first loadout: from the mods already there, or a mod installed right there as one. Finish lands on Loadouts home. Mods dropped on the window hide the flow for the install,
// and it comes back after, except on the first loadout page, where a drop or a picked mod ends the flow. The tour plays
// once Install is pressed on the first mod or loadout after it.
import { useEffect, useMemo, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { open as pick } from '@tauri-apps/plugin-dialog'
import { motion } from 'framer-motion'
import { ArrowRight, Bell, Check, ChevronDown, CircleAlert, CircleCheck, Gamepad2, ExternalLink, FileCode, FolderOpen, FolderPlus, LoaderCircle, Lock, MousePointerClick, Package, Plus, ShieldCheck, ToggleRight, Upload, VolumeX } from 'lucide-react'
import type { useAlert } from '../components/AlertHandler'
import Switch from '../components/ui/Switch'
import { DoctorProblems } from './SetupPanel'
import { BypassTrack, GalactaTrack, InstallTrack, KitTrack, type GalactaStep, galactaWords, useFinished, useGalactaStep } from './installTrack'
import { expectMods, kitDrop, usePreviewKit } from './previewKit'
import { OFF_EXT } from './offFiles'
import WelcomeIntro, { MiniCard } from './WelcomeIntro'
import catboy from './covers/welcome/catboy.webp'
import ultimate from './covers/welcome/ultimate.webp'
import godspeed from './covers/welcome/godspeed.webp'
import jiraSnow from './covers/welcome/jira-snow.webp'
import esuBlack from './covers/welcome/esu-black.webp'
import silhouette from './covers/silhouettes/1011.webp'
import { ShortcutButton, useShortcut } from './shortcut'
import { useDialogFocus } from './dialogFocus'
import { createFromMods } from './Loadouts'
import { type Mod, loadoutable, memberName, modKey, openLoadout, setView, useLoadouts } from './loadoutStore'
import { isBuiltin } from './builtinRows'
import { freeMods, smartRules } from './SmartLoadouts'
import { type Proposal, propose } from './smartGroups'
import { silhouetteOf } from './silhouettes'
import InstallRows, { type Install, recommended, useInstalls } from './InstallPicker'
import { generatePreviews, hasPreview, refreshPreviewsAvailable, usePreviewUrl, usePreviewVersion } from './previews'
import { nameKey } from './loadoutIdentity'
import { plural } from './modName'
import { SOUND_PACKS, type SoundName, cue, tryCue } from './sounds'
import { PACK_ICON, holdToasts, setSoundChoice, useSoundChoice } from './uiPrefs'
import './onboarding.css'

type Alert = ReturnType<typeof useAlert>
/** Off: turn it on. Older: update it in place. Anything else: install or repair. */
const bypassAction = (s?: Bypass['state']) => s === 'disabled' ? 'enable' : s === 'outdated' ? 'update' : 'install'
type Bypass = { state: 'installed' | 'disabled' | 'outdated' | 'partial' | 'other' | 'missing' }
type Galacta = { installed: string | null; disabled: boolean; up_to_date?: boolean | null }
type Pending = 'smart' | string | null // what Finish opens on Loadouts home, picked on the first loadout page (a string: that loadout's id)
type Auto = 'checking' | 'game-open' | 'no-game' | 'working' | 'failed' | 'done'

const NEXUS = 'https://www.nexusmods.com/marvelrivals/mods'
const ONBOARDED = 'repakxtra.onboarded2'
const TOUR_AFTER = 'repakxtra.tourAfterInstall' // set when the flow closes: the next Install pressed plays the tour
/** Mods a person installed: not the loader pak or built-ins. */
const realMods = (mods: Mod[]) => mods.filter(m => loadoutable(modKey(m.path)) && !isBuiltin(m.path))
const openUrl = (url: string) => import('@tauri-apps/plugin-shell').then(m => m.open(url)).catch(() => window.open(url, '_blank'))
const firstLaunch = () => !localStorage.getItem(ONBOARDED)

/** Everything a page reads and does: the flow's state lives in FirstRun, so Back and Next keep it. */
export type Flow = {
  alert: Alert; gamePath: string; hasMods: boolean; installedCount: number; smart: Proposal[]; shots: { l: Proposal; path: string }[]; freeCount: number; newMods: string[]; made?: { id: string; name: string } // the loadout the install saved them as
  busy: string | null; finished: string | null; bypass: Bypass | null; bypassError: string | null; galacta: Galacta | null; galactaStep: GalactaStep | null
  auto: Auto; setAuto: (a: Auto) => void
  checkStatus: () => void; run: (what: string, f: () => Promise<void>) => Promise<void>
  installBypass: () => void; installGalacta: () => void; setUpAll: () => Promise<void>; setUpMissing: () => Promise<string[] | null>
  onAutoDetect: () => Promise<void>; onBrowse: () => Promise<void>; addFiles: () => void
  installs: Install[]; picking: string | null; pickInstall: (i: Install) => Promise<void> // the installs to pick from, when there are several
  kit: ReturnType<typeof usePreviewKit>; shortcut: ReturnType<typeof useShortcut>
  enableDrp: boolean; onSetDrp: (on: boolean) => void
  finish: (p?: Pending) => void
  answer: (yes: boolean) => void; next: () => void; back: () => void; close: () => void
}
/** Which pages apply: guided (no mods on hand, or "Not yet") or the background setup, and whether mods are installed. */
export type Branch = { guided: boolean; hasMods: boolean }
/** A page: `when` leaves it out of the sequence, a `choice` page moves on by a pick (its footer offers Skip, not Next). */
export type Page = { id: string; title: string; step?: string; sub?: (f: Flow) => React.ReactNode | undefined; choice?: boolean; when?: (b: Branch) => boolean; body: (f: Flow) => React.ReactNode }
/** The ids of the pages that apply, in order. Pure. */
export const sequence = (pages: Page[], b: Branch) => pages.filter(p => !p.when || p.when(b)).map(p => p.id)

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

/** A pick with a picture on top, like the welcome page's demos (Jakob: it reads like the loadout cards it leads to). */
export function Choice({ stage, title, text, icon, onClick, disabled, hint }: { stage: React.ReactNode; title: string; text: string; icon?: React.ReactNode; onClick: () => void; disabled?: boolean; hint?: string }) {
  return (
    <button type="button" className="ob-choice" onClick={onClick} disabled={disabled} title={hint}>
      <span className="wi-stage ob-stage" aria-hidden="true">{stage}</span>
      <span className="ob-choice-text"><b>{icon}{title}</b><span>{text}</span></span>
    </button>
  )
}
/** An install button: its step's words shimmer inside while it runs (no spinner, the Nexus Mods card's look), then a
 *  green Installed for a moment once it finished (`done`). */
function StepButton({ working, done, label, className = 'lo-text-btn', ...rest }: { working?: string | false | null; done?: boolean; label: string } & React.ButtonHTMLAttributes<HTMLButtonElement>) {
  // a status, not a button: the Make it yours page's green "ready" line
  if (done) return <span key="done" className="ob-ok t-text-in"><Check size={14} strokeWidth={2.75} aria-hidden="true" />Installed</span>
  return (
    <button type="button" {...rest} className={`${className}${working ? ' is-working' : ''}`} aria-busy={Boolean(working)} disabled={rest.disabled || Boolean(working)}>
      {working ? <span key={working} className="t-text-in"><span className="t-shimmer">{working}</span></span> : label}
    </button>
  )
}
const SHOTS: [string, string][] = [['Jira Snow', jiraSnow], ['Godspeed', godspeed], ['ESU Black', esuBlack]]
/** Three loadout cards fanned out, Godspeed in front: mods that became loadouts. */
const Fan = () => <span className="ob-fan">{SHOTS.map(([name, src]) => <MiniCard key={name} name={name} src={src} />)}</span>

type Row = 'done' | 'busy' | 'todo' | 'kept' | 'off'
/** The game folder in miniature, each file lit as it goes in: what setup actually changes, shown, not described. */
function Folder({ f }: { f: Flow }) {
  const b = f.bypass?.state
  const rows: [string, string, Row][] = [
    ['Marvel Rivals', f.gamePath ? 'Found' : 'Not found yet', f.busy === 'find' ? 'busy' : f.gamePath ? 'done' : 'todo'],
    ['dsound.dll', b === 'other' ? 'Your own bypass, kept' : 'The signature bypass, next to the game', f.busy === 'bypass' ? 'busy' : b === 'installed' ? 'done' : b === 'other' ? 'kept' : 'todo'],
    [LOADER_PAK, `${LOADER_NAME}, in ~mods`, f.busy === 'galacta' ? 'busy' : !f.galacta?.installed ? 'todo' : f.galacta.disabled ? 'off' : 'done'],
  ]
  // Option 1, Windows Explorer's navigation pane (cable's pick, 2026-10-31): typed icons, a bar on the row going in
  const row = ([name, note, state]: [string, string, Row], i: number) => (
    <li key={name} className={`is-${state}`} style={{ '--d': i } as React.CSSProperties}>
      {i ? (i === 1 ? <FileCode size={15} className="ob-dll" /> : <Package size={15} className="ob-pak" />)
        : <><ChevronDown size={14} className="ob-caret" /><FolderOpen size={15} className="ob-dir" /></>}
      <span title={name}><b>{name}</b>{i > 0 && <small>{state === 'busy' ? 'Installing' : state === 'off' ? 'Switched off' : note}</small>}</span>
      <i className="ob-end">{state === 'busy' ? <LoaderCircle size={13} className="ob-spin" /> : (state === 'done' || state === 'kept') && <Check size={14} strokeWidth={2.75} />}</i>
    </li>
  )
  return (
    <ul className="ob-tree" aria-hidden="true">
      {row(rows[0], 0)}
      <li className="ob-tree-kids"><ul>{rows.slice(1).map((r, i) => row(r, i + 1))}</ul></li>
    </ul>
  )
}

/** Step 1 of the guided setup, also the fallback when the background setup cannot find the game. */
const findGame = (f: Flow) => {
  const where = '…\\' + f.gamePath.split(/[\\/]/).filter(Boolean).slice(-2).join('\\') // the last two folders, the whole path in its tooltip
  return (
    <Step n={1} done={Boolean(f.gamePath)} title="Find the game"
      action={!f.gamePath && !f.installs.length && <>
        <StepButton className="btn-primary" working={f.busy === 'find' && 'Looking'} label="Find it" disabled={Boolean(f.busy)} onClick={() => f.run('find', f.onAutoDetect)} />
        <button type="button" className="lo-text-btn" onClick={() => f.onBrowse()}>Browse…</button></>}>
      <p>{!f.gamePath ? (f.installs.length ? <>Installed more than once. Pick the one you play, or <button type="button" className="su-link" onClick={() => f.onBrowse()}>browse for another folder</button>.</> : 'Not found yet. Find it searches your Steam, Epic Games, and Loading Bay installs.') : <>Found. Mods go to <code title={f.gamePath}>{where}</code></>}</p>
      {f.installs.length > 0 && <InstallRows installs={f.installs} busy={f.picking} disabled={Boolean(f.busy)} onPick={i => void f.pickInstall(i)} />}
    </Step>
  )
}

const welcome: Page = { id: 'welcome', title: 'Welcome', body: () => null } // drawn by WelcomeIntro, below

const ask: Page = {
  id: 'ask', title: 'Got mods already?', step: 'Your mods', choice: true,
  sub: f => f.hasMods ? `Your game folder already has ${plural(f.installedCount, 'mod')}.` : undefined,
  body: f => (
    <div className="ob-choices">
      <Choice icon={<CircleCheck size={18} className="ob-yes" aria-hidden="true" />} onClick={() => f.answer(true)} stage={<Fan />}
        title="Yes, I have mods" text="Setup runs by itself, then your mods become loadouts." />
      <Choice icon={<FolderPlus size={18} className="ob-no" aria-hidden="true" />} onClick={() => f.answer(false)} title="Not yet" text="Three short steps get mods working, then your first mod and loadout."
        stage={<span className="ob-fan ob-ghosts"><i /><i><Plus size={22} /></i><i /></span>} />
    </div>
  ),
}

const setup: Page = {
  id: 'setup', title: 'Get mods working', step: 'Setup', when: b => b.guided,
  sub: f => {
    const n = [f.gamePath, f.bypass?.state === 'installed', f.galacta?.installed && !f.galacta.disabled].filter(Boolean).length
    return n === 3 ? 'Mods are ready to go.' : <>Three steps, <b className="fr-progress">{n} of 3 done</b>. Close the game first.</>
  },
  body: f => {
    const noGame = !f.gamePath
    const bypassOn = f.bypass?.state === 'installed'
    const galactaOn = Boolean(f.galacta?.installed && !f.galacta.disabled)
    const all = Boolean(f.gamePath && bypassOn && galactaOn)
    const mustPick = noGame && f.installs.length > 0 && !recommended(f.installs)
    const bypassText = bypassOn ? 'Installed. Mods load from the next game launch.'
      : f.bypass?.state === 'disabled' ? 'Installed but turned off. Mods that need it will not load.'
      : f.bypass?.state === 'outdated' ? 'An older version is installed. Update it so mods also load in the performance DLC launcher.'
      : f.bypass?.state === 'other' ? 'A different loader or bypass is installed. Installing keeps it next to the new one as a .repakxtra-backup file.'
      : f.bypass?.state === 'partial' ? 'Part of it is missing. Repair puts the missing files back.'
      : 'Lets the game load mods. Every mod needs it.'
    return (
      <div className="ob-split">
        <div className="ob-col">
          <ol className="fr-steps">
            {findGame(f)}
            <Step n={2} done={bypassOn} title="Install the signature bypass"
              action={f.bypassError
                ? <button type="button" className="lo-text-btn" onClick={f.checkStatus}>Retry</button>
                : (!bypassOn || f.finished === 'bypass') && <StepButton done={bypassOn} working={f.busy === 'bypass' && 'Installing'} disabled={noGame || !f.bypass || Boolean(f.busy)}
                    onClick={f.installBypass} title={noGame ? 'Find the game first' : undefined}
                    label={f.bypass?.state === 'disabled' ? 'Turn on' : f.bypass?.state === 'outdated' ? 'Update' : f.bypass?.state === 'partial' ? 'Repair' : 'Install'} />}>
              <p>{f.bypassError ? `Could not check it: ${f.bypassError}` : bypassText}</p>
            </Step>
            <Step n={3} done={galactaOn} title={`Install ${LOADER_NAME}`}
              action={(!f.galacta?.installed || f.finished === 'galacta') && <StepButton done={galactaOn} working={f.busy === 'galacta' && galactaWords(f.galactaStep)}
                disabled={noGame || Boolean(f.busy)} onClick={f.installGalacta} label="Install"
                title={noGame ? 'Find the game first' : 'Downloads the newest release from GitHub'} />}>
              <p>{f.galacta?.installed && !galactaOn ? `Installed but switched off. Turn it on in Setup, on the ${LOADER_NAME} card.` : galactaOn ? 'Installed.' : 'Most skin mods need it. It also lets you switch mods in game.'}</p>
            </Step>
          </ol>
          {/* One click for the three steps, in order, each showing its own progress (cable, 2026-10-21: as frictionless as possible) */}
          {!all && <StepButton className="btn-primary ob-all" disabled={Boolean(f.busy || f.picking) || (f.bypass === null && !f.bypassError) || mustPick} onClick={f.setUpAll} label="Set up all three"
            working={f.busy === 'find' ? 'Finding the game' : f.busy === 'bypass' ? 'Installing the bypass' : f.busy === 'galacta' ? `Installing ${LOADER_NAME}` : null}
            title={mustPick ? 'Pick the install first' : `Finds the game, installs the signature bypass and ${LOADER_NAME}, one after another`} />}
        </div>
        <Folder f={f} />
      </div>
    )
  },
}

/** The "yes" path: what is missing goes in by itself with its progress, unless the game is open (wait) or not found
 *  (Find it and Browse). Another loader or bypass (state other) is left alone. */
function AutoSetup({ f }: { f: Flow }) {
  const { auto: state, setAuto: setState } = f // in FirstRun: the footer's Next waits for it
  const [did, setDid] = useState<string[]>([])
  const [again, setAgain] = useState(0) // Check again, once the game is closed
  const looked = useRef(false) // one search for the game, then the Find it and Browse buttons
  // `live`: only the newest run acts (Strict Mode's first mount, or the run from before the game was found, stops
  // at its next check), so the installs run once
  useEffect(() => {
    let live = true
    ;(async () => {
      const running = await invoke<boolean>('check_game_running').catch(() => false)
      if (!live) return
      if (running) { setState('game-open'); return }
      if (!f.gamePath) {
        if (!looked.current) { looked.current = true; await f.onAutoDetect().catch(() => undefined) } // found: gamePath changes and this runs again
        if (live) setState('no-game')
        return
      }
      setState('working')
      const done = await f.setUpMissing()
      if (!live) return
      if (!done) { setState('failed'); return } // the warning says why: Retry, never a check mark
      setDid(done)
      setState('done')
      if (done.length) cue('success')
    })()
    return () => { live = false }
  }, [f.gamePath, again])
  const other = f.bypass?.state === 'other' ? ' Your own bypass was left as it is.' : ''
  // switched off on purpose (Setup turns it on), so it stays off: said, never called set up
  const off = f.galacta?.installed && f.galacta.disabled ? ` ${LOADER_NAME} is switched off. Turn it on in Setup, on its card.` : ''
  const status = state === 'checking' ? <InstallTrack text="Checking the game" share={null} />
    : state === 'game-open' ? <>
        <p>Marvel Rivals is open. Close it first, setup changes files the game holds.</p>
        <button type="button" className="btn-primary" onClick={() => setAgain(a => a + 1)}>Check again</button></>
    : state === 'no-game' ? <ol className="fr-steps">{findGame(f)}</ol>
    : state === 'failed' ? <>
        <p>Setup did not finish. The message below says why.</p>
        <button type="button" className="btn-primary" onClick={() => setAgain(a => a + 1)}>Retry</button></>
    : state === 'working' ? <>
        <p>Installing only what is missing. Nothing else changes.</p>
        <BypassTrack on={f.busy === 'bypass'} done={f.finished === 'bypass' ? 'Signature bypass installed' : undefined} />
        <GalactaTrack on={f.busy === 'galacta'} done={f.finished === 'galacta' ? `${LOADER_NAME} is in your mods folder` : undefined} /></>
    : <p className="ob-done"><Check size={16} strokeWidth={2.75} aria-hidden="true" />
        <span>{did.length ? `Installed ${did.join(' and ')}.` : off ? '' : 'Everything mods need is already set up.'}{other}{off}
</span></p>
  return <div className="ob-split"><div className="ob-col ob-status" aria-live="polite">{status}</div><Folder f={f} /></div>
}
const auto: Page = { id: 'auto', title: 'Setting up mods', step: 'Setup', when: b => !b.guided, body: f => <AutoSetup f={f} /> }

/** Smart loadouts in miniature: loose mods, each dot the color of the look it belongs to, sorted into two loadouts. */
const SMART_ROWS: [string, string, number][] = [['Catboy Mesh', 'Mesh', 0], ['Ultimate Suit', 'Mesh', 1], ['Catboy Trail', 'VFX', 0], ['Ultimate Icons', 'UI', 1]]
/** Smart loadouts in miniature, from the person's own mods when there are groups to show: two of their mods from each
 *  of the first two loadouts it would make, then those loadouts as their heroes' silhouettes. */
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
/** One suggested loadout: its mod's preview once there is one, else the hero's silhouette, drawn like a loadout card's
 *  shape while its preview renders (.lo-skel-shape). */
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
/** The Smart loadouts card's two suggestions and the mod each one previews: a mod whose own type is a look a render can
 *  show, a mesh before a static mesh before a texture (a UI mod with textures among its extras is not one), from two
 *  loadouts on different heroes when there are. A mod that already has a preview wins within its loadout. Pure apart
 *  from the preview list. */
export function smartShots(smart: Proposal[], mods: { path: string }[], details: Record<string, Details | undefined> | undefined) {
  const pathOf = new Map(mods.map(m => [modKey(m.path), m.path]))
  const rank = (path: string) => VISUAL.indexOf(details?.[path]?.category ?? '')
  const seen = (path: string) => (hasPreview(nameKey(path)) ? 0 : 1)
  const picks = smart.flatMap(l => {
    const path = l.keys.flatMap(k => pathOf.get(k) ?? []).filter(p => rank(p) >= 0).sort((a, b) => seen(a) - seen(b) || rank(a) - rank(b))[0]
    return path ? [{ l, path }] : []
  }).sort((a, b) => rank(a.path) - rank(b.path)) // loadouts with a mesh first
  const first = picks[0]
  const second = picks.find(x => x !== first && x.l.hero && x.l.hero !== first?.l.hero) ?? picks[1]
  return first ? second ? [first, second] : [first] : []
}
const SampleSmart = () => (
  <span className="ob-smart">
    <span className="ob-smart-mods">{SMART_ROWS.map(([name, type, g], i) => <span key={name} className={`is-g${g}`} style={{ '--i': i } as React.CSSProperties}><i />{name}<small>{type}</small></span>)}</span>
    <ArrowRight size={16} className="ob-smart-arrow" />
    <span className="ob-smart-out"><MiniCard name="Catboy" src={catboy} className="is-g0" /><MiniCard name="Ultimate" src={ultimate} className="is-g1" /></span>
  </span>
)

/** One empty loadout: the Not yet page's dashed card, alone. */
const EmptyCard = () => <span className="ob-fan ob-ghosts ob-one"><i><Plus size={22} /></i></span>
const loadout: Page = {
  id: 'loadout', title: 'Your first loadout', step: 'Loadout', choice: true,
  sub: () => 'A set of mods that turn on and off together.',
  body: f => (
    <div className="ob-choices">
      {f.hasMods && (
        <Choice onClick={() => f.finish('smart')} stage={<Smart f={f} />}
          title="Automatically make loadouts from my mods" text={f.smart.length
            ? `Sorts your ${plural(f.freeCount, 'mod')} into ${plural(f.smart.length, 'loadout')} by look, so one switch turns a whole skin on. You keep the ones you want.`
            : 'Sorts your mods into loadouts by look, so one switch turns a whole skin on. You keep the ones you want.'} />
      )}
      {f.made ? (
        <Choice onClick={() => f.finish(f.made!.id)} stage={<MiniCard name={f.made.name} src={silhouette} />}
          title={`Continue with ${f.made.name}`} text="The install saved your new mods as this loadout. Opens it now." />
      ) : f.newMods.length > 0 ? (
        <Choice onClick={() => f.finish(createFromMods(f.newMods).id)} stage={<MiniCard name="New loadout" src={silhouette} />}
          title={`From the ${plural(f.newMods.length, 'mod')} you added`} text="Made now and opened, ready to switch on." />
      ) : f.hasMods ? (
        <Choice onClick={() => f.finish(createFromMods([]).id)} stage={<EmptyCard />}
          title="Make my first loadout myself" text="Starts one empty loadout. Add mods to it from its page." />
      ) : (
        <Choice onClick={f.addFiles} disabled={!f.gamePath} hint={f.gamePath ? undefined : 'Find the game in Setup first'}
          stage={<span className="ob-fan ob-ghosts"><i /><i><Upload size={22} /></i><i /></span>}
          title="Install a new mod" text="Pick a mod file. It installs and becomes your first loadout, ready to switch on." />
      )}
      <p className="fr-hint">Mod files dropped anywhere on this window install too. Need one? <a className="su-link ob-out" href={NEXUS}
        onClick={e => { e.preventDefault(); openUrl(NEXUS) }}>Find mods on Nexus Mods<ExternalLink size={13} aria-hidden="true" /></a></p>
    </div>
  ),
}

/** App sounds (option D, cable's pick 2026-11-01): the packs as a described list on the left, four keys on the right
 *  that play the picked pack (Common Region: choose here, listen there). Off locks the keys. .sound-pack keeps the
 *  global click cue quiet so each key plays alone. */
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
/** One Make it yours setting: a picture of what it does, its words, and its control. */
/** The app's icon, the Geist x (scripts/make-icon.py draws the real one the same way). */
const AppMark = () => <b className="ob-mark">x</b>
function Pref({ stage, title, children, action }: { stage?: React.ReactNode; title: string; children: React.ReactNode; action?: React.ReactNode }) {
  return (
    <section className="ob-pref">
      {stage && <div className="wi-stage ob-stage" aria-hidden="true">{stage}</div>}
      <div className="ob-pref-text"><h3>{title}</h3>{children}</div>
      {action && <div className="ob-pref-action">{action}</div>}
    </section>
  )
}
/** Make it yours: four settings, each already in Settings (previews, Discord, the shortcut, the sound pack), all optional. */
function Yours({ f }: { f: Flow }) {
  const kitReady = Boolean(f.kit.kit?.version && f.kit.kit?.blender)
  const size = f.kit.latest?.size ? `${Math.round(f.kit.latest.size / 1048576)} MB, plus Blender` : 'a download, plus Blender'
  // winget's installer has started ("Starting package install..."): the admin prompt shows now, not while winget looks
  // Blender up or downloads it
  const bp = f.kit.beside ?? f.kit.progress // Blender's own track while it installs beside the kit
  const blenderWaits = bp?.stage === 'blender' && !bp.total && /package install/i.test(bp.text ?? '')
  return (
    <div className="ob-prefs">
      <Pref title="Pictures of your mods" stage={<MiniCard name="Catboy" src={catboy} className="wi-reveal ob-shot"><span className="wi-render"><span>Rendering</span></span></MiniCard>}
        action={kitReady ? <span className="ob-ok"><Check size={14} strokeWidth={2.75} /> Previews are ready on this PC</span>
          : !f.kit.plan && <StepButton className="btn-primary" working={f.kit.busy === 'setup' && 'Starting'} label="Set up previews" disabled={Boolean(f.kit.busy) || (f.kit.latest === null && !f.kit.kit?.version)} onClick={() => f.kit.setUp()}
            title={f.kit.latest === null ? 'No kit published yet: drop a kit zip on the window' : 'Downloads the preview kit and installs Blender if it is missing'} />}>
        <p>Every mod and loadout as a picture of how it looks in game, rendered on your PC ({size}).</p>
        {!kitReady && !f.kit.kit?.blender && <p className={`fr-admin${blenderWaits ? ' is-waiting' : ''}`} title={blenderWaits ? 'It may wait in the taskbar' : 'Windows asks once, when Blender installs'}>
          <ShieldCheck size={13} aria-hidden="true" />{blenderWaits ? 'Approve the Windows prompt.' : 'Blender needs admin rights once.'}</p>}
        <KitTrack plan={f.kit.plan} p={f.kit.progress} />
        {f.kit.beside && <KitTrack plan={['Blender']} p={f.kit.beside} />}
        <DoctorProblems d={f.kit.doctor} />
      </Pref>
      <Pref title="Show it on Discord" stage={<span className="ob-presence"><AppMark /><span><small>Playing</small><b>{APP_NAME}</b><small className="ob-activity"><Gamepad2 size={12} aria-hidden="true" />Switching loadouts</small></span></span>}
        action={<Switch size="sm" checked={f.enableDrp} onChange={f.onSetDrp} aria-label={`Show ${APP_NAME} in your Discord status`} />}>
        <p>Your Discord status shows {APP_NAME} while it is open. Off keeps it to yourself.</p>
      </Pref>
      <Pref title="Desktop shortcut" stage={<span className="ob-icon"><AppMark /><small>{APP_NAME}</small></span>}
        action={f.shortcut.exists ? <span className="ob-ok"><Check size={14} strokeWidth={2.75} /> On your desktop</span> : <ShortcutButton s={f.shortcut} />}>
        <p>Start {APP_NAME} from your desktop.</p>
      </Pref>
      <Sounds />
    </div>
  )
}
const yours: Page = { id: 'yours', title: 'Make it yours', step: 'Make it yours', sub: () => 'All optional. Change these later in Setup and Settings.', body: f => <Yours f={f} /> }

/** The flow, in order. Another edition's pages go on the line below yours, before the first loadout (always last: a
 *  pick there finishes the flow). */
export const PAGES: Page[] = [
  welcome,
  ask,
  setup,
  auto,
  yours,
  loadout,
]
/** The rail's steps by name, in order, the same four whatever the answers (a count that grew after a question read as
 *  the flow getting longer). A step a path skips shows as done once passed. */
const RAIL = [...new Set(PAGES.flatMap(p => p.step ? [p.step] : []))]

export default function FirstRun({ alert, gamePath, mods: allMods, details, installing, enableDrp, onSetDrp, onAutoDetect, onPickInstall, onBrowse, onAddFiles, onTour }: {
  alert: Alert
  onTour: () => void // plays the tour (App's OnboardingTour)
  installing: boolean // App's install panel is open
  gamePath: string
  mods: Mod[]
  details?: Record<string, Details | undefined> // App's modDetails: the heroes Smart loadouts groups by, the types a preview can show
  enableDrp: boolean
  onSetDrp: (on: boolean) => void
  onAutoDetect: () => Promise<void>
  onPickInstall: (i: Install) => Promise<string[] | null | undefined>
  onBrowse: () => Promise<void>
  onAddFiles: (paths: string[], asMods?: boolean) => Promise<void>
}) {
  const [open, setOpen] = useState(firstLaunch)
  const [at, setAt] = useState('welcome')
  const [path, setPath] = useState<'yes' | 'no' | null>(null) // the answer; unasked, mods on hand mean yes
  const [bypass, setBypass] = useState<Bypass | null>(null)
  const [bypassError, setBypassError] = useState<string | null>(null)
  const [galacta, setGalacta] = useState<Galacta | null>(null)
  const [auto, setAuto] = useState<Auto>('checking')
  const [note, setNote] = useState<string | null>(null) // a warning, said on the page: no toasts while the flow is open
  const loadouts = useLoadouts()
  const title = useRef<HTMLHeadingElement>(null)
  const asked = useRef(0) // the newest status check: answers to an older one (another game folder) are dropped
  const [busy, setBusy] = useState<string | null>(null)
  const { finished, finish } = useFinished() // a step that just installed, said in it for a moment
  const galactaStep = useGalactaStep(busy === 'galacta')
  const kit = usePreviewKit(alert)
  const shortcut = useShortcut(open && at === 'yours') // the flow stays mounted: ask only while its step is on screen
  const detected = useRef(false)
  const [installs, findInstalls] = useInstalls(gamePath, open)
  const [picking, setPicking] = useState<string | null>(null)
  const startMods = useRef<Set<string> | null>(null) // the mods there when the flow opened: the rest are "just added"
  const resume = useRef<{ count: number; seen: boolean } | null>(null) // hidden for an install: the mod count then, and whether the install panel opened
  const focus = useDialogFocus(open, () => close()) // focus inside, Tab stays inside, Esc closes (a changelog above it first), back to the opener

  const installed = realMods(allMods)
  const installingNow = useRef(installing)
  installingNow.current = installing // read after a drop, once the render that opens the install panel is in
  const atNow = useRef(at)
  atNow.current = at
  const hasMods = installed.length > 0
  const guided = (path ?? (hasMods ? 'yes' : 'no')) !== 'yes'
  const ids = sequence(PAGES, { guided, hasMods })
  const newMods = startMods.current ? installed.map(m => m.path).filter(p => !startMods.current!.has(p)) : []
  const made = newMods.length ? loadouts.find(l => newMods.every(p => l.scope.includes(modKey(p)))) : undefined
  const free = useMemo(() => freeMods(allMods, details, loadouts), [allMods, details, loadouts])
  const smart = useMemo(() => free.length ? propose(free, loadouts.map(l => l.name), smartRules()) : [], [free, loadouts])
  const previews = usePreviewVersion()
  const shots = useMemo(() => smartShots(smart, allMods, details), [smart, allMods, details, previews])
  // With previews set up, before onboarding or from Make it yours, the Smart loadouts card's two mods render in the
  // background while the flow is open, so their pictures are there by the last page. Each pair is asked for once
  const kitReady = Boolean(kit.kit?.version && kit.kit?.blender)
  const rendered = useRef('')
  useEffect(() => {
    const paths = shots.map(s => s.path).filter(p => !hasPreview(nameKey(p)))
    const pair = paths.join('|')
    if (!open || !kitReady || !paths.length || rendered.current === pair) return
    rendered.current = pair
    void refreshPreviewsAvailable().then(() => generatePreviews({ paths, name: 'Smart loadouts', quiet: true }))
  }, [open, kitReady, shots])
  const begin = () => { startMods.current = new Set(installed.map(m => m.path)) } // leaving the welcome: what is there now is not "just added"
  const page = PAGES.find(p => p.id === at) ?? welcome
  const railAt = RAIL.indexOf(page.step ?? '')
  const move = (d: 1 | -1, list = ids) => setAt(list[Math.max(0, Math.min(list.length - 1, list.indexOf(at) + d))])

  useEffect(() => {
    const show = () => { begin(); setPath(null); setAt(sequence(PAGES, { guided: !hasMods, hasMods })[1]); setOpen(true) } // Setup > Guided setup
    window.addEventListener('repakxtra-first-run', show)
    return () => window.removeEventListener('repakxtra-first-run', show)
  }, [hasMods])
  const close = () => {
    localStorage.setItem(ONBOARDED, '1')
    if (!localStorage.getItem('hasSeenOnboarding')) localStorage.setItem(TOUR_AFTER, '1')
    setOpen(false)
  }
  /** The first Install pressed after the flow (App's repakxtra-install-started): the tour, while the files go in. */
  useEffect(() => {
    const done = () => { if (localStorage.getItem(TOUR_AFTER)) { localStorage.removeItem(TOUR_AFTER); onTour() } }
    window.addEventListener('repakxtra-install-started', done)
    return () => window.removeEventListener('repakxtra-install-started', done)
  }, [])
  /** Out of the way for an install (App's drop handler shows its panel), back when the panel closes, installed or
   *  cancelled. Not marked seen: a restart while hidden shows the flow again. */
  const hide = () => { resume.current = { count: installed.length, seen: false }; setOpen(false) }
  useEffect(() => {
    const r = resume.current
    if (open || !r) return
    if (installing) { r.seen = true; return }
    if (!r.seen && installed.length <= r.count) return // the panel has not opened yet
    resume.current = null
    setOpen(true)
  }, [installing, installed.length])
  useEffect(() => { // a drop the install panel refused or could not read: hidden for it, so back now (App.tsx)
    // after this turn: the drop handler opened the panel in a render that may not be in yet
    const dropped = () => setTimeout(() => { if (resume.current && !resume.current.seen && !installingNow.current) { resume.current = null; setOpen(true) } })
    window.addEventListener('repakxtra-drop-done', dropped)
    return () => window.removeEventListener('repakxtra-drop-done', dropped)
  }, [])
  useEffect(() => { if (open && at !== 'welcome') title.current?.focus() }, [open, at]) // a screen reader hears the new page
  useEffect(() => {
    if (!open) return
    // a problem with its own button or link (a mod that could not be read) is not about setup: it shows whole after the
    // flow, with the id its caller kept (AlertHandler). An everyday toast (an Undo) is dropped: its moment has passed
    const later: Parameters<typeof alert.showAlert>[0][] = []
    holdToasts(t => {
      if (t.color !== 'warning' && t.color !== 'danger') return
      if (t.action || t.link) later.push(t as Parameters<typeof alert.showAlert>[0])
      else setNote(String(t.description || t.title))
    })
    return () => { holdToasts(null); later.forEach(t => alert.showAlert(t)) }
  }, [open])
  useEffect(() => setNote(null), [at])
  const checkStatus = () => {
    const id = ++asked.current
    const mine = () => asked.current === id
    setBypass(null); setBypassError(null); setGalacta(null)
    invoke<Bypass>('setup_bypass_status').then(b => { if (mine()) setBypass(b) }, e => { if (mine()) setBypassError(String(e)) })
    invoke<Galacta>('setup_galacta_status', { online: false }).then(g => { if (mine()) setGalacta(g) }, () => undefined)
  }
  useEffect(() => {
    if (!open) return
    checkStatus()
    kit.peek()
    if (!gamePath && !detected.current) { detected.current = true; onAutoDetect().catch(() => undefined) } // most installs are found, and their mods are known by the question
    // Mods dropped on the window go to the install panel: this screen steps aside for it. A kit zip installs as the
    // kit after its confirm (App's drop handler), so the screen stays and the previews row updates, except on the
    // loadout page, which waits for mods (kitDrop)
    const off = listen<{ paths?: string[] } | string[]>('tauri://drag-drop', e => {
      const paths = Array.isArray(e.payload) ? e.payload : e.payload?.paths ?? []
      // on the first loadout page a drop ends the flow: the install card shows, the tour follows the install
      if (!kitDrop(paths, installingNow.current)) atNow.current === 'loadout' ? finishFlow() : hide()
    })
    return () => { asked.current++; off.then(f => f()).catch(() => undefined) }
  }, [open, gamePath])
  useEffect(() => { expectMods(open && at === 'loadout'); return () => expectMods(false) }, [open, at])
  if (!open) return null

  const run = async (what: string, f: () => Promise<void>) => {
    setBusy(what)
    try { await f(); finish(what) } catch (e) { alert.warning('Setup', String(e)) } finally { setBusy(null) }
  }
  // a failed one (an antivirus took a file) still shows where the files stand, so the row's next try is the right action
  const bypassAct = (action: string) => invoke<Bypass>('setup_bypass', { action })
    .catch(e => { invoke<Bypass>('setup_bypass_status').then(setBypass, () => undefined); throw e })
  const installBypass = () => run('bypass', async () => {
    setBypass(await bypassAct(bypassAction(bypass?.state)))
    window.dispatchEvent(new Event('bypass-changed')) // the Setup button's dot
  })
  const installGalacta = () => run('galacta', async () => { setGalacta(await invoke<Galacta>('setup_galacta_install', { folder: null })) })
  /** The bypass and the loader, each only when missing, in order with its own progress. Names what went in. Another
   *  loader or bypass (state other) is left alone: its row's Install is the one way to replace it. */
  const setUpMissing = async (): Promise<string[] | null> => {
    const did: string[] = []
    try {
      const b = await invoke<Bypass>('setup_bypass_status')
      setBypass(b)
      if (b.state !== 'installed' && b.state !== 'other') {
        setBusy('bypass')
        let n = await bypassAct(bypassAction(b.state))
        if (n.state === 'disabled') n = await invoke<Bypass>('setup_bypass', { action: 'enable' }) // an older one that was off: updated, then on
        setBypass(n)
        window.dispatchEvent(new Event('bypass-changed'))
        finish('bypass')
        did.push('the signature bypass')
      }
      // online: an older copy already in ~mods is brought to the newest release too (offline, a missing one still installs).
      // Busy meanwhile: the check downloads the release (cached, so the install after it downloads nothing)
      setBusy('galacta')
      const g = await invoke<Galacta>('setup_galacta_status', { online: true })
        .catch(() => invoke<Galacta>('setup_galacta_status', { online: false }))
      setGalacta(g)
      if (!g.installed || (!g.disabled && g.up_to_date === false)) { setBusy('galacta'); setGalacta(await invoke<Galacta>('setup_galacta_install', { folder: null })); finish('galacta'); did.push(LOADER_NAME) }
    } catch (e) { alert.warning('Setup', String(e)); return null } finally { setBusy(null) }
    return did
  }
  const pickInstall = async (i: Install) => {
    setPicking(i.paks); setBusy('find') // the installs' buttons wait: they act on the one in use
    try {
      const there = await onPickInstall(i)
      if (there !== undefined) startMods.current = there && new Set(there) // what the install already holds is not "just added" (unread: nothing is)
    } finally { setPicking(null); setBusy(b => (b === 'find' ? null : b)) } // the background setup may have begun its own step
  }
  const setUpAll = async () => {
    const best = recommended(installs) // several installs: the recommended one (without one the button waits for a pick)
    if (!gamePath) { setBusy('find'); await (best ? pickInstall(best) : onAutoDetect().catch(() => undefined)) }
    await setUpMissing()
  }
  const addFiles = async () => {
    const got = await pick({ multiple: true, title: 'Mods to install', filters: [{ name: 'Mod files', extensions: ['pak', 'zip', 'rar', '7z', OFF_EXT] }] }).catch(() => null)
    const paths = Array.isArray(got) ? got : got ? [got] : []
    if (!paths.length) return
    finishFlow() // the flow ends here: the install card shows, the tour follows the install
    await onAddFiles(paths, true) // picked as mods: a kit-named zip is not the kit here
  }
  /** Done: Loadouts home, plus what the first loadout page picked. */
  const finishFlow = (pending: Pending = null) => {
    close()
    setView('home')
    if (pending === 'smart') { sessionStorage.setItem('repakxtra.smartPending', '1'); window.dispatchEvent(new Event('repakxtra-smart-loadouts')) } // Loadouts home may mount after this event
    else if (pending) openLoadout(pending)
  }
  const answer = (yes: boolean) => { const p = yes ? 'yes' : 'no'; setPath(p); move(1, sequence(PAGES, { guided: !yes, hasMods })) }

  const f: Flow = {
    alert, gamePath, hasMods, installedCount: installed.length, smart, shots, freeCount: free.length, newMods, made, auto, setAuto, busy, finished, bypass, bypassError, galacta, galactaStep, checkStatus, run, installBypass, installGalacta,
    setUpAll, setUpMissing, onAutoDetect: async () => { await onAutoDetect(); findInstalls() }, onBrowse, installs, picking, pickInstall, addFiles, kit, shortcut, enableDrp, onSetDrp, finish: finishFlow, answer,
    next: () => move(1), back: () => move(-1), close,
  }
  const last = at === ids[ids.length - 1]
  const coreDone = Boolean(gamePath && bypass?.state === 'installed' && galacta?.installed && !galacta.disabled)
  // Next waits while something runs. With setup unfinished, moving on is a quiet Skip for now, so it never reads as done
  const working = Boolean(busy) || (at === 'auto' && (auto === 'checking' || auto === 'working'))
  const unfinished = (at === 'setup' && !coreDone) || (at === 'auto' && auto !== 'done' && !working)

  return (
    <div className="modal-overlay fr-overlay" onClick={close}>
      <motion.div ref={focus.ref} onKeyDown={focus.onKeyDown} tabIndex={-1} className="modal-content fr-modal" role="dialog" aria-modal="true"
        {...(at === 'welcome' ? { 'aria-label': `Set up ${APP_NAME}` } : { 'aria-labelledby': 'fr-title' })}
        onClick={e => e.stopPropagation()}
        initial={{ opacity: 0, y: 10 }} animate={{ opacity: 1, y: 0 }} transition={{ duration: 0.18 }}>
        {at === 'welcome' ? <>
          <button className="modal-close fr-intro-close" onClick={close} aria-label="Close">×</button>
          <WelcomeIntro steps={RAIL.length} onNext={() => { begin(); move(1) }} onSkip={close} />
        </> : <>
        <button className="modal-close fr-intro-close" onClick={close} aria-label="Close">×</button>
        <div className="wi-head ob-head">
          <h2 className="wi-title fr-welcome" id="fr-title" ref={title} tabIndex={-1}>{page.title}</h2>
          {page.sub?.(f) && <p className="wi-lede">{page.sub(f)}</p>}
        </div>
        {/* transitions.dev: each page rises in; the key remounts it so Back and Next both play it */}
        <div key={at} className="modal-body fr-body t-rise-in">{page.body(f)}{note && <ul className="su-problems ob-note" role="alert"><li>{note}</li></ul>}</div>
        <div className="modal-footer fr-foot">
          <ol className="fr-rail" aria-label={`Step ${railAt + 1} of ${RAIL.length}`}>
            {RAIL.map((s, i) => <li key={s} className={i < railAt ? 'is-done' : i === railAt ? 'is-now' : ''} aria-current={i === railAt ? 'step' : undefined}>{i < railAt && <Check size={12} strokeWidth={3} aria-hidden="true" />}{s}</li>)}
          </ol>
          {/* Back and one way on: the X above closes for later, a choice page moves on
              by its cards, and the last page can end without a pick */}
          <button type="button" className="lo-text-btn" onClick={() => move(-1)}>Back</button>
          {last ? <button type="button" className="lo-text-btn" onClick={() => finishFlow()}>Finish without one</button>
            : unfinished ? <button type="button" className="lo-text-btn" disabled={working} onClick={() => move(1)}>Skip for now</button>
            : !page.choice && <button type="button" className="btn-primary ob-next" disabled={working} onClick={() => move(1)}>Next <ArrowRight size={15} aria-hidden="true" /></button>}
        </div>
        </>}
      </motion.div>
    </div>
  )
}

if (import.meta.env.DEV) {
  const installedMods = [{ path: 'C:/G/~mods/skin_9999999_P.pak' }, { path: `C:/G/~mods/${LOADER_PAK}` }, { path: 'C:/G/~mods/.repakxtra-builtin/repakxtra-skip-intro-movies_9999999_P.pak' }]
  console.assert(realMods(installedMods).length === 1 && realMods(installedMods)[0].path.includes('skin'), 'realMods leaves out the loader and the built-ins')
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
  const shared = (ids: string[]) => ids.filter(id => ['welcome', 'ask', 'setup', 'auto', 'yours', 'loadout'].includes(id)).join() // another edition's pages left out
  console.assert(shared(sequence(PAGES, { guided: true, hasMods: false })) === 'welcome,ask,setup,yours,loadout', 'no mods, not yet: the guided path')
  console.assert(shared(sequence(PAGES, { guided: false, hasMods: true })) === 'welcome,ask,auto,yours,loadout', 'mods installed: still asked, then the background setup')
  console.assert(shared(sequence(PAGES, { guided: false, hasMods: false })) === 'welcome,ask,auto,yours,loadout', 'yes but nothing installed: the mod comes on the loadout page')
}
