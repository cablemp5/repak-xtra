import { Guides, ToolHint } from '../Guides'
import { APP_NAME } from '../edition'
// repakxtra: the VFX Updater window; mods that need an update come first, ticked, so a game update is one press of Update
import { useCallback, useEffect, useId, useRef, useState } from 'react'
import { flushSync } from 'react-dom'
import { invoke } from '@tauri-apps/api/core'
import { emit, emitTo, listen } from '@tauri-apps/api/event'
import { AlertTriangle, Archive, Check, LockOpen, ChevronDown, ChevronRight, Copy, ExternalLink, Eye, Info, FilePlus, Map as MapIcon, Palette, RefreshCw, RotateCcw, ScrollText, Search, Tag, X } from 'lucide-react'
import TitleBar from '../../components/TitleBar'
import { useGlobalTooltips } from '../../hooks/useGlobalTooltips'
import Checkbox from '../../components/ui/Checkbox'
import { SwapText } from '../motion'
import ConfirmRow from '../ConfirmRow'
import { GlideFill } from '../GlideFill'
import { cue } from '../sounds'
import { DEFAULT_FILTER, parseWords, readFilter, resetFilter, writeFilter, type ColorFilter } from './filter'
import { canonKey } from '../loadoutIdentity'
import { InLoadouts } from '../LoadoutTag'
import { modKey, useLoadouts } from '../loadoutStore'
import { BATCH_DONE_EVENT, DELETED_EVENT, DELETE_EVENT, FIXED_EVENT, onHandoff, openLoadoutInMain, onReport, takeHandoff, takeReport, utocOf, type BatchDone, type DeleteMessage, type Fixed } from './handoff'
import { batchProblem, batchText, plural, readResult, readingText, took } from './updaterText'
import { KEEP_ENCRYPTED, KEEP_NAME, ORIGINALS, REPAIR_POLICY, SAFE_OFF, claimRun, readKeepEncrypted, newRunToken, onRunChange, readNaming, readOriginals, readRepairPolicy, readSafety, releaseRun, retireUnsafe, runLock, type Naming, type Originals, type RepairPolicy, type RunLock, type Safety } from './prefs'
import { ExtractQueue, NEVER_TOUCH, leftOut, neverStates, plainReportError, STEPS, failedNext, fixVfxMod, incompleteAssets, neverTouched, refusal, repairOutcome, type AssetKind, type VfxReport } from './pipeline'
import { live as dismissals, noticeKey as norm, reasonHash, type Dismissals } from '../updateDismiss'
import { actionNeeds, addRows, afterDialog, allPicked, bulkPick, dismissedKeys, droppedOnReload, handoffPicks, moveModRow, queueOf, riskyRowVerdicts, shownNeeds } from './queue'
import { ENCRYPTED, SCAN_FINDINGS, VERDICTS_CHANGED, VERDICTS_RESCAN, isUnsupported, keptVerdict, mappingsChanged, rescanForced, resumeScan, skipsUpdater, verdictsChanged } from '../brokenMods'
import { sourceOf } from '../nexusSource'
import { openNexusPage } from '../nexus'
import { OpDialogs, opKind, opText, runOp } from '../opDialogs'
import { SCAN_DONE, SCAN_STARTED, SCAN_QUERY, modLabel, type ScanStep } from '../scanProgress'
import { HeroFilter, heroOfName } from '../heroFilter'
import { heroMatches } from '../heroAliases'
import './vfx.css'
import ModRowsSkeleton from '../ModRowsSkeleton'
import { modStem } from '../loadoutIdentity'

type Status = 'waiting' | 'running' | 'fixed' | 'nothing' | 'failed' | 'cancelled' | 'mappings' | 'refused'
type Run = { status: Status; step?: number; sub?: string; report?: VfxReport }
type Mod = { path: string; utoc: string; enabled: boolean; name: string; hero?: string | null; modified?: number; niagara?: boolean; materials?: boolean; ui?: boolean; markedOnly?: boolean
  /** A May crash mod the updater cannot rebuild (not a VFX or material mod), with why: Update turns it off */
  risky?: string }
type ModList = { mods: Mod[]; all: PakFile[]; problems: string[] }
type PakFile = { path: string; utoc_path?: string | null; enabled: boolean; custom_name?: string | null; character_name?: string | null; modified_date?: number }
type Verdict = { path: string; kind: string; reason: string; staleNiagara?: number; usmapWait?: number; offOnly?: boolean; stamp?: string; neverTouch?: boolean }
type Log = { time: string; text: string; type: string }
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
  localStorage.setItem(TIMES, JSON.stringify(t))
}
// fallback until this PC has updated any: averages from a 5-mods-per-kind release benchmark
const START = { n: 30_000, p: 12_000 }
/** One mod's expected time: its kind's median on this PC (3 runs or more), else the benchmark's. */
const expected = (t: Times, niagara?: boolean) => median(niagara ? t.n : t.p) ?? (niagara ? START.n : START.p)
/** A mod whose only finding is that it is encrypted: decrypted at once (pipeline.ts decryptOnly), about this long. */
const DECRYPT_MS = 1000
const timeLeft = (ms: number) => (ms < 60_000 ? 'under a minute' : `about ${plural(Math.round(ms / 60_000), 'minute')}`)

const NAMING_NOTE: Record<Naming, string> = {
  broken: 'Loadouts and tags stay on the update. The original is renamed to end in _BROKEN.',
  updated: 'The update ends in _UPDATED, and loadouts move to it. Updating it again makes _UPDATED_V2, then V3.',
}
// a partial update always keeps its original (it is what a full update starts from later), whatever is picked here
const PARTIAL_KEEPS = 'A partial update keeps its original, off, as _ORIGINAL, for a full update later.'
const ORIGINALS_NOTE: Record<Originals, string> = {
  off: `Kept in the mods folder, turned off, so only the update loads. ${PARTIAL_KEEPS}`,
  trash: `Turned off and moved to Recently deleted. Restore it in Settings within 7 days. ${PARTIAL_KEEPS}`,
  keep: `Left as they are. If one is on, turn it or its update off before playing. ${PARTIAL_KEEPS}`,
}
/** A rivals-depot USMAP's release, from its file name (5.3.2-3939753+++depot_marvel+S10.5_release-Marvel.usmap). */
const usmapRelease = (name?: string | null) => name?.match(/\+([^+]+?)-Marvel\.usmap$/i)?.[1]?.replace(/_/g, ' ') ?? null
// groups fold on open except Needs an update and Failed; a run unfolds what it works on, and a fold sticks for the session only
const GROUP_IDS = ['added', 'needs', 'waiting', 'failed', 'all', 'updating', 'updated']
const START_FOLDED = GROUP_IDS.filter(id => id !== 'needs' && id !== 'failed')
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

function filePicks(paths: string[], listed: Mod[], waits: Map<string, number>, banner: boolean, verdicts: Verdict[], saved: Dismissals) {
  const wanted = new Map(paths.map(path => { const row = fileRow(path, listed); return [rowKey(row), row] }))
  const present = new Set(listed.map(rowKey))
  const fresh = [...wanted.values()].filter(m => !present.has(norm(m.path)))
  const hidden = dismissedKeys(verdicts, saved)
  const { pick, byHand } = handoffPicks([...wanted.keys()].filter(k => !waits.has(k)), banner, hidden)
  return { fresh, pick, byHand: new Map(byHand.map(k => [k, hidden.get(k)!])) }
}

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

/** A mod not marked as needing an update, on hover: what ticking it does */
const NO_NEED = "Not marked as needing an update. Updating it rebuilds it on the game's current files anyway."
/** the Paks folder above the mods folder, else its parent: the extract tool only serves a folder named Paks */
function paksOf(modsDir: string) {
  const parts = modsDir.split(/(?=[\\/])/) // each piece keeps its leading slash
  const at = parts.map(p => p.replace(/^[\\/]/, '').toLowerCase()).lastIndexOf('paks')
  if (at >= 0) return parts.slice(0, at + 1).join('')
  const cut = Math.max(modsDir.lastIndexOf('/'), modsDir.lastIndexOf('\\'))
  return cut > 0 ? modsDir.slice(0, cut) : modsDir
}

const STATUS: Record<Status, string> = { waiting: 'Queued', running: 'Updating', fixed: 'Updated', nothing: 'Nothing to update', failed: 'Failed', cancelled: 'Cancelled', mappings: 'Waiting for mappings', refused: 'Not updated' }
/** The copy under Waiting for game mappings: a typical time, not a promise */
export const MAPPINGS_NOTE = 'Mappings usually arrive within 24 hours of a game update.'
const KIND_ORDER: AssetKind[] = ['failed', 'left', 'unreadable', 'added', 'updated', 'same', 'passed']
const KIND_LABEL: Record<AssetKind, string> = { updated: 'Rebuilt', same: 'Match the game', added: 'The mod\'s own', passed: 'Kept as they were', left: 'Left out', unreadable: 'Could not be read', failed: 'Not updated' }
/** An update that left out Niagara files made for an older game build: it works, without those effects' colors */
const isPartial = (r?: VfxReport) => r?.status === 'fixed' && (r.counts.left + r.counts.ownGame + r.counts.unreadable > 0 || r.assets.some(a => a.kind === 'failed') || Boolean(r.lost) || Boolean(r.gray))
/** under a partial update's Updated pill: how many of its files the game plays its own version of, and how many may show gray */
const keptText = (r: VfxReport) => {
  const effects = r.counts.left + r.counts.ownGame, files = incompleteAssets(r) - effects + (r.lost ?? 0)
  const parts = [effects ? plural(effects, 'effect') : '', files ? plural(files, 'file') : ''].filter(Boolean)
  return [parts.length ? `${parts.join(' and ')} ${effects + files === 1 ? 'uses' : 'use'} the game's version` : '', r.gray ? `${plural(r.gray, 'material')} may show gray` : ''].filter(Boolean).join(', and ')
}
console.assert(keptText({ counts: { left: 1, ownGame: 0, unreadable: 0 }, assets: [] } as unknown as VfxReport) === "1 effect uses the game's version"
  && keptText({ counts: { left: 2, ownGame: 1, unreadable: 0 }, assets: [], lost: 1 } as unknown as VfxReport) === "3 effects and 1 file use the game's version"
  && keptText({ counts: { left: 0, ownGame: 0, unreadable: 0 }, assets: [], gray: 7 } as unknown as VfxReport) === '7 materials may show gray', 'the kept line counts effects, then other files, then gray materials')
const statusText = (r: VfxReport) => (r.turnedOff && r.status !== 'fixed' ? `${r.counts.relaid ? 'Not updated' : 'May crash'}, turned off` : r.status === 'fixed' || r.status === 'failed' || r.status === 'mappings' || r.status === 'refused' ? repairOutcome(r) : STATUS[r.status])
const leftText = (r: VfxReport) => `Left out ${plural(r.counts.left, 'effect file')} made for an older game build, so the game uses its own and ${r.counts.left === 1 ? 'that effect shows' : 'those effects show'} their usual colors.`
/** Niagara files the update could not carry with today's USMAP: the game's own effect, for good (a partial repair). */
const ownText = (r: VfxReport) => (r.counts.ownGame ? `${plural(r.counts.ownGame, 'asset')} could not be carried, so ${r.counts.ownGame === 1 ? 'that effect shows' : 'those effects show'} the game's own colors.` : '')
const bare = (path: string) => modStem(fileName(path)).replace(/(_\d+)?_P$/i, '') // a mod's name, no priority suffix
const emptyCounts = () => ({ updated: 0, same: 0, added: 0, passed: 0, left: 0, ownGame: 0, unreadable: 0, changes: 0, relaid: 0 })
/** A row whose change was refused for the moment: why, with Try again. Its Needs update stays. */
const refusedReport = (mod: { utoc: string; name: string }, why: string, never = false): VfxReport => ({ mod: mod.utoc, name: mod.name, status: 'refused', error: why, assets: [], warnings: [], counts: emptyCounts(), ms: 0, steps: [], ...(never ? { never } : {}) })
/** A Failed row with no report this session: its kept outcome, or the _UNSUPPORTED mark an older Mod Updater gave it. */
export const savedFailure = (mod: { utoc: string; name: string; path: string }, o?: Outcome): VfxReport => ({ mod: mod.utoc, name: mod.name, status: 'failed', assets: [], warnings: [], counts: emptyCounts(), ms: 0, steps: [],
  error: o?.error || 'An older version of the Mod Updater could not update it and renamed it _UNSUPPORTED. Its name stays as it is.', strictOnly: o?.next === 'best', next: o?.next as VfxReport['next'] })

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

/** a failed run's report offers the one next step that fits: Retry in Best effort, Try again, or the mod's page */
function Report({ r, path, on, onRetry, onRetryBest, onUsmap, busy }: { r: VfxReport; path: string; on: boolean; onRetry: () => void; onRetryBest: () => void; onUsmap: () => void; busy: boolean }) {
  const [assets, setAssets] = useState(false)
  const [allWarnings, setAllWarnings] = useState(false)
  const groups = KIND_ORDER.map(k => [k, r.assets.filter(a => a.kind === k)] as const).filter(([, list]) => list.length)
  const warnings = allWarnings ? r.warnings : r.warnings.slice(0, 4)
  const warningList = r.warnings.length > 0 && <ul className="vf-warnings" aria-label="Warnings">
    {warnings.map((w, i) => <li key={i}>{w}</li>)}
    {r.warnings.length > 4 && <li className="vf-more"><button type="button" className="su-link" onClick={() => setAllWarnings(v => !v)}>{allWarnings ? 'Show fewer' : `Show all ${r.warnings.length}`}</button></li>}
  </ul>
  const next = r.status === 'failed' ? failedNext(r) : r.status === 'cancelled' || (r.status === 'refused' && !r.never) ? 'again' : null
  const page = next === 'page' ? sourceOf(path) : undefined // by the mod's own file: Nexus sources are kept by its name
  const err = r.error && r.status !== 'cancelled' ? plainReportError(r.error) : null
  return (
    <div className="vf-report">
      {r.status === 'fixed'
        ? <p className="vf-note">{r.counts.updated ? `Rebuilt ${r.counts.updated.toLocaleString()} of ${plural(r.assets.length, 'asset')} with ${plural(r.counts.changes, 'edit')}. ` : ''}{r.counts.left ? `${leftText(r)} ` : ''}{ownText(r) ? `${ownText(r)} ` : ''}{placedText(r)}</p>
        // no Cancelled line under a cancelled run's pill; a mappings error links to Advanced
        : err && <p className="vf-note" title={err.tip}>{err.text}{/mappings in Advanced/.test(err.text) && <>{' '}<button type="button" className="su-link" onClick={onUsmap}>Open the mappings setting</button></>}</p>}
      {(r.status === 'failed' || r.status === 'mappings' || r.status === 'refused') && !r.turnedOff && <p className="vf-note">No replacement was installed. The original keeps its name and loadouts, and is {on ? 'on' : 'off'} as before.</p>}
      {r.offError && <p className="vf-note">Safety could not turn it off ({r.offError.replace(/[.!]?\s*$/, '')}), so it is still on.</p>}
      {next === 'best' && <button type="button" className="row-action" disabled={busy} onClick={onRetryBest} title="Update this mod again with Best effort, which installs what could be rebuilt"><RotateCcw size={13} aria-hidden="true" /> Retry in Best effort</button>}
      {next === 'again' && <button type="button" className="row-action" disabled={busy} onClick={onRetry}><RotateCcw size={13} aria-hidden="true" /> Try again</button>}
      {next === 'page' && (page
        ? <button type="button" className="row-action" onClick={() => openNexusPage(page.id)} title="A newer copy from its author may work with this game version"><ExternalLink size={13} aria-hidden="true" /> Open mod page</button>
        : <p className="vf-note">A newer copy from its author may work with this game version.</p>)}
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

/** a VFX mod's row: tick, name, loadouts, On badge, and its step or result once run; why it needs an update is the tooltip */
function Row({ mod, rowKey, loadouts, run, needs, partial, waits, made, picked, open, busy, onPick, onToggle, onRetry, onRetryBest, onUsmap }: {
  mod: Mod; rowKey: string; loadouts: { id: string; name: string }[]; run?: Run; needs?: string; partial?: number; waits?: number
  /** made by this updater for the installed game: whether it left files out (true), or not (false) */
  made?: boolean; picked: boolean; open: boolean; busy: boolean; onPick: (v: boolean) => void; onToggle: () => void; onRetry: () => void; onRetryBest: () => void; onUsmap: () => void
}) {
  const status = run?.status
  const running = status === 'running'
  const step = run?.step ?? 0
  const whyId = useId()
  return (
    <li className={`mod-row vf-row${status ? ` is-${status}` : ''}${picked ? ' is-picked' : ''}`} title={needs ?? (run ? undefined : NO_NEED)} data-key={rowKey}>
      <Checkbox size="sm" className="vf-pick" checked={picked && !waits} isDisabled={busy || Boolean(waits)} disabled={busy || Boolean(waits)} onChange={onPick} aria-describedby={needs ? whyId : undefined}>
        {/* on is bold white, off is gray: no dot */}
        <span className={`vf-row-name${mod.enabled ? '' : ' is-off'}`} title={mod.enabled ? mod.path : `${mod.path} (off)`}>{mod.name}</span>
      </Checkbox>
      {/* badges take focus, so their explanation is read with the tick, for keyboard users too */}
      {needs && <span id={whyId} className="xtra-sr-only">{needs}</span>}
      {/* a May crash mod Update turns off says so */}
      {waits && !run?.report ? <span className="vf-needs is-waiting" tabIndex={0} title={needs}>Waiting for mappings</span>
        : needs && mod.risky && !run && <span className="vf-needs" tabIndex={0} title={`${needs} Update turns it off: nothing here can rebuild it.`}>May crash, turns off</span>}
      {made !== undefined && !run && !needs && <span className="vf-made" tabIndex={0} title={made
        ? "Updated here for this game version, without the Niagara files only the game's new mappings can rebuild. They show the game's usual colors until then."
        : 'Updated here for this game version.'}>Updated</span>}
      {mod.niagara && !partial && <span className="vf-niagara" tabIndex={0} title="Has Niagara effects (particle systems). When a game update changes them, the update rebuilds them on the new game files.">Niagara</span>}
      {partial && !run?.report ? (
        <span className="vf-partial" tabIndex={0} title={`${plural(partial, 'Niagara file')} ${partial === 1 ? 'was' : 'were'} made for an older game build. ${partial === 1 ? 'It' : 'They'} will be left out, so ${partial === 1 ? 'that effect shows' : 'those effects show'} the game's usual colors. The rest still updates, and the original is kept, off.`}>Partial</span>
      ) : null}
      {loadouts.length > 0 && <InLoadouts className="vf-loadouts" held={loadouts} open={id => void openLoadoutInMain(id)} />}
      {run?.report
        ? <button type="button" className={`vf-pill is-${status}`} aria-expanded={open} onClick={onToggle} title={open ? 'Hide the report' : 'Show the report'}>
            {run.report.status === 'failed' && <AlertTriangle size={12} className="vf-pill-icon" aria-hidden="true" />}
            <span className="vf-pill-label">{statusText(run.report)}{run.report.status === 'fixed' ? ` in ${took(run.report.ms)}` : ''}</span>
            <ChevronDown size={12} className="vf-caret" aria-hidden="true" />
          </button>
        : status && !(running && step) && <span className={`vf-status is-${status}`}>{STATUS[status]}</span>/* running: the bar and its line say it */}
      {run?.report && isPartial(run.report) && <p className="vf-kept">{keptText(run.report)}</p>}
      {running && step ? (
        <div className="vf-progress">
          <div className="vf-bar" role="progressbar" aria-valuenow={step} aria-valuemin={0} aria-valuemax={STEPS.length} aria-label={`${mod.name} progress`}>
            <GlideFill pct={((step - 1) / STEPS.length) * 100} next={(step / STEPS.length) * 100} />{/* a step counts nothing itself: the fill moves on through its part */}
          </div>
          {/* one line: what the step is doing now once it reports it, else its name. The footer announces the step: one live region, not two */}
          <p className="vf-step"><span className="vf-step-text t-shimmer">{run?.sub ? <span className="vf-step-sub">{run.sub}</span>/* plain: it changes many times a second, faster than a swap-in finishes */ : <SwapText text={STEPS[step - 1]} />}</span></p>
        </div>
      ) : null}
      {run?.report && <div className="t-acc-panel vf-row-panel" data-open={open}><div className="t-acc-panel-inner" {...folded(!open)}><Report r={run.report} path={mod.path} on={mod.enabled} onRetry={onRetry} onRetryBest={onRetryBest} onUsmap={onUsmap} busy={busy} /></div></div>}
    </li>
  )
}

/** a group folds to its heading, which holds the fold, the name, the count and the Select all and Clear controls */
function Group({ title, count, tone, open, onFold, all, none, busy, onPick, about, extra, selectable = true, children }: {
  title: string; count: number; tone?: 'needs' | 'failed' | 'busy' | 'done' | 'waiting'; open: boolean; onFold: () => void; all: boolean; none: boolean; busy: boolean; onPick: (on: boolean) => void
  /** one line under the heading, folded with the rows */
  about?: string
  /** a group's own action, beside Select all and Clear (Failed: delete the ticked ones) */
  extra?: React.ReactNode
  /** false: nothing to tick there (its mods wait, update now, or are done), so no Select all / Clear */
  selectable?: boolean; children: React.ReactNode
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
        {selectable && <span className="vf-selects">
          <button type="button" className="vf-select" disabled={busy || all} onClick={() => onPick(true)}>Select all</button>
          <button type="button" className="vf-select" disabled={busy || none} onClick={() => onPick(false)}>Clear</button>
          {extra}
        </span>}
      </div>
      <div className="t-acc-panel" data-open={open}><div className="t-acc-panel-inner" {...folded(!open)}>{about && <p className="vf-grp-note">{about}</p>}{children}</div></div>
    </section>
  )
}

/** Failed's own action: the ticked mods go to Recently deleted, after it asks. */
function DeleteTicked({ count, busy, onDelete }: { count: number; busy: boolean; onDelete: () => void }) {
  const [asking, setAsking] = useState(false)
  useEffect(() => { if (!count) setAsking(false) }, [count])
  if (!count) return null
  return (
    <>
      <button type="button" className="vf-select" disabled={busy} title="Delete the ticked mods that could not be updated. Settings > Recently deleted keeps them for 7 days."
        onClick={() => setAsking(true)}>Delete {count}</button>
      {asking && <ConfirmRow text={`Delete ${plural(count, 'mod')}?`} why="They move to Recently deleted for 7 days." yes={`Delete ${count}`}
        onYes={() => { setAsking(false); onDelete() }} onNo={() => setAsking(false)} />}
    </>
  )
}

/** one part of Advanced, built like a Settings section: icon, heading and state, one line of purpose, then its control */
function Section({ icon, title, state, about, children }: { icon: React.ReactNode; title: string; state?: React.ReactNode; about?: string; children: React.ReactNode }) {
  return (
    <section className="vf-set">
      <h3>{icon}{title}{state ? <span className="vf-set-state">{state}</span> : null}</h3>
      {about && <p className="vf-set-about">{about}</p>}
      {children}
    </section>
  )
}

/** A choice of a few, the width of the section: Settings' Launcher switch. What the picked one does goes under it. */
function Seg<T extends string>({ label, value, options, disabled, onChange, note }: {
  label: string; value: T; options: [T, string][]; disabled: boolean; onChange: (v: T) => void; note: string
}) {
  return (
    <>
      <div className="mod-state-filter vf-seg" role="group" aria-label={label}>
        {options.map(([v, text]) => <button key={v} type="button" aria-pressed={value === v} disabled={disabled} onClick={() => onChange(v)}>{text}</button>)}
      </div>
      <p className="vf-set-note">{note}</p>
    </>
  )
}

function ColorNames() {
  const [f, setF] = useState<ColorFilter>(readFilter)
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
    <Section icon={<Palette size={15} aria-hidden="true" />} title="Color names" state={custom ? 'Custom' : 'Default'}
      about="Which blueprint and data table colors carry over. Material parameters always do.">
      <div className="vf-names">
        <label>Carry names containing<input value={text.includes} onChange={e => save({ ...text, includes: e.target.value })} spellCheck={false} /></label>
        <label>Never carry names containing<input value={text.excludes} onChange={e => save({ ...text, excludes: e.target.value })} spellCheck={false} /></label>
      </div>
      <p className="vf-set-note">Separate words with commas. Case does not matter.</p>
      {/* the defaults are tuned for the game's materials: a change is easy to make and hard to notice going wrong */}
      <p className="vf-warn">
        <AlertTriangle size={14} aria-hidden="true" />
        <span>Changing these is not advised. A wrong name can leave a mod's colors out of its update.{' '}
          <button type="button" className="su-link" disabled={!custom} onClick={reset} title={custom ? undefined : 'These are the defaults'}>Reset to defaults</button></span>
      </p>
    </Section>
  )
}

export function VfxUpdaterPanel() {
  const [mods, setMods] = useState<Mod[] | null>(null)
  const [needs, setNeeds] = useState<Map<string, string>>(new Map()) // a mod's main file (norm) -> why it needs an update
  // the same facts for what a run does (Safety's turn-off, decrypt only), every one whatever the user dismissed (queue.ts)
  const [actNeeds, setActNeeds] = useState<Map<string, string>>(new Map())
  // rows the user ticked by hand while their notice was dismissed: a run takes them, never a tick from before (queue.ts)
  const byHand = useRef(new Map<string, string>()) // main path -> the dismissal it was ticked under
  const [made, setMade] = useState<Map<string, boolean>>(new Map()) // a mod's main file (norm) this updater made for this game -> partial
  const [repairPolicy, setRepairPolicy] = useState(readRepairPolicy)
  // a mod's main file (norm) -> the last attempt that left it as it was (Failed), kept through restarts (xtra_broken.rs)
  const [saved, setSaved] = useState<Map<string, Outcome>>(new Map())
  const savedRef = useRef(saved)
  savedRef.current = saved
  const [stale, setStale] = useState<Map<string, number>>(new Map()) // a mod's .utoc (norm) -> its Niagara files an update will leave out
  // a mod's .utoc (norm) -> files it rebuilds that a patch newer than the USMAP changed: it waits for that patch's USMAP
  const [waits, setWaits] = useState<Map<string, number>>(new Map())
  const autoWaits = useRef(waits)
  const waitsRef = useRef(waits)
  waitsRef.current = waits
  const [runs, setRuns] = useState<Record<string, Run>>({}) // by norm(path)
  const [picked, setPicked] = useState<Set<string>>(new Set()) // norm(path)
  const [q, setQ] = useState('')
  const [hero, setHero] = useState('') // '' = every hero (the same filter as a loadout's Add mods)
  const [foldedIds, setFoldedIds] = useState<string[]>(START_FOLDED)
  const [filterClosed, setFilterClosed] = useState<string[]>([]) // manual folds while a search or hero filter is active
  useEffect(() => { setFilterClosed([]) }, [q, hero])
  const loadouts = useLoadouts()
  const [open, setOpen] = useState<Set<string>>(new Set())
  const [paks, setPaks] = useState<string | null>(null)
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
  const [busy, setBusy] = useState(false)
  // the Library's mod checks (brokenMods.ts, the header's Scanning mods): Check starts them, this follows their progress
  const [scan, setScan] = useState<string | null>(null)
  const scanning = useRef(false)
  const scanVersion = useRef(0)
  const [incomplete, setIncomplete] = useState(false)
  const startScan = () => {
    scanVersion.current++
    scanning.current = true
    setScanMenu(null)
    setScan('Getting ready')
  }
  useEffect(() => {
    const step = listen<ScanStep>('mod-scan-progress', e => { if (scanning.current) setScan(modLabel(e.payload.path)) })
    const started = listen(SCAN_STARTED, startScan)
    const findings = listen<Verdict[]>(SCAN_FINDINGS, ({ payload }) => {
      if (!scanning.current) return
      const saved = dismissals.read()
      setNeeds(shownNeeds(payload, saved, norm))
      setActNeeds(actionNeeds(payload, saved, norm))
      setUncertain(new Map(payload.filter(v => v.kind === 'unknown').map(v => [norm(v.path), v.reason])))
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
  const [logs, setLogs] = useState<Log[]>([])
  const [copied, setCopied] = useState<string | null>(null)
  const [batch, setBatch] = useState<string[]>([]) // the run in progress, in order
  const [lastTook, setLastTook] = useState<number | null>(null) // how long the last batch ran, for its end line
  // the last batch's result stays in the footer until the ticks change, since a failed mod stays ticked and would otherwise vanish
  const [ended, setEnded] = useState<{ text: string; retry: string[]; edits: number } | null>(null)
  const [pickEdits, setPickEdits] = useState(0) // ticks changed by the user (not by a run)
  const pickEditsRef = useRef(0)
  pickEditsRef.current = pickEdits
  const [reload, setReload] = useState(0)
  const [listedAt, setListedAt] = useState(-1)
  const library = useRef<PakFile[]>([])
  // Try again: reading the mods folder again shows how far it is and then what it found, also when nothing changed
  const [again, setAgain] = useState<{ phase: 'reading'; done: number; total: number } | { phase: 'done'; problems: number } | null>(null)
  const tryAgain = () => { cue('select'); setAgain({ phase: 'reading', done: 0, total: 0 }); setReload(n => n + 1) }
  useEffect(() => {
    const un = listen<{ done: number; total: number }>('vfx_mods_progress', e => setAgain(a => (a?.phase === 'reading' ? { ...a, ...e.payload } : a)))
    return () => { void un.then(f => f()) }
  }, [])
  // an update starting ends a read that was still going (the load below stops), so "Reading…" never stays up through the batch
  useEffect(() => { if (busy) setAgain(a => (a?.phase === 'reading' ? null : a)) }, [busy])
  useEffect(() => {
    if (again?.phase !== 'done') return
    if (again.problems === 0) cue('success', { emphasis: 'subtle' })
    // oxlint-disable-next-line no-restricted-globals -- a real delay: the result stays a moment, a problem stays in its warning below
    const t = setTimeout(() => setAgain(null), 8000)
    return () => clearTimeout(t)
  }, [again])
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
    const uns = [listen(VERDICTS_CHANGED, again), listen<string[] | null>(VERDICTS_RESCAN, e => { if (!e.payload?.length) again() })]
    return () => { uns.forEach(un => void un.then(f => f())) }
  }, [])
  const [loadError, setLoadError] = useState<string | null>(null) // the mods folder could not be read (the last list stays)
  const [scanProblems, setScanProblems] = useState<string[]>([]) // folders or mods the last read could not open
  const [held, setHeld] = useState<RunLock | null>(null) // who holds the run lock (prefs.ts), this window or another
  const myToken = useRef<string | null>(null) // this window's run, while it holds the lock
  const busyRef = useRef(false)
  const [deleting, setDeleting] = useState(false) // Failed's Delete is with the Library (its game-open dialog can hold it): Update and a second Delete wait
  const deletingRef = useRef<{ id: string; paths: string[]; timer?: ReturnType<typeof setInterval>; checking?: boolean } | null>(null)
  const [uncertain, setUncertain] = useState(new Map<string, string>())
  const [checkError, setCheckError] = useState(false) // which mods need an update could not be checked
  const [, bump] = useState(0)
  const cancel = useRef(false)
  const seeded = useRef(false) // the mods that need an update are ticked once, when the list first arrives
  const handed = useRef<{ paths: string[]; start: boolean; banner?: boolean } | null>(null) // mods the main window sent, ticked once the list is in
  const [autoRun, setAutoRun] = useState<string[] | null>(null) // exactly the mods the Library's notice sent, updated as soon as possible
  const groupOf = useRef(new Map<string, string>()) // each shown mod's group, so a run can unfold where it works
  const progress = useRef<((message: string, final?: boolean) => void) | null>(null)
  const runsRef = useRef(runs)
  const orderRef = useRef<string[]>([]) // the list's order, top to bottom, for the order a batch runs in
  const modStart = useRef(0)
  const [, tick] = useState(0) // the time left counts down while a batch runs
  runsRef.current = runs
  const modsRef = useRef(mods)
  modsRef.current = mods
  // mods the list does not show (another type, or outside the mods folder), chosen by their .utoc: kept through reloads
  const [added, setAdded] = useState<Mod[]>([])
  const addedRef = useRef(added)
  const verdictsRef = useRef<Verdict[]>([]) // the last load's verdicts, every one (dismissed too)
  const hiddenRef = useRef(new Set<string>()) // the main paths of mods whose notice is dismissed, at the last load
  addedRef.current = added

  useEffect(() => { if (!busy) return; const t = setInterval(() => tick(n => n + 1), 1000); return () => clearInterval(t) }, [busy])
  const addLog = useCallback((text: string, type = 'info') => setLogs(l => [...l.slice(-999), { time: new Date().toLocaleTimeString(), text, type }]), [])
  const patch = (key: string, p: Partial<Run>) => setRuns(r => ({ ...r, [key]: { ...(r[key] ?? { status: 'waiting' }), ...p } }))
  const pick = (keys: string[], on: boolean) => setPicked(s => { const n = new Set(s); keys.forEach(k => (on ? n.add(k) : n.delete(k))); return n })
  const userPick = (keys: string[], on: boolean) => { pick(keys, on); setPickEdits(++pickEditsRef.current) }
  const dismissedNow = () => dismissedKeys(verdictsRef.current, dismissals.read())
  // a tick by hand (a row, a mod sent here or chosen with Add .utoc): one on a dismissed row is the user's own choice
  const handPick = (keys: string[], on: boolean) => { const d = dismissedNow(); keys.forEach(k => { const at = on ? d.get(k) : undefined; if (at) byHand.current.set(k, at); else byHand.current.delete(k) }); userPick(keys, on) }

  // where the game is, its build, the USMAP (checked against rivals-depot once, quietly)
  useEffect(() => {
    invoke<string | null>('get_game_path').then(dir => {
      if (!dir) return
      setPaks(paksOf(dir))
    }).catch(() => {})
    invoke<GameBuild>('xtra_game_build').then(setBuild).catch(() => {})
    const before = selection.current
    invoke<{ usmapPath?: string | null }>('vfx_get_settings').then(s => { if (before === selection.current && s?.usmapPath) setUsmap(s.usmapPath) }).catch(() => {})
    invoke<Usmap>('vfx_check_usmap_update', { force: false })
      .then(r => { if (before !== selection.current) return; setUsmapInfo(r); if (r.localPath && !r.skipped) setUsmap(r.localPath) })
      .catch(e => addLog(`USMAP check failed: ${e}`, 'warning'))
      .finally(() => setChecking(false))
  }, [addLog])

  // the game's file index loads while the list is read, so the first mod does not wait for it (xtra_vfx.rs xtra_vfx_warm)
  useEffect(() => { if (paks) void invoke('xtra_vfx_warm', { gamePaks: paks }).catch(() => {}) }, [paks])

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
        let listed = [...read, ...addedRef.current.filter(a => !read.some(m => norm(m.path) === norm(a.path)))]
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
          .some(([p, o]) => o.status === 'failed' && !skipsUpdater(p) && !listedPaths.has(norm(p)))
        if (!live) return
        if (failedElsewhere || verdicts.some(v => v.kind === 'vfx' && /\.(pak|bak_repak)$/i.test(v.path) && !skipsUpdater(v.path) && !listedPaths.has(norm(v.path)))) {
          const again = await invoke<ModList>('xtra_vfx_mods').catch(() => null)
          if (!live) return
          listed = [...listed, ...(again?.mods ?? []).filter(m => m.markedOnly && !skipsUpdater(m.path) && !listedPaths.has(norm(m.path)))]
        }
        const ours = await invoke<{ path: string; partial: boolean; current: boolean }[]>('xtra_made_mods', { modPaths: listed.map(m => m.path) }).catch(() => [])
        if (!live) return
        // listed only for its marks: kept only with a verdict, or a kept failed update for that copy
        const failedAt = new Set(Object.entries(outcomes).filter(([, o]) => o.status === 'failed').map(([p]) => norm(p)))
        listed = listed.filter(m => !m.markedOnly || failedAt.has(norm(m.path)) || isUnsupported(m.path) || verdicts.some(v => norm(m.path) === norm(v.path)))
        const inList = new Set(listed.map(rowKey))
        const files = new Map(all.map(m => [norm(m.path), m]))
        // a dismissed mod keeps its row, so Update still turns it off; a screen shake or FOV slider mod gets no row
        const risky: Mod[] = riskyRowVerdicts(verdicts, inList, norm).filter(v => !v.neverTouch && /\.pak$/i.test(v.path) && !skipsUpdater(v.path)).map(v => {
          const m = files.get(norm(v.path))
          return { path: v.path, utoc: m?.utoc_path || utocOf(v.path), enabled: true, name: m?.custom_name?.trim() || modStem(fileName(v.path)).replace(/(_\d+)?_P$/i, ''),
            hero: m?.character_name ?? null, modified: m?.modified_date, risky: v.reason }
        })
        // a May crash mod nothing here fixes (a mesh with bones its skeleton lacks) is turned off, not rebuilt
        const marked = new Set(listed.filter(m => m.markedOnly).map(rowKey))
        const offOnly = new Map(verdicts.filter(v => v.offOnly || v.kind === 'risky' && marked.has(norm(v.path))).map(v => [norm(v.path), v.reason]))
        // off too: rebuilt, it would come back on (it was turned off to stay safe) with the same mesh
        const list = [...listed.map(m => (offOnly.has(norm(m.path)) ? { ...m, risky: offOnly.get(norm(m.path)) } : m)), ...risky]
        // a VFX or material mod that may crash and is on is rebuilt like one that needs an update, as the Library's notice counts it
        const n = shownNeeds(verdicts, saved, norm)
        const present = new Set(list.map(rowKey))
        setStale(new Map(verdicts.filter(v => v.kind === 'vfx' && v.staleNiagara && present.has(norm(v.path))).map(v => [norm(v.path), v.staleNiagara!])))
        // a mod that may crash waits too when an update found it needs mappings; a check that could not run keeps the old waits
        const nowWaits = failed ? waitsRef.current : new Map(verdicts.filter(v => v.kind !== 'broken' && v.usmapWait && present.has(norm(v.path))).map(v => [norm(v.path), v.usmapWait!]))
        // mods the new mappings let through move to Needs an update, ticked like the rest there
        const automatic = !scanning.current && !incomplete && !pickEditsRef.current && !failed
        if (automatic) {
          if (seeded.current) pick(list.filter(m => autoWaits.current.has(norm(m.path)) && !nowWaits.has(norm(m.path)) && n.has(norm(m.path))).map(rowKey), true)
          autoWaits.current = nowWaits
        }
        setWaits(nowWaits)
        const failedNow = new Map(Object.entries(outcomes).filter(([, o]) => o.status === 'failed').map(([p, o]) => [norm(p), o]))
        const was = savedRef.current // read before the batch: the runs updater below runs after this render's saved
        setSaved(failedNow)
        // this session's failures are judged again once their kept outcome stops holding; one never kept stays
        setRuns(rs => { const gone = list.filter(m => (rs[norm(m.path)]?.status === 'failed' && (rs[norm(m.path)]?.report?.kept || was.has(norm(m.path))) && !failedNow.has(norm(m.path))) || (rs[norm(m.path)]?.status === 'mappings' && !nowWaits.has(norm(m.path)))).map(rowKey); if (!gone.length) return rs; const n = { ...rs }; gone.forEach(k => delete n[k]); return n })
        setMods(list)
        setListedAt(reload)
        setScanProblems(problems)
        setAgain(a => (a?.phase === 'reading' ? { phase: 'done', problems: problems.length } : a)) // only the read Try again asked for, not a later one
        setUncertain(new Map(verdicts.filter(v => v.kind === 'unknown').map(v => [norm(v.path), v.reason])))
        setNeeds(n)
        setActNeeds(actionNeeds(verdicts, saved, norm))
        setMade(new Map(ours.filter(x => x.current).map(x => [norm(x.path), x.partial])))
        // a tick on a mod dismissed since the last load goes (one ticked again by hand after that stays)
        const hidden = dismissedKeys(verdicts, saved)
        const hiddenNow = new Set(hidden.keys())
        // never a tick by hand made under the dismissal this reload sees (queue.ts)
        const newlyHidden = droppedOnReload([...hiddenNow].filter(k => !hiddenRef.current.has(k)), hidden, byHand.current)
        hiddenRef.current = hiddenNow
        setPicked(p => { const kept = [...p].filter(k => present.has(k) && !nowWaits.has(k) && !newlyHidden.includes(k)); return kept.length === p.size ? p : new Set(kept) }) // an update elsewhere can rename or remove one, and a waiting mod is never ticked
        setCheckError(failed)
        if (!seeded.current && automatic) {
          seeded.current = true
          // every flagged mod: one Update covers them all. Not one waiting for mappings, nor one that failed last time
          pick(list.filter(m => n.has(norm(m.path)) && !nowWaits.has(norm(m.path)) && !failedNow.has(norm(m.path))).map(rowKey), true)
        }
      })
      .catch(e => { if (live) { setLoadError(String(e)); setAgain(null); setMods(m => m ?? []); addLog(`Could not read the mods folder: ${e}`, 'error') } })
    return () => { live = false }
  }, [busy, reload, addLog, incomplete])

  const choosePaths = (paths: string[], banner: boolean) => {
    const { fresh, pick, byHand: mine } = filePicks(paths, modsRef.current ?? [], waitsRef.current, banner, verdictsRef.current, dismissals.read())
    if (fresh.length) { setAdded(a => addRows(a, fresh, rowKey)); setMods(m => addRows(m ?? [], fresh, rowKey)) } // never twice for one row: a handoff waits on the door, so two can overlap (queue.ts)
    for (const [key, dismissal] of mine) byHand.current.set(key, dismissal)
    userPick(pick, true)
    return pick
  }

  // mods handed over by the main window: ticked (once the list is in), the Library's notice too: the user presses Update
  useEffect(() => {
    const take = (h: { paths: string[]; start: boolean; banner?: boolean }) => { if (h.paths.length) handed.current = h }
    const h = takeHandoff()
    if (h) take(h)
    return onHandoff(h => { take(h); bump(n => n + 1) }) // a render, so the effect below sees it
  }, [])
  useEffect(() => {
    const sent = handed.current
    if (!sent || !mods) return
    handed.current = null
    seeded.current = true // before the check below: the list's own first ticks never join these
    // repakxtra: never a screen shake or FOV slider mod sent here (xtra_never_touch.rs): said once, never a row
    void withoutNeverTouch(sent.paths).then(paths => {
      const keys = choosePaths(paths, Boolean(sent.banner))
      if (sent.start && keys.length) setAutoRun(prev => [...new Set([...(prev ?? []), ...keys])])
    })
  })

  // repakxtra: the door (xtra_never_touch.rs) leaves out screen shake and FOV slider mods; an unanswered one goes on to fixVfxMod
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
    const show = (r: VfxReport) => {
      const key = norm(r.placed?.fixed ?? fileRow(r.mod, modsRef.current ?? []).path)
      setRuns(rs => ({ ...rs, [key]: { status: r.status, report: r } }))
      setOpen(o => new Set(o).add(key))
      setQ('')
      setHero('') // clear active search or hero filters so the reported mod is always visible
      const reportGroup = r.status === 'fixed' ? 'updated' : r.status === 'failed' ? 'failed' : r.status === 'mappings' ? 'waiting' : 'needs'
      setFoldedIds(f => f.filter(x => x !== reportGroup)) // reveal only this report's group, keeping other manual folds
      setFilterClosed(f => f.filter(x => x !== reportGroup))
      setReload(n => n + 1)
      setTimeout(() => document.querySelector(`[data-key="${CSS.escape(key)}"]`)?.scrollIntoView({ block: 'center', behavior: 'smooth' }), 600)
    }
    const r = takeReport()
    if (r) show(r)
    return onReport(show)
  }, [])

  // Rust steps report inside the step (types read so far)
  useEffect(() => {
    const un = listen<{ message: string; current?: number; total?: number }>('vfx_progress', e => {
      // a command's closing done line can land after the next step started and stand in for its name, so it is skipped
      if (e.payload?.message && !/^(Extracted|Converted) \d|created successfully$/.test(e.payload.message)) progress.current?.(e.payload.message, Boolean(e.payload.total) && e.payload.current === e.payload.total)
    })
    return () => { un.then(f => f()) }
  }, [])

  const usmapCheck = async (force: boolean) => {
    const before = selection.current
    setChecking(true)
    try {
      const r = await invoke<Usmap>('vfx_check_usmap_update', { force })
      if (before !== selection.current) return
      setUsmapInfo(r)
      if (r.localPath && !r.skipped) setUsmap(r.localPath)
      if (r.updated) { setReload(n => n + 1); void mappingsChanged() } // the same path can hold new mappings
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

  // any mod by its .utoc, ticked: one in the list is just ticked, any other joins it under Chosen files
  const addUtoc = async () => {
    const { open: choose } = await import('@tauri-apps/plugin-dialog')
    const p = await choose({ multiple: true, filters: [{ name: 'IoStore mod', extensions: ['utoc'] }] })
    const paths = await withoutNeverTouch(p ? (Array.isArray(p) ? p : [p]) : [])
    if (!paths.length) return
    setQ('')
    setHero('')
    choosePaths(paths, false)
    showAdvanced(false)
  }

  const elsewhere = busy || !held || held.token === myToken.current ? null : held
  const listPaused = loadError?.startsWith('List paused.')
  const lock = busy ? null : scan ? 'Scanning mods…' : listPaused ? 'Resume the scan before updating.' : incomplete ? 'Scan stopped. Use Scan to finish checking mods before updating.' : listedAt !== reload ? loadError ?? 'Reading mods…' : elsewhere ? `Updating ${elsewhere.name ?? 'a mod'} elsewhere. Update waits for it.` : checking ? 'Checking for newer game mappings…' : !usmap ? 'Choose a game mappings file first' : usmapOk === false ? 'The game mappings file is missing' : !paks ? 'Set the game folder in Setup first' : null

  const asking = useRef(false) // the game open dialog is up for a run
  // `handoff`: `keys` came from the Library's banner, checked again for dismissals after the dialog (a retry is not)
  const run = useCallback(async (keys?: string[], policy?: RepairPolicy, handoff = false) => {
    if (asking.current || deletingRef.current || scanning.current || incomplete || listedAt !== reload) return
    const version = scanVersion.current
    const byKey = new Map((modsRef.current ?? []).map(m => [rowKey(m), m]))
    const rank = new Map(orderRef.current.map((k, i) => [k, i]))
    // ticks: never one inherited from before a dismissal, read now (queue.ts). `keys` were asked for by name (a retry, the Library)
    const asked = (keys ?? queueOf([...picked], dismissedNow(), byHand.current).filter(k => !isDone(runsRef.current[k]?.status))).filter(k => byKey.has(k))
    // top of the list first, but decrypt-only mods go first: a second each, so most of an encrypted library is done in minutes
    const quick = (k: string) => !keepEncrypted && Boolean(actNeeds.get(norm(byKey.get(k)!.path))?.startsWith(ENCRYPTED))
    let todo = asked.filter(k => !waitsRef.current.has(k))
      .sort((a, b) => Number(quick(b)) - Number(quick(a)) || (rank.get(a) ?? Infinity) - (rank.get(b) ?? Infinity))
    const skipped = asked.length - todo.length // their update waits for the USMAP of this game build
    if (skipped) addLog(`${plural(skipped, 'mod')} ${skipped === 1 ? 'is' : 'are'} waiting for game mappings and ${skipped === 1 ? 'was' : 'were'} skipped.`, 'warning')
    if (!todo.length || !usmap || !paks) return
    // repakxtra: the door as the queue is built: a screen shake or FOV slider mod is left out, the rest go on
    asking.current = true
    try {
      const ok = new Set((await withoutNeverTouch(todo.map(k => byKey.get(k)!.path))).map(norm))
      todo = todo.filter(k => ok.has(norm(byKey.get(k)!.path)))
    } finally { asking.current = false }
    if (!todo.length) return
    // asks whether the mods can change now: a game open or a loaded mod waits on a question; anything else says why
    const ready = (ks: string[], inRun: boolean) => {
      const ms = ks.filter(k => !(byKey.get(k)!.risky && !safeOff))
      const utoc = (k: string) => byKey.get(k)!.utoc
      return invoke('xtra_vfx_ready', { rebuild: ms.filter(k => !quick(k)).map(utoc), decrypt: ms.filter(quick).map(utoc), run: inRun })
    }
    asking.current = true
    let left: unknown
    try {
      if (!(await runOp(`update ${todo.length === 1 ? 'this mod' : plural(todo.length, 'mod')}`, () => ready(todo, false), { modes: false }))) return
    } catch (e) { left = e } finally { asking.current = false }
    if (scanning.current || version !== scanVersion.current) return
    // a notice dismissed while that dialog was up: its tick from before never runs (queue.ts)
    todo = afterDialog(todo, Boolean(keys), handoff, dismissedNow(), byHand.current)
    if (!todo.length && left === undefined) return
    if (left !== undefined) {
      addLog(opText(left), 'warning')
      cue('warning')
      setEnded({ text: opText(left), retry: todo, edits: pickEditsRef.current })
      return
    }
    const now = new Set((modsRef.current ?? []).map(rowKey))
    todo = todo.filter(k => now.has(k) && !waitsRef.current.has(k)) // the list can change while the dialog waits
    if (!todo.length) return
    const jobs = runGroups(todo, byKey, quick)
    todo = todo.filter(key => jobs.has(key))
    const token = newRunToken()
    if (!(await claimRun(token, byKey.get(todo[0])?.name))) { addLog(await runLock() ? 'Another update is running. Try again when it is done.' : 'Try again when the scan finishes.', 'warning'); return }
    if (scanning.current || version !== scanVersion.current) { await releaseRun(token); return }
    myToken.current = token
    // the run in view: a filter that hides a mod clears, and Updating, where its mods move, unfolds
    if (todo.some(k => !groupOf.current.has(k))) { setQ(''); setHero('') }
    const unfold = new Set(['updating'])
    setFoldedIds(f => (f.some(id => unfold.has(id)) ? f.filter(id => !unfold.has(id)) : f))
    setFilterClosed(f => (f.some(id => unfold.has(id)) ? f.filter(id => !unfold.has(id)) : f))
    setBusy(true); setBatch(todo); setLastTook(null); setEnded(null); cancel.current = false
    const startedAt = performance.now()
    todo.forEach(k => patch(k, { status: 'waiting', step: undefined, sub: undefined, report: undefined }))
    setOpen(o => { const n = new Set(o); todo.forEach(k => n.delete(k)); return n }) // a retried mod's new result starts folded too
    const filter = readFilter()
    let refused = 0 // refused for the moment: each keeps its tick and its Needs update
    let fixed = 0, failed = 0, partial = 0, cleared = 0, turnedOff = 0, waiting = 0 // cleared: Nothing to update, so no longer flagged
    const retry: string[] = [], stopped: string[] = [], broke: string[] = []
    // Keep the result on the main file returned by a rename or turn-off.
    const moveTo = (key: string, file: string) => {
      const moved = norm(file)
      if (moved === key) return
      setRuns(rs => { const { [key]: v, ...rest } = rs; return v ? { ...rest, [moved]: v } : rs })
      setOpen(o => { if (!o.has(key)) return o; const n = new Set(o); n.delete(key); n.add(moved); return n })
      setBatch(b => b.map(x => (x === key ? moved : x)))
      retry.forEach((x, i) => { if (x === key) retry[i] = moved })
      setMods(ms => (ms ? moveModRow(ms, key, file, rowKey) : ms))
      setAdded(a => a.map(m => (norm(m.path) === key ? chosenMod(utocOf(file), file) : m))) // a chosen mod's update stays in the list
    }
    // what a finished update changes: its row, the counts and the main window
    const finish = async (key: string, r: VfxReport) => {
      patch(key, { status: r.status, report: r, sub: undefined })
      // a decrypt alone says nothing about how long a rebuild takes, so it is not timed
      if (r.status !== 'cancelled' && r.ms > 0 && !r.decrypted) rememberTime(r.assets.some(a => /^(NS|NE)_/i.test(a.name)), r.ms)
      if (r.status === 'fixed') fixed++
      if (isDone(r.status)) {
        pick(jobs.get(key)!, false)
        setSaved(s => { if (!s.has(key)) return s; const n = new Map(s); n.delete(key); return n })
      }
      if (r.status === 'nothing') cleared++
      if (r.turnedOff) turnedOff++
      if (isPartial(r)) partial++ // installed and verified: a success, its pill says Updated with a line on what uses the game's version
      // a failure leaves the mod as it was, so its row moves to Failed; the footer retries only those another try may pass
      if (r.status === 'failed') { failed++; broke.push(key); pick([key], false); if (failedNext(r) === 'again') retry.push(key) }
      if (r.status === 'cancelled') { stopped.push(key); retry.push(key) }
      if (r.status === 'refused') { refused++; if (!r.never) retry.push(key) } // never-touch: nothing to try again
      // it needs the game's new mappings first: waits under Waiting for game mappings, never a failure
      if (r.status === 'mappings') { waiting++; pick([key], false); setWaits(w => (w.has(key) ? w : new Map(w).set(key, 1))) }
      // the main window reloads and moves loadouts from the original to the update (a no-op when the update kept the name)
      if (r.decrypted) await emit('mods_dir_changed').catch(() => {})
      // an update of a mod an older updater marked _UNSUPPORTED can lose the mark on placing; the log says when the name was taken
      const fixedFile = r.placed?.fixed
      if (fixedFile && isUnsupported(fixedFile)) addLog('Its update keeps the _UNSUPPORTED name.', 'warning')
      if (r.placed) await emitTo('main', FIXED_EVENT, { from: r.placed.source, to: fixedFile!, swap: true, original: r.placed.original } satisfies Fixed).catch(e => addLog(`Loadouts may still point at the old copy. Re-add the updated mod to them: ${e}`, 'warning')) // repakxtra: said, not swallowed
      if (fixedFile) moveTo(key, fixedFile)
      else if (r.turnedOff) moveTo(key, r.mod)
    }
    const refuse = (key: string, why: string, never = false) => { patch(key, { status: 'refused', report: refusedReport(byKey.get(key)!, why, never) }); refused++; if (!never) retry.push(key) }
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
    const batch = new ExtractQueue()
    try {
    for (const [index, key] of todo.entries()) {
      if (over.has(key)) continue
      const mod = byKey.get(key)!
      // one that could not go in is not rebuilt. A May crash mod is only turned off, or left on: turning it off asks itself
      const why = !cancel.current && !mod.risky ? await ready([key], true).then(() => null, e => e) : null
      if (why && !cancel.current) { refuse(key, opText(why)); if (!['loaded', 'locked'].includes(opKind(why) ?? '')) await stopRest(key); continue }
      if (!cancel.current) await claimRun(token, mod.name) // the lock says which mod, for the other window's message
      if (cancel.current) { patch(key, { status: 'cancelled' }); stopped.push(key); retry.push(key); continue }
      if (mod.risky && !safeOff) {
        // Safety: Leave it on. Nothing here rebuilds it, so it stays exactly as it was, flag and all
        patch(key, { status: 'nothing', report: { mod: mod.utoc, name: mod.name, status: 'nothing', error: `May crash: ${mod.risky} Left on, as Safety says.`,
          assets: [], warnings: [], counts: { updated: 0, same: 0, added: 0, passed: 0, left: 0, ownGame: 0, unreadable: 0, changes: 0, relaid: 0 }, ms: 0, steps: [] } })
        continue
      }
      if (mod.risky) {
        // nothing here rebuilds it, so it is turned off as Safety says; asked again right before, since it may now be a never-touch mod
        if (!(await withoutNeverTouch([mod.path])).length) { refuse(key, NEVER_TOUCH, true); continue } // said once in the log, nothing to try again
        const off = await retireUnsafe(mod.path, `May crash: ${mod.risky}`).then(r => ({ ok: true, path: r, why: '', refused: false, never: false }), e => ({ ok: false, path: null, why: refusal(e) ?? String(e), refused: Boolean(refusal(e)), never: neverTouched(e) }))
        if (off.refused) {
          refuse(key, off.why, off.never)
          addLog(`${mod.name}: ${off.why}`, 'warning')
          if (!off.never) await stopRest(key) // one the Mod Updater never touches is left out alone
          continue
        }
        const report: VfxReport = { mod: off.path ?? mod.path, name: mod.name, status: off.ok ? 'nothing' : 'failed', turnedOff: Boolean(off.path),
          error: off.ok ? `May crash: ${mod.risky} ${!off.path ? 'It was already off, so nothing changed.' : 'Turned off, so it cannot crash the game.'}` : `Could not turn it off: ${off.why}`,
          assets: [], warnings: [], counts: { updated: 0, same: 0, added: 0, passed: 0, left: 0, ownGame: 0, unreadable: 0, changes: 0, relaid: 0 }, ms: 0, steps: [] }
        patch(key, { status: report.status, report })
        addLog(off.ok ? (!off.path ? `${mod.name} may crash the game and was already off.` : `Turned ${mod.name} off: it may crash the game.`) : `${mod.name}: ${report.error}`, 'warning')
        if (off.path) { turnedOff++; moveTo(key, off.path) }
        if (off.ok) pick([key], false)
        else { failed++; broke.push(key); retry.push(key) }
        continue
      }
      patch(key, { status: 'running', step: 1 })
      modStart.current = performance.now()
      addLog(`Updating ${mod.name}`)
      let lastProgress = -Infinity
      let pending: string | undefined
      let timer: ReturnType<typeof setTimeout> | undefined
      const flushProgress = () => {
        clearTimeout(timer)
        timer = undefined
        if (pending === undefined) return
        patch(key, { sub: pending })
        pending = undefined
        lastProgress = performance.now()
      }
      progress.current = (message, final) => {
        pending = message
        const wait = 100 - (performance.now() - lastProgress)
        if (final) flushSync(flushProgress)
        else if (wait <= 0) flushProgress()
        else timer ??= setTimeout(flushProgress, wait)
      }
      const nextKey = todo[index + 1]
      const next = nextKey && !over.has(nextKey) && !quick(nextKey) ? byKey.get(nextKey) : undefined
      const r = await fixVfxMod({
        batch, nextMod: next && !next.risky ? next.utoc : undefined,
        // Retry in Best effort: that mod alone, this once
        policy: policy ?? repairPolicy,
        // new mappings mid-run: the next mod reads them
        modPath: mod.utoc, mainPath: mod.path, usmapPath: usmapRef.current ?? usmap, gamePaksPath: paks, turnOffOriginal: originals !== 'keep', trashOriginal: originals === 'trash', keepName, filter,
        safeOff: safeOff && actNeeds.has(norm(mod.path)), // a flagged mod a run proves crashes the game: a failed run leaves every mod as it was
        keepEncrypted, decryptOnly: actNeeds.get(norm(mod.path))?.startsWith(ENCRYPTED),
        log: addLog, cancelled: () => cancel.current,
        onStep: s => { flushProgress(); patch(key, { step: s.step, sub: undefined }) },
        onProgress: (current, total, message) => progress.current?.(message, current === total),
      })
      flushProgress()
      progress.current = null
      await finish(key, r)
      // one the Mod Updater never touches is left out alone, any other refusal stops the rest
      if (r.status === 'refused' && !r.never) await stopRest(key)
    }
    } finally { await batch.close() }
    if (fixed || turnedOff) await emit('mods_dir_changed').catch(() => {})
    await releaseRun(token)
    myToken.current = null
    // after the lock (a mod whose classes are still to be read waits while it is held): the Library reads the flags again (a failure clears Needs update)
    if (cleared || fixed || turnedOff || failed || waiting || refused) await verdictsChanged()
    setLastTook(performance.now() - startedAt)
    const counts = { total: todo.length, fixed, partial, failed: broke.length, refused, waiting, turnedOff, cancelled: stopped.length, nothing: cleared }
    const text = batchText(counts, performance.now() - startedAt)
    setEnded({ text, retry, edits: pickEditsRef.current })
    // the main window says it in a toast: this window is often behind the game or the Library by now
    void emitTo('main', BATCH_DONE_EVENT, { text, problem: batchProblem(counts) } satisfies BatchDone).catch(() => {})
    cue(failed || refused ? 'warning' : 'success', { emphasis: fixed > 1 ? undefined : 'subtle' }) // a problem is a warning, never an error sound
    setBusy(false); setCancelling(false)
  }, [picked, usmap, paks, originals, keepName, safety, needs, actNeeds, repairPolicy, keepEncrypted, addLog, listedAt, reload, incomplete])

  // the Library's notice updates exactly the mods it sent, once the list and USMAP are ready
  useEffect(() => {
    if (autoRun && mods && !lock && !busy) {
      // checked again as it starts: never a mod whose notice was dismissed since it was sent
      const d = dismissedNow()
      const keys = autoRun.filter(k => !d.has(k))
      setAutoRun(null)
      if (keys.length) void run(keys, undefined, true)
    }
  }, [mods, lock, busy, run, autoRun])

  const showAdvanced = (on: boolean) => {
    setAdvanced(on)
    if (on) setTimeout(() => document.querySelector('.vf-adv')?.scrollIntoView({ block: 'start', behavior: 'smooth' }), 60)
  }

  // Failed's Delete goes through the Library, which owns deletes; this window never invokes one itself
  const deleteFailed = async (keys: string[]) => {
    const rows = keys.map(k => (modsRef.current ?? []).find(m => rowKey(m) === k)).filter((m): m is Mod => Boolean(m))
    if (!rows.length || busyRef.current || deletingRef.current) return
    const request = { id: crypto.randomUUID(), paths: rows.map(m => m.path) }
    deletingRef.current = request; setDeleting(true)
    setEnded({ text: `Deleting ${plural(rows.length, 'mod')}…`, retry: [], edits: pickEditsRef.current })
    try {
      await emitTo('main', DELETE_EVENT, request)
      if (deletingRef.current !== request || deletingRef.current.checking) return
      // A game-close question can wait indefinitely. Only an idle Library can end the wait.
      deletingRef.current.timer = setInterval(() => {
        void emitTo('main', DELETE_EVENT, { id: request.id }).catch(e => addLog(`Waiting for the Library: ${e}`, 'warning'))
      }, 2000)
    } catch (e) {
      if (deletingRef.current !== request) return
      addLog(`The Library did not hear the delete: ${e}`, 'error'); setEnded(null); deletingRef.current = null; setDeleting(false)
    }
  }
  useEffect(() => {
    const un = listen<DeleteMessage>(DELETED_EVENT, async e => {
      const request = deletingRef.current
      if (!request || request.id !== e.payload?.id || request.checking) return
      request.checking = true
      clearInterval(request.timer)
      const of = request.paths.length
      const paths = e.payload.paths ?? await invoke<string[]>('xtra_vfx_missing', { paths: request.paths })
        .catch(error => { addLog(`Could not check the selected mods: ${error}`, 'error'); return [] })
      if (deletingRef.current !== request) return
      deletingRef.current = null; setDeleting(false)
      // the reload below keeps the old list while part of the folder cannot be read: the deleted rows leave it here
      const gone = new Set(paths.map(norm))
      if (gone.size) { setMods(ms => (ms ? ms.filter(m => !gone.has(norm(m.path))) : ms)); setAdded(a => a.filter(m => !gone.has(norm(m.path)))) } // handed-over rows come back on every reload otherwise
      setReload(n => n + 1)
      if (!e.payload.paths) {
        pick(request.paths.map(norm), false)
        const text = 'The Library did not confirm the deletion. Check the list before trying again.'
        setEnded({ text, retry: [], edits: pickEditsRef.current })
        addLog(text, 'warning')
        return
      }
      if (paths.length) { pick(paths.map(norm), false); addLog(`Deleted ${plural(paths.length, 'mod')}. Settings > Recently deleted keeps ${paths.length === 1 ? 'it' : 'them'} for 7 days.`, 'success') }
      setEnded({ text: paths.length ? `Deleted ${plural(paths.length, 'mod')}${paths.length < of ? `, ${of - paths.length} not deleted` : ''}. Settings > Recently deleted keeps ${paths.length === 1 ? 'it' : 'them'} for 7 days.` : 'Nothing was deleted.', retry: [], edits: pickEditsRef.current })
      cue(paths.length ? 'success' : 'warning', { emphasis: 'subtle' })
    })
    return () => { clearInterval(deletingRef.current?.timer); deletingRef.current = null; void un.then(f => f()) }
  }, [])

  const stop = (source: 'Cancel button' | 'Escape') => { cancel.current = true; setCancelling(true); addLog(`Cancellation requested by ${source}. Stopping after the current step.`, 'warning') }

  // Scan drops these mods' check records and reads them fresh first, then the rest: ticked, Library-on, or all
  const [menu, setScanMenu] = useState<{ on: string[]; all: string[]; version: number } | null>(null)
  const scanMenu = menu?.version === reload && listedAt === reload ? menu : null
  const scanRef = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (!scanMenu) return
    const close = (e: MouseEvent) => { if (!scanRef.current?.contains(e.target as Node)) setScanMenu(null) }
    const esc = (e: KeyboardEvent) => { if (e.key === 'Escape') { e.stopPropagation(); setScanMenu(null) } }
    document.addEventListener('mousedown', close)
    document.addEventListener('keydown', esc, true)
    return () => { document.removeEventListener('mousedown', close); document.removeEventListener('keydown', esc, true) }
  }, [scanMenu])
  const openScanMenu = () => {
    if (scanMenu || listedAt !== reload) { setScanMenu(null); return }
    const all = library.current
    setScanMenu({ version: reload, on: all.filter(m => m.enabled).map(m => m.path), all: all.map(m => m.path) })
  }
  const tickedPaths = () => (modsRef.current ?? []).filter(m => picked.has(norm(m.path)) && !addedKeys.has(norm(m.path))).map(m => m.path)
  const scanMods = async (paths: string[], what: string) => {
    setScanMenu(null)
    if (!paths.length || asking.current || scanning.current || !scanMenu) return
    startScan()
    cue('select')
    addLog(`Scanning ${what} again (${plural(paths.length, 'mod')}). Progress also shows in the main window's header.`)
    try { await rescanForced(paths) } catch (error) {
      scanning.current = false
      setScan(null)
      setIncomplete(true)
      addLog(`Could not start the scan: ${error}`, 'error')
    }
  }

  // Ctrl+Enter updates the ticked mods. Escape stops repairs only. Scans require the Cancel button.
  const keys = useRef({ go: () => {}, stop: () => {} })
  const updateWidth = useRef(0) // Update's width when pressed: while it runs it keeps it, so Cancel never moves under the pointer
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (document.querySelector('.guide-dialog')) return
      if (e.key === 'Enter' && (e.ctrlKey || e.metaKey)) { e.preventDefault(); keys.current.go() }
      else if (e.key === 'Escape' && !(e.target instanceof HTMLInputElement) && !e.defaultPrevented) keys.current.stop()
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [])
  const copy = async (what: 'log') => {
    await navigator.clipboard.writeText(logs.map(l => `[${l.time}] ${l.text}`).join('\n')).catch(() => {})
    setCopied(what); setTimeout(() => setCopied(null), 3000)
  }

  // the list: mods that need an update first, then newest first (A to Z among mods of the same time)
  const needsOf = (m: Mod) => needs.get(norm(m.path))
  const order = (a: Mod, b: Mod) => (b.modified ?? 0) - (a.modified ?? 0) || a.name.localeCompare(b.name)
  const list = [...(mods ?? [])].sort((a, b) => Number(Boolean(needsOf(b))) - Number(Boolean(needsOf(a))) || order(a, b))
  const needle = q.trim().toLowerCase()
  const heroes = [...new Set(list.map(m => heroOfName(m.hero)).filter(Boolean))].sort()
  const shown = list.filter(m => (!needle || m.name.toLowerCase().includes(needle) || heroMatches(m.hero ?? '', needle)) && (!hero || heroOfName(m.hero) === hero))
  const filteredOut = list.length > 0 && !shown.length
  const emptyHelp = library.current.length
    ? 'Add a mod under Advanced or check its download page for an update.'
    : 'Install a mod in Library first. Mods with effects or materials appear here automatically.'
  const guideHelp = filteredOut ? 'Click Clear filters to see the mods you can update.'
    : loadError || scanProblems.length ? 'Read the warning in Mod Updater and retry the scan before selecting a mod.'
    : mods && !list.length ? emptyHelp : undefined
  // groups: chosen files, Needs an update, all others, the run now, and those updated this session
  const updatedNow = (m: Mod) => runs[norm(m.path)]?.status === 'fixed'
  const updatingNow = (m: Mod) => { const s = runs[norm(m.path)]?.status; return (busy && s === 'waiting') || s === 'running' }
  const addedKeys = new Set(added.map(rowKey))
  // failed this session, or before (its kept outcome), or marked _UNSUPPORTED by an older Mod Updater: never renamed here
  const failedNow = (m: Mod) => { const s = runs[norm(m.path)]?.status; return s === 'failed' || ((!s || s === 'cancelled' || s === 'refused') && (saved.has(norm(m.path)) || isUnsupported(m.path))) }
  // the run for a row: this session's, else the kept failure
  const runOf = (m: Mod): Run | undefined => (runs[norm(m.path)]?.status === 'cancelled' && failedNow(m) ? undefined : runs[norm(m.path)]) ?? (failedNow(m) ? { status: 'failed', report: savedFailure(m, saved.get(norm(m.path))) } : undefined)
  // every mod that needs an update, any kind, plus one cancelled before it finished; one a run found nothing to update goes back to All mods
  const hidden = dismissedNow()
  const group = (id: string, title: string, ms: Mod[], count = ms.length) => {
    const keys = ms.map(rowKey)
    return { id, title, mods: ms, count, keys, all: allPicked(keys, picked, hidden), none: !keys.some(k => picked.has(k)) }
  }
  const groupId = (m: Mod) => (updatingNow(m) ? 'updating' : waits.has(norm(m.path)) ? 'waiting' : updatedNow(m) ? 'updated' : failedNow(m) ? 'failed'
    : addedKeys.has(norm(m.path)) ? 'added' : needsOf(m) || ['cancelled', 'refused'].includes(runs[norm(m.path)]?.status ?? '') ? 'needs' : 'all')
  groupOf.current = new Map(shown.map(m => [norm(m.path), groupId(m)]))
  const inGroup = (id: string) => shown.filter(m => groupOf.current.get(norm(m.path)) === id)
  const needing = inGroup('needs')
  const groups = [
    group('added', 'Chosen files', inGroup('added')),
    group('needs', 'Needs an update', needing, needing.filter(m => needsOf(m) && !isDone(runs[norm(m.path)]?.status)).length),
    // the game's mappings are older than the files they rebuild: never ticked, never in Update, never a failure
    group('waiting', 'Waiting for game mappings', inGroup('waiting')),
    group('failed', 'Failed', inGroup('failed')), // could not be updated: the mod stays as it was, never back in Needs an update
    group('all', 'All mods', inGroup('all')),
    group('updating', 'Updating', inGroup('updating')),
    group('updated', 'Updated', inGroup('updated')), // last: what is done goes below what is left to do
  ]
  const inLoadouts = (m: Mod) => { const k = canonKey(modKey(m.path)); return loadouts.filter(l => l.on.some(x => canonKey(x) === k)).map(l => ({ id: l.id, name: l.name })) }
  const fold = (id: string) => setFoldedIds(f => (f.includes(id) ? f.filter(x => x !== id) : [...f, id]))
  const filtering = Boolean(needle || hero)
  const toggleGroup = (id: string) => filtering
    ? setFilterClosed(f => (f.includes(id) ? f.filter(x => x !== id) : [...f, id]))
    : fold(id)
  // a ticked mod that waits for the USMAP is skipped by Update, so it is not counted (its tick shows off)
  const todo = [...picked].filter(k => !isDone(runs[k]?.status) && !waits.has(k)).length
  const runningAt = batch.findIndex(k => runs[k]?.status === 'running')
  const reports = Object.values(runs).filter(r => r.report)
  const updated = reports.filter(r => r.status === 'fixed').length
  const cl = usmapCl(usmap ? fileName(usmap) : null) // the file in use, not the last download
  const behind = cl && build?.cl && cl < build.cl
  const usmapState = checking ? 'Checking for a newer one…' : !usmap ? 'None chosen' : usmapOk === false ? 'File missing' : usmapInfo?.upToDate || usmapInfo?.updated ? 'Up to date' : 'Ready'
  const usmapMissing = !checking && (!usmap || usmapOk === false)
  const runningKey = batch.find(k => runs[k]?.status === 'running')
  const runningMod = runningKey ? (mods ?? []).find(m => norm(m.path) === runningKey) : undefined
  const ids = new Map(list.map(m => [m, groupId(m)]))
  orderRef.current = [...list.filter(m => ids.get(m) === 'added'), ...list.filter(m => ids.get(m) === 'needs'), ...list.filter(m => !['added', 'needs'].includes(ids.get(m)!))].map(rowKey)
  const byPath = new Map((mods ?? []).map(m => [rowKey(m), m]))
  const times = readTimes()
  // time left while a batch runs: the mod in progress less its run time, then the rest; one mod's expected time is its kind's median
  const encryptedOnly = (k: string) => { const m = byPath.get(k); return !keepEncrypted && Boolean(m && needs.get(norm(m.path))?.startsWith(ENCRYPTED)) }
  const est = (k: string) => (encryptedOnly(k) ? DECRYPT_MS : expected(times, byPath.get(k)?.niagara))
  const left = busy ? (() => {
    const rest = batch.slice(runningAt + 1).map(est)
    const now = runningAt >= 0 ? est(batch[runningAt]) : 0
    if (now === undefined || rest.some(x => x === undefined)) return undefined
    return Math.max(0, now - (performance.now() - modStart.current)) + rest.reduce<number>((a, b) => a + (b ?? 0), 0)
  })() : undefined
  // before Update: what the ticked mods should take
  const ahead = !busy && todo ? (() => {
    const xs = [...picked].filter(k => !isDone(runs[k]?.status) && !waits.has(k)).map(est)
    return xs.some(x => x === undefined) ? undefined : xs.reduce<number>((a, b) => a + (b ?? 0), 0)
  })() : undefined
  const state = cancelling ? 'Cancelling. The current step finishes first.'
    : busy ? `Updating ${runningAt + 1} of ${batch.length}${runningMod ? `: ${runningMod.name}` : '…'}${left !== undefined ? `. ${timeLeft(left).replace(/^./, c => c.toUpperCase())} left` : ''}` // its row shows the step
      : scan ? `Scanning mods: ${scan}` : lock ?? (todo ? '' : reports.length ? `${updated === reports.length ? plural(updated, 'mod') : `${updated} of ${plural(reports.length, 'mod')}`} updated${lastTook ? ` in ${took(lastTook)}` : ''}` : shown.length ? 'Select the mods to update' : '')

  // the last batch's result, until the ticks change
  const summary = !busy && !scan && !lock && ended && ended.edits === pickEdits ? ended : null
  keys.current = { go: () => { if (!busy && !lock && todo) void run() }, stop: () => { if (busy && !cancelling) stop('Escape') } }
  const openUsmap = () => showAdvanced(true)


  return (
    <div className="vf-panel">
      <Guides updaterHelp={guideHelp} />
      <ToolHint topic="updater" />
      <div className="vf-body">
        <div className="lp-filters vf-filters">
          {/* always there, while the folder is read and while mods update too, so the bar never appears or goes under the pointer */}
          <label className="lp-search vf-search">
            <Search size={15} aria-hidden="true" />
            <input value={q} placeholder="Search mods" aria-label="Search mods" onChange={e => setQ(e.target.value)}
              onKeyDown={e => { if (e.key === 'Escape') setQ('') }} />
            {q && <button type="button" className="lo-icon vf-search-clear" onClick={() => setQ('')} aria-label="Clear the search" title="Clear the search"><X size={14} /></button>}
          </label>
          <HeroFilter heroes={heroes} value={hero} onChange={setHero} always />
        </div>
        {/* Try again: the progress while the folder is read, then what the read found (it stays in the warning when a place still cannot be read) */}
        {again?.phase === 'reading' && (
          <p className="vf-warn" role="status">
            <RefreshCw size={14} className="vf-spin" aria-hidden="true" />
            <span className="t-shimmer">{readingText(again)}</span>
          </p>
        )}
        {again?.phase === 'done' && !loadError && !checkError && scanProblems.length === 0 && (
          <p className="vf-note-ok" role="status"><Check size={14} strokeWidth={2.5} aria-hidden="true" />{readResult(0)}</p>
        )}
        {again?.phase !== 'reading' && loadError && (
          <p className="vf-warn" role="alert">
            <AlertTriangle size={14} aria-hidden="true" />
            <span>{listPaused ? 'The scan is paused.' : `The mods folder could not be read${mods?.length ? ', so this is the list from before' : ''}. ${loadError.replace(/[.!]?\s*$/, '.')}`}{' '}
              <button type="button" className="su-link" disabled={busy || Boolean(scan)} onClick={listPaused ? () => void resumeScan() : tryAgain}>{listPaused ? 'Resume scan' : 'Try again'}</button></span>
          </p>
        )}
        {again?.phase !== 'reading' && scanProblems.length > 0 && !loadError && (
          <p className="vf-warn" role="alert">
            <AlertTriangle size={14} aria-hidden="true" />
            <span>{again?.phase === 'done' ? `${readResult(scanProblems.length)} ` : <>Part of the mods folder could not be read, so some mods may be missing here. The Log names {scanProblems.length === 1 ? 'it' : `all ${scanProblems.length}`}.{' '}</>}
              <button type="button" className="su-link" disabled={busy} onClick={tryAgain}>Try again</button></span>
          </p>
        )}
        {again?.phase !== 'reading' && checkError && !loadError && (
          <p className="vf-warn" role="alert">
            <AlertTriangle size={14} aria-hidden="true" />
            <span>Which mods need an update could not be checked, so none are marked.{' '}
              <button type="button" className="su-link" disabled={busy} onClick={tryAgain}>Try again</button></span>
          </p>
        )}
        {behind && !usmapMissing && (
          <p className="vf-warn" role="note">
            <AlertTriangle size={14} aria-hidden="true" />
            <span title={`Mappings for build ${cl}, the game is on build ${build!.cl}`}>{Boolean(usmapInfo && !usmapInfo.skipped && (usmapInfo.upToDate || usmapInfo.updated) && usmap && usmapInfo.localPath && norm(usmap) === norm(usmapInfo.localPath))
              ? 'The game updated and its new mappings are not out yet.'
              : 'The selected game mappings are older than the game.'} {waits.size
              ? `${plural(waits.size, 'mod')} ${waits.size === 1 ? 'uses' : 'use'} files this update changed and ${waits.size === 1 ? 'waits' : 'wait'} for them. Every other mod updates now`
              : 'This update did not change the files any of these mods rebuild, so they all update now'}.{' '}
              <button type="button" className="su-link" disabled={checking || busy} onClick={() => usmapCheck(true)}>{checking ? 'Checking…' : 'Check for updates'}</button></span>
          </p>
        )}
        {mods === null
          ? <ModRowsSkeleton />
          : shown.length === 0
            ? (!filteredOut && (loadError || scanProblems.length) ? null : <div className="lp-empty vf-empty">
                <strong>{filteredOut ? 'No mods match your filters' : library.current.length ? 'No effects or materials to repair' : 'No mods installed yet'}</strong>
                {filteredOut
                  ? <button type="button" className="su-link" onClick={() => { setQ(''); setHero('') }}>Clear filters</button>
                  : <span>{emptyHelp}</span>}
              </div>)
            : <div className="vf-groups">{groups.map(g => g.mods.length > 0 && (
              <Group key={g.id} title={g.title} count={g.count} tone={g.id === 'needs' ? 'needs' : g.id === 'failed' ? 'failed' : g.id === 'updating' ? 'busy' : g.id === 'updated' ? 'done' : g.id === 'waiting' ? 'waiting' : undefined} busy={busy} all={g.all} none={g.none}
                about={g.id === 'waiting' ? MAPPINGS_NOTE : undefined} selectable={!['waiting', 'updating', 'updated'].includes(g.id)}
                extra={g.id === 'failed' ? <DeleteTicked count={g.keys.filter(k => picked.has(k)).length} busy={busy || deleting} onDelete={() => void deleteFailed(g.keys.filter(k => picked.has(k)))} /> : undefined}
                open={filtering ? !filterClosed.includes(g.id) : !foldedIds.includes(g.id)} onFold={() => toggleGroup(g.id)} onPick={on => (on ? userPick(bulkPick(g.keys, dismissedNow()), true) : handPick(g.keys, false))}>
                <ul className="mod-rows vf-rows">
                  {g.mods.map(m => {
                    const key = rowKey(m)
                    return (
                      <Row key={key} rowKey={key} mod={m} loadouts={inLoadouts(m)} run={runOf(m)} needs={needsOf(m) ?? uncertain.get(norm(m.path))} partial={behind ? stale.get(key) : undefined} waits={waits.get(key)} made={made.get(norm(m.path))} picked={picked.has(key)} open={open.has(key)} busy={busy}
                        onPick={v => handPick([key], v)} onUsmap={openUsmap}
                        onToggle={() => setOpen(o => { const n = new Set(o); n.has(key) ? n.delete(key) : n.add(key); return n })}
                        onRetry={() => lock ? addLog(lock, 'warning') : void run([key])} onRetryBest={() => lock ? addLog(lock, 'warning') : void run([key], 'bestEffort')} />
                    )
                  })}
                </ul>
              </Group>
            ))}</div>}

        {usmapMissing && (
          <p className="vf-warn">
            <AlertTriangle size={14} aria-hidden="true" />
            <span>{usmap ? 'The game mappings file is missing.' : 'No game mappings yet.'} Updates need them to read the game's files.{' '}
              <button type="button" className="su-link" disabled={checking || busy} onClick={() => usmapCheck(true)}>Fetch latest</button> or{' '}
              <button type="button" className="su-link" disabled={busy} onClick={browseUsmap}>browse for one</button>.</span>
          </p>
        )}

        <section className={`ia vf-adv${advanced ? ' is-open' : ''}`}>
          <h2 className="vf-adv-title">
            <button type="button" className="ia-toggle" aria-expanded={advanced} onClick={() => showAdvanced(!advanced)}>
              <ChevronRight size={15} className="ia-caret" aria-hidden="true" />
              Advanced
            </button>
          </h2>
          <div className="t-acc-panel" data-open={advanced}>
            <div className="t-acc-panel-inner" {...folded(!advanced)}>
              <div className="vf-adv-body">
                <Section icon={<FilePlus size={15} aria-hidden="true" />} title="Add a mod manually" about="For a mod that isn’t listed, choose its .utoc file next to the .pak file.">
                  <button type="button" className="lo-text-btn" disabled={busy || mods === null} onClick={() => void addUtoc()}>Choose .utoc file</button>
                </Section>
                <Section icon={<Check size={15} aria-hidden="true" />} title="Repair policy" about="Which checks must pass before an update can replace the original.">
                  <Seg label="Repair policy" value={repairPolicy} disabled={busy}
                    note={repairPolicy === 'strict' ? 'Strict installs only an update it can prove whole. Anything less is listed under Failed, and the mod stays as it was.' : 'Best effort installs an update that passes the checks, even when part of it could not be rebuilt. Those parts use the game\'s own version.'}
                    options={[['strict', 'Strict'], ['bestEffort', 'Best effort']]}
                    onChange={v => { setRepairPolicy(v); localStorage.setItem(REPAIR_POLICY, v) }} />
                </Section>

                <Section icon={<Tag size={15} aria-hidden="true" />} title="Names" about="Which copy keeps the mod's name after an update.">
                  <Seg label="Names" value={naming} disabled={busy} note={NAMING_NOTE[naming]}
                    options={[['broken', 'The update keeps it'], ['updated', 'The original keeps it']]}
                    onChange={v => { setNaming(v); localStorage.setItem(KEEP_NAME, v === 'broken' ? '1' : '0') }} />
                </Section>

                <Section icon={<Archive size={15} aria-hidden="true" />} title="Originals" about="What happens to a mod once its update is in.">
                  <Seg label="Originals" value={originals} disabled={busy} note={ORIGINALS_NOTE[originals]}
                    options={[['off', 'Turn off'], ['trash', 'Move to Recently deleted'], ['keep', 'Leave as they are']]}
                    onChange={v => { setOriginals(v); localStorage.setItem(ORIGINALS, v) }} />
                </Section>

                <Section icon={<AlertTriangle size={15} aria-hidden="true" />} title="Safety" about="What happens to a mod known to crash the game that the updater cannot rebuild. A failed update never changes the mod.">
                  <Seg label="Safety" value={safety} disabled={busy}
                    note={{ off: 'It is turned off, so it cannot crash the game. Its flag stays, and you can update it again later.', on: 'It stays on as it was, and can crash the game.' }[safety]}
                    options={[['off', 'Turn it off'], ['on', 'Leave it on']]}
                    onChange={v => { setSafety(v); localStorage.setItem(SAFE_OFF, v === 'off' ? '1' : '0') }} />
                </Section>

                <Section icon={<LockOpen size={15} aria-hidden="true" />} title="Encrypted mods" about="Season 11's file check reports mods it cannot read, and Project Galacta skips them.">
                  <Seg label="Encrypted mods" value={keepEncrypted ? 'keep' : 'decrypt'} disabled={busy}
                    note={keepEncrypted ? 'They stay encrypted, and an update of one is encrypted again. The game reports them.' : 'Updates decrypt them, and an encrypted mod that needs nothing else is decrypted on its own.'}
                    options={[['decrypt', 'Decrypt them'], ['keep', 'Keep them encrypted']]}
                    onChange={v => { setKeepEncrypted(v === 'keep'); localStorage.setItem(KEEP_ENCRYPTED, v === 'keep' ? '1' : '0'); void verdictsChanged(); setReload(n => n + 1) }} />
                </Section>

                <Section icon={<MapIcon size={15} aria-hidden="true" />} title="Game mappings"
                  about="The game's property layout. Updates read the game's files with it.">
                  <div className="vf-usmap">
                    {/* older than the game: a warning mark, never the green check */}
                    <span className={`su-part-mark${usmapOk && !behind ? ' is-ok' : ''}${usmapOk && behind ? ' is-behind' : ''}`} role="img" aria-label={!usmapOk ? 'Missing' : behind ? 'Older than the game' : 'Ready'}>
                      {usmapOk && (behind ? <AlertTriangle size={13} strokeWidth={2.25} /> : <Check size={14} strokeWidth={2.5} />)}
                    </span>
                    <div className="su-part-text">
                      <b title={usmap ?? undefined}>{usmap ? usmapRelease(fileName(usmap)) ?? fileName(usmap) : 'No game mappings chosen'}</b>
                      <span>{usmap ? [cl && `Build ${cl}`, behind ? `the game is on ${build!.cl}` : usmapInfo?.commitDate].filter(Boolean).join(' · ') || fileName(usmap) : 'Check for updates downloads the newest from rivals-depot'}</span>
                    </div>
                    <span className="su-part-links">
                      <button type="button" className="su-link" disabled={checking || busy} onClick={() => usmapCheck(true)} title="Download the newest game mappings from rivals-depot and use them">
                        {checking ? 'Checking…' : 'Check for updates'}
                      </button>
                      <button type="button" className="su-link" disabled={busy} onClick={browseUsmap} title="Use a .usmap file from this PC">Browse…</button>
                    </span>
                  </div>
                  {behind ? (
                    <div className="vf-behind" role="note">
                      <p className="vf-behind-head"><AlertTriangle size={14} aria-hidden="true" /><span><b>These game mappings do not match the game.</b> They are for build {cl}, and the game updated to build {build!.cl}.</span></p>
                      <p>Until the mappings for build {build!.cl} are out, VFX mods with Niagara effects can only partially update. Their materials are rebuilt, and Niagara files made for the old build are left out (marked Partial in the list). Those mods need the new mappings for a full update.</p>
                      <p>rivals-depot usually publishes them soon after a game update. Check for updates gets them.</p>
                    </div>
                  ) : null}
                  {moved?.newest?.structs.length ? (
                    <details className="vf-moved" role="note">
                      <summary><Info size={14} aria-hidden="true" />Build {moved.newest.build} moved {plural(moved.newest.structs.length, 'class layout')}{moved.notHandled.length ? `, ${moved.notHandled.length} not rewritten here` : ''}<span className="vf-moved-more">Details</span></summary>
                      <p>Game build {moved.newest.build} moved the property layout of {plural(moved.newest.structs.length, 'class or struct', 'classes and structs')} since build {moved.newest.from}, read from the game mappings.</p>
                      {moved.notHandled.length ? <p>The Mod Updater does not rewrite {moved.notHandled.length === 1 ? 'this one' : `${moved.notHandled.length} of them`} itself: {moved.notHandled.slice(0, 4).join(', ')}{moved.notHandled.length > 4 ? `, and ${moved.notHandled.length - 4} more` : ''}. Blueprint mods holding the game's classes get May crash from their class check.</p> : null}
                    </details>
                  ) : null}
                </Section>

                <ColorNames />

                <Section icon={<ScrollText size={15} aria-hidden="true" />} title="Log" state={logs.length ? plural(logs.length, 'line') : undefined}>
                  <div className="vf-log" role="log">{logs.length ? logs.map((l, i) => <div key={i} className={`is-${l.type}`}><span>{l.time}</span> {l.text}</div>) : <span>Each step of an update writes a line here.</span>}</div>
                  {logs.length > 0 && <button type="button" className="row-action vf-copy-log" onClick={() => copy('log')}><Copy size={13} /> {copied === 'log' ? 'Copied' : 'Copy log'}</button>}
                </Section>
              </div>
            </div>
          </div>
        </section>
      </div>

      <footer className="vf-foot">
        {/* the note wraps (never cut off): what Update does to the files is the reassurance before a run */}
        <p className="vf-state">
          {summary
            ? <>{summary.text}{summary.retry.length > 0 && <>{' '}<button type="button" className="su-link" onClick={() => void run(summary.retry)}>Try {plural(summary.retry.length, 'mod')} again</button></>}</>
            : state ? <span className={scan && !busy ? 't-shimmer' : undefined}>{state}{lock && !usmap && !checking && !elsewhere && <>{' '}<button type="button" className="su-link" onClick={() => showAdvanced(true)}>Choose it in Advanced</button></>}</span>
            // only the time it should take, as quiet subtext
            : ahead !== undefined && <span className="vf-eta">{timeLeft(ahead).replace(/^./, c => c.toUpperCase())} for {plural(todo, 'mod')}</span>}
        </p>
        {/* read out: the run's progress and its result, not every tick's estimate */}
        <span className="xtra-sr-only" aria-live="polite">{summary ? summary.text : busy || scan || cancelling ? state : ''}</span>
        <div className="vf-foot-actions">
          {/* Cancel beside the button, never in its place: a double-click on Update must not cancel the run */}
          {busy && <button type="button" className="lo-text-btn" disabled={cancelling} onClick={() => stop('Cancel button')} title="Esc"><span className="stop-glyph" aria-hidden="true" />{cancelling ? 'Cancelling…' : 'Cancel'}</button>}
          {/* the same scan as the header's Scanning mods (Pause and Cancel live there), from scratch for the mods picked
              here: a menu like the Loadouts screen's Generate previews, each choice with its count (Hick: three, no more) */}
          {!busy && <div className="lo-gen" ref={scanRef}>
            <button type="button" className="lo-text-btn" disabled={Boolean(scan) || listedAt !== reload} aria-haspopup="menu" aria-expanded={Boolean(scanMenu)} onClick={() => void openScanMenu()}
              title="Scan mods again from scratch, without changing files. Progress shows in the main window's header too">
              <Eye size={14} aria-hidden="true" />{scan ? <span className="t-shimmer">Scanning</span> : 'Scan'}</button>
            {scanMenu && (
              <div className="xtra-menu lo-gen-menu vf-scan-menu" role="menu">
                <button type="button" role="menuitem" className="xtra-item" disabled={!tickedPaths().length} onClick={() => void scanMods(tickedPaths(), 'the ticked mods')}>
                  <span>Ticked mods</span><small>{tickedPaths().length}</small></button>
                <button type="button" role="menuitem" className="xtra-item" disabled={!scanMenu.on.length} onClick={() => void scanMods(scanMenu.on, 'the mods that are on')}>
                  <span>Mods that are on</span><small>{scanMenu.on.length}</small></button>
                <button type="button" role="menuitem" className="xtra-item" disabled={!scanMenu.all.length} onClick={() => void scanMods(scanMenu.all, 'all mods')}>
                  <span>All mods</span><small>{scanMenu.all.length}</small></button>
              </div>
            )}
          </div>}
          <button type="button" className={`btn-primary${!busy && !todo ? ' is-quiet' : ''}`} disabled={busy || deleting || Boolean(lock) || !todo} title={busy || !todo ? undefined : 'Ctrl+Enter'}
            ref={el => { if (el && !busy) updateWidth.current = el.offsetWidth }} style={busy ? { minWidth: updateWidth.current } : undefined} onClick={() => run()}>
            <RefreshCw size={14} aria-hidden="true" className={busy ? 'vf-spin' : undefined} />{busy ? 'Updating' : todo ? `Update ${todo} ${todo === 1 ? 'mod' : 'mods'}` : 'Update'}
          </button>
        </div>
      </footer>
    </div>
  )
}

export default function VfxUpdaterWindow() {
  useGlobalTooltips() // the app's tooltips, as the main window's: on hover and on keyboard focus, read out with the element
  return (
    <div className="vfx-window-container vf-window">
      <TitleBar title="Mod Updater" hideMaximize={true} />
      <VfxUpdaterPanel />
      <OpDialogs />{/* its own window: the shared game open and file in use dialogs */}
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
    const hidden = dismissedKeys(verdicts, saved)
    const selected = bulkPick(keys, hidden)
    const jobs = runGroups(queueOf(keys, hidden, new Map()), byKey, () => true)
    console.assert(selected.join() === norm(on.path) && jobs.size === 1 && jobs.has(norm(on.path)), 'Select all and Update target the enabled main beside the dismissed main')
    console.assert(runGroups(keys, byKey, () => true).get(norm(on.path))?.length === 2, 'two selected mains decrypt their shared container once')
    console.assert(runGroups(keys, byKey, k => k === norm(on.path)).has(norm(off.path)), 'a shared container rebuild covers a decrypt-only request')
    const unsafe = new Map(byKey).set(norm(off.path), { ...off, risky: 'mesh' })
    console.assert(runGroups(keys, unsafe, () => false).size === 2, 'a safety turn-off stays with its main file beside a container rebuild')
    const handoff = filePicks([off.path, on.path], [on], new Map(), true, verdicts, saved)
    console.assert(handoff.fresh[0]?.path === off.path && handoff.pick.join() === norm(on.path) && !handoff.byHand.size, 'a banner adds a missing dismissed copy without ticking it')
    const manual = filePicks([off.path], [on], new Map(), false, verdicts, saved)
    console.assert(manual.byHand.get(norm(off.path)) === hidden.get(norm(off.path)) && manual.pick.join() === norm(off.path), 'Send on a missing dismissed copy ticks that copy by hand')
  }
}
