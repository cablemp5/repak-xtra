// repakxtra: built-ins are rebuilt from the game's tables (xtra_builtins.rs), and the rows show where each stands
import { memo, useEffect, useRef, useState, useSyncExternalStore, type RefObject } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { ChevronDown, ChevronRight, RotateCcw, TriangleAlert } from 'lucide-react'
import Switch from '../components/ui/Switch'
import type { LoadoutProps } from './Loadouts'
import { inSettings } from './builtinHome'
import { Num, SwapText } from './motion'
import { savedItem } from './storageCarryOver'
import { setView } from './loadoutStore'
import { ClapperboardIcon, ShieldHalfIcon, TrophyIcon, type BuiltinIconComponent } from './PixelIcon'
import { openSettings } from './showInLibrary'
import { directMatch } from './smartSearch'
import { cue } from './sounds'
import { stretchModsWanted } from './StretchSetting'

export type Builtin = { id: string; on: boolean; current: boolean; active: boolean; builtAt?: number; summary?: string; error?: string; path: string; size: number
  ready?: boolean; gameChanged?: boolean; buildSeconds?: number | null
  gaveUp?: boolean
  /** Off, but its file is still in this mods folder: it was turned off while another install was in use */
  leftOn?: boolean
  /** In the game but partly built: these many game files the last patch changed wait for its USMAP (xtra_builtins.rs) */
  partial?: number }

// icon: a pixel-grid drawing (PixelIcon.tsx), sharp at any display scale. A new built-in adds its drawing there
const ABOUT: Record<string, { name: string; what: string; icon: BuiltinIconComponent }> = {
  'skip-intro-movies': { name: 'Skip startup logos', what: 'The game opens faster, without the Marvel, NetEase, and Unreal Engine logo videos that play each time it starts', icon: ClapperboardIcon },
  'attack-or-defend': { name: 'Attack or defend', what: 'Your objective reads ATTACK or DEFEND at every step, on maps where one team attacks', icon: ShieldHalfIcon },
  'full-color-mvps': { name: 'Mod compatible MVPs', what: 'Modded skins keep their real colors in MVP scenes, without the flashes, color filters, and end overlay', icon: TrophyIcon },
  'stretched-hud': { name: 'Stretched resolution HUD', what: 'Fits the HUD and menus to stretched resolution', icon: ClapperboardIcon },
  'stretched-view': { name: 'Wider people', what: 'Makes people wider in stretched resolution, with less view at the sides', icon: ClapperboardIcon },
}
/** Their choices sit under Stretched resolution in Settings, so no list of built-ins shows them. */
export const STRETCH_HUD = 'stretched-hud'
export const STRETCH_VIEW = 'stretched-view'
const ofStretch = (id: string) => id === STRETCH_HUD || id === STRETCH_VIEW
const FOLD_KEY = 'repakxtra.builtins.folded'
export const BLOCKED = 'Close Marvel Rivals to change built-in mods'

// one store for every remount: the list, which ones are building, and the switch each was last set to
let list: Builtin[] = []
let busy = new Set<string>()
let building = new Set<string>() // the busy ones that really build: the rest only move files
const wanted = new Map<string, boolean>()
const changing = new Map<string, number>() // how many switches of each still run
const listeners = new Set<() => void>()
const shown = () => ({ list: list.filter(b => !ofStretch(b.id)), stretch: list.filter(b => ofStretch(b.id)) })
let snap = { ...shown(), busy, building }
const emit = () => { snap = { ...shown(), busy, building }; listeners.forEach(l => l()) }
const subscribe = (l: () => void) => { listeners.add(l); return () => { listeners.delete(l) } }
const useStore = () => useSyncExternalStore(subscribe, () => snap)
/** The built-ins and which are building, for the Library's rows. */
export const useBuiltins = useStore
export const loadBuiltins = () => load()
export const stretchHudOn = () => snap.stretch.some(b => b.id === STRETCH_HUD && b.on)
export const stretchBusy = () => [...snap.busy].some(ofStretch)
/** Resolves once every built-in that is on fits this game version and none is building or moving files: Rivals reads its mods only as it starts. */
async function builtinsSettled() {
  await settleNow()
  if (!list.length || Object.values(stretchModsWanted()).some(Boolean) || list.some(b => b.on || b.leftOn) || busy.size) {
    await load() // the game may have updated since the list was read
    await settleNow()
    if (list.some(needsRefresh)) await refreshBuiltins()
  }
  await idle(() => busy.size > 0)
}
const idle = (going: () => boolean) => new Promise<void>(done => {
  if (!going()) { done(); return }
  const off = subscribe(() => { if (!going()) { off(); done() } })
})

let goNow: (() => void) | null = null
/** Ends the wait of settledForLaunch: Rivals starts without the built-ins that are not ready. */
export const launchAnyway = () => goNow?.()
/** Before Rivals starts: waits for the built-ins, or until launchAnyway. onWait runs once there is something to wait for. launch_game itself leaves out the ones still out of date. */
export async function settledForLaunch(onWait: () => void) {
  const pending = () => busy.size > 0 || list.some(needsRefresh)
  let told = false
  const tell = () => { if (!told && pending()) { told = true; onWait() } }
  const off = subscribe(tell)
  try {
    const anyway = new Promise<void>(r => { goNow = r })
    const ready = builtinsSettled()
    tell()
    await Promise.race([ready, anyway])
  } finally { off(); goNow = null }
}
/** What Launch waits for. Pure. */
export const waitingFor = (ids: string[]) => ids.length === 1 ? `Building ${ABOUT[ids[0]!]?.name ?? 'a built-in mod'}` : ids.length ? `Building ${ids.length} built-in mods` : 'Finishing built-in mods'
/** Started in the same step, so it counts as busy at once: a check still asking whether Rivals runs then finds nothing left to do. */
function settleNow() {
  const need = stretchModsWanted()
  for (const b of snap.stretch) if (!snap.busy.has(b.id) && (b.on !== need[b.id] || needsRefresh(b))) void change(b.id, { on: need[b.id] })
  return idle(stretchBusy)
}
export const builtinAbout = (id: string) => ABOUT[id]
/** Its icon where a mod row shows its hero (the Library's rows). */
export function BuiltinIcon({ id }: { id: string }) {
  const Icon = ABOUT[id]?.icon ?? ClapperboardIcon
  const b = useStore().list.find(x => x.id === id)
  // blue on the same terms as its Loadouts screen icon (.bi-item.is-on): a working build, else the quiet gray
  const on = Boolean(b && (b.active || (b.current && b.on)))
  return <span className={`mod-hero-icon-inline builtin-icon${on ? ' is-on' : ''}`} aria-hidden="true"><Icon size={16} /></span>
}
/** Turns one on or off (the Library's switch). */
export const toggleBuiltin = (id: string, on: boolean, alert: LoadoutProps['alert']) => change(id, { on }, alert)

/** What a built-in's switch shows, also while a change to it still runs. */
export const switchedOn = (b: Builtin) => wanted.get(b.id) ?? b.on
/** The built-in a Library search names, which is a switch in Settings instead. */
export const builtinNamed = (query: string) => query.trim() ? snap.list.find(b => inSettings(b.id) && directMatch(ABOUT[b.id]!.name, query))?.id : undefined

let reveal: string | null = null
/** Opens the place a built-in is switched, with its row in view. */
export function revealBuiltin(id: string) {
  reveal = id
  if (inSettings(id)) openSettings('general')
  else setView('home')
  emit()
}
/** The row to point at, taken once by the place that lists it. */
export function useRevealed(list: Builtin[], onReveal?: () => void) {
  const { busy } = useStore()
  const [revealed, setRevealed] = useState<string | null>(null)
  useEffect(() => {
    if (!list.some(b => b.id === reveal)) return
    setRevealed(reveal); reveal = null
    onReveal?.()
  }, [list, busy])
  useEffect(() => {
    if (!revealed) return
    const t = setTimeout(() => setRevealed(null), 2000)
    return () => clearTimeout(t)
  }, [revealed])
  return revealed
}
/** Scrolls to the row and lights it once. */
export function useFlash(item: RefObject<HTMLElement | null>, revealed: boolean, block: ScrollLogicalPosition) {
  useEffect(() => {
    if (!revealed) return
    const el = item.current
    el?.classList.add('is-flash')
    // after the section or window has opened, so the row lands where it stays
    const t = setTimeout(() => el?.scrollIntoView({ block, behavior: document.documentElement.dataset.motion === 'off' ? 'auto' : 'smooth' }), 300)
    const u = setTimeout(() => el?.classList.remove('is-flash'), 1600)
    return () => { clearTimeout(t); clearTimeout(u) }
  }, [revealed])
}
const load = () => invoke<Builtin[]>('xtra_builtins_list').then(async v => { list = v.filter(b => Boolean(ABOUT[b.id])); emit(); await sayNotice() }).catch(e => console.warn('[builtins]', e))
let notify: LoadoutProps['alert'] | null = null
/** Says once that the saved settings were damaged (xtra_builtins.rs NOTICE). */
async function sayNotice() {
  const text = notify && await invoke<string | null>('xtra_builtins_notice')
  if (text) notify?.warning('Built-in mods repaired', text, { keep: true })
}

/** Puts the stretched resolution mods in step with their settings when a switch could not (Rivals or Repak X held their files). */
export async function settleStretch() {
  const due = () => { const need = stretchModsWanted(); return snap.stretch.filter(b => !snap.busy.has(b.id) && b.on !== need[b.id]) }
  if (!due().length || await invoke<boolean>('check_game_running').catch(() => false)) return
  await Promise.all(due().map(b => change(b.id, { on: !b.on })))
}

/** On but stale, and not given up for this run (its card's Try again has that one), or off with its file still in this install. */
const needsRefresh = (b: Pick<Builtin, 'on' | 'current' | 'gaveUp' | 'leftOn'>) => Boolean(b.leftOn) || (b.on && !b.current && !b.gaveUp)
let running: Promise<void> | null = null, again = false
/** One check at a time: asked for while one runs, it looks once more after it. */
export function refreshBuiltins() {
  if (running) { again = true; return running }
  const run = async () => {
    try { do { again = false; await refreshOnce() } while (again) } finally { running = null }
  }
  running = run()
  return running
}
/** rebuilds the on-but-stale ones after a game update or a switch to another install, skipped while the game runs since its files are locked */
async function refreshOnce() {
  await load()
  await settleStretch()
  const due = list.filter(needsRefresh), stale = due.map(b => b.id)
  if (!stale.length || await invoke<boolean>('check_game_running').catch(() => false)) return
  // with any switch made while the game was checked
  busy = new Set([...busy, ...stale]); building = new Set([...building, ...due.filter(b => b.on).map(b => b.id)]); emit()
  try { list = (await invoke<Builtin[]>('xtra_builtins_refresh')).filter(b => Boolean(ABOUT[b.id])) } catch (e) { console.warn('[builtins] refresh', e) }
  // a switch made meanwhile is still going, and Launch waits on it
  busy = new Set([...busy].filter(id => changing.has(id))); building = new Set([...building].filter(id => changing.has(id))); emit()
}

let watching = false
/** checked at start, on focus, when the game's own files changed (xtra_game_watch.rs), and once the game closes */
export function watchBuiltins(alert: LoadoutProps['alert']) {
  notify = alert
  void refreshBuiltins()
  if (watching) return
  watching = true
  window.addEventListener('focus', () => { void refreshBuiltins() })
  void listen('game_files_changed', () => { void refreshBuiltins() })
  // Project Galacta put in or turned on makes one stale. Not for a leftOn one: a switch-off that keeps failing moves files, and so would ask again
  void listen('mods_dir_changed', () => { void load().then(() => { if (list.some(b => !b.leftOn && needsRefresh(b))) void refreshBuiltins() }) })
}

/** Turning it on builds only when no build for this game is kept: otherwise the switch just moves files. Pure. */
export const buildsOnSwitch = (b: Pick<Builtin, 'ready' | 'current'> | undefined, on?: boolean) => on === true && !b?.ready && !b?.current

async function change(id: string, args: { on?: boolean }, alert?: LoadoutProps['alert']) {
  if (args.on !== undefined) wanted.set(id, args.on)
  changing.set(id, (changing.get(id) ?? 0) + 1)
  busy = new Set(busy).add(id)
  if (buildsOnSwitch(list.find(b => b.id === id), args.on)) building = new Set(building).add(id)
  emit()
  const name = ABOUT[id].name
  try {
    const before = list.find(b => b.id === id)?.builtAt
    list = (await invoke<Builtin[]>('xtra_builtins_set', { id, ...args })).filter(b => Boolean(ABOUT[b.id]))
    const after = list.find(b => b.id === id)
    // the done chime only when a build ran: putting kept files back is a plain switch, its click is the sound
    if (after?.current && after.on && after.builtAt !== before) cue('success')
  } catch (e) {
    await load() // a build error is saved on the built-in and shown on its row, anything else (Repak X open) is a toast
    if (list.find(b => b.id === id)?.error !== String(e)) alert?.error(`${name} not changed`, String(e))
  }
  const left = (changing.get(id) ?? 1) - 1
  if (left > 0) { changing.set(id, left); return } // a newer switch of it still runs, and frees it
  changing.delete(id)
  wanted.delete(id)
  busy = new Set([...busy].filter(x => x !== id)); building = new Set([...building].filter(x => x !== id)); emit()
}

const units = (n: number, word: string) => `${n} ${word}${n === 1 ? '' : 's'} ago`
const ago = (secs?: number) => {
  if (!secs) return ''
  const d = Date.now() / 1000 - secs
  return d < 90 ? 'just now' : d < 5400 ? units(Math.round(d / 60), 'minute') : d < 129600 ? units(Math.round(d / 3600), 'hour') : units(Math.round(d / 86400), 'day')
}

/** A mappings error clears itself once new mappings are out (checked at every start): no Try again for it. Pure. */
export const retryable = (error?: string) => Boolean(error) && !error!.startsWith('Not active yet.')

/** A partly built one's line: what is missing in the game, and that it completes by itself. */
export const partialText = (n: number) =>
  `In the game, but ${n === 1 ? '1 file' : `${n} files`} the last patch changed ${n === 1 ? 'is' : 'are'} left as the game ships ${n === 1 ? 'it' : 'them'} until the new game mappings are out. Then it completes by itself`

export function builtinReadiness(b: Pick<Builtin, 'ready' | 'gameChanged' | 'buildSeconds'>) {
  if (b.ready) return 'Ready'
  if (b.gameChanged) return 'Out of date, rebuilds after the game update'
  const secs = b.buildSeconds
  if (secs == null || !Number.isFinite(secs) || secs < 0) return 'Builds on first use'
  return `Last build took ${secs < 1 ? 'under 1 s' : secs < 60 ? `${secs} s` : `${Math.round(secs / 60)} min`}`
}

if (import.meta.env.DEV) {
  console.assert(builtinReadiness({ buildSeconds: 4 }) === 'Last build took 4 s', 'short builds use measured seconds')
  console.assert([null, undefined, -1, NaN].every(buildSeconds => builtinReadiness({ buildSeconds }) === 'Builds on first use'), 'unknown times stay hidden')
}

function status(b: Builtin, building: boolean) {
  if (building) return b.active ? 'Rebuilding from your game files. The last build stays in use' : 'Building from your game files. Not in the game yet'
  if (!b.on) return builtinReadiness(b)
  if (b.error) return b.active ? `${b.error}. The last build is still in use` : retryable(b.error) ? `${b.error}. Not in the game` : b.error
  if (b.current && b.partial) return partialText(b.partial)
  if (b.current) return [b.summary ?? 'Up to date', b.builtAt ? `Built ${ago(b.builtAt)} for this game version` : ''].filter(Boolean).join('. ')
  return b.gameChanged ? builtinReadiness(b) : 'Waiting to rebuild for this game version'
}

/** Where one stands, as words: which part of them warns, and whether a plain switch takes long enough to say so. */
export function useBuiltinStatus(b: Builtin, busy: boolean, building: boolean) {
  // a switch that only moves files says nothing, unless it takes long enough to look stuck
  const [slow, setSlow] = useState(false)
  useEffect(() => {
    if (!busy || building) return
    // oxlint-disable-next-line no-restricted-globals -- a real delay: a quick switch never flashes a status line
    const t = setTimeout(() => setSlow(true), 300)
    return () => { clearTimeout(t); setSlow(false) }
  }, [busy, building])
  // a build not in the game yet warns too, like an error
  const warn = !slow && (building ? !b.active : b.on && Boolean(b.error)) // building a first time: b.on is still false
  const text = slow ? (switchedOn(b) ? 'Turning on' : 'Turning off') : status(b, building)
  return { text, warn, slow }
}
export function BuiltinStatus({ text, warn, building }: { text: string; warn: boolean; building: boolean }) {
  // the warning (icon and amber) is the "Not in the game" part, after what is happening. Other errors warn whole
  const cut = warn ? Math.max(0, text.indexOf('Not in the game')) : text.length
  const lead = text.slice(0, cut).trim()
  return <span className={`bi-status${warn ? ' is-warn' : ''}`} title={text} aria-live="polite">
    {lead && (building ? <span className="t-shimmer"><SwapText text={lead} /></span> : <SwapText text={lead} />)}
    {warn && <span className="bi-warn"><TriangleAlert size={13} aria-hidden="true" />{text.slice(cut)}</span>}
  </span>
}
export const PartlyBuilt = ({ b }: { b: Builtin }) => b.current && b.partial ? <span className="bi-partial" tabIndex={0} title={`${partialText(b.partial)}. ${b.summary ?? ''}`}>Partly built</span> : null
export const TryAgain = ({ b, blocked, alert }: { b: Builtin; blocked: boolean; alert: LoadoutProps['alert'] }) =>
  <button type="button" className="lo-text-btn" disabled={blocked} onClick={() => change(b.id, { on: true }, alert)}
    title={blocked ? BLOCKED : 'Build it again'}><RotateCcw size={13} /> Try again</button>

function Row({ b, busy, building, blocked, alert, revealed }: { b: Builtin; busy: boolean; building: boolean; blocked: boolean; alert: LoadoutProps['alert']; revealed: boolean }) {
  const about = ABOUT[b.id]
  const item = useRef<HTMLLIElement>(null)
  const { text, warn } = useBuiltinStatus(b, busy, building)
  useFlash(item, revealed, 'start')
  const Icon = about.icon
  return (
    <li ref={item} className={`bi-item${b.active || (b.current && b.on) ? ' is-on' : ''}`}>
      <div className="bi-row">
        <span className="bi-icon" aria-hidden="true"><Icon size={20} /></span>
        <div className="bi-text">
          <span className="bi-name">{about.name}<PartlyBuilt b={b} /></span>
          {!b.on && !building && <span className="bi-status" title={about.what}><span>{about.what}</span></span>}
          <BuiltinStatus text={text} warn={warn} building={building} />
        </div>
        {warn && !building && retryable(b.error) && <TryAgain b={b} blocked={blocked} alert={alert} />}
        <Switch size="sm" checked={switchedOn(b)} isDisabled={blocked} disabled={busy || blocked /* busy is not locked: it keeps its slide and full color */} onChange={on => change(b.id, { on }, alert)}
          aria-label={about.name} title={blocked ? BLOCKED : about.what} />
      </div>
    </li>
  )
}

// memo: Loadouts redraws on every move of a card drag, and this section has nothing to do with it
export default memo(function BuiltinMods({ blocked, alert }: { blocked: boolean; alert: LoadoutProps['alert'] }) {
  const { list: all, busy, building } = useStore()
  const list = all.filter(b => !inSettings(b.id))
  const foldKey = FOLD_KEY
  const [folded, setFolded] = useState(() => savedItem(foldKey) === '1')
  const revealed = useRevealed(list, () => setFolded(false))
  useEffect(() => { if (!all.length) load() }, [all.length])
  if (!list.length) return null
  const ready = list.filter(b => b.on && (b.active || b.current)).length
  const fold = () => { localStorage.setItem(foldKey, folded ? '0' : '1'); setFolded(!folded) }
  return (
    <section className={`bi-section${folded ? ' is-folded' : ''}`} aria-label="Built-in mods">
      <div className="lo-group-head">
        <button type="button" className="lo-icon lo-group-fold" aria-expanded={!folded} onClick={fold}
          aria-label={folded ? 'Show Built-in' : 'Collapse Built-in'} title={folded ? 'Show the built-in mods' : 'Collapse'}>
          {folded ? <ChevronRight size={15} /> : <ChevronDown size={15} />}
        </button>
        <span className="lo-group-name" role="heading" aria-level={3} onClick={fold}>Built-in</span>
        <span className="lo-group-count" title={`${ready} of ${list.length} working`}><Num id="bi-on" value={`${ready}/${list.length}`} /></span>
        <span className="bi-sub">Made from your game files and rebuilt after game updates. Also in the Library, not part of loadouts</span>
      </div>
      <div className="t-acc-panel" data-open={!folded} ref={el => el?.toggleAttribute('inert', folded)}>
        <div className="t-acc-panel-inner">
          <ul className="mod-rows bi-rows">
            {list.map(b => <Row key={b.id} b={b} busy={busy.has(b.id)} building={building.has(b.id)} blocked={blocked} alert={alert} revealed={revealed === b.id} />)}
          </ul>
        </div>
      </div>
    </section>
  )
})

if (import.meta.env.DEV) {
  console.assert(!retryable('Not active yet. The game updated and repakxtra waits for the support files for it. It checks for them at every start') && retryable('Could not write the packages') && !retryable(undefined), 'no Try again while waiting for support files')
  console.assert(Object.values(ABOUT).every(a => !/[;\u2014]/.test(a.what)), 'no semicolons or em dashes')
  const kept: Builtin = { id: 'skip-intro-movies', on: false, current: true, ready: true, active: false, path: '', size: 0 }
  console.assert(!/Building|Rebuilding/.test(status(kept, buildsOnSwitch(kept, true))) && !/Building|Rebuilding/.test(status({ ...kept, on: true }, buildsOnSwitch(kept, false))),
    'a ready, current built-in switched on or off says no Building line')
  console.assert(buildsOnSwitch({ ready: false, current: false }, true) && /Building/.test(status({ ...kept, ready: false, current: false }, true)) && !buildsOnSwitch(undefined, false),
    'a first turn on builds and says so, turning off never builds')
  console.assert(waitingFor(['full-color-mvps']) === 'Building Mod compatible MVPs' && waitingFor(['a', 'b', 'c']) === 'Building 3 built-in mods' && waitingFor([]) === 'Finishing built-in mods', 'Launch says what it waits for')
  console.assert(needsRefresh({ on: false, current: false, leftOn: true }) && !needsRefresh({ on: false, current: false }) && needsRefresh({ on: true, current: false }) && !needsRefresh({ on: true, current: false, gaveUp: true }),
    'one left on in another install is refreshed there too, a plain off one is not')
}
