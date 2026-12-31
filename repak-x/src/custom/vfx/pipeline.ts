// repakxtra: the VFX Updater for one mod: rebuilds its materials and blueprints on the game's own files, then places the fix
import { invoke } from '@tauri-apps/api/core'
import { readJsonFile, writeJsonText } from './jsonFile'
import { DEFAULT_FILTER, type ColorFilter } from './filter'
import { retireUnsafe } from './prefs'
import { namesMore, recordActivity } from '../crashTimeline'
import { type ColorProp, type ModParam, type Paint, applyColor, isMaterialInstance, packageImports, paintColors, portParam, readColors, readModParams, uncarriedPackages } from './assets'
import { flippedPath } from '../loadoutIdentity'
import { APP_NAME } from '../edition'
import { ownCode, TOOL_FALLBACK } from '../ownCode'

export const STEPS = ['Reading the mod', 'Opening its materials', 'Finding its edits', "Reading the game's files", "Opening the game's files", 'Carrying the edits over', 'Rebuilding Niagara effects', 'Rebuilding the assets', 'Packing the update'] as const

export type AssetKind = 'updated' | 'same' | 'added' | 'passed' | 'left' | 'unreadable' | 'failed'
export type AssetResult = { name: string; path: string; kind: AssetKind; detail: string }
/** mappings waits for the game's new USMAP, never a failure; refused leaves nothing saved, so Needs update stays */
export type VfxStatus = 'fixed' | 'nothing' | 'failed' | 'cancelled' | 'mappings' | 'refused'

/** a refusal in plain words (the game, Repak X, a backup, a file in use); null for any other error */
export const refusal = (e: unknown) => String(e).match(/\[refused\] (?:\[never\] )?([\s\S]*)/)?.[1] ?? null
export const incompleteAssets = (r: Pick<VfxReport, 'counts' | 'assets'>) =>
  omittedAssets(r) + r.counts.unreadable + r.assets.filter(a => a.kind === 'failed').length

const omittedEffects = (r: Pick<VfxReport, 'counts'>) => r.counts.left + r.counts.ownGame
const omittedAssets = (r: Pick<VfxReport, 'counts'>) => omittedEffects(r) + (r.counts.animations ?? 0)

/** an installed update clears the Needs update flag, partial ones too; an original left on keeps its flag, since it can still crash */
export const repairedPaths = (r: VfxReport): string[] =>
  r.status === 'fixed' && r.placed ? [r.placed.fixed, ...(!r.placed.trashed && /\.bak_repak$/i.test(r.placed.original) ? [r.placed.original] : [])] : []
/** assets the candidate keeps unchecked (the mod's own copy, unrebuilt or unread): any may crash the game, so none goes in */
export const uncheckedAssets = (r: Pick<VfxReport, 'counts' | 'assets'>) => r.counts.unreadable + r.assets.filter(a => a.kind === 'failed').length

/** A game file another program holds (Steam, an antivirus): nothing about the mod or its mappings, so it is tried again and never kept as failed. */
const LINKS_UNREAD = "Not updated: a file of this mod, or the game's copy of a material it needs, could not be read. The mod was not changed. Try again: the game's files are read again."
const GAME_UNREAD = /one of the game's files could not be read|^Not updated: a file of this mod/i

/** a failure another try would not fix; cancels, waits, lost connections and game updates keep Try again instead */
export const unsupportedFailure = (r: Pick<VfxReport, 'status' | 'error'>) =>
  r.status === 'failed' && (/without the game's class names/.test(r.error ?? '') // that extract was already read again one-shot (xtra_uat_cli.rs)
    || !GAME_UNREAD.test(r.error ?? '') && !/^(Not updated yet|Stopped on an unexpected problem|Not decrypted|Could not turn it off)|internet|game updated|could not be encrypted|layout could not be checked|could not be listed/i.test(r.error ?? ''))

/** A tool error another try fails the same way on, in plain words with the mod's page as the way on (the log keeps the tool's own words) */
export function knownFailure(why: string): string | undefined {
  const plain = /Missing package name|Different packages for|Invalid package name in|hash their names differently|package header is not laid out|repaired package name of .* did not read back/i.test(why)
    ? "a file in it is named differently from the game's copy in a way the updater cannot correct"
    : /cannot be (de|en)crypted here|so it cannot be decrypted/i.test(why)
      ? 'its files are packed in a way the updater cannot read'
      : undefined
  return plain && `Not updated: ${plain}. The mod was not changed. An updated copy from its author is needed.`
}

export const isPartialRepair = (r: VfxReport) => incompleteAssets(r) > 0 || Boolean(r.lost || r.gray)
export const repairOutcome = (r: VfxReport) => (r.status === 'mappings' ? 'Waiting for mappings' : r.status === 'refused' ? 'Not updated' : r.status !== 'fixed' ? 'Failed' : isPartialRepair(r) ? 'Partially updated' : 'Updated')

/** what a Failed row offers: Retry in Best effort for a Strict-only rejection, Try again if another try may pass, else the mod's page */
export const failedNext = (r: Pick<VfxReport, 'status' | 'error' | 'strictOnly' | 'next'>): 'best' | 'again' | 'page' =>
  r.next ? r.next : r.strictOnly ? 'best' : unsupportedFailure(r) && !/game's files are read again/.test(r.error ?? '') ? 'page' : 'again'

/** rewrites technical USMAP errors into plain English, keeping build numbers for the tooltip; Logs keep the raw string */
export function plainReportError(error: string): { text: string; tip?: string } {
  const builds = [...error.matchAll(/game build (\d+)/g)].map(m => m[1])
  const tip = builds.length >= 2 ? `Mappings for build ${builds[0]}, the game is on build ${builds[1]}` : builds.length === 1 ? `Game build ${builds[0]}` : undefined
  const text = error
    .replace(/the saved USMAP \(game build \d+\)/g, 'the current game mappings')
    .replace(/once the USMAP for game build \d+ is out/g, 'once the mappings for this game update are out')
    .replace(/the USMAP for game build \d+/g, 'the mappings for this game update')
    .replace(/If the USMAP in Advanced is current/g, 'If the game mappings in Advanced are current')
    .replace(/the USMAP in Advanced/g, 'the game mappings in Advanced')
    .replace(/(game build's) USMAP\b/g, '$1 mappings')
    .replace(/\bUSMAP\b/g, 'game mappings')
  return { text, tip }
}
/** The same for the main window, which has no Advanced section to point at. */
export const plainToastError = (error: string) => plainReportError(error).text.replace(/ in Advanced\b/g, '')

export type Placed = { fixed: string; fixedSnapshot?: string | null; originalSnapshot?: string | null; source: string; original: string; turnedOff: boolean; replaced: boolean; trashed?: boolean; warning?: string | null }
export type VfxReport = {
  mod: string
  name: string
  status: VfxStatus
  /** Refused because the Mod Updater never touches this mod (xtra_never_touch.rs): no retry, and the rest go on */
  never?: boolean
  /** What went wrong, or why nothing was made */
  error?: string
  /** The fixed mod: its .pak or .bak_repak beside the original (or the .utoc packed into outputDir) */
  output?: string
  placed?: Placed
  /** Proved to crash the game as it is, so it was turned off (FixOptions.safeOff) */
  turnedOff?: boolean
  /** Decrypted in place, nothing else changed (fixVfxMod: an encrypted mod that needed nothing else) */
  decrypted?: boolean
  /** Failed only because Strict refuses what Best effort would install (warnings, files left out): Retry in Best effort */
  strictOnly?: boolean
  /** Safety tried to turn it off and could not: why (it is still on) */
  offError?: string
  /** Its Failed or Waiting outcome was kept (xtra_broken.rs Outcome): the Mod Updater drops the row once that stops holding */
  kept?: boolean
  /** Rebuilt assets that lost an edit the game no longer has a place for: the update is partial */
  lost?: number
  /** The colors the mod paints with (paintColors), once its edits were read */
  palette?: string[]
  /** Materials kept as the mod's own with an older game build's shader data: they may show gray, so the update is partial */
  gray?: number
  /** A kept outcome's next step as it was saved (savedFailure): wins over working it out again from the error */
  next?: 'best' | 'again' | 'page'
  assets: AssetResult[]
  warnings: string[]
  /** counts: left is Niagara files for an older build, relaid is materials rewritten to today's layout, ownGame is not carried, for good */
  counts: { updated: number; same: number; added: number; passed: number; left: number; ownGame: number; animations: number; unreadable: number; changes: number; relaid: number }
  ms: number
  steps: { step: number; ms: number }[]
}

export type FixOptions = {
  modPath: string
  /** The selected main file when the caller knows it. Safety turns off this copy. */
  mainPath?: string
  usmapPath: string
  gamePaksPath: string
  /** strict installs only what it proves whole, best effort fails a run that keeps unchecked assets */
  policy?: 'strict' | 'bestEffort'
  /** packs here and stops (the benchmark) */
  outputDir?: string
  turnOffOriginal?: boolean
  /** The update takes the mod's name and the original becomes <name>_BROKEN (the default). Off: the update is <name>_UPDATED. */
  keepName?: boolean
  /** The original goes to Recently deleted (off, so a restore never clashes with the update) */
  trashOriginal?: boolean
  /** a run that proves the original crashes the game turns it off unless this is false; a failed run never does */
  safeOff?: boolean
  filter?: ColorFilter
  log?: (message: string, type?: 'info' | 'success' | 'warning' | 'error') => void
  onStep?: (s: { step: number; title: string }) => void
  /** keep mods encrypted: the update is encrypted again; off, updates come out unencrypted and an encrypted mod is decrypted in place */
  keepEncrypted?: boolean
  /** its only finding is encryption: decrypted at once, with no rebuild attempt, which would read every file first */
  decryptOnly?: boolean
  /** an update the user did not ask for: from the mod's own files or not at all, never from an older copy in Recently deleted */
  ownFilesOnly?: boolean
  /** Nobody asked for this update: another copy it would replace must be proven to be this mod's own, or nothing moves. */
  automatic?: boolean
  /** the files an install put in (xtra_vfx_installed_as), on or off: a copy that took their place since is left alone */
  installedAs?: string | null
  /** Progress inside a step that runs here (reading files); Rust steps send vfx_progress events */
  onProgress?: (current: number, total: number, message: string) => void
  /** set by runsAhead: this run started before its turn */
  early?: Early
  /** Checked between steps and files: true stops the run once the call in flight returns */
  cancelled?: () => boolean
}

/** A newer mapping always waits. With an older mapping, changed counts the files a newer patch rewrote. */
export type UsmapWait = { usmap: number; game: number; changed: number }
export const compareMappingBuild = (mapping?: number | null, game?: number | null) =>
  mapping && game ? Math.sign(mapping - game) : null
/** an older USMAP reads every property after an inserted one under the wrong name, silently; only changed files make a mod wait */
export const usmapWaitText = (w: UsmapWait) => compareMappingBuild(w.usmap, w.game) === 1
  ? `The saved USMAP is for game build ${w.usmap}. Select the USMAP for the installed game build ${w.game} to update it.`
  : `The game update changed ${plural(w.changed, 'file')} it rebuilds, and the saved USMAP (game build ${w.usmap}) would read ${w.changed === 1 ? 'it' : 'them'} wrong. It can be updated once the USMAP for game build ${w.game} is out.`

type Dirs = { modExtract: string; modJson: string; editedJson: string; finalUassets: string; stage: string; vanillaExtract: string; vanillaJson: string; vanillaIndex: string }
/** xtra_vfx.rs: a mod's packages by class, and the ones the game cannot load as they are */
type Classes = { classes: Record<string, string>; marks: Record<string, string> }
type Detected = { kind: 'material_instance' | 'blueprint' | 'maybe' | 'other'; class: string | null; error: string | null }
/** xtra_carry.rs: a mod JSON read where it lies, and one file carried there */
type NativeRead = { path: string; notMine: boolean; params: number; colors: number; paint: Paint[]; error: string | null }
type NativeCarried = { key: string } & ({ kind: 'gameUnread' } | { kind: 'swapped'; extra: string[] } | { kind: 'done'; changed: string[]; notes: string[] })
type VanillaIndex = { have: string[] } // an older index's "absent" list is not read (see step 4)

/** the saved index with one update's changes, null when there are none: another update may have saved since this one read it */
const indexAfter = (saved: string[], added: string[], gone: string[]) =>
  added.length || gone.length ? [...new Set([...saved, ...added])].filter(k => !gone.includes(k)) : null
type NiagaraRun = { ready: boolean; why?: string | null; oldBuild?: number | null; files: { file: string; edits: number; error?: string | null; retry?: boolean }[] }

/** xtra_vfx_engine.rs Answer. No `carried`: the game has no copy. `remade`: those of `plain` rewritten (values carried, rows added, references left as the game's). `stops`: files that cannot be, and why. */
type Engine = { taken: { rel: string; class: string; relaid: boolean; params: number; paint: Paint[]; carried: NativeCarried | null; packed: boolean }[]; kept: string[]; rest: string[]; why: string[]; oldBuild: number | null; current: boolean; effects: NiagaraRun | null; plain: [string, string][]
  remade: { rel: string; relaid: boolean; written: boolean; table: [number, number, number, number] | null }[]; stops: [string, string][] }

class Cancelled extends Error {}
/** what the engine took cannot go on with the rest: the mod is read again whole with UAssetTool */
class EngineOff extends Error {}

const slash = (p: string) => p.replace(/\\/g, '/')
/** Comparison key: forward slashes, no leading slash or extension, lowercase. */
export const assetKey = (rel: string) => slash(rel).replace(/^\/+/, '').replace(/\.(uasset|json)$/i, '').toLowerCase()
/** Maps a mod's relative path to the game's vanilla cache path (bare Content/ lives under Marvel/Content/ in the game). */
export const vanillaRel = (rel: string) => (/^content\//i.test(slash(rel).replace(/^\/+/, '')) ? `Marvel/${slash(rel).replace(/^\/+/, '')}` : slash(rel).replace(/^\/+/, ''))
/** `path` relative to `base`, tolerant of mixed slashes and case. */
export function relativeTo(path: string, base: string) {
  const p = slash(path), b = slash(base).replace(/\/+$/, '')
  return (p.toLowerCase().startsWith(`${b.toLowerCase()}/`) ? p.slice(b.length + 1) : p).replace(/^\/+/, '')
}
const fileName = (p: string) => slash(p).split('/').pop() ?? p
const stem = (p: string) => fileName(p).replace(/\.[^.]+$/, '')

/** passed by name prefix, since reading each type parses it whole, about a second each. shortcut: trusts the prefix, a misnamed asset passes unedited */
export const PASS_BY_NAME = /^(NS|NE|T|SK|SM)_/i

/** copied as is, but one cooked before a patch that renumbered its properties crashes the game, so step 7 rebuilds it. shortcut: by name prefix */
export const NIAGARA_BY_NAME = /^(NS_|NE_|CurveAtlas_)/i
/** The upstream name: without its _<priority>_P suffix, spaces as underscores (xtra_vfx.rs fixed_stem matches). */
export const fixedName = (modPath: string) => {
  const b = stem(modPath).replace(/(_\d+)?_P$/i, '').trim().replace(/\s+/g, '_')
  const v = b.match(/^(.+)_UPDATED(?:_V(\d+))?$/i) // an update of an update is its next version
  return v ? `${v[1]}_UPDATED_V${(Number(v[2]) || 1) + 1}_9999999_P` : `${b}_UPDATED_9999999_P`
}

async function mapLimit<T>(items: T[], limit: number, worker: (item: T) => Promise<void>) {
  let next = 0
  const jobs = Array.from({ length: Math.min(limit, items.length) }, async () => {
    while (next < items.length) await worker(items[next++])
  })
  try { await Promise.all(jobs) }
  catch (error) {
    // In-flight writes must finish before run_done removes the staging directory.
    next = items.length
    await Promise.allSettled(jobs)
    throw error
  }
}

function relaidSuffix(path: string, relaid: Set<string>) {
  for (let i = path.indexOf('/'); i >= 0; i = path.indexOf('/', i + 1)) {
    if (relaid.has(path.slice(i + 1))) return true
  }
  return false
}

/** One kept as the mod's own that was cooked for an older build may draw gray. A blueprint has no shader data. */
const mayDrawGray = (key: string, kind: string | undefined, relaid: Set<string>) => kind !== 'blueprint' && (relaid.has(key) || relaidSuffix(key, relaid))

const plural = (n: number, word: string, many = `${word}s`) => `${n.toLocaleString()} ${n === 1 ? word : many}`

/** a never-touch refusal (xtra_never_touch.rs): no retry, and the rest of the batch goes on */
export const neverTouched = (e: unknown) => /\[refused\] \[never\] /.test(String(e))

if (import.meta.env.DEV) {
  console.assert(neverTouched('[refused] [never] The Mod Updater never changes Blueprint mods, so it left this one as it is.') &&!neverTouched('[refused] The game is running.'), 'the never-touch refusal is told apart by its tag')
  console.assert(refusal('[refused] [never] Left as it is.') === 'Left as it is.', 'its tag is never shown')
  console.assert(vanillaRel('Content/Marvel/VFX/MI_A.uasset') === 'Marvel/Content/Marvel/VFX/MI_A.uasset' && vanillaRel('Marvel/Content/Marvel/VFX/MI_A.uasset') === 'Marvel/Content/Marvel/VFX/MI_A.uasset', 'bare Content/ maps to Marvel/Content/ for vanilla cache lookups')
}

/** What the Mod Updater says when it refuses a Blueprint, screen shake or FOV slider mod (xtra_never_touch.rs REFUSED). */
export const NEVER_TOUCH = 'The Mod Updater never changes Blueprint mods, such as HUDs, screen shake, and FOV sliders, so it left this one as it is. A newer version has to come from its author.'
/** What it says when it could not check (xtra_never_touch.rs UNSURE): refused, with Try again. */
export const NEVER_UNSURE = "The Mod Updater could not read this mod's files to make sure it is not a Blueprint mod, so it left it as it is. Try again."

/** One mod as the Mod Updater sees it (xtra_never_touch.rs Answer): unknown when it cannot be told now. */
export type NeverState = 'never' | 'ordinary' | 'unknown'
/** Each of `paths`, one answer per path: a call that fails is unknown for every one, never a "no". */
export const neverStates = async (paths: string[]): Promise<Map<string, NeverState>> => {
  const answers = await invoke<{ path: string; state: NeverState }[]>('xtra_vfx_never_touch', { modPaths: paths }).catch(() => [])
  return new Map(paths.map(p => [p, answers.find(a => a.path === p)?.state ?? 'unknown']))
}
/** the never-touch paths to leave out; unknown ones go on, and the door refuses each one alone */
export const leftOut = (paths: string[], states: Map<string, NeverState>) => paths.filter(p => states.get(p) === 'never')

if (import.meta.env.DEV) {
  const s = new Map<string, NeverState>([['a', 'never'], ['b', 'unknown'], ['c', 'ordinary']])
  console.assert(leftOut(['a', 'b', 'c'], s).join() === 'a', 'one mod that cannot be told never hides another one known to be never-touch')
}

/** Whether `path` is one the Mod Updater never touches: null when that could not be told, which changes nothing. */
const neverTouch = async (path: string) => {
  const state = (await neverStates([path])).get(path)
  return state === 'never' ? true : state === 'ordinary' ? false : null
}

/** The mods about to go through fixVfxMod, read ahead side by side. Best effort only, and false with nothing done unless native-first is on. */
export const readAhead = (modPaths: string[], o: Pick<FixOptions, 'gamePaksPath' | 'usmapPath' | 'filter'>) =>
  invoke<boolean>('xtra_vfx_engine_start', { modPaths, gamePaks: o.gamePaksPath, usmapPath: o.usmapPath, filter: o.filter ?? DEFAULT_FILTER }).catch(() => false)
/** drops what was read ahead and not used */
export const readAheadDone = () => invoke('xtra_vfx_engine_stop').catch(() => {})

/** What a run started before its turn shares with runsAhead. `waits` is called when all that is left needs the turn, with the outcome when it has one. */
type Early = { turn: Promise<void>; waits: (outcome?: VfxStatus) => void; read: Map<string, string>; since: number; dropped: boolean }

/** more would only hold more packed updates in the work folder: each run already uses every core */
const RUNS_AHEAD = 3

/** Starts a list's next runs early, each stopped before anything is told or put in place. `take` is a mod's turn: a run that failed, or whose files changed since, is made again. */
export function runsAhead(list: FixOptions[], depth = RUNS_AHEAD) {
  const start = (o: FixOptions) => {
    let go!: () => void, waits!: (outcome?: VfxStatus) => void, live: FixOptions | undefined
    let step: Parameters<NonNullable<FixOptions['onStep']>>[0] | undefined
    let held: Parameters<NonNullable<FixOptions['log']>>[] | null = []
    const waiting = new Promise<VfxStatus | undefined>(r => { waits = r })
    const early: Early = { turn: new Promise(r => { go = r }), waits, read: new Map(), since: 0, dropped: false }
    const report = fixVfxMod({ ...o, early, cancelled: () => early.dropped || Boolean(o.cancelled?.()),
      log: (...l) => { if (held) held.push(l); else live?.log?.(...l) },
      onStep: s => { step = s; live?.onStep?.(s) }, onProgress: (...p) => live?.onProgress?.(...p) })
    report.then(r => waits(r.status), () => waits('failed'))
    const drop = async () => { early.dropped = true; go(); await report.catch(() => {}) }
    const take = async (now: FixOptions) => {
      live = now
      early.since = performance.now()
      if (step) now.onStep?.(step)
      const outcome = await waiting
      const same = JSON.stringify(now) === JSON.stringify(o) && outcome !== 'failed' && outcome !== 'refused'
        && (await Promise.all([...early.read].map(([modPath, was]) => invoke('xtra_vfx_snapshot', { modPath }).then(is => is === was, () => false)))).every(Boolean)
      if (!same) { live = undefined; await drop(); return null }
      for (const l of held!) now.log?.(...l)
      held = null
      go()
      return report
    }
    return { take, drop }
  }
  const runs = new Map<string, ReturnType<typeof start>>()
  return {
    take: async (o: FixOptions): Promise<VfxReport> => {
      const at = list.findIndex(m => m.modPath === o.modPath)
      if (at >= 0) for (const m of list.slice(at + 1, at + 1 + depth)) if (!runs.has(m.modPath)) runs.set(m.modPath, start(m))
      const run = runs.get(o.modPath)
      runs.delete(o.modPath)
      return await run?.take(o) ?? fixVfxMod(o)
    },
    /** ends every run whose turn did not come, and waits until each has removed its work folder */
    drop: async () => { await Promise.all([...runs.values()].map(r => r.drop())); runs.clear() },
  }
}

/** an encrypted mod with nothing else to update is decrypted in place, unless Keep mods encrypted is on */
export async function fixVfxMod(o: FixOptions): Promise<VfxReport> {
  // repakxtra: the door, before anything is read or changed (a decrypt only too): no never-touch mod
  const never = await neverTouch(o.modPath)
  if (never !== false) {
    const why = never ? NEVER_TOUCH : NEVER_UNSURE
    o.log?.(why, 'warning')
    return { mod: o.modPath, name: stem(o.modPath).replace(/(_\d+)?_P$/i, ''), status: 'refused', ...(never ? { never } : {}), error: why, assets: [], warnings: [],
      counts: { updated: 0, same: 0, added: 0, passed: 0, left: 0, ownGame: 0, animations: 0, unreadable: 0, changes: 0, relaid: 0 }, ms: 0, steps: [] }
  }
  const direct = Boolean(o.decryptOnly) && !o.keepEncrypted && !o.outputDir
  const t0 = performance.now()
  const report: VfxReport = direct
    ? { mod: o.mainPath ?? o.modPath, name: stem(o.modPath).replace(/(_\d+)?_P$/i, ''), status: 'nothing', assets: [], warnings: [],
        counts: { updated: 0, same: 0, added: 0, passed: 0, left: 0, ownGame: 0, animations: 0, unreadable: 0, changes: 0, relaid: 0 }, ms: 0, steps: [] }
    : await rebuild(o)
  // a rebuild that found nothing forgets the last outcome once it is known that a decrypt does not follow, or that it worked
  const forget = () => direct || o.outputDir || report.status === 'failed' || report.status === 'refused' ? undefined
    : invoke('xtra_vfx_outcome', { modPath: o.modPath, status: null, error: null, next: null, usmap: null, game: null }).catch(() => {})
  // not one Safety just turned off as made for an older game build: that one stays as it is now
  if (report.status !== 'nothing') return report
  if (report.turnedOff || o.keepEncrypted || o.outputDir) { await forget(); return report }
  const encrypted = await invoke<boolean>('xtra_mod_encrypted', { modPath: o.modPath }).catch(e => refusal(e) ?? false)
  // cancelled meanwhile: one that is still encrypted has nothing done, it is not "Nothing to update"
  if (encrypted !== false && o.cancelled?.()) {
    if (encrypted === true) await forget()
    report.status = 'cancelled'
    report.error = 'Cancelled.'
    return report
  }
  if (typeof encrypted === 'string') { report.status = 'refused'; report.error = encrypted; o.log?.(encrypted, 'warning') }
  if (encrypted !== true) { await forget(); return report }
  const beforeDecrypt = await invoke<string>('xtra_vfx_snapshot', { modPath: o.modPath }).catch(() => null)
  const log = o.log ?? (() => {})
  try {
    report.output = await invoke<string>('xtra_decrypt_mod', { modPath: o.modPath, installedAs: o.installedAs })
    report.status = 'fixed'
    report.decrypted = true
    report.error = undefined
    log(`Decrypted ${stem(o.modPath)}: the game's Season 11 check can read it now. The encrypted copy is in Recently deleted.`, 'success')
    void recordActivity('update', [report.output], [], 'decrypted')
    await forget()
  } catch (e) {
    const why = refusal(e)
    if (why) { report.status = 'refused'; report.error = why; if (neverTouched(e)) report.never = true; log(why, 'warning'); return report }
    report.status = 'failed'
    const raw = String(e).replace(/[.!]?\s*$/, '')
    const known = knownFailure(raw)
    if (known) { log(raw, 'warning'); report.next = 'page' }
    report.error = known ?? `Not decrypted: ${raw}. The mod was not changed. Try again later.`
    log(report.error, 'warning')
    if (beforeDecrypt) await invoke('xtra_vfx_outcome', { modPath: o.modPath, snapshot: beforeDecrypt, decryptOnly: true, status: 'failed', error: report.error, next: known ? 'page' : 'again', usmap: o.usmapPath, game: null }).then(() => { report.kept = true }, () => {})
    void recordActivity('update_failed', [], [o.modPath])
  }
  // only a decrypt that worked says how long it took: a failed one never counts as a rebuild's time (ms 0 is never recorded)
  if (direct && report.decrypted) report.ms = performance.now() - t0
  return report
}

const rebuild = async (o: FixOptions): Promise<VfxReport> => {
  const own = await ownCode()
  return await attempt(o, true, own.updates && !own.fallback) ?? (await attempt(o, false))!
}

const ALONE = `Not updated: ${APP_NAME} could not do this one by itself, so the mod was not changed. Turn on "${TOOL_FALLBACK}" in Settings, Library, then update it again.`

/** What became of a table's values (xtra_tables.rs Merged): `kept` references are the game's, `leftOut` values have no place in the game's rows */
type MergedTable = { file: string; carried: number; added: number; kept: number; leftOut: number; error?: string | null }

/** null: the engine's part could not go on, so nothing was placed or recorded. `alone`: UAssetTool may not take over */
async function attempt(o: FixOptions, engineOn: boolean, alone = false): Promise<VfxReport | null> {
  let engineOff = false
  const filter = o.filter ?? DEFAULT_FILTER
  const log = o.log ?? (() => {})
  const t0 = performance.now()
  const report: VfxReport = { mod: o.mainPath ?? o.modPath, name: stem(o.modPath).replace(/(_\d+)?_P$/i, ''), status: 'failed', assets: [], warnings: [],
    counts: { updated: 0, same: 0, added: 0, passed: 0, left: 0, ownGame: 0, animations: 0, unreadable: 0, changes: 0, relaid: 0 }, ms: 0, steps: [] }
  let step = 0, stepAt = t0
  let correctedNamesOnly = false
  let linkedOnly = false
  const unreadMods = new Set<string>()
  const textureCheck = async <T>(cmd: string, args: Record<string, unknown>) => {
    const { value, unread } = await invoke<{ value: T | null; unread: string[] }>(cmd, args)
    for (const mod of unread) unreadMods.add(mod)
    return value
  }
  let checkedSelected = false
  const snapshot = (modPath: string) => invoke<string>('xtra_vfx_snapshot', { modPath })
  let input: string | undefined
  let selectedSnapshot: string | undefined
  let sourceSnapshot: string | undefined
  const checkInput = async (modPath: string) => {
    if (!input || await snapshot(modPath) !== input) throw Error('The mod changed during repair. Run the update again.')
  }
  let layoutsTold = false // the layout pass told every file it was given (animations too) and none is unreadable
  const enter = (n: number) => {
    if (o.cancelled?.()) throw new Cancelled()
    const now = performance.now()
    if (step) report.steps.push({ step, ms: now - stepAt })
    step = n; stepAt = now
    o.onStep?.({ step: n, title: STEPS[n - 1] })
  }
  const check = () => { if (o.cancelled?.()) throw new Cancelled() }
  const myTurn = async () => { if (o.early) { o.early.waits(); await o.early.turn; check() } }
  const relaid = new Set<string>() // file names rewritten in today's layout
  const asset = (path: string, kind: AssetKind, detail: string) => {
    if (relaid.size && /kept as it was/i.test(detail) && relaidSuffix(assetKey(path), relaid)) detail = detail.replace(/kept as it was/i, m => `${m[0]}ept, rewritten in the new game build's layout`)
    report.assets.push({ name: stem(path), path, kind, detail }); if (kind in report.counts) report.counts[kind as keyof typeof report.counts]++
  }
  const warn = (w: string) => { report.warnings.push(w); log(w, 'warning') }
  let runId: string | undefined // its work folder, removed when the run ends (placed or dropped by then)
  let niagaraEarly: Promise<NiagaraRun> | undefined // the Niagara rebuild started before step 7
  let ending: Promise<void> | undefined
  const endRun = async () => {
    // Even on cancellation the early Niagara rebuild can still be writing here.
    await niagaraEarly?.catch(() => {})
    if (runId) await invoke('xtra_vfx_run_done', { runId }).catch(() => {})
  }
  const strict = o.policy !== 'bestEffort'
  let buildAt = 0 // the game build the run read (0: not read yet, or not known)
  let generation: string | null = null
  type GameBuild = { updated: number; generation: string | null }
  const gameBuild = () => invoke<GameBuild>('xtra_game_build')
  const matchesBuild = (b: GameBuild) => b.updated === buildAt && b.generation === generation
  const changePolicy = 'Update the rest installs what could be rebuilt.'

  try {
    enter(1)
    // the game build now, before judging: an update landing mid-run makes this run stale, so placing and the outcome check it again
    const initial = await gameBuild()
    buildAt = initial.updated
    generation = initial.generation
    if (!generation) throw Error('The game files could not be checked. Run the update again when all game files are available.')

    // an earlier update starts again from its original beside it, since that update may lack or carry wrong what it left out
    selectedSnapshot = await snapshot(o.modPath)
    if (o.installedAs && await invoke<string>('xtra_vfx_installed_as', { modPath: o.modPath }) !== o.installedAs) throw Error('[refused] Another copy took its place after it was installed. Update it from the Library if it needs one.')
    o.early?.read.set(o.modPath, selectedSnapshot)
    // (never a mod just installed: the original beside that one is an older version's)
    const src = await invoke<string>('xtra_vfx_source', { modPath: o.modPath, own: Boolean(o.ownFilesOnly) })
    if (src !== o.modPath) log(`Starting from its original, ${stem(src)}.`)
    // class marks: damaged reads the original from Recently deleted instead, moved is repointed and packed, null means not listed
    const classesIn = (modPath: string) => invoke<Classes | null>('xtra_vfx_classes', { modPath, gamePaks: o.gamePaksPath }).catch(() => null)
    const damagedIn = (m: Record<string, string>) => Object.values(m).filter(v => v === 'damaged').length
    sourceSnapshot = src === o.modPath ? selectedSnapshot : await snapshot(src)
    o.early?.read.set(src, sourceSnapshot)
    input = sourceSnapshot
    let from = src, listed = await classesIn(src), marks = listed?.marks ?? {}
    // a class check that could not be made: nothing changed or kept, never Nothing to update
    const unsureIn = (m: Record<string, string>) => Object.values(m).some(v => v.endsWith('unsure'))
    // (the game-file words keep it from being kept as failed: GAME_UNREAD)
    const unsureText = "Not updated: one of the game's files could not be read, or one of the mod's own, so which game classes it uses is not known. The mod was not changed. Close what uses the game's files, or verify them in Steam, then try again. If it stays, install the mod again from where you got it."
    if (unsureIn(marks)) {
      report.error = unsureText
      log(report.error, 'warning')
      return report
    }
    const damaged = damagedIn(marks)
    if (damaged) {
      let sound: string | undefined, unsure = false
      for (const original of o.ownFilesOnly ? [] : await invoke<string[]>('xtra_vfx_trashed_originals', { modPath: o.modPath }).catch(() => [] as string[])) {
        const originalInput = await snapshot(original).catch(() => null)
        if (!originalInput) { unsure = true; continue }
        o.early?.read.set(original, originalInput)
        const l = await classesIn(original), m = l?.marks
        unsure ||= Boolean(m && unsureIn(m))
        if (m && !damagedIn(m) && !unsureIn(m)) { sound = original; input = originalInput; listed = l; marks = m; break } // one that cannot be listed is not known to be sound
      }
      if (!sound) {
        // an original that is there but could not be checked: Try again, never "no longer in Recently deleted"
        report.error = unsure ? unsureText : o.ownFilesOnly ? `Not updated: ${plural(damaged, 'file')} in it ${damaged === 1 ? 'has' : 'have'} no game class, so the game crashes on it. Get another copy from where you got it.` : `Not updated: an earlier update left ${plural(damaged, 'file')} without a game class, so the game crashes on it, and its original is no longer in Recently deleted. Install the mod again from where you got it.`
        log(report.error, 'warning')
        return report
      }
      // repakxtra: the door checks the original it starts from too, before it is read (xtra_never_touch.rs)
      const never = await neverTouch(sound)
      if (never !== false) {
        report.status = 'refused'; report.error = never ? NEVER_TOUCH : NEVER_UNSURE
        if (never) report.never = true
        log(report.error, 'warning')
        return report
      }
      from = sound
      log(`An earlier update left ${plural(damaged, 'file')} without a game class. Starting again from its original in Recently deleted.`, 'warning')
    }
    // the USMAP may be older than the game: fine unless the patch rewrote files this update decodes
    const wait = await invoke<UsmapWait | null>('xtra_vfx_usmap_wait', { modPath: from, gamePaks: o.gamePaksPath, usmapPath: o.usmapPath })
    // not a policy refusal: it waits for the game's new mappings, and its files stay as they are
    if (wait?.changed) { report.status = 'mappings'; report.error = `Not updated yet. ${usmapWaitText(wait)}`; return report }
    if (wait && alone) { report.status = 'mappings'; report.error = `Not updated yet. ${usmapWaitText(wait)}`; return report }
    runId = `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`
    const dirs = await invoke<Dirs>('xtra_vfx_dirs', { gamePaks: o.gamePaksPath, runId, usmapPath: o.usmapPath }) // the game files' cache is per USMAP too
    checkedSelected = from === o.modPath
    // materials whose texture the game moved: they are pointed at the mod's again once the rest is packed (xtra_moved_textures.rs)
    const movedYet = textureCheck<number>('xtra_moved_count', { gamePaks: o.gamePaksPath, source: from }).catch(e => { log(`Could not check for moved textures: ${e}`); return 0 })
    const engine = engineOn && !strict && !wait && Object.values(marks).every(m => m === 'stale' || m === 'moved')
      ? await invoke<Engine | null>('xtra_vfx_engine_take', { modPath: from, gamePaks: o.gamePaksPath, usmapPath: o.usmapPath, filter, outDir: `${dirs.stage}/native` })
        .catch(e => { if (!o.cancelled?.()) log(alone ? `It could not be read: ${e}` : `Reading it with UAssetTool instead: ${e}`); return null }) : null
    const moved = await movedYet
    check()
    if (moved === null) { report.error = LINKS_UNREAD; log(report.error, 'warning'); return report }
    // what tells this update from another one made from the same original: the mod picked, and how the update is named
    const apart = () => `${o.outputDir ? 'out' : o.keepName ?? true} ${report.counts.left > 0} ${slash(o.modPath)}`
    const mine = new Map((engine?.taken ?? []).map(t => [assetKey(t.rel), t]))
    const effects = engine?.effects?.files ?? [], told = new Set(effects.map(f => assetKey(f.file)))
    const plain = new Map((engine?.plain ?? []).map(([r, c]) => [assetKey(r), c])), asKept = [...engine?.kept ?? [], ...(engine?.plain ?? []).map(p => p[0])]
    const stops = engine?.stops ?? [], stopped = new Set(stops.map(f => assetKey(f[0])))
    const remade = new Map((engine?.remade ?? []).map(f => [assetKey(f.rel), f]))
    // only a file written anew names a moved class where the game has it now
    const oldName = (k: string) => told.has(k) || mine.get(k)?.class.startsWith('MaterialInstance') || (plain.has(k) || (engine?.kept ?? []).some(r => assetKey(r) === k)) && !remade.get(k)?.written
    if (engine && Object.keys(marks).some(k => marks[k] === 'moved' && oldName(k))) throw new EngineOff()
    const asIs = new Set(asKept.map(assetKey)), took = mine.size + asIs.size + told.size + stops.length
    if (took) log(`Read ${plural(mine.size, 'material or blueprint', 'materials and blueprints')}, ${plural(asIs.size + stops.length, 'other file')}, and ${plural(told.size, 'Niagara file')} without UAssetTool. ${engine!.rest.length ? `It reads ${engine!.why.join(', ')}.` : ''}`)
    if (alone && (!took || engine!.rest.length)) throw new EngineOff()
    // UAssetTool does one thing at a time and its progress shows as this mod's
    if (!took || engine!.rest.length) await myTurn()
    const extracted = took && !engine!.rest.length ? [] : await invoke<string[]>('vfx_extract_mod_assets', { gamePaks: o.gamePaksPath, modPath: from, outputDir: dirs.modExtract, only: took ? engine!.rest : null })
      .catch(e => { throw took ? new EngineOff() : e })
    check()
    if (took && extracted.length !== engine!.rest.length) throw new EngineOff()
    // a hybrid mod's .pak half: raw files like audio banks go along into the update's .pak, or the update would lose them
    const half = await invoke<string[]>('xtra_vfx_pak_half', { modPath: from, modExtract: dirs.modExtract })
      .catch(e => { throw new Error(`Its .pak half could not be read (${e}), and an update without it would lose part of the mod`) })
    const raw = half.filter(p => !/\.(uasset|umap)$/i.test(p))
    extracted.push(...half.filter(p => /\.(uasset|umap)$/i.test(p)))
    if (half.length) log(`Read its .pak half too: ${plural(half.length - raw.length, 'package')} and ${plural(raw.length, 'other file')}.`)
    // the engine read the container alone, and a package in both halves would be two
    if (took && half.length > raw.length) throw new EngineOff()
    if (took) {
      extracted.push(...[...[...mine.values()].map(t => t.rel), ...asKept, ...effects.map(f => f.file), ...stops.map(f => f[0])].map(r => `${slash(dirs.modExtract)}/${r}`))
      extracted.sort() // as the extract lists a whole mod
    }
    if (!extracted.length) throw new Error('No assets could be read from the mod. Check the mods folder in Settings > General and that the mod is a .utoc mod.')
    const rel = (p: string) => relativeTo(p, dirs.modExtract)
    const manifest = extracted.map(rel)
    // by name, unless the mod's listing says a file named like a texture or mesh is a material or blueprint
    const classes = (listed ?? await classesIn(from))?.classes
    if (took && !classes) throw new EngineOff() // then names alone say what is rebuilt
    const isMine = (p: string) => mine.has(assetKey(rel(p)))
    const passes = (p: string) => PASS_BY_NAME.test(fileName(p)) && !/^(MaterialInstance|.*BlueprintGeneratedClass$|DataTable$|StringTable$)/i.test(classes?.[assetKey(rel(p))] ?? '')
    const isAsIs = (p: string) => asIs.has(assetKey(rel(p)))
    if (extracted.some(p => isAsIs(p) && !passes(p) && !plain.has(assetKey(rel(p))))) throw new EngineOff()
    const isTold = (p: string) => told.has(assetKey(rel(p)))
    const isPlain = (p: string) => plain.has(assetKey(rel(p)))
    const ask = extracted.filter(p => !passes(p) && !isMine(p) && !isTold(p) && !isPlain(p) && !stopped.has(assetKey(rel(p))))
    // a patch that inserts properties moves every later one, and a file cooked before it crashes the game; rewritten to today's layout here
    const older = ask.filter(p => !NIAGARA_BY_NAME.test(fileName(p))).map(p => rel(p).replace(/\.uasset$/i, ''))
    let held = false // a game file another program holds: nothing about the mod or its mappings
    const re = older.length ? await invoke<{ files: string[]; failed: string[]; why?: string[]; unread: string[]; untold: string[]; complete: boolean; oldBuild: number | null; noUsmap: boolean }>('xtra_vfx_relayout', { modPath: from, gamePaks: o.gamePaksPath, usmapPath: o.usmapPath, modExtract: dirs.modExtract, files: older, stageDir: dirs.stage })
      .catch(e => { warn(`Could not check its material layout (${e}).`); held = GAME_UNREAD.test(String(e)); return undefined }) : null
    check()
    layoutsTold = re === null || Boolean(re && re.complete && !re.unread.length)
    re?.files.forEach(f => relaid.add(assetKey(f)))
    const rewritten = [...mine, ...remade].filter(([, t]) => t.relaid)
    rewritten.forEach(([k]) => relaid.add(k))
    // one that named a class the game moved came out of the extract pointing at its new place: rewritten too
    const repointed = Object.keys(marks).filter(k => marks[k] === 'moved')
    repointed.forEach(k => relaid.add(k))
    report.counts.relaid = relaid.size
    if (repointed.length) log(`Pointed ${plural(repointed.length, 'file')} at a game class a game update moved.`, 'warning')
    // a material not checked, or left in the old layout, can crash the game if passed on, so the mod stays as it was
    const unrewritten = (re?.failed.length ?? 0) + stops.length
    const whyNot = [...stops.map(([r, why]) => `${stem(r)}: ${why}`), ...re?.why ?? []]
    // only materials count here: widgets and blueprints keep exports the tool never reads in any layout, so the class check judges them
    const isMaterial = (r: string) => /^MaterialInstance/i.test(classes?.[assetKey(r)] ?? '') || /^MI_/i.test(r.split('/').pop() ?? '')
    const untold = re ? [...re.unread, ...re.untold].filter(isMaterial).length : 0
    if (re === undefined || unrewritten || untold) {
      // no older USMAP could be had at all (offline, or GitHub out of lookups for now): the connection, not the USMAP
      const offline = Boolean(re?.noUsmap) && !unrewritten
      const why = held ? "one of the game's files could not be read" : re === undefined ? 'its material layout could not be checked'
        : unrewritten ? `${plural(unrewritten, 'file')} could not be rewritten in the new game build's layout`
          : offline ? `checking the layout of ${plural(untold, 'material or blueprint', 'materials and blueprints')} needs an older game build's USMAP, and none could be downloaded`
            : `the layout of ${plural(untold, 'material or blueprint', 'materials and blueprints')} could not be told (no older USMAP read ${untold === 1 ? 'it' : 'them'})`
      // only a write that did not happen (a tool or disk hiccup) may pass on another try, the rest fails the same way again
      const passing = Boolean(unrewritten && !untold && whyNot.length) && whyNot.every(w => /: (was not written|could not be copied into the mod)$/.test(w))
      if (passing) report.next = 'again'
      report.error = `Not updated: ${why}. The mod was not changed. ${held ? "Close what uses the game's files, or verify them in Steam, then try again." : offline ? 'Check the internet connection, then try again.' : re === undefined ? 'Check the USMAP in Advanced, then try again.' : passing ? 'Try again.' : 'If the USMAP in Advanced is current, a newer copy of the mod may be needed.'}`
      whyNot.slice(0, 5).forEach(w => log(`Not rewritten: ${w}`, 'warning'))
      log(report.error, 'warning')
      return report
    }
    const rewrote = rewritten.length + (re?.files.length ?? 0), oldBuild = Math.max(engine?.oldBuild ?? 0, re?.oldBuild ?? 0)
    if (rewrote) log(`Rewrote ${plural(rewrote, 'file')} cooked in an older game build's layout${oldBuild ? ` (build ${oldBuild})` : ''}.`, 'warning')
    log(`Read ${plural(extracted.length, 'asset')}. Reading the type of ${ask.length + mine.size + told.size + plain.size}.`)
    const found = ask.length ? await invoke<Record<string, Detected>>('xtra_vfx_detect', { usmapPath: o.usmapPath, paths: ask }) : {}
    check()
    // a class read as __ScriptImport_ means the extract lost the game's class names: a run would wrongly find nothing to update
    if (Object.values(found).some(d => d.class?.startsWith('__ScriptImport_'))) throw new Error("The mod's files were read without the game's class names, so what to rebuild is not known. Try again")
    const types = new Map(Object.entries(found).map(([p, d]) => [assetKey(slash(p)), d]))
    const isBlueprint = (k: string) => mine.has(k) && mine.get(k)!.class !== 'MaterialInstanceConstant'
    extracted.filter(isMine).forEach(p => types.set(assetKey(slash(p)), { kind: isBlueprint(assetKey(rel(p))) ? 'blueprint' : 'material_instance', class: mine.get(assetKey(rel(p)))!.class, error: null }))
    extracted.filter(isPlain).forEach(p => types.set(assetKey(slash(p)), { kind: 'other', class: plain.get(assetKey(rel(p)))!, error: null }))
    extracted.filter(isTold).forEach(p => types.set(assetKey(slash(p)), { kind: 'other', class: 'NiagaraSystem', error: null })) // every one is left out below
    let editable: string[] = [], keep: string[] = []
    const maybe = new Map<string, string>()
    for (const p of extracted) {
      // a material rewritten to today's layout is still rebuilt on the game's copy: its shader data was cooked for the old game and draws gray
      const d = passes(p) && !isMine(p) ? undefined : types.get(assetKey(slash(p)))
      if (d && d.kind !== 'other') { editable.push(p); if (d.kind === 'maybe') maybe.set(assetKey(rel(p)), d.class ?? ''); continue }
      keep.push(p)
      if (d?.error) asset(p, 'unreadable', `Could not be read (${d.error}). Kept as it was.`)
      else if (!d && !passes(p)) asset(p, 'unreadable', 'Its type could not be read. Kept as it was.')
      else asset(p, 'passed', d?.class ? `${d.class}, kept as it was.` : 'Kept as it was.')
    }
    // Niagara files rewritten by a game update after the mod was made can crash it: left out here, and step 7 rebuilds what it can
    const niagara = keep.filter(p => NIAGARA_BY_NAME.test(fileName(p)))
    let staleList = niagara.length ? await invoke<string[]>('xtra_vfx_stale', { modPath: from, gamePaks: o.gamePaksPath, files: niagara.map(rel) }) : []
    // a file dated newer than the update can still be in the old layout, so one Niagara system is decoded to tell
    if (niagara.length && !staleList.length && !engine?.current) {
      const old = told.size ? effects.map(f => f.file)
        : await invoke<string[]>('xtra_vfx_old_layout', { modPath: from, gamePaks: o.gamePaksPath, usmapPath: o.usmapPath, files: niagara.map(rel), modExtract: dirs.modExtract }).catch(e => String(e))
      // not checked is not "none stale": passed on unchecked, an old Niagara file can crash the game
      if (typeof old === 'string') { report.error = `Not updated: its Niagara layout could not be checked (${old}). The mod was not changed.`; log(report.error, 'warning'); return report }
      staleList = old
      if (staleList.length) log(`Its Niagara files are in an older game build's layout, although the mod is newer. Rebuilding ${plural(staleList.length, 'Niagara file')}.`, 'warning')
    }
    const stale = new Set(staleList.map(assetKey))
    const staleFiles = niagara.filter(p => stale.has(assetKey(rel(p))))
    if (told.size && (staleFiles.length !== told.size || !staleFiles.every(isTold))) throw new EngineOff()
    if (stale.size) {
      for (const a of report.assets) if (stale.has(assetKey(rel(a.path)))) {
        report.counts.passed--; report.counts.left++
        a.kind = 'left'; a.detail = 'Made for an older game build. Left out, so the game uses its own.'
      }
      keep = keep.filter(p => !stale.has(assetKey(rel(p))))
      log(`Leaving out ${plural(stale.size, 'Niagara file')} made for an older game build.`, 'warning')
    }
    // animation blueprints the game cooked again are left out, since nothing here rebuilds them. shortcut: decided by date, like Niagara
    const anims = keep.filter(p => /^ABP_/i.test(fileName(p)) || /^AnimBlueprint/i.test(types.get(assetKey(slash(p)))?.class ?? ''))
    const staleAnims = new Set((anims.length ? await invoke<string[]>('xtra_vfx_stale', { modPath: from, gamePaks: o.gamePaksPath, files: anims.map(rel) }) : []).map(assetKey))
    if (staleAnims.size) {
      for (const a of report.assets) if (staleAnims.has(assetKey(rel(a.path)))) {
        report.counts.passed--; report.counts.animations++
        a.kind = 'left'; a.detail = "An Animation Blueprint the game rebuilt since the mod was made. Left out, so the game's own plays: nothing here can rebuild it."
      }
      keep = keep.filter(p => !staleAnims.has(assetKey(rel(p))))
      log(`Leaving out ${plural(staleAnims.size, 'Animation Blueprint')} the game rebuilt since the mod was made.`, 'warning')
    }
    // the mod's values go onto the game's current table (xtra_tables.rs), keeping rows the update added; one that cannot merge stays as it was
    const tables = keep.filter(p => /^(DataTable|CompositeDataTable|StringTable)$/i.test(types.get(assetKey(slash(p)))?.class ?? ''))
    const staleTables = tables.length ? await invoke<string[]>('xtra_vfx_stale', { modPath: from, gamePaks: o.gamePaksPath, files: tables.map(rel) }) : []
    let tablesUpdated = 0
    const mergedHere = staleTables.filter(f => remade.get(assetKey(f))?.table)
    if (mergedHere.length !== [...remade.values()].filter(t => t.table).length || staleTables.some(f => plain.has(assetKey(f)) && !remade.get(assetKey(f))?.table)) throw new EngineOff()
    if (staleTables.length) {
      const toMerge = staleTables.filter(f => !plain.has(assetKey(f)))
      const merged = mergedHere.map(f => { const [carried, added, kept, leftOut] = remade.get(assetKey(f))!.table!; return { file: f, carried, added, kept, leftOut } as MergedTable })
      if (toMerge.length) merged.push(...await invoke<MergedTable[]>('xtra_vfx_merge_tables', {
        gamePaks: o.gamePaksPath, usmapPath: o.usmapPath, modExtract: dirs.modExtract, files: toMerge.map(f => f.replace(/\.uasset$/i, '')), out: dirs.finalUassets, stageDir: dirs.stage,
      }).catch(e => { if (GAME_UNREAD.test(String(e))) throw e; warn(`Could not merge its tables (${e}). They are kept as they were.`); return [] }))
      const done = new Map(merged.filter(m => !m.error).map(m => [assetKey(m.file), m]))
      for (const m of merged.filter(m => m.error)) warn(`${m.file.split('/').pop()}: could not be merged onto the game's table (${m.error}). Kept as it was.`)
      for (const a of report.assets) {
        const m = done.get(assetKey(rel(a.path)))
        if (!m) continue
        report.counts.passed--; report.counts.updated++; tablesUpdated++; report.counts.changes += m.carried + m.added
        a.kind = 'updated'
        if (m.kept) warn(`${a.name}: ${plural(m.kept, 'object reference')} replaced with the game's.`)
        // no warning: Strict refuses any, and a row without these values was never a reason to stop
        const leftOut = m.leftOut ? ` ${plural(m.leftOut, 'value')} left out, because the game's rows leave ${m.leftOut === 1 ? 'it at its default' : 'them at their defaults'}.` : ''
        if (leftOut) log(`${a.name}:${leftOut}`)
        a.detail = `Merged onto the game's new table: ${plural(m.carried, 'value')} carried, ${plural(m.added, 'row or key', 'rows and keys')} of its own added${m.kept ? `, ${plural(m.kept, 'object reference')} left as the game's` : ''}.${leftOut}`
      }
      keep = keep.filter(p => !done.has(assetKey(rel(p))))
      if (done.size) log(`Merged ${plural(done.size, 'table')} onto the game's new ${done.size === 1 ? 'one' : 'ones'}.`)
    }
    const allStale = () => `Not updated: everything it changes is ${plural(omittedAssets(report), 'file')} made for an older game build that could not be rebuilt, and the game can crash on them. Turn the mod off until its author updates it.`
    // only stale files the old mappings cannot rebuild: it waits for the new ones (never a failure) when they are behind
    const staleOrWait = () => { if (wait) { report.status = 'mappings'; report.error = `Not updated yet. Its Niagara files can be rebuilt once the USMAP for game build ${wait.game} is out.`; log(report.error, 'warning') } else report.error = allStale() }
    const copied = keep.filter(p => !isAsIs(p)) // the pack takes the others from the mod itself
    if (copied.length) await invoke('vfx_copy_uasset_files', { sourcePaths: copied, sourceBaseDir: dirs.modExtract, destBaseDir: dirs.finalUassets })
    // the .pak half's raw files, as they are (the pack puts them in the update's .pak)
    if (raw.length) await invoke('vfx_copy_uasset_files', { sourcePaths: raw, sourceBaseDir: dirs.modExtract, destBaseDir: dirs.finalUassets })

    // ---- 7 (after 6, or early when the mod changes only Niagara files): rebuild the stale Niagara files ----
    const gameBulk: string[] = []
    let niagaraDone = 0, niagaraUpdated = 0 // carried, and of those the ones counted as updated (the rest match the game)
    // quiet: started early (below), its progress lines would take the place of the step the row shows
    const niagaraRun = (quiet: boolean) => told.size ? Promise.resolve(engine!.effects!) : invoke<NiagaraRun>('xtra_vfx_niagara', { gamePaks: o.gamePaksPath, usmapPath: o.usmapPath, modExtract: dirs.modExtract, files: staleFiles.map(rel),
      finalUassets: dirs.finalUassets, stageDir: dirs.stage, vanillaExtract: dirs.vanillaExtract, modPath: from, quiet })
    const rebuildNiagara = async () => {
      if (!staleFiles.length) return
      enter(7)
      const r = await (niagaraEarly ?? niagaraRun(false))
      if (!r.ready) { log(`The Niagara files stay left out: ${r.why}.`, 'warning'); return }
      const results = new Map(r.files.map(f => [assetKey(f.file), f]))
      for (const a of report.assets) {
        const f = a.kind === 'left' ? results.get(assetKey(rel(a.path))) : undefined
        if (!f) continue
        // a failure a later USMAP can pass leaves the file out, so the update is partial and tried again; the rest is final
        if (f.error && f.retry) { a.detail = `Made for an older game build. Not rebuilt this time (${f.error}), so it is left out and tried again on the next update.`; continue }
        if (f.error) { report.counts.left--; report.counts.ownGame++; a.detail = `Made for an older game build and could not be carried (${f.error}). Left out, so the game uses its own.`; continue }
        gameBulk.push(rel(a.path))
        if (told.size) native8.rels.push(f.file)
        report.counts.left--; niagaraDone++
        if (f.edits) { a.kind = 'updated'; report.counts.updated++; niagaraUpdated++; report.counts.changes += f.edits; a.detail = `Rebuilt on the game's new file with ${plural(f.edits, 'edit')}.` }
        else { a.kind = 'same'; report.counts.same++; a.detail = "Matches the game: the game's own new file is used." }
      }
      const stuck = r.files.filter(f => f.error).length
      log(`Rebuilt ${plural(niagaraDone, 'Niagara file')}${r.oldBuild ? `, reading the mod's as build ${r.oldBuild}` : ''}${stuck ? `. ${stuck} stay left out` : ''}.`, stuck ? 'warning' : 'info')
    }

    // native-first: carried material instances written onto the game's packages (xtra_container_write.rs), their JSON moved out of the tool's way
    const keptNow = new Set(keep.map(p => assetKey(rel(p))))
    const fromMod = asKept.filter(r => keptNow.has(assetKey(r)) && !remade.get(assetKey(r))?.written)
    const native8 = { items: [] as { rel: string; gameJson: string; edited: string }[], rels: [...[...mine.values()].filter(t => t.packed), ...[...remade.values()].filter(t => t.written && (t.table || keptNow.has(assetKey(t.rel))))].map(t => t.rel), dir: `${dirs.stage}/native`, json: `${dirs.stage}/native-json` }
    // ---- 9 (also reached early when the mod changes only Niagara files): pack and place ----
    let linksNeeded = false // nothing but the links makes this an update
    const packAndPlace = async () => {
      // with an older USMAP only a whole update goes in; a partial one waits for the USMAP instead
      const missing = incompleteAssets(report)
      // an incomplete result rebuilt from a damaged copy would keep that copy as its original, and the next update would start from it
      if (from !== src && missing) {
        report.error = `Not updated: ${plural(missing, 'file')} could not be rebuilt from its original in Recently deleted, and the installed copy crashes the game. Install the mod again from where you got it.`
        log(report.error, 'warning')
        return
      }
      // waiting for the game's mappings first, under either policy: never a failure
      if (wait && missing) {
        report.status = 'mappings'
        report.error = `Not updated yet. With the saved USMAP (game build ${wait.usmap}) ${plural(missing, 'file')} of it could not be rebuilt, so the update would not look the same in the game. It can be updated once the USMAP for game build ${wait.game} is out.`
        log(report.error, 'warning')
        return
      }
      if (strict && (missing || report.warnings.length)) {
        report.strictOnly = !uncheckedAssets(report)
        report.error = `Not updated: Strict repair found ${[missing && plural(missing, 'incomplete asset'), report.warnings.length && plural(report.warnings.length, 'warning')].filter(Boolean).join(' and ')}. The mod was not changed.${report.strictOnly ? ` ${changePolicy}` : ''}`
        log(report.error, 'warning')
        return
      }
      enter(9)
      // rebuilt assets must read back whole with today's USMAP, or the game crashes; Niagara files are checked by their own step
      const verify = (kinds: (a: AssetResult) => boolean, jsonDir: string) => invoke<string[]>('xtra_vfx_verify', { usmapPath: o.usmapPath, dir: dirs.finalUassets, stageDir: dirs.stage, jsonDir,
        rels: report.assets.filter(a => kinds(a) && !NIAGARA_BY_NAME.test(fileName(a.path))).map(a => rel(a.path).replace(/\.uasset$/i, '')) })
      const decoded = new Set(editable.map(p => assetKey(rel(p))))
      const nativeKeys = new Set(native8.rels.map(assetKey))
      const unread = [...await verify(a => a.kind === 'updated' && !nativeKeys.has(assetKey(rel(a.path))), dirs.editedJson),
        ...(strict ? await verify(a => a.kind !== 'updated' && a.kind !== 'same' && a.kind !== 'left' && decoded.has(assetKey(rel(a.path))), dirs.modJson) : [])]
      if (unread.length) {
        report.error = `Not updated: ${plural(unread.length, 'rebuilt file')} ${unread.length === 1 ? 'does' : 'do'} not read back with the new game build's USMAP (${unread.slice(0, 3).map(r => r.split('/').pop()).join(', ')}${unread.length > 3 ? ', and more' : ''}). The mod was not changed.`
        log(report.error, 'warning')
        return
      }
      const toolPack = () => invoke<string>('vfx_pack_to_iostore', { usmapPath: o.usmapPath, inputDir: dirs.finalUassets, outputBase: `${dirs.stage}/packed`, allowedAssets: manifest })
      const packed = native8.rels.length || fromMod.length ? await invoke<string>('xtra_vfx_native_pack', { usmapPath: o.usmapPath, inputDir: dirs.finalUassets, outputBase: `${dirs.stage}/packed`, allowedAssets: manifest, nativeDir: native8.dir, rels: native8.rels, source: from, apart: apart(), kept: fromMod, gamePaks: o.gamePaksPath })
        .catch(e => { log(`Packing with UAssetTool instead: ${e}`); return null }) : null
      if (!packed && took) throw new EngineOff()
      if (!packed && native8.rels.length) {
        // the tool's whole route for the packages written natively: their JSON converted and read back as step 8 does
        const built = await invoke<string[]>('vfx_convert_json_to_uassets', { usmapPath: o.usmapPath, inputDir: native8.json, outputDir: dirs.finalUassets })
        const out = new Set(built.map(p => assetKey(relativeTo(p, dirs.finalUassets))))
        const short = native8.rels.filter(r => !out.has(assetKey(r)))
        if (short.length) { report.error = `Not updated: ${plural(short.length, 'asset')} did not come out of the rebuild (${short.join(', ')}). The mod was not changed.`; log(report.error, 'warning'); return }
        const again = await invoke<string[]>('xtra_vfx_verify', { usmapPath: o.usmapPath, dir: dirs.finalUassets, stageDir: dirs.stage, jsonDir: native8.json, rels: native8.rels.map(r => r.replace(/\.uasset$/i, '')) })
        if (again.length) { report.error = `Not updated: ${plural(again.length, 'rebuilt file')} ${again.length === 1 ? 'does' : 'do'} not read back with the new game build's USMAP. The mod was not changed.`; log(report.error, 'warning'); return }
      }
      await finish(packed ?? await toolPack(), missing, packed ? 'native' : 'tool')
    }

    const finish = async (source: string, missing: number, kind: 'native' | 'tool' | 'names') => {
      const namesOnly = kind === 'names'
      await checkInput(from)
      // A complete native pack with correct names can go straight through the bundle and placement checks.
      const packedBase = `${dirs.stage}/packed`
      const proof = kind === 'native' && runId && !moved && !o.keepEncrypted && !o.outputDir && source === packedBase + '.utoc'
        ? await invoke<string | null>('xtra_vfx_verify_names', { gamePaks: o.gamePaksPath, source, packedRun: runId })
        : null
      let base = proof ? packedBase : `${dirs.stage}/fixed`
      // The native shader check stages editable packages itself. The names command always returns false for this case.
      const checkShaders = namesOnly && mine.size > 0 && editable.length > 0
      let staged = !!proof || (!checkShaders && await invoke<boolean>('xtra_vfx_names', { gamePaks: o.gamePaksPath, source, outputBase: base, namesOnly, editable: editable.length > 0, apart: apart() }))
      let asIs = moved > 0 && !staged && namesOnly && !editable.length // only its links are old: they go into the mod as it is
      if (!staged && namesOnly && editable.length) {
        // A saved Library verdict cannot prove this copy still matches the current game payloads.
        const wrong = manifest.some(p => /_\d+\.uasset$/i.test(p))
          && await invoke('xtra_vfx_verify_names', { gamePaks: o.gamePaksPath, source }).then(() => false, () => true)
        if (!wrong && !moved) return false
        // A conclusive check with nothing to record can start the rebuild early. Placement still waits.
        if (wrong && o.early && !o.early.since && engine && !engine.rest.length) {
          check()
          // Only drop can release the turn before waits(). The probe never uses the work folder.
          const probe = invoke<boolean>('xtra_vfx_can_pack_ahead', { modPath: source, usmapPath: o.usmapPath }).catch(() => false)
          const packEarly = await Promise.race([probe, o.early.turn])
          check()
          if (packEarly) return false
        }
        await myTurn() // it may need UAssetTool
        check()
        const result = await invoke<{ staged: boolean; verdict: string }>('xtra_vfx_check', { modPath: source, usmapPath: o.usmapPath, repairRun: runId, apart: apart() })
          .catch(e => { if (wrong || refusal(e)) throw e; log(`Its materials could not be checked, so they are rebuilt: ${e}`); return null })
        check()
        staged = Boolean(result?.staged)
        asIs = !staged && !wrong && ['current', 'custom'].includes(result?.verdict ?? '')
      }
      if (!staged && !asIs) {
        if (!namesOnly) throw Error('The rebuilt packages could not be checked.')
        return false
      }
      const added: string[] = []
      if (moved) {
        const relinked = `${dirs.stage}/relinked`
        let unread = false
        const got = await textureCheck<string[]>('xtra_moved_relink', { gamePaks: o.gamePaksPath, source: asIs ? source : `${base}.utoc`, output: `${relinked}.utoc`, apart: apart() })
          .catch(e => {
            if (refusal(e)) throw e
            if (/try again/i.test(String(e))) { unread = true; return null }
            if (strict) throw e
            // without its links the mod as it is is no update, so the usual one goes on and says it
            if (asIs) log(`The moved textures could not be linked again (${e}).`, 'warning')
            else warn(`The moved textures could not be linked again (${e}).`)
            return null
          })
        if (unread) { report.error = LINKS_UNREAD; log(report.error, 'warning'); return }
        if (got) { added.push(...got); base = relinked }
        else if (asIs) return false
        else if (linksNeeded) throw Error('The moved textures could not be linked again.')
      }
      for (const r of added) {
        const detail = "The game's own, reading the mod's texture again after a game update moved it."
        const was = report.assets.find(a => assetKey(rel(a.path)) === assetKey(r))
        if (was) { if (was.kind in report.counts) report.counts[was.kind as keyof typeof report.counts]--; was.kind = 'updated'; was.detail = detail; report.counts.updated++ }
        else asset(`${slash(dirs.modExtract)}/${r}`, 'updated', detail)
      }
      if (added.length) log(`Pointed ${plural(added.length, 'material')} at the mod's textures again. A game update had moved them.`)
      else if (base.endsWith('/relinked')) log("Pointed the mod's own materials at the game's new texture paths. A game update had moved them.")
      const utoc = `${base}.utoc`
      let stagedSnapshot = proof || await snapshot(utoc)
      if (namesOnly && !asIs) log("Corrected the numbered package names to match the game's copies.")
      // a packed mod is listed again: none may be left that the game cannot load, and a failed listing proves nothing
      const packed = Object.keys(marks).length ? (await classesIn(utoc))?.marks : {}
      const unsound = packed ? Object.keys(packed).length : -1
      if (unsound) {
        report.error = packed && unsureIn(packed) ? unsureText : unsound < 0 ? 'Not updated: the update could not be listed to check its class references, so it is not known to be safe. The mod was not changed.'
          : `Not updated: ${plural(unsound, 'file')} of the update still ${unsound === 1 ? 'has' : 'have'} a class reference the game cannot load, so it could crash the game. The mod was not changed.`
        log(report.error, 'warning')
        return
      }
      // Keep mods encrypted: an encrypted mod's update is encrypted too, in the run's folder before anything is placed
      if (o.keepEncrypted && !o.outputDir && await invoke<boolean>('xtra_mod_encrypted', { modPath: src })) {
        try {
          stagedSnapshot = await invoke<string>('xtra_encrypt_staged', { utoc, stagedSnapshot })
        } catch (e) {
          if (refusal(e)) throw e
          report.error = `Not updated: the update could not be encrypted like the mod (${e}). The mod was not changed.`
          log(report.error, 'warning')
          return
        }
      }
      const unchecked = uncheckedAssets(report)
      if (o.policy === 'bestEffort' && !o.outputDir && unchecked) {
        report.error = `Not updated: ${plural(unchecked, 'material or blueprint', 'materials and blueprints')} could not be rebuilt or read, and the game can crash on ${unchecked === 1 ? 'it' : 'them'}. The mod was not changed.${report.assets.some(a => /game's copy could not be read/.test(a.detail)) ? " Try again: the game's files are read again." : ''}`
        log(report.error, 'warning')
        return // failed: the mod stays as it was
      }
      const omitted = namesOnly ? [] : report.assets.filter(a => a.kind === 'left' || a.kind === 'same' && !stale.has(assetKey(rel(a.path)))).map(a => rel(a.path))
      try {
        const warning = await invoke<string | null>('xtra_vfx_check_bundle', { source: from, staged: utoc, omitted, added, gameBulk, gamePaks: o.gamePaksPath })
        if (warning && !o.outputDir) {
          report.status = 'refused'
          report.error = 'Not updated: some files in the original mod have no names, so the updater could not check that it kept them. The mod was not changed. Export the update instead, or install the mod again from where you got it'
          log(report.error, 'warning')
          return
        }
        if (warning) warn(warning)
      } catch (e) {
        if (took && !refusal(e)) throw new EngineOff() // UAssetTool may make one that passes
        report.error = `Not updated: ${e instanceof Error ? e.message : String(e)}`; log(report.error, 'warning'); return
      }
      await myTurn()
      await checkInput(from)
      const [packedBuild, kept] = await Promise.all([
        gameBuild(),
        o.outputDir ? null : invoke<string | null>('xtra_safe_off_kept', { modPath: o.modPath }).catch(() => null),
      ])
      // 0: the game build could not be read (a mods folder outside Paks), so there is nothing to compare
      if (buildAt && !matchesBuild(packedBuild)) { report.error = 'Not updated: the game updated while this ran, so the update was made from old game files. Update it again.'; log(report.error, 'warning'); return }
      if (o.outputDir) {
        check()
        report.output = await invoke<string>('xtra_vfx_export', { source: utoc, stagedSnapshot, outputBase: `${slash(o.outputDir)}/${fixedName(o.modPath)}`, gamePaks: o.gamePaksPath, gameUpdated: buildAt, gameGeneration: generation })
      }
      else {
        check() // the last moment a cancel keeps the original as it was
        // assets not rebuilt keep the original, turned off, since a later update starts from it; a damaged copy never becomes the original
        const partial = isPartialRepair(report)
        const retainOriginal = missing > 0
        report.placed = await invoke<Placed>('xtra_vfx_place', { source: src, sourceSnapshot, selected: o.modPath, selectedSnapshot, stagedBase: base, stagedSnapshot, turnOffOriginal: retainOriginal || (o.turnOffOriginal ?? true), keepName: o.keepName ?? true, trashOriginal: !retainOriginal && (from !== src || (o.trashOriginal ?? false)), partial: omittedAssets(report) > 0, automatic: Boolean(o.automatic) })
        const installed = report.placed
        // Turned off earlier because it could crash: restore the safe update to its original state.
        const enabledSnapshot = kept && installed.fixedSnapshot && /\.bak_repak$/i.test(installed.fixed)
          ? await invoke<string>('xtra_vfx_turn_on', { modPath: installed.fixed, snapshot: installed.fixedSnapshot }).catch(e => { log(`It stays off: ${refusal(e) ?? String(e)}`, 'warning'); return null })
          : null
        if (enabledSnapshot) {
          installed.fixedSnapshot = enabledSnapshot
          report.placed.fixed = flippedPath(report.placed.fixed)
          log('It was off because it could crash the game: the update is on.')
        }
        report.output = report.placed.fixed
        // xtra_stamp reads the installed files to date the update, so the run folder can retire alongside it.
        ending = endRun()
        if (installed.fixedSnapshot) await invoke('xtra_vfx_stamp', { modPath: installed.fixed, snapshot: installed.fixedSnapshot, gamePaks: o.gamePaksPath, usmapPath: o.usmapPath, gameUpdated: buildAt || null, generation, repair: { partial, effectsOmitted: omittedEffects(report) > 0, retryEffects: report.counts.left > 0 } }).catch(e => log(`Could not stamp the update: ${e}`, 'warning'))
        if (report.placed.warning) warn(report.placed.warning)
      }
      correctedNamesOnly = namesOnly && !asIs
      linkedOnly = asIs
      report.status = 'fixed'
      log(`${repairOutcome(report)}: ${fileName(report.output)}`, incompleteAssets(report) || report.warnings.length ? 'warning' : 'success')
    }

    // Current layouts and no other repairs pending. Keep even edits the material rebuild cannot carry.
    if (layoutsTold && !report.counts.relaid && !incompleteAssets(report)
      && !staleTables.length && !Object.keys(marks).length && !report.warnings.length && from === src && src === o.modPath
      && await finish(from, 0, 'names') !== false) return report

    if (!editable.length) {
      if (report.counts.unreadable && strict) {
        if (wait) { report.status = 'mappings'; report.error = `Not updated yet. With the saved USMAP (game build ${wait.usmap}) ${plural(report.counts.unreadable, 'asset')} could not be read. It can be updated once the USMAP for game build ${wait.game} is out.`; log(report.error, 'warning'); return report }
        report.error = `${plural(report.counts.unreadable, 'asset')} could not be read, so it is not known whether ${report.counts.unreadable === 1 ? 'it needs' : 'they need'} rebuilding. If the USMAP in Advanced is current, a newer copy of the mod may be needed.`
        return report // failed: the mod stays as it was
      }
      if (omittedAssets(report) || report.counts.relaid || tablesUpdated || (o.policy === 'bestEffort' && report.counts.unreadable)) {
        await rebuildNiagara()
        // the rebuilt Niagara files, or at least the rest without the stale ones, which no longer crashes the game
        if (keep.length || niagaraDone || tablesUpdated) await packAndPlace()
        else staleOrWait()
        return report
      }
      if (moved) {
        if (strict && report.warnings.length) {
          report.strictOnly = true
          report.error = `Not updated: Strict found ${plural(report.warnings.length, 'warning')}. The mod was not changed. ${changePolicy}`
          log(report.error, 'warning')
          return report
        }
        enter(9)
        if (await finish(from, 0, 'names') === false) throw Error('The moved textures could not be linked again.')
        return report
      }
      report.status = 'nothing'
      report.error = 'Nothing to update: the mod has no materials or blueprints to rebuild.'
      return report
    }
    // convert only these, in place (the extract's list names every asset)
    const forTool = editable.filter(p => !isMine(p))
    if (forTool.length) await writeJsonText(`${dirs.modExtract}/uasset_list.txt`, forTool.map(p => rel(p).replace(/\.uasset$/i, '')).join('\n'))

    // ---- 2: the mod's editable assets to JSON ----
    enter(2)
    // the tool reads class and struct definitions from the mod's other files, so relayout's decode stands in only when
    // every file its folder lacked, or that it rewrote, is of a class that defines none
    const staged = new Set(older.map(assetKey))
    const defineNone = (k: string) => /^(Texture|SkeletalMesh|StaticMesh|Niagara|CurveLinearColor|MaterialInstance)/i.test(classes?.[k] ?? '')
    const handOver = extracted.map(p => assetKey(rel(p))).every(k => mine.has(k) && !isBlueprint(k) || staged.has(k) && !relaid.has(k) || defineNone(k))
    const modJson = !forTool.length ? [] : await invoke<string[]>('xtra_vfx_mod_json', { usmapPath: o.usmapPath, modExtract: dirs.modExtract, outputDir: dirs.modJson, stageDir: dirs.stage, handOver })
    log(`Converted ${plural(modJson.length + mine.size, 'material or blueprint', 'materials and blueprints')} to JSON.`)

    // the Niagara rebuild starts early, beside steps 3 to 6, since the tool takes one call at a time; not under Strict
    if (!strict && staleFiles.length) { niagaraEarly = niagaraRun(true); niagaraEarly.catch(() => {}) }

    enter(3)
    const edits = new Map<string, { params: ModParam[]; colors: ColorProp[]; packages: Set<string> }>()
    const notMine = new Set<string>()
    let read = 0
    // native-first reads each JSON where it lies (xtra_carry.rs), so none crosses IPC; null when off
    const keyOf = (path: string) => assetKey(relativeTo(path, dirs.modJson))
    const native = await invoke<NativeRead[] | null>('xtra_vfx_read_edits', { paths: modJson, maybe: modJson.filter(p => maybe.has(keyOf(p))), filter }).catch(() => null)
    if (!native && mine.size) throw new EngineOff()
    const counted = new Map<string, NativeRead>([...mine].map(([k, t]) => [k, { path: t.rel, notMine: false, params: t.params, colors: 0, paint: t.paint, error: null }]))
    const readN = modJson.length + mine.size
    for (const r of native ?? []) {
      if (r.error) warn(`${stem(r.path)}: could not read its JSON (${r.error}). The mod's copy is kept.`)
      else if (r.notMine) notMine.add(keyOf(r.path))
      else counted.set(keyOf(r.path), r)
    }
    if (native) o.onProgress?.(readN, readN, `Reading the mod: ${readN} of ${readN} files`)
    else await mapLimit(modJson, 6, async path => {
      check()
      const key = assetKey(relativeTo(path, dirs.modJson))
      try {
        const json = await readJsonFile(path)
        // a 'maybe' (its first export was user data) is edited only when it holds a material instance after all
        if (maybe.has(key) && !isMaterialInstance(json)) notMine.add(key)
        else edits.set(key, { params: readModParams(json, filter), colors: readColors(json, filter), packages: packageImports(json) })
      } catch (e) {
        warn(`${stem(path)}: could not read its JSON (${e}). The mod's copy is kept.`)
      }
      o.onProgress?.(++read, modJson.length, `Reading the mod: ${read} of ${modJson.length} files`)
    })
    if (notMine.size) {
      const pass = editable.filter(p => notMine.has(assetKey(rel(p))))
      pass.forEach(p => asset(p, 'passed', `${maybe.get(assetKey(rel(p))) || 'Not a material'}, kept as it was.`))
      await invoke('vfx_copy_uasset_files', { sourcePaths: pass, sourceBaseDir: dirs.modExtract, destBaseDir: dirs.finalUassets })
      keep.push(...pass); copied.push(...pass)
      editable = editable.filter(p => !notMine.has(assetKey(rel(p))))
    }
    report.palette = paintColors(edits.values(), [...counted.values()].flatMap(r => r.paint))
    const params = [...edits.values(), ...counted.values()].reduce((n, e) => n + (typeof e.params === 'number' ? e.params : e.params.length), 0)
    const colors = [...edits.values(), ...counted.values()].reduce((n, e) => n + (typeof e.colors === 'number' ? e.colors : e.colors.length), 0)
    log(`Found ${plural(params, 'material parameter')} and ${plural(colors, 'color property', 'color properties')} to carry.`)

    // ---- 4: the game's own copies, cached per game build ----
    enter(4)
    // an unread index is the first run on this game build
    const savedIndex = () => readJsonFile<VanillaIndex>(dirs.vanillaIndex).then(i => i.have ?? [], () => [])
    // only extracted files are kept between runs: a file one extract missed is asked for again, never saved as absent for the build
    // Native carries already have their game data. A failed read still needs to evict a stale cache entry.
    const needsIndex = forTool.length > 0 || [...mine.values()].some(t => t.carried?.kind === 'gameUnread')
    const have = new Set<string>(needsIndex ? await savedIndex() : []), absent = new Set<string>()
    const wanted = editable.map(p => assetKey(vanillaRel(rel(p))))
    const missing = editable.filter((p, i) => !isMine(p) && !have.has(wanted[i]) && !absent.has(wanted[i]))
    let fresh = new Set<string>()
    if (missing.length) {
      log(`Extracting ${plural(missing.length, 'game file')} (${wanted.length - missing.length} already extracted).`)
      // material instances extract without dependencies, most of the extract's time; blueprints keep theirs, as parent properties may live elsewhere
      const noDeps = missing.filter(p => types.get(assetKey(slash(p)))?.kind === 'material_instance').map(p => rel(p).replace(/\.uasset$/i, ''))
      const got = await invoke<string[]>('vfx_extract_vanilla_assets', { gamePaks: o.gamePaksPath, outputDir: dirs.vanillaExtract, filterPatterns: missing.map(p => rel(p).replace(/\.uasset$/i, '')), noDeps })
      const asked = new Set(missing.map(p => assetKey(vanillaRel(rel(p)))))
      fresh = new Set(got.map(p => assetKey(relativeTo(p, dirs.vanillaExtract))).filter(k => asked.has(k)))
      for (const k of asked) if (!fresh.has(k)) absent.add(k)
    } else log(`All ${plural(wanted.length, 'game file')} already extracted.`)

    enter(5)
    const added: string[] = [], gone: string[] = []
    if (fresh.size) {
      // the extract wrote the list of exactly these, so only they convert (the dependencies stay for schemas)
      const converted = new Set((await invoke<string[]>('vfx_convert_uassets_to_json', { usmapPath: o.usmapPath, inputDir: dirs.vanillaExtract, outputDir: dirs.vanillaJson }))
        .map(p => assetKey(relativeTo(p, dirs.vanillaJson))))
      for (const k of fresh) if (converted.has(k)) { have.add(k); added.push(k) }
    }
    const saveIndex = async () => {
      const next = indexAfter(await savedIndex(), added, gone)
      if (next) await writeJsonText(dirs.vanillaIndex, JSON.stringify({ have: next }))
    }
    if (added.length) await saveIndex()

    enter(6)
    const own: string[] = []
    let done = 0, swapped = 0 // swapped: kept for references an update cannot carry
    // one warning a kind for the whole mod, each file's own words go to the log: a mod can have hundreds
    const gray: string[] = [], rebuilt: string[] = [], matched: string[] = [], uncarried: string[] = []
    const jsonOf = (r: string) => r.replace(/\.uasset$/i, '.json')
    const modJsonOf = new Map(modJson.map(p => [keyOf(p), p]))
    // native-first: every file carried where it lies in one call, the edited copies already written
    const nativeCarry = native ? new Map((await invoke<NativeCarried[] | null>('xtra_vfx_carry', { filter, items: editable.map(rel)
      .filter(r => !mine.has(assetKey(r)) && counted.has(assetKey(r)) && have.has(assetKey(vanillaRel(r))) && !absent.has(assetKey(vanillaRel(r))))
      .map(r => ({ key: assetKey(r), modJson: modJsonOf.get(assetKey(r)), gameJson: `${dirs.vanillaJson}/${jsonOf(vanillaRel(r))}`, writeTo: `${dirs.editedJson}/${jsonOf(r)}` })) })
      .then(c => { if (!c) throw Error('The native carry is off'); return c })).map(c => [c.key, c])) : null
    for (const [k, t] of mine) if (t.carried) nativeCarry!.set(k, t.carried)
    await mapLimit(editable, 6, async p => {
      check()
      const r = rel(p), key = assetKey(r), vRel = vanillaRel(r), vKey = assetKey(vRel)
      const t = mine.get(key)
      const keepOwn = () => { if (!t) own.push(p) } // the engine's are already in the pack's folder
      const e = edits.get(key)
      const c = nativeCarry?.get(key)
      const jsonRel = jsonOf(r)
      const vJsonRel = jsonOf(vRel)
      const json = nativeCarry ? (c && c.kind !== 'gameUnread' ? {} : null) : have.has(vKey) && e ? await readJsonFile(`${dirs.vanillaJson}/${vJsonRel}`).catch(() => null) : null
      if (t ? !t.carried : absent.has(vKey)) { keepOwn(); asset(p, 'added', 'Not in the game: the mod\'s own, kept as it was.') }
      else if (nativeCarry ? !counted.has(key) : !e) { own.push(p); asset(p, 'failed', 'Its JSON could not be read: the mod\'s copy is kept, unfixed.') }
      else if (!json) {
        // gone from the cache (a temp folder cleanup): extracted again by the next try, not trusted from the index
        if (have.delete(vKey)) gone.push(vKey)
        own.push(p); asset(p, 'failed', 'The game\'s copy could not be read: the mod\'s copy is kept, unfixed.')
      }
      else if ((c ? (c.kind === 'swapped' ? c.extra : []) : uncarriedPackages(e!.packages, json, e!.params)).length) {
        // a different parent material, mesh or material than the game's would be lost on a rebuild, so the mod's own copy stays
        const extra = (c?.kind === 'swapped' ? c.extra : uncarriedPackages(e!.packages, json, e!.params)).map(k => k.split('/').pop())
        // one cooked for an older build keeps its shader data, which the game may draw gray: said in the report
        if (mayDrawGray(key, types.get(assetKey(slash(p)))?.kind, relaid)) { gray.push(stem(p)); log(`${stem(p)}: kept with its own parent material and the shader data of an older game build. It may show gray in the game.`, 'warning') }
        swapped++; keepOwn(); asset(p, 'passed', `Kept as it was: it uses ${namesMore(extra.map(String))} where the game's file does not, which an update cannot carry.`)
      }
      else {
        const changed: string[] = [], notes: string[] = []
        if (c?.kind === 'done') { changed.push(...c.changed); notes.push(...c.notes) }
        else {
          for (const prm of e!.params) {
            const res = portParam(json, prm)
            if (res === 'changed') changed.push(prm.id.name)
            else if (res === 'missing') notes.push(`${prm.id.name} is no longer in the game's material`)
            else if (res === 'unportable') notes.push(`${prm.id.name} points at a texture inside the mod's own file, which cannot be carried`)
          }
          for (const col of e!.colors) {
            const res = applyColor(json, col)
            if (res === 'changed') changed.push(col.label)
            else if (res === 'missing') notes.push(`${col.label} is no longer in the game's file`)
          }
        }
        notes.forEach(n => log(`${stem(p)}: ${n}.`, 'warning'))
        if (notes.length) uncarried.push(stem(p))
        if (!changed.length && notes.length) {
          // its edits had nowhere to go: the game's file is not known to match the mod's
          keepOwn(); asset(p, 'failed', `Its edits could not be carried (${notes.slice(0, 2).join(', ')}${notes.length > 2 ? ', and more' : ''}): the mod's copy is kept, unfixed.`)
        } else if (changed.length) {
          rebuilt.push(stem(p))
          if (!c) await writeJsonText(`${dirs.editedJson}/${jsonRel}`, JSON.stringify(json))
          else if (!t) native8.items.push({ rel: r, gameJson: `${dirs.vanillaJson}/${vJsonRel}`, edited: `${dirs.editedJson}/${jsonRel}` })
          report.counts.changes += changed.length
          if (notes.length) report.lost = (report.lost ?? 0) + 1 // known edits left behind: partial, not whole
          asset(p, 'updated', `Rebuilt on the game's file with ${plural(changed.length, 'edit')}: ${changed.slice(0, 6).join(', ')}${changed.length > 6 ? `, and ${changed.length - 6} more` : ''}.${notes.length ? ` ${plural(notes.length, 'edit')} could not be carried.` : ''} Other creator edits are not proven preserved.`)
        } else {
          matched.push(stem(p))
          asset(p, 'same', 'Supported parameters match the game. Original asset omitted, so vanilla is used. Other creator edits are not proven preserved.')
        }
      }
      o.onProgress?.(++done, editable.length, `Carrying the edits over: ${done} of ${editable.length} assets`)
    })
    const named = (list: string[]) => namesMore([...new Set(list)], list.length)
    const them = (n: number, one: string, many: string) => (n === 1 ? one : many)
    if (gray.length) {
      report.gray = gray.length
      warn(`${plural(gray.length, 'material')} (${named(gray)}) ${them(gray.length, 'was', 'were')} kept as the mod made ${them(gray.length, 'it', 'them')}, with an older game build's shader data, so ${them(gray.length, 'it', 'they')} may show gray in the game.`)
    }
    if (rebuilt.length) warn(`${plural(rebuilt.length, 'file')} (${named(rebuilt)}) ${them(rebuilt.length, 'was', 'were')} rebuilt on the game's new ${them(rebuilt.length, 'file', 'files')}. Only material values and colors were carried over, so any other creator edits in ${them(rebuilt.length, 'it', 'them')} now match the game.`)
    if (matched.length) warn(`${plural(matched.length, 'file')} (${named(matched)}) ${them(matched.length, 'matches', 'match')} the game in every material value and color, so the game's own ${them(matched.length, 'file is', 'files are')} used. Any other creator edits in ${them(matched.length, 'it', 'them')} are not kept.`)
    if (uncarried.length) warn(`Some edits in ${plural(uncarried.length, 'file')} (${named(uncarried)}) could not be carried over, because the game's new files no longer have a place for them.`)
    if (gone.length) await saveIndex()
    if (own.length) await invoke('vfx_copy_uasset_files', { sourcePaths: own, sourceBaseDir: dirs.modExtract, destBaseDir: dirs.finalUassets })
    log(`Rebuilt ${plural(report.counts.updated, 'asset')} with ${plural(report.counts.changes, 'edit')}, ${report.counts.same} match the game, ${report.counts.added} are the mod's own.`)

    const linksOnly = () => moved > 0 && (report.counts.same > 0 || swapped > 0) && (keep.length > 0 || swapped > 0) && !omittedAssets(report)
    // an incomplete rebuild is not placed: one failed or unread asset may be the one that broke, so the mod stays as it was
    const failedN = report.assets.filter(a => a.kind === 'failed').length
    if ((failedN || report.counts.unreadable || report.warnings.length) && strict) {
      // with mappings older than the game, a failed or unread asset or stale Niagara file waits for the new mappings
      if (wait && (failedN || report.counts.unreadable || staleFiles.length)) {
        report.status = 'mappings'
        report.error = `Not updated yet. With the saved USMAP (game build ${wait.usmap}) ${plural(failedN + report.counts.unreadable + staleFiles.length, 'file')} of it cannot be rebuilt whole. It can be updated once the USMAP for game build ${wait.game} is out.`
        log(report.error, 'warning')
        return report
      }
      report.strictOnly = !failedN && !report.counts.unreadable && Boolean(report.counts.updated || report.counts.added || linksOnly() || report.assets.some(a => relaid.has(assetKey(rel(a.path))) && a.kind !== 'same')) // Best effort would install it (a match alone it would not)
      const why = [failedN && plural(failedN, 'material or blueprint', 'materials and blueprints') + ' could not be rebuilt', report.counts.unreadable && plural(report.counts.unreadable, 'asset') + ' could not be read', report.warnings.length && `Strict found ${plural(report.warnings.length, 'warning')}`].filter(Boolean).join(', and ')
      report.error = `Not updated: ${why}. The mod was not changed. ${report.strictOnly ? changePolicy : failedN || report.counts.unreadable ? 'If the USMAP in Advanced is current, a newer copy of the mod may be needed.' : 'Its creator edits could not be proven preserved.'}${report.assets.some(a => /game's copy could not be read/.test(a.detail)) ? " Try again: the game's files are read again." : ''}`
      log(report.error, 'warning')
      return report // failed: the mod stays as it was
    }

    await rebuildNiagara()

    enter(8)
    // rewritten in today's layout and still in the update (one that matches the game is left out)
    const relaidKept = report.assets.filter(a => relaid.has(assetKey(rel(a.path))) && a.kind !== 'same').length
    let nativeUpdated = [...mine.values()].filter(t => t.carried?.kind === 'done' && t.carried.changed.length).length
    // merged tables are already in the update's folder (xtra_tables.rs): only the edited JSON converts here
    if (native8.items.length) {
      const w = await invoke<{ written: string[]; declined: [string, string][] } | null>('xtra_vfx_native_write', { gamePaks: o.gamePaksPath, usmapPath: o.usmapPath, items: native8.items, outDir: native8.dir, jsonOut: native8.json })
        .catch(e => { log(`Writing with UAssetTool instead: ${e}`); return null })
      const wrote = w?.written ?? []
      native8.rels.push(...wrote)
      nativeUpdated += wrote.length
      if (wrote.length) log(`Wrote ${plural(wrote.length, 'material instance')} without UAssetTool.`)
      const [first] = w?.declined ?? []
      if (w && first) log(`${plural(w.declined.length, 'material instance')} written by UAssetTool instead, first ${fileName(first[0])}: ${first[1]}.`)
    }
    if (report.counts.updated > niagaraUpdated + tablesUpdated + nativeUpdated) {
      const built = await invoke<string[]>('vfx_convert_json_to_uassets', { usmapPath: o.usmapPath, inputDir: dirs.editedJson, outputDir: dirs.finalUassets })
      const expected = copied.length + own.length + report.counts.updated - niagaraUpdated - nativeUpdated - mergedHere.length
      // a short rebuild leaves the game's own copy, or nothing, where the mod's was: never placed
      if (built.length < expected) { report.error = `Not updated: only ${built.length} of ${expected} assets came out of the rebuild. The mod was not changed.`; log(report.error, 'warning'); return report }
    }
    // nothing rebuilt or left out, only kept: the "update" would be the original again, under a new name
    const onlySwapped = swapped && !report.counts.updated && !report.counts.same && !report.counts.left && !niagaraDone && !relaidKept
    const unchanged = !report.counts.updated && !report.counts.added && !niagaraDone && !relaidKept && !(omittedAssets(report) && keep.length)
    linksNeeded = Boolean(onlySwapped || unchanged) && linksOnly()
    if (!linksNeeded && onlySwapped) {
      report.status = 'nothing'
      report.error = "Nothing to update: its materials and blueprints use other materials or meshes than the game's, which an update cannot carry, so the original stays as it is."
      return report
    }
    if (!linksNeeded && unchanged) {
      if (omittedAssets(report)) { staleOrWait(); return report }
      if (report.warnings.length) { report.error = 'Not updated: preserving all creator edits could not be verified. Review the asset report. The original was not changed.'; return report }
      // every material and blueprint was read and matches the game (anything else stopped above): it works as it is
      if (report.counts.same || swapped) {
        report.status = 'nothing'
        report.error = swapped
          ? "Nothing to update: its materials and blueprints use other materials or meshes than the game's, which an update cannot carry, so the original stays as it is."
          : report.counts.relaid
            ? "Nothing to update: every material and blueprint matches the game, but the original was made for an older game build and can crash it. Turn it off, the game's own files look the same."
            : 'Nothing to update: every material and blueprint already matches the game, so the original works as it is.'
      } else report.error = 'Not updated: none of its materials or blueprints could be rebuilt. If the USMAP in Advanced is current, a newer copy of the mod may be needed.'
      return report
    }

    await packAndPlace()
  } catch (e) {
    const refused = alone && e instanceof EngineOff ? ALONE : refusal(e)
    if (e instanceof EngineOff && !alone) { engineOff = true; report.status = 'cancelled' } // recorded nowhere, as a cancel is
    else if (e instanceof Cancelled) { report.status = 'cancelled'; report.error = 'Cancelled.' }
    else if (refused) { report.status = 'refused'; report.error = refused; if (neverTouched(e)) report.never = true; log(refused, 'warning') }
    else {
      // a tool's own message, said as what it is: the run stopped on it (the log keeps it word for word)
      const why = String(e instanceof Error ? e.message : e).replace(/^\[VFX\]\s*/, '').replace(/[.!]?\s*$/, '')
      const known = knownFailure(why)
      // a .pak-only mod, or one missing its .ucas, has nothing the updater works on: no retry, and the rest go on
      if (/has no \.utoc and \.ucas/.test(why)) { report.status = 'refused'; report.never = true; report.error = 'Not updated: the Mod Updater only updates mods that come with both a .utoc and a .ucas file, and this one does not.' }
      else if (report.next === 'again' || /try again/i.test(why)) { report.status = 'failed'; report.next = 'again'; report.error = `Not updated. ${why}. The mod was not changed.` }
      else { report.status = 'failed'; report.error = known ?? `Stopped on an unexpected problem: ${why}.` }
      if (known || report.status === 'refused') log(why, 'warning')
      log(report.error, report.status === 'refused' ? 'warning' : 'error')
    }
  } finally {
    // These skipped links do not invalidate independent repairs in Strict mode.
    for (const mod of unreadMods) warn(`Could not read ${mod}. Kept texture links that might use it.`)
    if (o.early) {
      o.early.waits(report.status)
      await o.early.turn
      if (o.early.dropped) { report.status = 'cancelled'; report.error = 'Cancelled.' }
    }
    const now = performance.now()
    if (step) report.steps.push({ step, ms: now - stepAt })
    report.ms = now - Math.max(t0, o.early?.since ?? 0)
    await (ending ?? endRun())
    // A kept original can need no material edits while the selected copy still has a bad name.
    if (report.status === 'nothing' && !report.counts.relaid) {
      try {
        await invoke('xtra_vfx_verify_names', { gamePaks: o.gamePaksPath, source: o.modPath })
        if (checkedSelected) await checkInput(o.modPath)
      }
      catch (e) { report.status = 'failed'; report.error = `Not updated: ${e} The mod was not changed.` }
      if (report.status === 'nothing' && !checkedSelected) {
        report.status = 'refused'
        report.error = 'The kept original needed no changes. Check the selected copy for VFX updates separately.'
      }
    }
    // a run that saw a game update records nothing about the new build; a failure or wait says to update it again
    const sameBuild = !buildAt || report.status === 'cancelled' || report.status === 'refused' || await gameBuild().then(matchesBuild, () => false)
    if (!sameBuild && (report.status === 'failed' || report.status === 'mappings' || report.status === 'nothing')) {
      report.status = 'failed'; report.strictOnly = false; report.error = 'Not updated: the game updated while this ran, so what it found was for the old game files. Update it again.'
    }
    // Needs VFX update stops flagging it until the mod or game changes, but not when its materials were rewritten, since they still need turning off
    if (sameBuild && report.status === 'nothing' && !report.counts.relaid) await invoke('xtra_vfx_no_update', { modPath: o.modPath, snapshot: input, animsTold: layoutsTold, game: buildAt || null, generation }).catch(e => log(`Could not note that it needs nothing: ${e}`, 'warning'))
    if (!sameBuild && report.status === 'fixed') { const w = 'The game updated while this update was installed, so it is flagged for the new game version. Update it again.'; report.warnings.push(w); log(w, 'warning') }
    for (const modPath of sameBuild ? repairedPaths(report) : []) { // installed during a patch: it stays flagged for the new build
      // the original: kept off by xtra_safe_off.rs first (Turn on anyway still works), so a later switch-on warns
      const reason = correctedNamesOnly ? "Its update corrected a numbered package name that differed from the game's copy."
        : linkedOnly ? 'Its update linked its materials and textures again. A game update had moved them.' : 'Its update replaced it. It was made for an older game build and can crash the game.'
      const placed = report.placed!
      const saved = modPath === placed.fixed ? placed.fixedSnapshot : placed.originalSnapshot
      if (!saved) {
        report.warnings.push('Could not verify the installed files. Recheck the mod in the Mod Updater.')
        continue
      }
      if (modPath !== placed.fixed && !await invoke('xtra_vfx_turn_off', { modPath, reason, snapshot: saved }).then(() => true, () => false)) continue
      await invoke('xtra_vfx_no_update', { modPath, snapshot: saved, game: buildAt || null, generation }).catch(e => {
        const message = `The mod was updated, but its compatibility status could not be saved: ${e}. Recheck it in the Mod Updater.`
        report.warnings.push(message); log(message, 'warning')
      })
    }
    // a failed or cancelled run leaves the files as they were; only a proven crash turns the original off, never deletes it
    if (report.status === 'nothing' && report.counts.relaid > 0 && o.safeOff !== false && !o.outputDir && !o.cancelled?.()) {
      // the container, not the picked copy: the copy the game loads must go off even when the off copy was the one ticked
      const out = await retireUnsafe(o.modPath, report.error ?? 'It was made for an older game build and can crash it.', selectedSnapshot)
        .catch(e => {
          const why = refusal(e)
          if (why) { report.status = 'refused'; report.error = why; if (neverTouched(e)) report.never = true } else report.offError = String(e)
          log(`Could not turn it off: ${why ?? e}`, 'warning')
          return false as const
        })
      if (out) report.mod = out
      report.turnedOff = Boolean(out)
      if (out) log(`Turned ${stem(o.modPath)} off, so it cannot crash the game. Turn it back on in the Library to use it anyway.`, 'warning')
    }
    // a kept attempt that left the mod as it was: Failed stops the flag, Waiting shows Waiting for mappings; any other result forgets it
    const canRecord = report.status === 'fixed' || (sourceSnapshot && input === sourceSnapshot)
    if (selectedSnapshot && canRecord && !o.outputDir && !['cancelled', 'refused', 'nothing'].includes(report.status) && sameBuild && !/game updated (while|during)/.test(report.error ?? '') && !GAME_UNREAD.test(report.error ?? '')) {
      const failed = report.status === 'failed'
      await invoke('xtra_vfx_outcome', failed || report.status === 'mappings'
        ? { modPath: o.modPath, snapshot: selectedSnapshot, sourceSnapshot, status: failed ? 'failed' : 'waiting', error: report.error ?? null, next: failed ? failedNext(report) : null, usmap: o.usmapPath, game: buildAt || null, generation }
        : { modPath: o.modPath, status: null, error: null, next: null, usmap: null, game: null }).then(() => { report.kept = failed || report.status === 'mappings' }, e => log(`Could not save how the update ended: ${e}`, 'warning'))
    }
    // What changed? before a crash (crashTimeline.ts): an installed update, or an attempt that left the mod as it was
    if (!o.outputDir && report.status === 'fixed' && report.placed) void recordActivity('update', [report.placed.fixed], [], isPartialRepair(report) ? 'partial' : '')
    else if (!o.outputDir && report.status === 'failed') void recordActivity('update_failed', [], [o.modPath])
  }
  return engineOff ? null : report
}

if (import.meta.env.DEV) {
  const relaid = new Set(['a/b', 'c'])
  console.assert(relaidSuffix('x/a/b', relaid) && relaidSuffix('x/c', relaid) && !relaidSuffix('xa/b', relaid) && !relaidSuffix('a/b', relaid), 'rewritten paths match only after a slash')
  console.assert(mayDrawGray('c', 'material_instance', relaid) && !mayDrawGray('c', 'blueprint', relaid), 'a kept blueprint is not told as a gray material')
  const sample: VfxReport = { mod: '', name: '', status: 'fixed', assets: [], warnings: [], counts: { updated: 0, same: 0, added: 0, passed: 1, left: 0, ownGame: 0, animations: 0, unreadable: 0, changes: 0, relaid: 1 }, ms: 0, steps: [] }
  console.assert(isPartialRepair({ ...sample, counts: { ...sample.counts, animations: 1 } }), 'an omitted Animation Blueprint makes the result partial')
  console.assert(repairOutcome({ ...sample, counts: { ...sample.counts, ownGame: 1 } }) === 'Partially updated', 'a permanent effect omission is visible in the update title')
  const placed = { fixed: 'updated.pak', source: 'old.pak', original: 'old.bak_repak', turnedOff: true, replaced: true }
  console.assert(repairedPaths({ ...sample, placed }).join() === 'updated.pak,old.bak_repak', 'an installed update clears itself and its original')
  console.assert(!repairedPaths(sample).length && !repairedPaths({ ...sample, placed, status: 'failed' }).length, 'uninstalled and failed repairs clear nothing here')
  console.assert(repairedPaths({ ...sample, placed, warnings: ['unverified'] }).length === 2 && repairedPaths({ ...sample, placed: { ...placed, trashed: true } }).join() === 'updated.pak', 'reviewed repairs clear too, a trashed original is gone')
  console.assert(repairedPaths({ ...sample, placed: { ...placed, original: 'old.pak' } }).join() === 'updated.pak', 'an original left on keeps its flag')
  console.assert(uncheckedAssets({ ...sample, counts: { ...sample.counts, left: 2, ownGame: 1 } }) === 0 && uncheckedAssets({ ...sample, counts: { ...sample.counts, unreadable: 1 }, assets: [{ name: 'a', path: 'a', kind: 'failed', detail: '' }] }) === 2, 'left-out Niagara files are safe, unread and unfixed assets are not')
  console.assert(refusal(new Error('[refused] A. B.')) === 'A. B.' && refusal('Not a container') === null, 'only a marked refusal is one')
  console.assert(plainToastError('Not updated: x. If the USMAP in Advanced is current, a newer copy of the mod may be needed.') === 'Not updated: x. If the game mappings are current, a newer copy of the mod may be needed.'
    && !/USMAP/.test(plainReportError("2 rebuilt files do not read back with the new game build's USMAP").text) && plainReportError('Check the USMAP in Advanced, then try again.').text === 'Check the game mappings in Advanced, then try again.', 'errors say game mappings, and the main window has no Advanced')
  console.assert(repairOutcome(sample) === 'Updated', 'preserved structural repair')
  console.assert(repairOutcome({ ...sample, warnings: ['lost parameter'] }) === 'Updated', 'warnings alone are still Updated')
  console.assert(repairOutcome({ ...sample, status: 'failed' }) === 'Failed' && repairOutcome({ ...sample, status: 'mappings' }) === 'Waiting for mappings', 'failed is never repaired, waiting never failed')
  console.assert(failedNext({ status: 'failed', strictOnly: true, error: 'Not updated: Strict' }) === 'best' && failedNext({ status: 'failed', error: 'Stopped on an unexpected problem: x.' }) === 'again'
    && failedNext({ status: 'failed', error: 'Not updated: none of its materials or blueprints could be rebuilt. If the USMAP in Advanced is current, a newer copy of the mod may be needed.' }) === 'page'
    && failedNext({ status: 'failed', error: "Not updated: 1 material or blueprint could not be rebuilt or read, and the game can crash on it. The mod was not changed. Try again: the game's files are read again." }) === 'again'
    && failedNext({ status: 'failed', error: 'Not updated: x. Check the internet connection, then try again.' }) === 'again', 'what a Failed row offers')
  const named = knownFailure('Missing package name /Game/Marvel/Characters/1026/SK_1026 in /Game/Marvel/Characters/1026/SK_1026_1026001')
  console.assert(Boolean(named) && !/;|Missing|SK_/.test(named!) && failedNext({ status: 'failed', error: named }) === 'page'
    && failedNext({ status: 'failed', error: knownFailure('Signed or multi-part containers cannot be decrypted here') }) === 'page'
    && knownFailure("The mod's file list could not be read. Close what uses the mod and check it again") === undefined && knownFailure('x') === undefined, 'a known tool error says what happened in plain words and offers the mod page')
  console.assert(unsupportedFailure({ status: 'failed', error: 'Not updated: none of its materials or blueprints could be rebuilt. If the USMAP in Advanced is current, a newer copy of the mod may be needed.' })
    && !unsupportedFailure({ status: 'failed', error: 'Stopped on an unexpected problem: x.' }) && !unsupportedFailure({ status: 'failed', error: 'Not updated yet. Waits.' })
    && !unsupportedFailure({ status: 'failed', error: 'Not updated: x. Check the internet connection, then try again.' }) && !unsupportedFailure({ status: 'cancelled' })

    && !unsupportedFailure({ status: 'failed', error: 'Not updated: its material layout could not be checked. The mod was not changed. Check the USMAP in Advanced, then try again.' })
    && !unsupportedFailure({ status: 'failed', error: "Not updated: one of the game's files could not be read. The mod was not changed. Close what uses the game's files, or verify them in Steam, then try again." }), 'only a lasting failure is unsupported')
  console.assert(assetKey('A/MI_Body.uasset') !== assetKey('B/MI_Body.uasset'), 'same basename keeps distinct repair identities')
  console.assert(fixedName('C:/m/BlueColoredVFX_9999999_P.utoc') === 'BlueColoredVFX_UPDATED_9999999_P', 'fixed name drops the priority')
  console.assert(fixedName('C:/m/A b_UPDATED_9999999_P.utoc') === 'A_b_UPDATED_V2_9999999_P', 'an update of an update is its next version')
  console.assert(fixedName('C:/m/A_UPDATED_V2_9999999_P.utoc') === 'A_UPDATED_V3_9999999_P', 'then V3')
  console.assert(assetKey('/Marvel/Content/X/MI_A.json') === assetKey('Marvel\\Content\\X\\MI_A.uasset'), 'keys ignore slashes and extensions')
  console.assert(relativeTo('C:\\T\\a/B/c.uasset', 'c:/t/A/') === 'B/c.uasset', 'relative across slash styles')
  console.assert(indexAfter(['a', 'b'], [], []) === null && indexAfter(['a', 'b'], ['c'], ['a'])?.join() === 'b,c', 'an update adds to the saved index what it extracted, takes out what is gone, and saves nothing when it did neither')
  console.assert(PASS_BY_NAME.test('NS_Fire.uasset') && !PASS_BY_NAME.test('MI_NS_Fire.uasset'), 'only the prefix passes by name')
}
