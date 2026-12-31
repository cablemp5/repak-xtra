// repakxtra: the Mod Updater. One button updates every mod that needs it, and the list under it updates any single mod
import { memo, useCallback, useEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { emit, emitTo, listen } from '@tauri-apps/api/event'
import { AlertTriangle, ArrowLeft, Eye, Check, ChevronRight, Copy, Search, Settings, X } from 'lucide-react'
import { ProgressBar } from '../GlideFill'
import { cue } from '../sounds'
import { DEFAULT_FILTER, parseWords, readFilter, resetFilter, writeFilter, type ColorFilter } from './filter'
import { canonKey, flippedPath } from '../loadoutIdentity'
import { GAME_RUNNING, modsBlocked } from '../keepOne'
import { flipMods, modKey, nameKey, renameModKey, useView } from '../loadoutStore'
import { renameSource } from '../nexusSource'
import Checkbox from '../../components/ui/Checkbox'
import { openSettings } from '../showInLibrary'
import { FIXED_EVENT, PROGRESS_EVENT, STOP_EVENT, onHandoff, onReport, takeHandoff, takeReport, updaterInFront, utocOf, type Fixed, type Progress } from './handoff'
import { WAITS, cantText, patchDay, plural, progressText } from './updaterText'
import { canRetry, failText } from './failureText'
import { KEEP_ENCRYPTED, KEEP_NAME, ORIGINALS, REPAIR_POLICY, SAFE_OFF, claimRun, readKeepEncrypted, newRunToken, onRunChange, readNaming, readOriginals, readRepairPolicy, readSafety, releaseRun, retireUnsafe, runLock, setUpdateActive, type Naming, type Originals, type RepairPolicy, type RunLock, type Safety } from './prefs'
import { NEVER_TOUCH, compareMappingBuild, leftOut, neverStates, STEPS, failedNext, fixVfxMod, neverTouched, readAhead, readAheadDone, refusal, repairOutcome, runsAhead, type AssetKind, type FixOptions, type VfxReport } from './pipeline'
import { live as dismissals, noticeKey as norm, reasonHash } from '../updateDismiss'
import { actionNeeds, addRows, dismissedKeys, keepAsked, moveModRow, riskyRowVerdicts, sameFiles, shownNeeds } from './queue'
import { endUpdate, ENCRYPTED, onItsWay as updateOnItsWay, startUpdates, SCAN_FINDINGS, VERDICTS_CHANGED, VERDICTS_RESCAN, isUnsupported, keptVerdict, mappingsChanged, rescanForced, resumeScan, skipsUpdater, useBrokenVersion, verdictsChanged } from '../brokenMods'
import { HeroFilter, heroOfName } from '../heroFilter'
import { heroMatches } from '../heroAliases'
import ModRowsSkeleton from '../ModRowsSkeleton'
import { opKind, opText, runOp } from '../opDialogs'
import { SCAN_DONE, SCAN_STARTED, SCAN_QUERY, modLabel, type ScanStep } from '../scanProgress'
import './vfx.css'
import { modStem } from '../loadoutIdentity'

type Status = 'waiting' | 'running' | 'fixed' | 'nothing' | 'failed' | 'cancelled' | 'mappings' | 'refused'
type Run = { status: Status; step?: number; report?: VfxReport }
/** A mod of the last run: still to do, updated, or updated with parts left on the game's own look */
type Batched = 'todo' | 'full' | 'partial'
/** Mods to update once nothing is in the way. `own`: the app's own list, where a mod dismissed since stays out. */
type Job = { keys: string[]; own: boolean; policy?: RepairPolicy }
type Mod = { path: string; utoc: string; enabled: boolean; name: string; hero?: string | null; modified?: number; niagara?: boolean; category?: string | null; materials?: boolean; ui?: boolean; markedOnly?: boolean
  /** A May crash mod the updater cannot rebuild (not a VFX or material mod), with why: Update turns it off */
  risky?: string
  /** Its files as they were at that check, so only that copy is turned off */
  checked?: string }
type ModList = { mods: Mod[]; all: PakFile[]; problems: string[] }
type PakFile = { path: string; utoc_path?: string | null; enabled: boolean; custom_name?: string | null; character_name?: string | null; modified_date?: number; category?: string | null }
type Verdict = { path: string; kind: string; reason: string; staleNiagara?: number; usmapWait?: number; offOnly?: boolean; stamp?: string; neverTouch?: boolean }
type Log = { id: number; time: string; text: string; type: string }
/** xtra_broken.rs Outcome: the last attempt that left a mod as it was, while it holds */
type Outcome = { status: string; error: string; next: string }
type Usmap = { updated: boolean; upToDate: boolean; skipped: boolean; localPath?: string | null; filename?: string | null; version?: string | null; buildNumber?: number | null; commitDate?: string | null; message: string }
type GameBuild = { updated: number; cl?: number | null }
/** xtra_usmap_diff.rs: what the newest game build on disk moved, and of that what nothing here handles yet */
type LayoutNews = { newest?: { build: number; from: number; structs: string[] } | null; notHandled: string[] }

// how long updates took on this PC, the last 12 per kind, for the time left; a separate key keeps older, slower runs out
const TIMES = 'repakxtra.vfx.times.v2'
type Times = { n: number[]; p: number[] }
const readTimes = (): Times => { try { const t = JSON.parse(localStorage.getItem(TIMES) ?? ''); return { n: Array.isArray(t.n) ? t.n : [], p: Array.isArray(t.p) ? t.p : [] } } catch { return { n: [], p: [] } } }
/** The middle run, once there are 3: one slow run (a cold cache, a busy PC) never sets the estimate alone. */
const median = (xs: number[]) => (xs.length < 3 ? undefined : [...xs].sort((a, b) => a - b)[Math.floor(xs.length / 2)])
function rememberTime(niagara: boolean, ms: number) {
  if (import.meta.env.DEV) return // the dev copy is a debug build, several times slower than the app
  const t = readTimes(), k = niagara ? 'n' : 'p'
  t[k] = [...t[k], ms].slice(-12)
  try { localStorage.setItem(TIMES, JSON.stringify(t)) } catch { /* full storage: the estimate stays as it was */ }
}
// fallback until this PC has updated any: averages from a 5-mods-per-kind release benchmark
const START = { n: 30_000, p: 12_000 }
/** One mod's expected time: its kind's median on this PC (3 runs or more), else the benchmark's. */
const expected = (t: Times, niagara?: boolean) => median(niagara ? t.n : t.p) ?? (niagara ? START.n : START.p)
const timeText = (ms: number) => (ms < 60_000 ? 'Under a minute' : `About ${plural(Math.round(ms / 60_000), 'minute')}`)
/** A mod whose only finding is that it is encrypted: decrypted at once (pipeline.ts decryptOnly), about this long. */
const DECRYPT_MS = 1000

const NAMING_NOTE: Record<Naming, string> = {
  broken: 'The update is "Lime VFX" and the original becomes "Lime VFX_BROKEN". Loadouts and tags stay on the update.',
  updated: 'The original is "Lime VFX" and the update becomes "Lime VFX_UPDATED". Loadouts move to the update.',
}
const ORIGINALS_NOTE: Record<Originals, string> = {
  off: 'It stays in your mods folder, turned off.',
  trash: 'You can restore it for 7 days.',
  keep: 'If it is on, turn it or the update off before playing.',
}
/** A rivals-depot USMAP's release, from its file name (5.3.2-3939753+++depot_marvel+S10.5_release-Marvel.usmap). */
const usmapRelease = (name?: string | null) => name?.match(/\+([^+]+?)-Marvel\.usmap$/i)?.[1]?.replace(/_/g, ' ') ?? null
const fileName = (p: string) => p.replace(/\\/g, '/').split('/').pop() ?? p
/** A folded panel's content: out of reach of Tab and screen readers (the React 18 types this app uses lack inert). */
const folded = (hidden: boolean) => (hidden ? { inert: true } : {}) as object
const usmapCl = (name?: string | null) => Number(name?.match(/-(\d{6,})\+/)?.[1]) || null
/** A mod chosen by its .utoc (Add .utoc, Send to VFX Updater): its main file (the .pak beside it unless named), named as the list names mods. */
const chosenMod = (utoc: string, path = utoc.replace(/\.utoc$/i, '.pak')): Mod =>
  ({ path, utoc, enabled: /\.pak$/i.test(path), name: fileName(utoc).replace(/\.[^.]+$/, '').replace(/(_\d+)?_P$/i, '') })
const rowKey = (m: Mod) => norm(m.path)

// A container chosen directly uses its enabled main when both copies are listed.
const fileRow = (path: string, listed: Mod[]) => {
  if (!/\.utoc$/i.test(path)) return chosenMod(utocOf(path), path)
  const copies = listed.filter(m => norm(m.utoc) === norm(path))
  return copies.find(m => m.enabled) ?? copies[0] ?? chosenMod(path)
}

/** The rows for mods sent here by path, one a mod. */
const sentRows = (paths: string[], listed: Mod[]) => addRows([], paths.map(p => fileRow(p, listed)), rowKey)

// Rebuild or decrypt each selected container once. Safety turn-offs act on individual main files.
function runGroups(keys: string[], byKey: Map<string, Mod>, quick: (key: string) => boolean) {
  const groups = new Map<string, string[]>()
  for (const key of keys) {
    const mod = byKey.get(key)!
    const target = mod.risky ? key : norm(mod.utoc)
    const group = groups.get(target)
    if (group) group.push(key)
    else groups.set(target, [key])
  }
  const jobs = new Map<string, string[]>()
  for (const group of groups.values()) {
    // A full rebuild covers a decrypt-only request too. Prefer the enabled copy for equivalent requests.
    const first = group.reduce((a, b) => {
      if (quick(a) !== quick(b)) return quick(a) ? b : a
      return !byKey.get(a)!.enabled && byKey.get(b)!.enabled ? b : a
    })
    jobs.set(first, group)
  }
  return jobs
}

const isDone = (s?: Status) => s === 'fixed' || s === 'nothing'

/** the Paks folder above the mods folder, else its parent: the extract tool only serves a folder named Paks */
function paksOf(modsDir: string) {
  const parts = modsDir.split(/(?=[\\/])/) // each piece keeps its leading slash
  const at = parts.map(p => p.replace(/^[\\/]/, '').toLowerCase()).lastIndexOf('paks')
  if (at >= 0) return parts.slice(0, at + 1).join('')
  const cut = Math.max(modsDir.lastIndexOf('/'), modsDir.lastIndexOf('\\'))
  return cut > 0 ? modsDir.slice(0, cut) : modsDir
}

const STATUS: Record<Status, string> = { waiting: 'Queued', running: 'Updating', fixed: 'Updated', nothing: 'Nothing to update', failed: 'Failed', cancelled: 'Cancelled', mappings: 'Waiting for mappings', refused: 'Not updated' }
const KIND_ORDER: AssetKind[] = ['failed', 'left', 'unreadable', 'added', 'updated', 'same', 'passed']
const KIND_LABEL: Record<AssetKind, string> = { updated: 'Rebuilt', same: 'Match the game', added: 'The mod\'s own', passed: 'Kept as they were', left: 'Left out', unreadable: 'Could not be read', failed: 'Not updated' }
/** An update that left out Niagara files made for an older game build: it works, without those effects' colors */
const isPartial = (r?: VfxReport) => r?.status === 'fixed' && (r.counts.left + r.counts.ownGame + r.counts.unreadable > 0 || r.assets.some(a => a.kind === 'failed') || Boolean(r.lost) || Boolean(r.gray))
const statusText = (r: VfxReport) => (r.turnedOff && r.status !== 'fixed' ? `${r.counts.relaid ? 'Not updated' : 'May crash'}, turned off` : r.status === 'fixed' || r.status === 'failed' || r.status === 'mappings' || r.status === 'refused' ? repairOutcome(r) : STATUS[r.status])
/** What an update that went in only in part says, on hover and in the Log */
const PARTLY = 'Some effects look like the normal game.'
const leftText = (r: VfxReport) => `Left out ${plural(r.counts.left, 'effect file')} made for an older game build, so the game uses its own and ${r.counts.left === 1 ? 'that effect shows' : 'those effects show'} their usual colors.`
/** Niagara files the update could not carry with today's USMAP: the game's own effect, for good (a partial repair). */
const ownText = (r: VfxReport) => (r.counts.ownGame ? `${plural(r.counts.ownGame, 'asset')} could not be carried, so ${r.counts.ownGame === 1 ? 'that effect shows' : 'those effects show'} the game's own colors.` : '')
const bare = (path: string) => modStem(fileName(path)).replace(/(_\d+)?_P$/i, '') // a mod's name, no priority suffix
/** A result with no rebuild behind it. */
const bareReport = (mod: { utoc: string; name: string }, status: VfxReport['status'], more: Partial<VfxReport> = {}): VfxReport => ({ mod: mod.utoc, name: mod.name, status, assets: [], warnings: [],
  counts: { updated: 0, same: 0, added: 0, passed: 0, left: 0, ownGame: 0, unreadable: 0, changes: 0, relaid: 0 }, ms: 0, steps: [], ...more })
/** A failed mod with no report this session: its kept outcome, or the _UNSUPPORTED mark an older Mod Updater gave it. */
const savedFailure = (mod: { utoc: string; name: string }, o?: Outcome) => bareReport(mod, 'failed',
  { error: o?.error || 'An older version of the Mod Updater could not update it and renamed it _UNSUPPORTED. Its name stays as it is.', strictOnly: o?.next === 'best', next: o?.next as VfxReport['next'] })

/** Where the update went, in words: the original's new name, or the update's own when it was named _UPDATED. */
function placedText(r: VfxReport) {
  const p = r.placed
  if (r.decrypted) return "Decrypted in place: the game's Season 11 check can read it now. The encrypted copy is in Settings > Recently deleted."
  if (!p) return r.output ? `Saved as ${fileName(r.output)}.` : ''
  const kept = bare(p.original)
  const where = p.trashed ? 'is in Recently deleted' : p.turnedOff ? 'is off' : 'is beside it'
  if (/_ORIGINAL$/i.test(kept)) return `Saved as ${bare(p.fixed)}. The original is off and kept as ${kept}, for a full update later.`
  return (/_BROKEN$/i.test(kept) ? `It kept the mod's name. The original, ${kept}, ${where}.` : `Saved as ${bare(p.fixed)}. The original ${where}.`)
    + (p.replaced ? ' An earlier copy is in Recently deleted.' : '')
}

/** What an update did, opened from a right-click update's Show report. */
function Report({ r, on }: { r: VfxReport; on: boolean }) {
  const [assets, setAssets] = useState(false)
  const [allWarnings, setAllWarnings] = useState(false)
  const groups = KIND_ORDER.map(k => [k, r.assets.filter(a => a.kind === k)] as const).filter(([, list]) => list.length)
  const warnings = allWarnings ? r.warnings : r.warnings.slice(0, 4)
  const warningList = r.warnings.length > 0 && <ul className="vf-warnings" aria-label="Warnings">
    {warnings.map((w, i) => <li key={i}>{w}</li>)}
    {r.warnings.length > 4 && <li className="vf-more"><button type="button" className="su-link" onClick={() => setAllWarnings(v => !v)}>{allWarnings ? 'Show fewer' : `Show all ${r.warnings.length}`}</button></li>}
  </ul>
  return (
    <div className="vf-report">
      {r.status === 'fixed'
        ? <p className="vf-note">{r.counts.updated ? `Rebuilt ${r.counts.updated.toLocaleString()} of ${plural(r.assets.length, 'asset')} with ${plural(r.counts.changes, 'edit')}. ` : ''}{r.counts.left ? `${leftText(r)} ` : ''}{ownText(r) ? `${ownText(r)} ` : ''}{placedText(r)}</p>
        : null}
      {r.status === 'mappings' && !r.turnedOff && <p className="vf-note">No replacement was installed. The original keeps its name and loadouts, and is {on ? 'on' : 'off'} as before.</p>}
      {warningList}
      {groups.length > 0 && <>
        <div className="vf-stats">
          <button type="button" className="vf-assets-toggle" aria-expanded={assets} onClick={() => setAssets(v => !v)}>
            {assets ? 'Hide' : 'Show'} {plural(r.assets.length, 'asset')} <ChevronRight size={12} className="vf-assets-caret" aria-hidden="true" />
          </button>
        </div>
        <div className="t-acc-panel" data-open={assets}>
          <div className="t-acc-panel-inner" {...folded(!assets)}>
            {assets && <div className="vf-assets">{groups.map(([k, list]) => (
              <div key={k} className="vf-group">
                <h4>{KIND_LABEL[k]} <span>{list.length.toLocaleString()}</span></h4>
                <ul>{list.map(a => <li key={a.path}><span className="vf-asset">{a.name}</span><span className="vf-detail">{a.detail}</span></li>)}</ul>
              </div>
            ))}</div>}
          </div>
        </div>
      </>}
    </div>
  )
}

/** A run's report in the page's two results: one that may crash the game and cannot be rebuilt is a fail, turned off or not */
const settled = (r: VfxReport): VfxReport => r.offError ? { ...r, status: 'failed', next: 'again', error: `Could not turn it off, so it can still crash the game: ${r.offError.replace(/[.!]?\s*$/, '.')}` }
  : r.status === 'nothing' && (r.turnedOff || r.counts.relaid > 0) ? { ...r, status: 'failed', next: 'page' } : r

/** What every row ends with: the Library's type tag */
const Type = ({ m }: { m: Mod }) => (m.category ? <span className={`mod-type-badge category-badge ${m.category.toLowerCase().replace(/\s+/g, '-')}-badge`}>{m.category}</span> : null)
/** On is bold white, off is gray: no dot */
const Name = ({ m }: { m: Mod }) => <span className={`vf-row-name${m.enabled ? '' : ' is-off'}`} title={m.enabled ? m.path : `${m.path} (off)`}>{m.name}</span>

const rowProgress = (m: Mod, step: number) => step > 0 && <div className="vf-progress">
  <ProgressBar className="vf-bar" label={`${m.name} progress`} max={STEPS.length} pct={((step - 1) / STEPS.length) * 100} />
  <p className="vf-step"><span className="t-shimmer">{STEPS[step - 1]}</span></p>
</div>

const UpdateRow = memo(function UpdateRow({ m, step, done, partial }: { m: Mod; step: number; done: boolean; partial: boolean }) {
  return <li className="mod-row vf-row" data-key={rowKey(m)}>
    <span className="vf-row-lead"><Name m={m} /></span>
    <Type m={m} />
    {done ? <span className="vf-status is-fixed" {...(partial ? { title: PARTLY, tabIndex: 0 } : {})}><Check size={14} aria-hidden="true" />Updated</span> : !step && <span className="vf-status">{STATUS.waiting}</span>}
    {rowProgress(m, step)}
  </li>
})

/** One mod with its result: one that can't be updated (its group's note says why), or a right-click update's report. The technical reason is in the Log. */
function Result({ mod, r, risky, open, busy, onAgain, onDone }: { mod: Mod; r: VfxReport; risky: boolean; open: boolean; busy: boolean; onAgain: (policy?: RepairPolicy) => void; onDone?: () => void }) {
  const retry = canRetry(r), failed = retry || r.status === 'failed' || r.status === 'refused'
  const button = (label: string, go: () => void, title?: string) => <button type="button" className="row-action" disabled={busy} title={title} aria-label={`${label}: ${mod.name}`} onClick={go}>{label}</button>
  return (
    <li className="mod-row vf-row vf-problem" data-key={rowKey(mod)}>
      <span className="vf-row-lead"><Name m={mod} />{r.palette?.length ? <span className="vf-swatch" aria-hidden="true">{r.palette.map(c => <i key={c} style={{ background: c }} />)}</span> : null}</span>
      {risky && <span className="vf-status is-risky">May crash</span>}
      <Type m={mod} />
      {retry ? button('Try again', () => onAgain())
        : r.status === 'failed' && failedNext(r) === 'best' ? button('Update the rest', () => onAgain('bestEffort'), 'Installs what could be rebuilt. The rest uses the game\'s own version.')
          : onDone && button('Close', onDone)}
      {onDone && <p className="vf-why">{failed ? failText(r).text : statusText(r)}</p>}
      {open && !failed && <Report r={r} on={mod.enabled} />}
    </li>
  )
}

/** What happened to the mods that can't be updated and what to do, said once above their rows */
function Note({ children }: { children: React.ReactNode }) {
  return (
    <p className="vf-grp-note vf-tell" role="note">
      {children}
    </p>
  )
}

/** A folding group: its name and count, its own actions at the far end, one line under it, then its rows */
function Group({ title, count, tone, open, onFold, actions, note, about, children }: {
  title: string; count: number; tone?: 'needs' | 'failed' | 'busy' | 'done'; open: boolean; onFold: () => void; actions?: React.ReactNode; note?: React.ReactNode; about?: React.ReactNode; children: React.ReactNode
}) {
  return (
    <section className={`vf-grp${tone ? ` is-${tone}` : ''}${open ? '' : ' is-folded'}`}>
      <div className="vf-grp-head">
        <h2 className="vf-grp-title">
          <button type="button" className="vf-grp-fold" aria-expanded={open} onClick={onFold}>
            <ChevronRight size={15} className="vf-grp-caret" aria-hidden="true" />
            <span className="vf-grp-name">{title}</span>
            <span className="vf-grp-count">{count}</span>
          </button>
        </h2>
        {actions && <span className="vf-selects">{actions}</span>}
      </div>
      <div className="t-acc-panel" data-open={open}><div className="t-acc-panel-inner" {...folded(!open)}>{note}{about && <p className="vf-grp-note">{about}</p>}<ul className="mod-rows vf-rows">{children}</ul></div></div>
    </section>
  )
}

/** One part of Advanced: heading, one line of purpose, then its control */
function Section({ title, state, about, children }: { title: string; state?: React.ReactNode; about?: string; children: React.ReactNode }) {
  return (
    <section className="vf-set">
      <h3>{title}{state ? <span className="vf-set-state">{state}</span> : null}</h3>
      {about && <p className="vf-set-about">{about}</p>}
      {children}
    </section>
  )
}

// Only the open Advanced section subscribes to the latest 1,000 entries.
function updaterLog() {
  let next = 0
  let entries: Log[] = []
  const listeners = new Set<() => void>()
  return {
    add(text: string, type = 'info') {
      entries = [...entries.slice(-999), { id: next++, time: new Date().toLocaleTimeString(), text, type }]
      listeners.forEach(notify => notify())
    },
    read: () => entries,
    subscribe(notify: () => void) {
      listeners.add(notify)
      return () => { listeners.delete(notify) }
    },
  }
}

const LogSection = memo(function LogSection({ log, copied, copy }: {
  log: ReturnType<typeof updaterLog>; copied: string | null; copy: (what: 'log') => void
}) {
  const logs = useSyncExternalStore(log.subscribe, log.read)
  return (
    <Section title="Log" state={logs.length ? plural(logs.length, 'line') : undefined} about="Each step of an update, newest last.">
      {logs.length > 0 && <>
        <div className="vf-log" role="log">{logs.map(l => <div key={l.id} className={`is-${l.type}`}><span>{l.time}</span> {l.text}</div>)}</div>
        <button type="button" className="row-action vf-copy-log" onClick={() => copy('log')}><Copy size={13} aria-hidden="true" /> {copied === 'log' ? 'Copied' : 'Copy log'}</button>
      </>}
    </Section>
  )
})

/** A choice of a few, the width of its words: Settings' Launcher switch. The section's text says what the picked one does. */
function Seg<T extends string>({ label, value, options, disabled, onChange }: {
  label: string; value: T; options: [T, string][]; disabled: boolean; onChange: (v: T) => void
}) {
  return (
    <div className="mod-state-filter vf-seg" role="group" aria-label={label}>
      {options.map(([v, text]) => <button key={v} type="button" aria-pressed={value === v} disabled={disabled} onClick={() => onChange(v)}>{text}</button>)}
    </div>
  )
}

/** Opens what a section holds under it */
const Unfold = ({ label, open, onClick }: { label: string; open: boolean; onClick: () => void }) => <button type="button" className="lo-text-btn vf-unfold" aria-expanded={open} onClick={onClick}>{label}<ChevronRight size={15} aria-hidden="true" /></button>

function ColorNames() {
  const [f, setF] = useState<ColorFilter>(readFilter)
  const [open, setOpen] = useState(false)
  const [text, setText] = useState({ includes: f.includes.join(', '), excludes: f.excludes.join(', ') })
  const save = (next: typeof text) => {
    setText(next)
    const filter = { includes: parseWords(next.includes), excludes: parseWords(next.excludes) }
    setF(filter)
    writeFilter(filter)
  }
  const reset = () => { resetFilter(); setF(DEFAULT_FILTER); setText({ includes: DEFAULT_FILTER.includes.join(', '), excludes: DEFAULT_FILTER.excludes.join(', ') }) }
  const custom = JSON.stringify(f) !== JSON.stringify(DEFAULT_FILTER)
  return (
    <Section title="Colors to keep" about={`Only for a mod that loses its own colors. ${custom ? 'The names you chose are kept.' : 'Common color names, such as GlowColor, are kept already.'}`}>
      <Unfold label="Add a color name" open={open} onClick={() => setOpen(!open)} />
      {open && <div className="vf-moved">
        <p>These are the names of colors in blueprints and data tables. The defaults suit almost every mod, and a wrong name can leave a mod's colors out of its update. Separate words with commas. Case does not matter.</p>
        <div className="vf-names">
          <label>Keep names containing<input value={text.includes} onChange={e => save({ ...text, includes: e.target.value })} spellCheck={false} /></label>
          <label>Never keep names containing<input value={text.excludes} onChange={e => save({ ...text, excludes: e.target.value })} spellCheck={false} /></label>
          {custom && <button type="button" className="su-link" onClick={reset}>Reset to defaults</button>}
        </div>
      </div>}
    </Section>
  )
}

export function VfxUpdaterPanel() {
  const [mods, setMods] = useState<Mod[] | null>(null)
  const [needs, setNeeds] = useState<Map<string, string>>(new Map()) // a mod's main file (norm) -> why it needs an update
  // the same facts for what a run does (Safety's turn-off, decrypt only), every one whatever the user dismissed (queue.ts)
  const [actNeeds, setActNeeds] = useState<Map<string, string>>(new Map())
  const [repairPolicy, setRepairPolicy] = useState(readRepairPolicy)
  // a mod's main file (norm) -> the last attempt that left it as it was (Failed), kept through restarts (xtra_broken.rs)
  const [saved, setSaved] = useState<Map<string, Outcome>>(new Map())
  const savedRef = useRef(saved)
  savedRef.current = saved
  // a mod's .utoc (norm) -> files it rebuilds that a patch newer than the USMAP changed: it waits for that patch's USMAP
  const [waits, setWaits] = useState<Map<string, number>>(new Map())
  const waitsRef = useRef(waits)
  waitsRef.current = waits
  const [runs, setRuns] = useState<Record<string, Run>>({}) // by norm(path)
  const [open, setOpen] = useState<Set<string>>(new Set()) // the reports the user asked to see
  const openRef = useRef(open)
  openRef.current = open
  const [paks, setPaks] = useState<string | null>() // undefined until read
  const [build, setBuild] = useState<GameBuild | null>(null)
  const [usmap, setUsmap] = useState<string | null>(null)
  const usmapRef = useRef(usmap)
  const selection = useRef(0)
  usmapRef.current = usmap
  const [usmapInfo, setUsmapInfo] = useState<Usmap | null>(null)
  const [usmapOk, setUsmapOk] = useState<boolean | null>(null)
  const [checking, setChecking] = useState(true)
  const [naming, setNaming] = useState<Naming>(readNaming)
  const [originals, setOriginals] = useState<Originals>(readOriginals)
  const [safety, setSafety] = useState<Safety>(readSafety)
  const [keepEncrypted, setKeepEncrypted] = useState(readKeepEncrypted)
  const safeOff = safety !== 'on'
  const [moved, setMoved] = useState<LayoutNews | null>(null)
  useEffect(() => { void invoke<LayoutNews>('xtra_layout_moves').then(setMoved, () => {}) }, [usmapInfo])
  const keepName = naming === 'broken'
  const [advanced, setAdvanced] = useState(false)
  const [q, setQ] = useState('')
  const [hero, setHero] = useState('')
  const [flipped, setFlipped] = useState<Set<string>>(new Set()) // groups folded or opened by hand, against how they start
  const [ticks, setTicks] = useState<Map<string, boolean>>(new Map()) // ticks set by hand, else every mod that needs an update is ticked
  const [busy, setBusy] = useState(false)
  // the Library's mod checks (brokenMods.ts, the header's Scanning mods): Check starts them, this follows their progress
  const [scan, setScan] = useState<string | null>(null)
  const scanning = useRef(false)
  const scanVersion = useRef(0)
  const [incomplete, setIncomplete] = useState(false)
  const startScan = () => {
    scanVersion.current++
    scanning.current = true
    setScan('')
  }
  useEffect(() => {
    const step = listen<ScanStep>('mod-scan-progress', e => { if (scanning.current) setScan(modLabel(e.payload.path)) })
    const started = listen(SCAN_STARTED, startScan)
    const findings = listen<Verdict[]>(SCAN_FINDINGS, ({ payload }) => {
      if (!scanning.current) return
      const saved = dismissals.read()
      setNeeds(shownNeeds(payload, saved, norm))
      setActNeeds(actionNeeds(payload, saved, norm))
    })
    const done = listen<boolean>(SCAN_DONE, ({ payload }) => {
      if (!scanning.current && payload) return
      scanning.current = false
      setIncomplete(!payload)
      setListedAt(-1)
      setScan(null)
      setReload(r => r + 1)
    })
    void Promise.all([started, done, findings]).then(() => emitTo('main', SCAN_QUERY)).catch(() => {})
    return () => { for (const un of [step, started, done, findings]) void un.then(f => f()) }
  }, [])
  const [cancelling, setCancelling] = useState(false)
  const [showMoved, setShowMoved] = useState(false)
  const [log] = useState(updaterLog)
  const [copied, setCopied] = useState<string | null>(null)
  const [reload, setReload] = useState(0)
  const [listedAt, setListedAt] = useState(-1)
  const library = useRef<PakFile[]>([])
  const tryAgain = () => { cue('select'); setNow(n => (n?.phase === 'blocked' ? null : n)); setReload(n => n + 1) }
  // a newer USMAP can let waiting mods update, so the list is read again; not on the first, which the first read already uses
  const lastUsmap = useRef<string | null>(null)
  useEffect(() => {
    if (lastUsmap.current && usmap && usmap !== lastUsmap.current) { setReload(n => n + 1); void verdictsChanged() } // the Library's Waiting for mappings too
    lastUsmap.current = usmap
  }, [usmap])
  // the main window's checks found new mappings or changed a verdict: the list and the USMAP in use are read again
  useEffect(() => {
    // the USMAP in use follows at once, a run in progress too (its next mod reads it); the list waits for the run's end
    const again = () => {
      const before = selection.current
      void invoke<{ usmapPath?: string | null }>('vfx_get_settings').then(s => { if (before === selection.current && s?.usmapPath) setUsmap(s.usmapPath) }).catch(() => {})
      setReload(n => n + 1)
    }
    // VERDICTS_RESCAN: the main window's USMAP watch downloaded new mappings (usmapWatch.ts)
    const uns = [listen(VERDICTS_CHANGED, again), listen<string[] | 'mappings' | null>(VERDICTS_RESCAN, e => { if (e.payload === 'mappings' || !e.payload?.length) again() })]
    return () => { uns.forEach(un => void un.then(f => f())) }
  }, [])
  const [loadError, setLoadError] = useState<string | null>(null) // the mods folder could not be read (the last list stays)
  const [scanProblems, setScanProblems] = useState<string[]>([]) // folders or mods the last read could not open
  const [held, setHeld] = useState<RunLock | null>(null) // who holds the run lock (prefs.ts), this window or another
  const myToken = useRef<string | null>(null) // this window's run, while it holds the lock
  const busyRef = useRef(false)
  const [checkError, setCheckError] = useState(false) // which mods need an update could not be checked
  const [, bump] = useState(0)
  const cancel = useRef(false)
  const handed = useRef<{ paths: string[]; start: boolean; banner?: boolean }[]>([]) // mods the main window sent, taken once the list is in
  const [job, setJob] = useState<Job | null>(null) // the next run, started as soon as nothing is in the way
  const [holding, setHolding] = useState(false) // a run is asking whether it can start (the game may be open)
  const [chosen, setChosen] = useState<string[] | null>(null) // mods the user sent or added: Update takes these alone
  const [now, setNow] = useState<Progress | null>(null)
  // the page and the banner on the other pages show the same run
  const publish = (p: Progress) => { setNow(p.phase === 'idle' ? null : p); void emitTo('main', PROGRESS_EVENT, p).catch(() => {}) }
  useEffect(() => {
    if (now?.phase !== 'done') return
    // oxlint-disable-next-line no-restricted-globals -- a real delay: the finished line is read, then the page is at rest again
    const t = setTimeout(() => setNow(null), 3500)
    return () => clearTimeout(t)
  }, [now])
  const active = busy || holding || job !== null || now?.phase === 'starting'
  useEffect(() => { setUpdateActive(active); return () => setUpdateActive(false) }, [active])
  const runsRef = useRef(runs)
  runsRef.current = runs
  const modsRef = useRef(mods)
  modsRef.current = mods
  // mods the list does not show (another type, or outside the mods folder), chosen by their .utoc: kept through reloads
  const [added, setAdded] = useState<Mod[]>([])
  const addedRef = useRef(added)
  const verdictsRef = useRef<Verdict[]>([]) // the last load's verdicts, every one (dismissed too)
  addedRef.current = added

  const addLog = log.add
  const [turning, setTurning] = useState(false)
  const [offError, setOffError] = useState<string | null>(null)
  const [atRisk, setAtRisk] = useState<Set<string>>(new Set()) // mods a check said may crash the game, kept after a failed update takes the flag away
  const [batch, setBatch] = useState<Map<string, Batched>>(new Map()) // the last run's mods: they keep their place while it works
  const patch = (key: string, p: Partial<Run>) => setRuns(r => ({ ...r, [key]: { ...(r[key] ?? { status: 'waiting' }), ...p } }))
  const dismissedNow = () => dismissedKeys(verdictsRef.current, dismissals.read())
  // where the game is, its build, and the saved choices, read again when the page shows: it stays mounted while they change elsewhere
  const onScreen = useView() === 'updater'
  const [scanMenu, setScanMenu] = useState(false)
  useEffect(() => { if (!onScreen) { setAdvanced(false); setScanMenu(false); setNow(n => (n?.phase === 'failed' ? null : n)) } }, [onScreen]) // the page opens on its mods, a reason already read is gone
  useEffect(() => {
    if (busy) return
    let live = true
    setRepairPolicy(readRepairPolicy()); setNaming(readNaming()); setOriginals(readOriginals()); setSafety(readSafety()); setKeepEncrypted(readKeepEncrypted())
    invoke<string | null>('get_game_path').then(dir => {
      if (live) setPaks(dir ? paksOf(dir) : null)
    }).catch(() => { if (live) setPaks(p => p ?? null) })
    invoke<GameBuild>('xtra_game_build').then(b => { if (live) setBuild(b) }).catch(() => {})
    return () => { live = false }
  }, [onScreen, busy, reload])

  // the USMAP, checked against rivals-depot once, quietly
  useEffect(() => {
    const before = selection.current
    const set = invoke<{ usmapPath?: string | null }>('vfx_get_settings').then(s => { if (before === selection.current && s?.usmapPath) setUsmap(s.usmapPath) }).catch(() => {})
    const check = invoke<Usmap>('vfx_check_usmap_update', { force: false })
      .then(r => {
        if (before !== selection.current) return
        setUsmapInfo(r)
        if (r.localPath && !r.skipped) {
          const changed = r.updated || r.localPath !== usmapRef.current
          setUsmap(r.localPath)
          if (changed) void mappingsChanged()
        }
      })
      .catch(e => addLog(`USMAP check failed: ${e}`, 'warning'))
    void Promise.all([set, check]).then(() => setChecking(false)) // both: until then a missing file is not known to be missing
  }, [addLog])

  // the game's file index loads while the list is read, so the first mod does not wait for it (xtra_vfx.rs xtra_vfx_warm)
  useEffect(() => { if (paks) void invoke('xtra_vfx_warm', { gamePaks: paks }).catch(() => {}) }, [paks])
  useEffect(() => { if (onScreen && !busy && paks && usmap) void readAhead([], { gamePaksPath: paks, usmapPath: usmap, filter: readFilter() }) }, [onScreen, busy, paks, usmap])

  useEffect(() => {
    if (!usmap) { setUsmapOk(null); return }
    let live = true
    invoke<boolean>('vfx_usmap_exists', { path: usmap }).catch(() => false).then(ok => { if (live) setUsmapOk(ok) })
    return () => { live = false }
  }, [usmap, usmapInfo])

  // read again after each run; a folder that cannot be read keeps the last list and says so, never an empty list
  useEffect(() => {
    if (busy) return
    let live = true
    setLoadError(null)
    invoke<ModList>('xtra_vfx_mods')
      .then(async ({ mods: fresh, all, problems }) => {
        // a read that missed folders keeps the last list; built-ins and project loaders are never listed, their app keeps them current
        const read = (problems.length && modsRef.current?.length ? modsRef.current : fresh).filter(m => !skipsUpdater(m.path))
        let listed = [...read, ...addedRef.current.filter(a => !read.some(m => norm(m.path) === norm(a.path)) && !(runsRef.current[rowKey(a)]?.report?.turnedOff && !all.some(m => norm(m.path) === rowKey(a))))] // one turned off here, then moved, leaves
        if (problems.length) addLog(`Part of the mods folder could not be read: ${problems.slice(0, 3).join('. ')}${problems.length > 3 ? ` and ${problems.length - 3} more` : ''}`, 'warning')
        if (!live) return
        // every other mod too: one that may crash and is on is listed, and Update turns it off (nothing here rebuilds it)
        library.current = all.filter(m => !skipsUpdater(m.path))
        const modPaths = [...new Set([...listed, ...all].map(m => m.path))]
        const history = invoke<Record<string, Outcome>>('xtra_vfx_outcomes', { modPaths }).catch(() => ({} as Record<string, Outcome>))
        let verdicts: Verdict[] = [], failed = false
        try { verdicts = (await invoke<Verdict[]>('xtra_broken_mods', { updaterList: true, modPaths })).filter(keptVerdict) } catch (e) { if (String(e).startsWith('List paused.')) throw e; failed = true; addLog(`Could not check which mods need an update: ${e}`, 'warning') }
        const outcomes = await history
        if (!live) return
        verdictsRef.current = verdicts
        // a dismissed notice leaves Needs an update and is never ticked; the facts below still read every verdict
        const saved = dismissals.read()
        // a mod a check just found a moved class in is listed in this load too, and so is one whose kept failed update hides its verdict
        const listedPaths = new Set(listed.map(rowKey))
        const failedElsewhere = Object.entries(outcomes)
          .filter(([p, o]) => o.status === 'failed' && !skipsUpdater(p) && !listedPaths.has(norm(p))).map(([p]) => p)
        if (!live) return
        const only = [...failedElsewhere, ...verdicts.filter(v => v.kind === 'vfx' && /\.(pak|bak_repak)$/i.test(v.path) && !skipsUpdater(v.path) && !listedPaths.has(norm(v.path))).map(v => v.path)]
        if (only.length) {
          // asked with them, never alone: the other mods whose marks can put them on the list
          const byMark = [...verdicts.map(v => v.path), ...all.map(m => m.path).filter(isUnsupported)].filter(p => !skipsUpdater(p) && !listedPaths.has(norm(p)))
          const again = await invoke<ModList>('xtra_vfx_mods', { only: [...only, ...byMark] }).catch(() => null)
          if (!live) return
          const more = (again?.mods ?? []).filter(m => m.markedOnly && !skipsUpdater(m.path) && !listedPaths.has(norm(m.path)))
          listed = [...listed, ...more]
        }
        // listed only for its marks: kept only with a verdict, or a kept failed update for that copy
        const failedAt = new Set(Object.entries(outcomes).filter(([, o]) => o.status === 'failed').map(([p]) => norm(p)))
        listed = listed.filter(m => !m.markedOnly || failedAt.has(norm(m.path)) || isUnsupported(m.path) || verdicts.some(v => norm(m.path) === norm(v.path)))
        const inList = new Set(listed.map(rowKey))
        const files = new Map(all.map(m => [norm(m.path), m]))
        // a dismissed mod keeps its row, so Update still turns it off; a never-touch mod gets no row
        const risky: Mod[] = riskyRowVerdicts(verdicts, inList, norm).filter(v => !v.neverTouch && /\.pak$/i.test(v.path) && !skipsUpdater(v.path)).map(v => {
          const m = files.get(norm(v.path))
          return { path: v.path, utoc: m?.utoc_path || utocOf(v.path), enabled: true, name: m?.custom_name?.trim() || modStem(fileName(v.path)).replace(/(_\d+)?_P$/i, ''),
            hero: m?.character_name ?? null, modified: m?.modified_date, risky: v.reason }
        })
        // a May crash mod nothing here fixes (a mesh with bones its skeleton lacks) is turned off, not rebuilt
        const marked = new Set(listed.filter(m => m.markedOnly).map(rowKey))
        const offOnly = new Map(verdicts.filter(v => v.offOnly || v.kind === 'risky' && marked.has(norm(v.path))).map(v => [norm(v.path), v.reason]))
        // off too: rebuilt, it would come back on (it was turned off to stay safe) with the same mesh
        const typed = (m: Mod): Mod => ({ ...m, category: files.get(norm(m.path))?.category })
        const list = [...listed.map(m => (offOnly.has(norm(m.path)) ? { ...m, risky: offOnly.get(norm(m.path)) } : m)), ...risky].map(typed)
        const risks = list.filter(m => m.risky)
        await Promise.all(risks.map(async m => { m.checked = await invoke<string>('xtra_vfx_snapshot', { modPath: m.path }).catch(() => undefined) }))
        // asked again after the snapshot: the same stamp on both sides means the snapshot is of the files the warning is about
        const now = risks.length ? await invoke<Verdict[]>('xtra_broken_mods', { updaterList: true, modPaths: risks.map(m => m.path) }).catch(() => []) : []
        for (const m of risks) if (!sameFiles(verdicts, now, m.path)) m.checked = undefined
        if (!live) return
        // a VFX or material mod that may crash and is on is rebuilt like one that needs an update, as the Library's notice counts it
        const n = shownNeeds(verdicts, saved, norm)
        const present = new Set(list.map(rowKey))
        // a mod that may crash waits too when an update found it needs mappings; a check that could not run keeps the old waits
        const nowWaits = failed ? waitsRef.current : new Map(verdicts.filter(v => v.kind !== 'broken' && v.usmapWait && present.has(norm(v.path))).map(v => [norm(v.path), v.usmapWait!]))
        setWaits(nowWaits)
        const failedNow = new Map(Object.entries(outcomes).filter(([, o]) => o.status === 'failed').map(([p, o]) => [norm(p), o]))
        const was = savedRef.current // read before the batch: the runs updater below runs after this render's saved
        setSaved(failedNow)
        // out go failures whose kept outcome no longer holds, and finished updates with no report open, so a later game update can ask again
        setRuns(rs => {
          const gone = Object.entries(rs).filter(([k, run]) => (run.status === 'failed' && (run.report?.kept || was.has(k)) && !failedNow.has(k)) || (run.status === 'mappings' && !nowWaits.has(k)) || (isDone(run.status) && !openRef.current.has(k))).map(([k]) => k)
          return gone.length ? Object.fromEntries(Object.entries(rs).filter(([k]) => !gone.includes(k))) : rs
        })
        setMods(list)
        setListedAt(reload)
        setScanProblems(problems)
        setNeeds(n)
        setActNeeds(actionNeeds(verdicts, saved, norm))
        setCheckError(failed)
      })
      .catch(e => { if (live) { setLoadError(String(e)); setMods(m => m ?? []); addLog(`Could not read the mods folder: ${e}`, 'error') } })
    return () => { live = false }
  }, [busy, reload, addLog, incomplete])

  /** The keys of mods sent by path, each with a row to run on. */
  const rowsFor = (paths: string[]) => {
    const rows = sentRows(paths, modsRef.current ?? [])
    const have = new Set((modsRef.current ?? []).map(rowKey)), fresh = rows.filter(m => !have.has(rowKey(m)))
    if (fresh.length) { setAdded(a => addRows(a, fresh, rowKey)); setMods(m => addRows(m ?? [], fresh, rowKey)) } // never twice for one row: a handoff waits on the door, so two can overlap (queue.ts)
    return rows.map(rowKey)
  }
  const choose = (paths: string[]) => { setAdvanced(false); setQ(''); setHero(''); setChosen(rowsFor(paths)); setTicks(new Map()); setNow(n => (n && ['starting', 'game', 'running'].includes(n.phase) ? n : null)) } // a run keeps its line

  // mods handed over by the main window: the banner's run at once, the user's own wait for Update
  useEffect(() => {
    const take = (h: { paths: string[]; start: boolean; banner?: boolean }) => {
      if (!h.paths.length) return
      handed.current.push(h)
      if (h.start && !busyRef.current) publish({ phase: 'starting', total: h.paths.length })
    }
    const h = takeHandoff()
    if (h) take(h)
    return onHandoff(h => { take(h); bump(n => n + 1) }) // a render, so the effect below sees it
  }, [])
  useEffect(() => {
    if (!mods) return
    for (const sent of handed.current.splice(0)) takeSent(sent)
  })
  const calledOff = useRef(0) // counts Cancel, so a start still on its way here is dropped
  const takeSent = (sent: { paths: string[]; start: boolean; banner?: boolean }) => {
    if (sent.banner && !sent.start) return // the page finds those by itself
    const asked = calledOff.current
    // repakxtra: no never-touch mod sent here (xtra_never_touch.rs): said once, never a row
    void withoutNeverTouch(sent.paths).then(paths => {
      if (sent.start && asked !== calledOff.current) return
      if (!paths.length) publish({ phase: 'blocked', total: sent.paths.length, why: NEVER_TOUCH })
      else if (sent.start) { const keys = rowsFor(paths); setJob(j => ({ keys: [...new Set([...(j?.keys ?? []), ...keys])], own: Boolean(sent.banner) })) }
      else choose(paths)
    })
  }

  // repakxtra: the door (xtra_never_touch.rs) leaves out never-touch mods; an unanswered one goes on to fixVfxMod
  const withoutNeverTouch = async (paths: string[]) => {
    if (!paths.length) return paths
    const never = new Set(leftOut(paths, await neverStates(paths)).map(norm)) // one answer per mod: an unknown one hides no other
    paths.filter(p => never.has(norm(p))).forEach(p => addLog(`${fileName(p).replace(/\.[^.]+$/, '').replace(/(_\d+)?_P$/i, '')}: ${NEVER_TOUCH}`, 'warning'))
    return paths.filter(p => !never.has(norm(p)))
  }

  // the run lock's holder: a right-click update in the main window makes Update wait (and say so), and its end frees it
  useEffect(() => { void runLock().then(setHeld); return onRunChange(setHeld) }, [])
  busyRef.current = busy

  // an update elsewhere changed the mods folder: read it again; this window's own runs reload when they end
  useEffect(() => {
    const hold = listen<boolean>('scan-hold-changed', () => { if (!busyRef.current) setReload(n => n + 1) })
    const un = listen('mods_dir_changed', () => { if (!busyRef.current) setReload(n => n + 1) })
    return () => { un.then(f => f()); hold.then(f => f()) }
  }, [])

  // a right-click update's report, opened from its toast (Show report): shown under its mod, open
  useEffect(() => {
    const show = (sent: VfxReport) => {
      const r = settled(sent)
      if (canRetry(r)) setNow({ phase: 'failed', total: 1, retry: 1, why: failText(r).text })
      const key = norm(r.placed?.fixed ?? fileRow(r.mod, modsRef.current ?? []).path)
      setRuns(rs => ({ ...rs, [key]: { status: r.status, report: r } }))
      setOpen(o => new Set(o).add(key))
      setQ(''); setHero(''); setAdvanced(false) // the reported mod is never hidden
      setReload(n => n + 1)
      setTimeout(() => document.querySelector(`[data-key="${CSS.escape(key)}"]`)?.scrollIntoView({ block: 'center', behavior: 'smooth' }), 600)
    }
    const r = takeReport()
    if (r) show(r)
    return onReport(show)
  }, [])

  const usmapCheck = async (force: boolean) => {
    const before = selection.current
    const previous = usmapRef.current
    setChecking(true)
    try {
      const r = await invoke<Usmap>('vfx_check_usmap_update', { force })
      if (before !== selection.current) return
      setUsmapInfo(r)
      if (r.localPath && !r.skipped) {
        setUsmap(r.localPath)
        if (r.updated || r.localPath !== previous) { setReload(n => n + 1); void mappingsChanged() }
      }
      addLog(r.message, r.updated || r.upToDate ? 'success' : 'warning')
    } catch (e) { addLog(`USMAP fetch failed: ${e}`, 'warning') } finally { setChecking(false) }
  }

  const browseUsmap = async () => {
    const { open: choose } = await import('@tauri-apps/plugin-dialog')
    const p = await choose({ multiple: false, filters: [{ name: 'Game mappings', extensions: ['usmap'] }] })
    if (typeof p !== 'string') return
    const current = await invoke<Record<string, unknown>>('vfx_get_settings').catch(() => ({}))
    // keeps the auto-update bookkeeping. repakxtra: a failed save leaves the old USMAP in place and says so
    try { await invoke('vfx_save_settings', { settings: { ...current, usmapPath: p } }) } catch (e) {
      addLog(`The game mappings choice was not saved. Choose it again: ${e}`, 'error'); return
    }
    selection.current++
    setUsmapInfo(null) // its version, date and Up to date described the downloaded file, not this one
    setUsmap(p) // after the save: the checks it starts read the saved USMAP
    setReload(n => n + 1); void mappingsChanged() // the same path, or a first one, can hold new mappings too
  }

  // any mod by its .utoc, for one the app did not find by itself
  const addUtoc = async () => {
    const { open: pick } = await import('@tauri-apps/plugin-dialog')
    const p = await pick({ multiple: true, filters: [{ name: 'IoStore mod', extensions: ['utoc'] }] })
    const sent = p ? (Array.isArray(p) ? p : [p]) : []
    if (!sent.length) return
    const paths = await withoutNeverTouch(sent)
    if (paths.length) choose(paths)
    else publish({ phase: 'blocked', total: sent.length, why: NEVER_TOUCH })
    setAdvanced(false)
    document.querySelector('.vf-body')?.scrollTo({ top: 0, behavior: 'smooth' })
  }

  const elsewhere = busy || !held || held.token === myToken.current ? null : held
  const listPaused = loadError?.startsWith('List paused.')
  // what passes by itself, so an update waits for it
  const wait = scan !== null ? 'Your mods are being checked first.' : elsewhere ? `${elsewhere.name ?? 'Another mod'} is updating first.`
    : (listedAt !== reload && !loadError) || checking || paks === undefined || (usmap && usmapOk === null) ? '' : null
  // what only the user can clear, with the button that does
  const block: { head: string; why: string; label?: string; go?: () => void } | null = wait !== null ? null
    : listPaused || incomplete ? { head: 'Your mods are not all checked', why: 'The check stopped before the end. Updates start after it.', label: 'Finish checking', go: () => { void resumeScan() } }
      : loadError ? { head: 'Your mods folder could not be read', why: loadError.replace(/[.!]?\s*$/, '.'), label: 'Try again', go: tryAgain }
        : !paks ? { head: 'The game folder is not set', why: 'Updates read the game\'s own files.', label: 'Open Settings', go: () => openSettings('general') }
          : !usmap || usmapOk === false ? { head: 'One game file is missing', why: 'Updates need the game mappings. The app can download them.', label: 'Download', go: () => { void usmapCheck(true) } }
            : null

  const asking = useRef(false) // a run is finding out whether it can start
  // Keep the result on the main file returned by a rename or turn-off.
  const moveTo = useCallback((key: string, file: string, off?: Mod) => {
    const moved = norm(file)
    if (moved === key) return
    setBatch(b => new Map([...b].map(([k, ok]) => [k === key ? moved : k, ok])))
    setAtRisk(s => (s.has(key) ? new Set([...s].map(k => (k === key ? moved : k))) : s))
    setRuns(rs => { const { [key]: v, ...rest } = rs; return v ? { ...rest, [moved]: v } : rs })
    setOpen(o => { if (!o.has(key)) return o; const n = new Set(o); n.delete(key); n.add(moved); return n })
    setMods(ms => (ms ? moveModRow(ms, key, file, rowKey) : ms))
    // a chosen mod's update stays in the list, and so does one turned off, which nothing else would list
    setAdded(a => addRows(a.map(m => (norm(m.path) === key ? chosenMod(utocOf(file), file) : m)), off ? [{ ...off, path: file, enabled: false, risky: undefined, markedOnly: undefined }] : [], rowKey))
  }, [])

  const run = useCallback(async (job: Job) => {
    const later = () => setJob(j => j ?? job) // what is in the way now is waited for like at the start
    if (asking.current || scanning.current || incomplete || listedAt !== reload) return later()
    asking.current = true
    cancel.current = false
    setHolding(true)
    publish({ phase: 'starting', total: job.keys.length })
    const version = scanVersion.current
    const scanned = () => scanning.current || version !== scanVersion.current
    const byKey = new Map((modsRef.current ?? []).map(m => [rowKey(m), m]))
    // decrypt-only mods go first: a second each, so most of an encrypted library is done in minutes
    const quick = (k: string) => !keepEncrypted && Boolean(actNeeds.get(norm(byKey.get(k)!.path))?.startsWith(ENCRYPTED))
    // asks whether the mods can change now: a loaded mod or a file in use asks the user, anything else says why
    const ready = (ks: string[], inRun: boolean) => {
      const ms = ks.filter(k => !(byKey.get(k)!.risky && !safeOff))
      const utoc = (k: string) => byKey.get(k)!.utoc
      return invoke('xtra_vfx_ready', { rebuild: ms.filter(k => !quick(k)).map(utoc), decrypt: ms.filter(quick).map(utoc), run: inRun })
    }
    // the Library shows them as updating, wherever this was asked for, until each ends
    const mine = new Set<string>()
    const showUpdating = (ks: string[]) => startUpdates(ks.map(k => byKey.get(k)!.path)).forEach(p => mine.add(p))
    const ended = (path: string, changed = false) => { if (mine.delete(path)) endUpdate(path, changed) }
    const prepare = async () => {
      const no = (why?: string) => {
        publish(why ? { phase: 'blocked', total: job.keys.length, why } : { phase: 'idle', total: 0 })
        if (why) { addLog(why, 'warning'); cue('warning') }
        return null
      }
      const again = () => { later(); return null }
      // the list and the dismissals can both change while something here waits
      const still = (ks: string[]) => {
        const here = new Set((modsRef.current ?? []).map(rowKey))
        return keepAsked(ks.filter(k => byKey.has(k) && here.has(k) && !waitsRef.current.has(k)), job.own, dismissedNow())
      }
      let todo = still(job.keys).sort((a, b) => Number(quick(b)) - Number(quick(a)))
      if (!usmap || !paks) return again() // the page's own line says what is missing
      if (!todo.length) return no(job.keys.some(k => waitsRef.current.has(k)) ? WAITS : undefined)
      // repakxtra: the door as the queue is built: a never-touch mod is left out, the rest go on
      const ok = new Set((await withoutNeverTouch(todo.map(k => byKey.get(k)!.path))).map(norm))
      todo = todo.filter(k => ok.has(norm(byKey.get(k)!.path)))
      if (!todo.length) return no(NEVER_TOUCH)
      showUpdating(todo)
      const GAME_OPEN = 'game open'
      for (;;) {
        if (cancel.current) return no()
        if (scanned()) return again()
        try {
          const can = () => ready(todo, false).catch(e => { throw opKind(e) === 'game_running' ? GAME_OPEN : e })
          if (!(await runOp(`update ${todo.length === 1 ? 'this mod' : plural(todo.length, 'mod')}`, can, { modes: false }))) return no()
          break
        } catch (e) {
          if (e !== GAME_OPEN) return no(opText(e))
          publish({ phase: 'game', total: todo.length })
          // oxlint-disable-next-line no-restricted-globals -- a real delay: the game closing sends no event, so it is asked again
          await new Promise(r => setTimeout(r, 1500))
        }
      }
      todo = still(todo)
      if (cancel.current || !todo.length) return no()
      const jobs = runGroups(todo, byKey, quick)
      todo = todo.filter(key => jobs.has(key))
      const token = newRunToken()
      if (scanned() || !(await claimRun(token, byKey.get(todo[0] ?? '')?.name))) {
        setHeld(await runLock()) // another update, or a scan that is ending: known before this is tried again
        // oxlint-disable-next-line no-restricted-globals -- a real delay: the holder may not be known yet, so the lock is not asked in a tight loop
        await new Promise(r => setTimeout(r, 500))
        return cancel.current ? no() : again()
      }
      if (scanned() || cancel.current) { await releaseRun(token); return cancel.current ? no() : again() }
      return { todo, token, usmap, paks }
    }
    const stopped = (e: unknown) => addLog(`The update stopped: ${e}`, 'error')
    const going = await prepare().catch(e => {
      stopped(e)
      publish({ phase: 'blocked', total: job.keys.length, why: 'Something went wrong. Try again.' })
      return null
    }).finally(() => { asking.current = false; setHolding(false); setCancelling(false) })
    if (!going) { mine.forEach(p => ended(p)); return }
    const { todo, token, usmap: mappings, paks: gamePaks } = going
    /** how one ended. `changed`: the check after the run tells more of it than the verdict from before */
    const end = (key: string, p: Partial<Run>, changed = false) => { patch(key, p); ended(byKey.get(key)!.path, changed) }
    myToken.current = token
    const total = todo.length
    // each mod ends as one: updated, waiting for the game's files, can't be updated (of those: turned off, on and may crash), or still to do
    let fixed = 0, waiting = 0, failed = 0, off = 0, risky = 0, retry = 0, skipped = 0, why = '', thrown = false
    let nextListing = 0
    try {
      showUpdating(todo)
      setBusy(true); setChosen(null); setTicks(new Map()); setFlipped(new Set())
      setOffError(null)
      todo.forEach(k => patch(k, { status: 'waiting', report: undefined }))
      setBatch(new Map(todo.map(k => [k, 'todo'] as const)))
      setAtRisk(s => new Set([...s, ...todo.filter(k => actNeeds.has(k))]))
      setOpen(o => { const n = new Set(o); todo.forEach(k => n.delete(k)); return n })
      const filter = readFilter()
      const notIn = (key: string, r: VfxReport) => {
        if (canRetry(r)) { retry++; why ||= failText(r).text; return }
        failed++
        if (r.turnedOff) off++
        else if (byKey.get(key)!.enabled && actNeeds.has(key)) risky++
      }
      // what a finished update changes: its row, the counts and the main window
      const finish = async (key: string, result: VfxReport) => {
        const r = settled(result)
        // first, before anything here can fail or the lock goes: loadouts move from the original to the update
        if (r.placed) {
          try { renameModKey(modKey(r.placed.source), modKey(r.placed.fixed)); renameSource(nameKey(r.placed.source), nameKey(r.placed.fixed), nameKey(r.placed.original)) } catch (e) { addLog(`${r.name}: your loadouts could not be saved, so they may still point at the old copy. Add the updated mod to them again: ${e}`, 'warning') }
        }
        end(key, { status: r.status, report: r }, r.status !== 'cancelled')
        if (r.status === 'fixed') setBatch(b => new Map(b).set(key, isPartial(r) ? 'partial' : 'full'))
        // a decrypt alone says nothing about how long a rebuild takes, so it is not timed
        if (r.status !== 'cancelled' && r.ms > 0 && !r.decrypted) rememberTime(r.assets.some(a => /^(NS|NE)_/i.test(a.name)), r.ms)
        if (r.status === 'cancelled') skipped++
        else if (r.status === 'fixed') { fixed++; if (isPartial(r)) addLog(`${r.name}: updated. ${PARTLY}`, 'warning') }
        else if (r.status === 'failed' || r.status === 'refused') notIn(key, r)
        if (isDone(r.status)) setSaved(s => { if (!s.has(key)) return s; const n = new Map(s); n.delete(key); return n })
        // it needs the game's new mappings first: never a failure
        if (r.status === 'mappings') { waiting++; setWaits(w => (w.has(key) ? w : new Map(w).set(key, 1))) }
        // the Library counts it down at once and reloads, and gets a final refresh after release
        if (r.decrypted) await emit('mods_dir_changed').catch(() => {})
        // an update of a mod an older updater marked _UNSUPPORTED can lose the mark on placing; the log says when the name was taken
        const fixedFile = r.placed?.fixed
        if (fixedFile && isUnsupported(fixedFile)) addLog('Its update keeps the _UNSUPPORTED name.', 'warning')
        if (r.placed) {
          const now = performance.now(), deferReload = now < nextListing
          if (!deferReload) nextListing = now + 1000
          await emitTo('main', FIXED_EVENT, { from: r.placed.source, deferReload } satisfies Fixed).catch(() => {})
        }
        if (fixedFile) moveTo(key, fixedFile)
        else if (r.turnedOff) moveTo(key, r.mod, byKey.get(key))
      }
      const refuse = (key: string, error: string, never = false) => { const report = bareReport(byKey.get(key)!, 'refused', { error, ...(never ? { never } : {}) }); end(key, { status: 'refused', report }); notIn(key, report) }
      // a refusal that covers all mods (the game, Repak X, a backup) ends the run at once; a loaded mod is refused alone
      const over = new Set<string>()
      const refusesAll = (ks: string[]) => ready(ks, false).then(() => null, e => (opKind(e) === 'loaded' ? null : e))
      const stopRest = async (key: string) => {
        const rest = todo.slice(todo.indexOf(key) + 1).filter(k => !over.has(k) && !(byKey.get(k)!.risky && !safeOff))
        for (const part of [rest.filter(k => !quick(k)), rest.filter(quick)]) {
          if (!part.length || cancel.current || !(await refusesAll(part))) continue
          // one of them can be refused for itself (a file outside this library): each is asked
          for (const k of part) { if (cancel.current) break; const e = await refusesAll([k]); if (e && !cancel.current) { over.add(k); refuse(k, opText(e)) } }
        }
      }
      const options = (mod: Mod): FixOptions => ({
        // Update the rest: that mod alone, this once
        policy: job.policy ?? repairPolicy,
        // new mappings mid-run: the next mod reads them
        modPath: mod.utoc, mainPath: mod.path, usmapPath: usmapRef.current ?? mappings, gamePaksPath: gamePaks, turnOffOriginal: originals !== 'keep', trashOriginal: originals === 'trash', keepName, filter,
        safeOff: safeOff && actNeeds.has(norm(mod.path)), // a flagged mod a run proves crashes the game: a failed run leaves every mod as it was
        keepEncrypted, decryptOnly: actNeeds.get(norm(mod.path))?.startsWith(ENCRYPTED),
        cancelled: () => cancel.current,
      })
      let early: ReturnType<typeof runsAhead> | undefined
      const ahead = todo.map(k => byKey.get(k)!).filter(m => !m.risky && !actNeeds.get(norm(m.path))?.startsWith(ENCRYPTED))
      try {
        if (ahead.length && !cancel.current && (job.policy ?? repairPolicy) === 'bestEffort'
          && await readAhead(ahead.map(m => m.utoc), { gamePaksPath: gamePaks, usmapPath: usmapRef.current ?? mappings, filter })) early = runsAhead(ahead.map(options))
        for (const [i, key] of todo.entries()) {
          if (over.has(key)) continue
          const mod = byKey.get(key)!
          if (!cancel.current) publish({ phase: 'running', total, at: i + 1, name: mod.name })
          // one that could not go in is not rebuilt. A May crash mod is only turned off, or left on: turning it off asks itself
          const inWay = !cancel.current && !mod.risky ? await ready([key], true).then(() => null, e => e) : null
          if (inWay && !cancel.current) { refuse(key, opText(inWay)); if (!['loaded', 'locked'].includes(opKind(inWay) ?? '')) await stopRest(key); continue }
          if (!cancel.current) await claimRun(token, mod.name) // the lock says which mod, for the other window's message
          if (cancel.current) { skipped++; end(key, { status: 'cancelled' }); continue }
          if (mod.risky && !safeOff) {
            // Safety: Leave it on. Nothing here rebuilds it, so it stays exactly as it was, flag and all
            const report = bareReport(mod, 'failed', { next: 'page', error: `May crash: ${mod.risky} Left on, as chosen under Advanced.` })
            end(key, { status: 'failed', report }); notIn(key, report)
            continue
          }
          if (mod.risky) {
            // nothing here rebuilds it, so it is turned off as Safety says; asked again right before, since it may now be a never-touch mod
            if (!(await withoutNeverTouch([mod.path])).length) { refuse(key, NEVER_TOUCH, true); continue } // said once in the log, nothing to try again
            if (!mod.checked) { refuse(key, 'Its files changed or could not be read. Scan it, then try again.'); continue }
            if (cancel.current) { skipped++; end(key, { status: 'cancelled' }); continue }
            const retired = await retireUnsafe(mod.path, `May crash: ${mod.risky}`, mod.checked).then(r => ({ ok: true, path: r, why: '', refused: false, never: false }), e => ({ ok: false, path: null, why: refusal(e) ?? String(e), refused: Boolean(refusal(e)), never: neverTouched(e) }))
            if (retired.refused) {
              refuse(key, retired.why, retired.never)
              addLog(`${mod.name}: ${retired.why}`, 'warning')
              if (!retired.never) await stopRest(key) // one the Mod Updater never touches is left out alone
              continue
            }
            const report = bareReport({ utoc: retired.path ?? mod.path, name: mod.name }, 'failed', { next: retired.ok ? 'page' : 'again', turnedOff: Boolean(retired.path),
              error: retired.ok ? `May crash: ${mod.risky} ${!retired.path ? 'It was already off, so nothing changed.' : 'Turned off, so it cannot crash the game.'}` : `Could not turn it off: ${retired.why}` })
            end(key, { status: report.status, report }, Boolean(retired.path))
            addLog(retired.ok ? (!retired.path ? `${mod.name} may crash the game and was already retired.` : `Turned ${mod.name} off: it may crash the game.`) : `${mod.name}: ${report.error}`, 'warning')
            if (retired.path) moveTo(key, retired.path, mod)
            notIn(key, report)
            continue
          }
          patch(key, { status: 'running', step: 1 })
          addLog(`Updating ${mod.name}`)
          const r = await (early?.take ?? fixVfxMod)({ ...options(mod), log: addLog, onStep: s => { addLog(s.title); patch(key, { step: s.step }) } })
          await finish(key, r)
          // one the Mod Updater never touches is left out alone, any other refusal stops the rest
          if (r.status === 'refused' && !r.never) await stopRest(key)
        }
      } finally {
        if (ahead.length) await Promise.all([early?.drop(), readAheadDone()])
      }
    } catch (e) {
      thrown = true
      stopped(e)
      retry = total - fixed - waiting - failed - skipped
      why ||= 'The update stopped before the end. Try again.'
      setRuns(rs => Object.fromEntries(Object.entries(rs).map(([k, r]) => [k, todo.includes(k) && ['waiting', 'running'].includes(r.status) ? { status: 'cancelled' as const } : r])))
    } finally {
      mine.forEach(p => ended(p))
      await releaseRun(token)
      myToken.current = null
    }
    try {
      if (fixed || off || thrown || nextListing) await emit('mods_dir_changed').catch(() => {})
      // after the lock (a mod whose classes are still to be read waits while it is held): the Library reads the flags again
      await verdictsChanged()
      const counts = { total: total - skipped, fixed, waiting, failed, off, risky, retry }
      const how: Progress = failed || retry ? { phase: 'failed', why, ...counts } : cancel.current ? { phase: 'idle', total } : { phase: 'done', ...counts }
      publish(how)
      const said = progressText(how)
      addLog(how.phase === 'idle' ? 'Cancelled.' : `${said.head}. ${said.sub}`, failed || retry ? 'warning' : 'success')
      if (how.phase !== 'idle') cue(failed || retry ? 'warning' : 'success', { emphasis: fixed > 1 ? undefined : 'subtle' }) // a problem is a warning, never an error sound
    } finally { setBusy(false); setCancelling(false) }
  }, [usmap, paks, originals, keepName, safety, actNeeds, repairPolicy, keepEncrypted, addLog, listedAt, reload, incomplete])

  // every update starts here: at once, or when what is in the way has passed
  useEffect(() => {
    if (!job || !mods || busy || holding) return
    if (wait !== null) { publish({ phase: 'starting', total: job.keys.length, ...(wait ? { why: wait } : {}) }); return }
    setJob(null)
    if (block) publish({ phase: 'blocked', total: job.keys.length, why: `${block.head}. ${block.why}` })
    else if (job.own && checkError) publish({ phase: 'blocked', total: job.keys.length, why: 'Your mods could not be checked, so it is not known what each one needs.' })
    else void run(job)
  }, [job, mods, busy, holding, wait, block?.why, checkError, run])

  const stop = () => {
    cancel.current = true
    calledOff.current++
    handed.current = handed.current.filter(h => !h.start)
    if (busyRef.current) { setCancelling(true); void readAheadDone(); addLog('Cancelled by you. Stopping after the current step.', 'warning') }
    else { setJob(null); publish({ phase: 'idle', total: 0 }) }
  }
  const stopRef = useRef(stop)
  stopRef.current = stop
  useEffect(() => { const un = listen(STOP_EVENT, () => stopRef.current()); return () => { un.then(f => f()) } }, [])

  // a scan drops these mods' check records and reads them fresh first, then the rest
  const scanMods = async (paths: string[], what: string) => {
    if (!paths.length || asking.current || scanning.current) return
    startScan()
    cue('select')
    addLog(`Scanning ${what} again (${plural(paths.length, 'mod')}).`)
    try { await rescanForced(paths) } catch (error) {
      scanning.current = false
      setScan(null)
      setIncomplete(true)
      addLog(`Could not start the scan: ${error}`, 'error')
    }
  }

  const scanRef = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (!scanMenu) return
    const close = (e: MouseEvent) => { if (!scanRef.current?.contains(e.target as Node)) setScanMenu(false) }
    const esc = (e: KeyboardEvent) => { if (e.key === 'Escape') { e.stopPropagation(); setScanMenu(false) } }
    document.addEventListener('mousedown', close)
    document.addEventListener('keydown', esc, true)
    return () => { document.removeEventListener('mousedown', close); document.removeEventListener('keydown', esc, true) }
  }, [scanMenu])

  // Ctrl+Enter presses Update, Escape cancels an update
  const keys = useRef({ go: () => {}, stop: () => {} })
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (document.querySelector('.guide-dialog') || !updaterInFront()) return
      if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) { e.preventDefault(); keys.current.go() }
      else if (e.key === 'Escape' && !(e.target instanceof HTMLInputElement) && !e.defaultPrevented) keys.current.stop()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [])
  const copy = useCallback(async (what: 'log') => {
    await navigator.clipboard.writeText(log.read().map(l => `[${l.time}] ${l.text}`).join('\n')).catch(() => {})
    setCopied(what); setTimeout(() => setCopied(null), 3000)
  }, [log])

  const failedNow = (m: Mod) => { const s = runs[rowKey(m)]?.status; return s === 'failed' || s === 'refused' || ((!s || s === 'cancelled') && (saved.has(rowKey(m)) || isUnsupported(m.path))) }
  const list = useMemo(() => [...(mods ?? [])].sort((a, b) => a.name.localeCompare(b.name)), [mods])
  const chosenKeys = useMemo(() => chosen && new Set(chosen), [chosen])
  const reportOf = (m: Mod) => runs[rowKey(m)]?.report ?? savedFailure(m, saved.get(rowKey(m)))
  // one another try may get in stays with the mods that need an update
  const problems = list.filter(m => !waits.has(rowKey(m)) && failedNow(m) && !canRetry(reportOf(m)))
  const failedRows = new Set(problems)
  const isRisky = (m: Mod) => m.enabled && (atRisk.has(rowKey(m)) || actNeeds.has(rowKey(m))) && failedRows.has(m)
  useBrokenVersion() // which mods an update outside this page takes
  const onItsWay = (m: Mod) => updateOnItsWay(m.path)
  const inRun = (m: Mod) => busy && ['waiting', 'running'].includes(runs[rowKey(m)]?.status ?? '')
  const needing = list.filter(m => needs.has(rowKey(m)) && !onItsWay(m) && !waits.has(rowKey(m)) && !failedRows.has(m) && !isDone(runs[rowKey(m)]?.status))
  const waiting = list.filter(m => waits.has(rowKey(m)))
  const sent = list.filter(m => chosenKeys?.has(rowKey(m)))
  // mods the user sent start ticked alone, else every mod that needs an update does
  const ticked = (m: Mod) => ticks.get(rowKey(m)) ?? (!chosenKeys || chosenKeys.has(rowKey(m)))
  const todo = [...new Set([...sent.filter(m => !waits.has(rowKey(m)) && !onItsWay(m)), ...needing])].filter(ticked)
  const tick = (ms: Mod[], on: boolean) => setTicks(t => new Map([...t, ...ms.map(m => [rowKey(m), on] as const)]))
  const cl = usmapCl(usmap ? fileName(usmap) : null) // the file in use, not the last download
  const mappingOrder = compareMappingBuild(cl, build?.cl)
  const behind = mappingOrder === -1
  const mismatched = mappingOrder !== null && mappingOrder !== 0
  const idle = !busy && !holding && !job
  const update = (keys: string[], own: boolean, policy?: RepairPolicy) => { if (!idle) return; cue('select'); setNow({ phase: 'starting', total: keys.length }); setJob({ keys, own, policy }) }

  const turnOff = async (ms: Mod[]) => {
    if (!idle || turning) return
    if (modsBlocked()) { setOffError(GAME_RUNNING[1]); return }
    cue('select'); setTurning(true)
    const failed = await flipMods(ms.map(m => ({ path: m.path, enabled: true })))
    ms.filter(m => !failed.some(f => f.path === m.path)).forEach(m => moveTo(rowKey(m), flippedPath(m.path), m))
    setOffError(failed.length ? failed.reason ?? `${plural(failed.length, 'mod')} could not be turned off. Close anything using the mod files, then try again.` : null)
    setTurning(false)
    await emit('mods_dir_changed').catch(() => {})
  }

  const onMods = library.current.filter(m => m.enabled).map(m => m.path), allMods = library.current.map(m => m.path)

  // what a mod should still take: a decrypt or a turn-off is a second, a running one counts its steps left
  const times = readTimes()
  const est = (m: Mod) => (m.risky || (!keepEncrypted && needs.get(rowKey(m))?.startsWith(ENCRYPTED)) ? DECRYPT_MS : expected(times, m.niagara)) * (1 - ((runs[rowKey(m)]?.step ?? 1) - 1) / STEPS.length)
  const timeFor = (ms: Mod[]) => timeText(ms.reduce((a, m) => a + est(m), 0))

  // the groups, what needs the user first
  const needle = q.trim().toLowerCase(), filtering = Boolean(needle || hero)
  const heroes = [...new Set(list.map(m => heroOfName(m.hero)).filter(Boolean))].sort()
  const shown = list.filter(m => (!needle || m.name.toLowerCase().includes(needle) || heroMatches(m.hero ?? '', needle)) && (!hero || heroOfName(m.hero) === hero))
  const updated = new Map([...batch].filter(([, how]) => how !== 'todo').map(([k, how]) => [norm(utocOf(k)), how])) // by its .utoc: turned on or off, it is still the updated mod
  const partly = (m: Mod) => updated.get(norm(m.utoc)) === 'partial'
  const neededRows = new Set(needing)
  const groupOf = (m: Mod) => {
    const k = rowKey(m)
    return onItsWay(m) || inRun(m) ? 'busy' : failedRows.has(m) ? 'failed' : open.has(k) && runs[k]?.report && !neededRows.has(m) ? 'report' : waits.has(k) ? 'waits'
      : chosenKeys?.has(k) ? 'sent' : neededRows.has(m) ? 'needs' : updated.has(norm(m.utoc)) ? 'done' : 'all'
  }
  const byGroup = new Map<string, Mod[]>()
  for (const m of shown) {
    const id = groupOf(m)
    const rows = byGroup.get(id)
    if (rows) rows.push(m)
    else byGroup.set(id, [m])
  }
  const groups = ([['busy', 'Updating', 'busy'], ['report', 'Last update'], ['sent', 'Chosen mods'], ['needs', 'Needs an update', 'needs'], ['failed', "Can't update", 'failed'], ['waits', 'Waiting for new game files'], ['all', 'All mods'], ['done', 'Updated', 'done']] as const)
    .map(([id, title, tone]) => ({ id, title, tone, mods: byGroup.get(id) ?? [] })).filter(g => g.mods.length)
  const isOpen = (id: string) => (filtering || groups.length === 1 || !(id === 'all' || id === 'done')) !== flipped.has(id)

  // what is in the way sits above the list with its fix, everything else is said beside Update
  const warn = mods === null || scan !== null || !idle ? null : block ?? (checkError ? { head: 'Your mods could not be checked', why: 'So it is not known which need an update.', label: 'Try again', go: tryAgain } : null)
  type Line = { text: string; live?: boolean; bad?: boolean; label?: string; go?: () => void }
  const line = (): Line => {
    const say = (t: { head: string; sub: string }) => (t.sub ? `${t.head}. ${t.sub}` : `${t.head}.`)
    if (cancelling) return { text: 'Cancelling. The current step finishes first.' }
    if (now?.phase === 'running') {
      // Search hides rows, but their time still counts.
      const pending = list.filter(inRun)
      return { text: `${total(now)}${now.name}. ${timeFor(pending)} left` }
    }
    if (now?.phase === 'done') return { text: say(progressText(now)) }
    if (now && now.phase !== 'failed' && now.phase !== 'blocked') return { text: say(progressText(now)), live: true }
    if (mods === null || scan !== null) return { text: scan ? `Checking your mods: ${scan}` : 'Checking your mods', live: true }
    if (warn) return { text: '' }
    if (now?.phase === 'blocked') return { text: say(progressText(now)), label: 'OK', go: () => setNow(null) }
    if (now?.phase === 'failed' && now.retry) return { text: now.why || say(progressText({ ...now, failed: 0 })), bad: true } // the groups count the rest
    if (todo.length) return { text: `${timeFor(todo)} for ${plural(todo.length, 'mod')}` }
    if (sent.length || needing.length) return { text: sent.length && sent.every(m => waits.has(rowKey(m))) ? WAITS : 'Select the mods to update' }
    if (problems.length) return { text: now?.phase === 'failed' ? `${progressText(now).head}.` : `${plural(problems.length, 'mod')} can't be updated`, bad: true }
    if (waiting.length || !list.length) return { text: 'Nothing to update right now' }
    return { text: `All mods are up to date${build?.updated ? `. Checked for the ${patchDay(build.updated)} patch` : ''}` }
  }
  const total = (p: Progress) => (p.total === 1 ? 'Updating ' : `Updating ${p.at} of ${p.total}: `)
  const said = line()
  const stoppable = busy || (now && ['starting', 'game'].includes(now.phase))
  const ready = idle && !warn && scan === null && todo.length > 0
  const go = () => { if (ready) update(todo.map(rowKey), !sent.length) }
  keys.current = { go, stop: () => { if (stoppable) { if (!cancelling) stop() } else if (advanced) showAdvanced(false) } }

  // the other view's own button takes the focus, so the keyboard stays where the eye is
  const showAdvanced = (on: boolean) => {
    setAdvanced(on)
    requestAnimationFrame(() => { document.querySelector('.vf-updater .vf-body')?.scrollTo({ top: 0 }); document.querySelector<HTMLElement>(on ? '.vf-adv-back' : '.vf-adv-open')?.focus({ preventScroll: true }) })
  }

  const risks = problems.filter(isRisky)
  const note = () => {
    return <Note>{cantText(problems.length, problems.filter(m => reportOf(m).turnedOff && !m.enabled).length, risks.length)}{risks.length > 0 && offError && <> <b role="alert">{offError}</b></>}</Note>
  }

  const row = (m: Mod, id: string) => {
    const key = rowKey(m)
    if (id === 'failed' || id === 'report') return <Result key={key} mod={m} r={reportOf(m)} risky={id === 'failed' && risks.length < problems.length && isRisky(m)} open={open.has(key)} busy={!idle || turning} onAgain={policy => update([key], false, policy)}
      onDone={id === 'report' ? () => { setOpen(o => { const n = new Set(o); n.delete(key); return n }); setRuns(({ [key]: _, ...rest }) => rest) } : undefined} />
    const step = runs[key]?.status === 'running' ? runs[key].step ?? 1 : 0
    if (id === 'busy' || id === 'done') return <UpdateRow key={key} m={m} step={step} done={id === 'done'} partial={id === 'done' && partly(m)} />
    return (
      <li key={key} className="mod-row vf-row" title={id === 'needs' ? needs.get(key) : undefined} data-key={key}>
        {id === 'needs' || id === 'sent'
          ? <Checkbox size="sm" className="vf-pick" checked={ticked(m)} isDisabled={!idle} disabled={!idle} onChange={(on: boolean) => tick([m], on)}><Name m={m} /></Checkbox>
          : <span className="vf-row-lead"><Name m={m} /></span>}
        {id === 'needs' && m.risky && safeOff && <span className="vf-needs" tabIndex={0} title={`${m.risky} Update turns it off: nothing here can rebuild it.`}>May crash, turns off</span>}
        <Type m={m} />
        {id === 'all' && !(m.risky && !safeOff) && <button type="button" className="row-action" disabled={!idle} aria-label={`${m.risky ? 'Turn off' : 'Force update'} ${m.name}`}
          title={m.risky ?? "Not marked as needing an update. This rebuilds it on the game's current files anyway."} onClick={() => update([key], false)}>{m.risky ? 'Turn off' : 'Force update'}</button>}
        {rowProgress(m, step)}
      </li>
    )
  }
  const pick = (label: string, off: boolean, go: () => void) => <button type="button" className="vf-select" disabled={!idle || turning || off} onClick={go}>{label}</button>

  return (
    <div className="vf-panel vf-updater">
      <div className="vf-body">
        {advanced ? <div className="vf-adv-head">
          <button type="button" className="lo-text-btn vf-adv-back" onClick={() => showAdvanced(false)}><ArrowLeft size={14} aria-hidden="true" /> Back</button>
          <h2>Advanced</h2>
        </div> : <div className="lp-filters vf-filters">
          <label className="lp-search vf-search">
            <Search size={15} aria-hidden="true" />
            <input value={q} placeholder="Search mods" aria-label="Search mods" onChange={e => { setQ(e.target.value); setFlipped(new Set()) }} onKeyDown={e => { if (e.key === 'Escape' && q) { e.stopPropagation(); setQ('') } }} />
            {q && <button type="button" className="lo-icon vf-search-clear" onClick={() => setQ('')} aria-label="Clear the search" title="Clear the search"><X size={14} /></button>}
          </label>
          <HeroFilter heroes={heroes} value={hero} onChange={h => { setHero(h); setFlipped(new Set()) }} always />
          <button type="button" className="lo-text-btn vf-adv-open" onClick={() => showAdvanced(true)}>Advanced</button>
        </div>}
        {warn && <p className="vf-warn" role="alert"><AlertTriangle size={14} aria-hidden="true" /><span>{warn.head}. {warn.why}{warn.label && <>{' '}<button type="button" className="su-link" onClick={warn.go}>{warn.label}</button></>}</span></p>}
        {scanProblems.length > 0 && !loadError && <p className="vf-warn" role="alert"><AlertTriangle size={14} aria-hidden="true" /><span>{plural(scanProblems.length, 'place')} in your mods folder could not be read, so a mod may be missing here. The Log names {scanProblems.length === 1 ? 'it' : 'them'}.{' '}
          <button type="button" className="su-link" disabled={busy} onClick={tryAgain}>Try again</button></span></p>}

        {advanced ? null : mods === null ? <ModRowsSkeleton />
          : !shown.length ? <div className="lp-empty vf-empty"><strong>{list.length ? 'No mods match your filters' : 'No mods with effects or materials yet'}</strong>
            {list.length > 0 && <button type="button" className="su-link" onClick={() => { setQ(''); setHero('') }}>Clear filters</button>}</div>
            : <div className="vf-groups">{groups.map(({ id, title, tone, mods: ms }) => (
              <Group key={id} title={title} count={ms.length} tone={tone} open={isOpen(id)} onFold={() => setFlipped(s => { const n = new Set(s); if (!n.delete(id)) n.add(id); return n })}
                actions={id === 'needs' ? ms.length > 1 && (ms.every(ticked) ? pick('Clear', false, () => tick(ms, false)) : pick('Select all', false, () => tick(ms, true)))
                  : id === 'failed' ? risks.length > 0 && pick(`Turn off ${plural(risks.length, 'mod')}`, false, () => void turnOff(risks))
                  : id === 'sent' ? pick('Not now', false, () => { setChosen(null); setTicks(new Map()) })
                    : undefined}
                note={id === 'failed' && note()}
                about={id === 'waits' ? <>{WAITS} <button type="button" className="su-link" disabled={checking || busy} onClick={() => usmapCheck(true)}>{checking ? 'Checking…' : 'Check now'}</button></> : undefined}>
                {ms.map(m => row(m, id))}
              </Group>
            ))}</div>}

        {advanced && <div className="vf-adv-body">
            <Section title="Add a mod manually" about="For a mod that isn't listed. Choose its .utoc file, next to the .pak file.">
              <button type="button" className="lo-text-btn" disabled={!idle || mods === null} onClick={() => void addUtoc()}>Choose .utoc file</button>
            </Section>
            <Section title="When part of a mod can't be rebuilt" about="Update the rest, and that part looks like the normal game. Or skip the mod, and it stays as it was.">
              <Seg label="Repair policy" value={repairPolicy} disabled={!idle}
                options={[['bestEffort', 'Update the rest'], ['strict', 'Skip the mod']]}
                onChange={v => { setRepairPolicy(v); localStorage.setItem(REPAIR_POLICY, v) }} />
            </Section>
            <Section title="Mods that can't be updated" about={safety === 'off' ? 'A mod is turned off only when it is certain to crash the game. You decide on the rest.' : 'No mod is turned off for you, even one that is certain to crash the game.'}>
              <Seg label="Safety" value={safety} disabled={!idle}
                options={[['off', 'Turn off if certain to crash'], ['on', 'Leave all on']]}
                onChange={v => { setSafety(v); localStorage.setItem(SAFE_OFF, v === 'off' ? '1' : '0') }} />
            </Section>
            <Section title="Encrypted mods" about={`Since Season 11, the game cannot read encrypted mods and reports them, and Project Galacta skips them. ${keepEncrypted ? 'They stay encrypted after an update too.' : 'They are listed as needing an update, and updating decrypts them.'}`}>
              <Seg label="Encrypted mods" value={keepEncrypted ? 'keep' : 'decrypt'} disabled={!idle}
                options={[['decrypt', 'Decrypt them'], ['keep', 'Keep them encrypted']]}
                onChange={v => { setKeepEncrypted(v === 'keep'); localStorage.setItem(KEEP_ENCRYPTED, v === 'keep' ? '1' : '0'); void verdictsChanged(); setReload(n => n + 1) }} />
            </Section>
            <Section title="What happens to the original" about={`${ORIGINALS_NOTE[originals]}${originals === 'off' ? '' : ' If only part of a mod is updated, its original is kept, turned off.'}`}>
              <Seg label="Originals" value={originals} disabled={!idle}
                options={[['trash', 'Move to Recently deleted'], ['off', 'Turn it off'], ['keep', 'Leave it as it is']]}
                onChange={v => { setOriginals(v); localStorage.setItem(ORIGINALS, v) }} />
            </Section>
            <Section title="Which file keeps the mod's name" about={naming === 'broken' && originals === 'trash' ? 'The update takes over the name, so loadouts and tags still find it.' : NAMING_NOTE[naming]}>
              <Seg label="Names" value={naming} disabled={!idle}
                options={[['broken', 'Updated file'], ['updated', 'Original file']]}
                onChange={v => { setNaming(v); localStorage.setItem(KEEP_NAME, v === 'broken' ? '1' : '0') }} />
            </Section>
            <Section title="Game mappings" about="A file that lets updates read the game. Get newer ones if updates keep failing.">
              <div className="vf-usmap">
                <span className={`su-part-mark${usmapOk && !mismatched ? ' is-ok' : ''}${usmapOk && mismatched ? ' is-behind' : ''}`} role="img" aria-label={!usmapOk ? 'Missing' : mismatched ? 'Different game build' : 'Ready'}>
                  {usmapOk && (mismatched ? <AlertTriangle size={13} strokeWidth={2.25} /> : <Check size={14} strokeWidth={2.5} />)}
                </span>
                <div className="su-part-text">
                  <b title={usmap ?? undefined}>{!usmap ? 'No game mappings chosen' : behind ? 'Older than your game' : mismatched ? 'Newer than your game' : mappingOrder === 0 ? 'Matches your game' : usmapRelease(fileName(usmap)) ?? fileName(usmap)}</b>
                  <span>{usmap ? [cl && `Build ${cl}`, mismatched && `the game is on ${build!.cl}`].filter(Boolean).join(' · ') || fileName(usmap) : 'Get newer mappings downloads them from rivals-depot'}</span>
                </div>
                <span className="su-part-links">
                  <button type="button" className="su-link" disabled={checking || busy} onClick={() => usmapCheck(true)} title="Download the newest game mappings from rivals-depot and use them">{checking ? 'Checking…' : 'Get newer mappings'}</button>
                  <button type="button" className="su-link" disabled={busy} onClick={browseUsmap} title="Use a .usmap file from this PC">Browse…</button>
                </span>
              </div>
              {behind ? (
                <div className="vf-behind" role="note">
                  <p className="vf-behind-head"><AlertTriangle size={14} aria-hidden="true" /><span><b>These game mappings do not match the game.</b> They are for build {cl}, and the game updated to build {build!.cl}.</span></p>
                  <p>Until the mappings for build {build!.cl} are out, VFX mods with Niagara effects can only partially update. Their materials are rebuilt, and Niagara files made for the old build are left out. Those mods need the new mappings for a full update.</p>
                  <p>rivals-depot usually publishes them soon after a game update. Get newer mappings downloads them.</p>
                </div>
              ) : null}
            </Section>

            <ColorNames />

            {moved?.newest?.structs.length ? (
              <Section title="Last game update" about="What it changed in the game's files.">
                <Unfold label="Show changes" open={showMoved} onClick={() => setShowMoved(!showMoved)} />
                {showMoved && <div className="vf-moved" role="note">
                  <p>Game build {moved.newest.build} moved the property layout of {plural(moved.newest.structs.length, 'class or struct', 'classes and structs')} since build {moved.newest.from}, read from the game mappings.</p>
                  {moved.notHandled.length ? <p>The Mod Updater does not rewrite {moved.notHandled.length === 1 ? 'this one' : `${moved.notHandled.length} of them`} itself: {moved.notHandled.slice(0, 4).join(', ')}{moved.notHandled.length > 4 ? `, and ${moved.notHandled.length - 4} more` : ''}. Blueprint mods holding the game's classes get May crash from their class check.</p> : null}
                </div>}
              </Section>
            ) : null}
            <LogSection log={log} copied={copied} copy={copy} />
        </div>}
      </div>

      <footer className="vf-foot">
        <p className={`vf-state${said.bad ? ' is-bad' : ''}`} role="status">{said.bad && <AlertTriangle size={14} aria-hidden="true" />}<span className={said.live ? 't-shimmer' : undefined}>{said.text}</span>{said.label && <>{' '}<button type="button" className="su-link" onClick={said.go}>{said.label}</button></>}</p>
        <div className="vf-foot-actions">
          {stoppable ? <button type="button" className="lo-text-btn" disabled={cancelling} title="Mods already updated stay updated (Esc)" onClick={stop}><span className="stop-glyph" aria-hidden="true" />Cancel</button>
            : <div className="lo-gen" ref={scanRef}>
              <button type="button" className="lo-text-btn" disabled={!idle || wait !== null} aria-haspopup="menu" aria-expanded={scanMenu} title="Check mods again from scratch, without changing files" onClick={() => setScanMenu(!scanMenu)}>
                <Eye size={14} aria-hidden="true" />{scan !== null ? <span className="t-shimmer">Scanning</span> : 'Scan'}</button>
              {scanMenu && <div className="xtra-menu lo-gen-menu vf-scan-menu" role="menu">
                {([['Ticked mods', 'the ticked mods', todo.map(m => m.path).filter(p => allMods.includes(p))], ['Mods that are on', 'the mods that are on', onMods], ['All mods', 'all mods', allMods]] as const).map(([label, what, paths]) => (
                  <button key={label} type="button" role="menuitem" className="xtra-item" disabled={!paths.length} onClick={() => { setScanMenu(false); void scanMods([...paths], what) }}><span>{label}</span><small>{paths.length}</small></button>))}
              </div>}
            </div>}
          <button type="button" className={`btn-primary${!stoppable && !ready ? ' is-quiet' : ''}`} disabled={!ready} title={ready ? 'Ctrl+Enter' : undefined} onClick={go}>
            {stoppable ? 'Updating' : todo.length ? `Update ${plural(todo.length, 'mod')}` : 'Update'}</button>
        </div>
      </footer>
    </div>
  )
}

if (import.meta.env.DEV) {
  console.assert(paksOf('C:/G/Marvel/Content/Paks/~mods') === 'C:/G/Marvel/Content/Paks' && paksOf(String.raw`C:\G\Paks\~mods\sub`) === String.raw`C:\G\Paks`, 'the Paks ancestor', paksOf(String.raw`C:\G\Paks\~mods\sub`))
  console.assert(paksOf('D:/Mods/~mods') === 'D:/Mods', 'no Paks folder: the parent')
  // the estimate: the benchmark until 3 runs, then the middle one (a slow outlier does not move it)
  console.assert(expected({ n: [409_000], p: [] }, true) === START.n && expected({ n: [], p: [] }, false) === START.p, 'under 3 runs: the benchmark')
  console.assert(expected({ n: [20_000, 409_000, 24_000], p: [] }, true) === 24_000, 'the middle run, not the average')
  // an update that kept the name is the same loadout member as the original was, and its _BROKEN copy is not
  const m = '~mods/Lime_9999999_P'
  console.assert(canonKey(modKey(`${m}.bak_repak`)) === canonKey(modKey(`${m}.pak`)), 'loadouts hold the update under the original key')
  console.assert(canonKey(modKey('~mods/Lime_BROKEN_9999999_P.bak_repak')) !== canonKey(modKey(`${m}.pak`)), 'the broken copy leaves its loadouts')
  const on = chosenMod('D:\\x\\Aqua Shine_9999999_P.utoc'), off = chosenMod('D:/x/A_P.utoc', 'D:/x/A_P.bak_repak')
  console.assert(on.name === 'Aqua Shine' && on.path === 'D:\\x\\Aqua Shine_9999999_P.pak' && on.enabled && !off.enabled && off.name === 'A', 'a chosen .utoc reads as the list reads mods')
  {
    const utoc = 'C:/mods/Glow.utoc', on = chosenMod(utoc), off = chosenMod(utoc, 'C:/mods/Glow.bak_repak')
    const rows = [on, off], keys = rows.map(rowKey), byKey = new Map(rows.map(m => [rowKey(m), m]))
    const verdicts = rows.map(m => ({ path: m.path, kind: 'vfx', reason: ENCRYPTED, stamp: 's' }))
    const saved = { [norm(off.path)]: { stamp: 's', kind: 'vfx', reason: reasonHash(ENCRYPTED) } }
    const jobs = runGroups(keepAsked(keys, true, dismissedKeys(verdicts, saved)), byKey, () => true)
    console.assert(jobs.size === 1 && jobs.has(norm(on.path)), 'Update targets the enabled main beside the dismissed main')
    console.assert(runGroups(keys, byKey, () => true).get(norm(on.path))?.length === 2, 'two selected mains decrypt their shared container once')
    console.assert(runGroups(keys, byKey, k => k === norm(on.path)).has(norm(off.path)), 'a shared container rebuild covers a decrypt-only request')
    const unsafe = new Map(byKey).set(norm(off.path), { ...off, risky: 'mesh' })
    console.assert(runGroups(keys, unsafe, () => false).size === 2, 'a safety turn-off stays with its main file beside a container rebuild')
    console.assert(sentRows([off.path, off.path], [on]).map(m => m.path).join() === off.path, 'a copy that is sent runs itself, once, never the listed copy beside it')
  }
}
