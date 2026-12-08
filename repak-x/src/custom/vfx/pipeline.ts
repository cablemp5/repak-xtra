// repakxtra: the VFX Updater, one mod at a time: rebuilds a VFX mod's materials and blueprints from the installed game's own
// files and carries the mod's edits onto them (assets.ts), so a game update that changed those files no longer breaks it.
// Started from the upstream VFX Updater's usePipeline; its Rust steps (vfx_updater/) do the UAssetTool work.
//   1 Extract the mod, rewrite materials and blueprints cooked in an older property layout in today's (xtra_mi_layout.rs),
//     read each asset's type (Niagara systems, textures and meshes by name: they always pass through)
//   2 The mod's materials and blueprints to JSON (converted in place, from a list)
//   3 Read what to carry: material parameters, color properties
//   4 The game's own copies of those assets, extracted once per game build and kept for the next mod (xtra_vfx.rs)
//   5 Those to JSON
//   6 Carry the edits over. An asset the game does not have is the mod's own and stays as it was.
//   7 Niagara files a game update rewrote after the mod was made: the mod's changed value tables go into the game's new
//     copies, byte for byte (xtra_niagara.rs). Only when the USMAP matches the game. One that cannot be carried is left out
//   8 Edited JSON back to assets
//   9 Pack, then put the fix in the mod's place: it takes the mod's name, on or off like it, and the original is renamed
//     <name>_BROKEN and turned off (xtra_vfx_place). A partial update (Niagara files left out) is <name>_PARTIAL beside
//     its kept <name>_ORIGINAL, and updating either later starts from the original
// Never throws: the report says what happened, asset by asset.
import { invoke } from '@tauri-apps/api/core'
import { DEFAULT_FILTER, type ColorFilter } from './filter'
import { retireUnsafe } from './prefs'
import { namesMore, recordActivity } from '../crashTimeline'
import { type ColorProp, type ModParam, applyColor, isMaterialInstance, packageImports, portParam, readColors, readModParams, uncarriedPackages } from './assets'
import { flippedPath } from '../loadoutIdentity'

export const STEPS = ['Reading the mod', 'Opening its materials', 'Finding its edits', "Reading the game's files", "Opening the game's files", 'Carrying the edits over', 'Rebuilding Niagara effects', 'Rebuilding the assets', 'Packing the update'] as const

export type AssetKind = 'updated' | 'same' | 'added' | 'passed' | 'left' | 'unreadable' | 'failed'
export type AssetResult = { name: string; path: string; kind: AssetKind; detail: string }
/** mappings: it needs the game's new mappings (USMAP) before it can be rebuilt whole, so it waits, never a failure.
 *  refused: the change was refused for the moment (refusal), so nothing is saved about it and Needs update stays */
export type VfxStatus = 'fixed' | 'nothing' | 'failed' | 'cancelled' | 'mappings' | 'refused'

/** Why a change was refused for the moment, in plain words: the game, Galacta Mode's lock, Repak X, a backup or cleanup,
 *  or a file in use (xtra_ops.rs refused marks it). Null for any other error. */
export const refusal = (e: unknown) => String(e).match(/\[refused\] (?:\[never\] )?([\s\S]*)/)?.[1] ?? null
export const incompleteAssets = (r: Pick<VfxReport, 'counts' | 'assets'>) =>
  r.counts.left + r.counts.ownGame + r.counts.unreadable + r.assets.filter(a => a.kind === 'failed').length

/** The mods whose Needs update flag an installed update clears: the update, partial ones too, since nothing
 *  the updater could do is left for that game build, and its original when it is off (blocked from going on first, so
 *  turning it on later still warns). An original left on keeps its flag: it can still crash the game. */
export const repairedPaths = (r: VfxReport): string[] =>
  r.status === 'fixed' && r.placed ? [r.placed.fixed, ...(!r.placed.trashed && /\.bak_repak$/i.test(r.placed.original) ? [r.placed.original] : [])] : []
/** Assets a candidate keeps unchecked: the mod's own copy of a material or blueprint that could not be rebuilt or read.
 *  Any of them may be the one that crashes the game, so no candidate with them goes in, under either policy. */
export const uncheckedAssets = (r: Pick<VfxReport, 'counts' | 'assets'>) => r.counts.unreadable + r.assets.filter(a => a.kind === 'failed').length

/** A game file another program holds (Steam, an antivirus): nothing about the mod or its mappings, so it is tried again and never kept as failed. */
const GAME_UNREAD = /one of the game's files could not be read/i

/** A failure another try with the same tools and USMAP would not fix (its pill says Unsupported or ambiguous). Not a
 *  cancel, a wait for a newer USMAP, a lost connection, the game updating mid-run, a decrypt, or a tool that stopped on
 *  an unexpected problem (a layout check that threw included): those keep Try again and leave the mod as it is. */
export const unsupportedFailure = (r: Pick<VfxReport, 'status' | 'error'>) =>
  r.status === 'failed' && (/without the game's class names/.test(r.error ?? '') // that extract was already read again one-shot (xtra_uat_cli.rs)
    || !GAME_UNREAD.test(r.error ?? '') && !/^(Not updated yet|Stopped on an unexpected problem|Not decrypted|Could not turn it off)|internet|game updated|could not be encrypted|layout could not be checked|could not be listed/i.test(r.error ?? ''))

export const repairOutcome = (r: VfxReport) => (r.status === 'mappings' ? 'Waiting for mappings' : r.status === 'refused' ? 'Not updated' : r.status !== 'fixed' ? 'Failed' : incompleteAssets(r) || r.lost ? 'Partially updated' : 'Updated')

/** What a Failed row offers: Retry in Best effort for a rejection only Strict makes, Try again for a problem another try
 *  may pass, else a newer copy of the mod (its page, when one is known). */
export const failedNext = (r: Pick<VfxReport, 'status' | 'error' | 'strictOnly' | 'next'>): 'best' | 'again' | 'page' =>
  r.next ? r.next : r.strictOnly ? 'best' : unsupportedFailure(r) && !/game's files are read again/.test(r.error ?? '') ? 'page' : 'again'

/** Rewrites technical USMAP/build error strings (also ones older versions saved) into plain English, keeping the build
 *  numbers for the tooltip. Logs keep the string as it is. */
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

export type Placed = { fixed: string; source: string; original: string; turnedOff: boolean; replaced: boolean; trashed?: boolean; warning?: string | null }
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
  /** Rebuilt assets that lost an edit the game no longer has a place for: the update is Partially updated */
  lost?: number
  /** A kept outcome's next step as it was saved (savedFailure): wins over working it out again from the error */
  next?: 'best' | 'again' | 'page'
  assets: AssetResult[]
  warnings: string[]
  /** left: Niagara files made for an older game build, left out until a USMAP for the game is out (a partial update).
   *  relaid: materials and blueprints rewritten from an older game build's property layout (they crash the game as they were).
   *  ownGame: ones the Niagara step could not carry with today's USMAP, left out for good: the game's own is used, and
   *  the result is partial even when no later USMAP would change them */
  counts: { updated: number; same: number; added: number; passed: number; left: number; ownGame: number; unreadable: number; changes: number; relaid: number }
  ms: number
  steps: { step: number; ms: number }[]
}

export type FixOptions = {
  modPath: string
  /** The selected main file when the caller knows it. Safety turns off this copy. */
  mainPath?: string
  usmapPath: string
  gamePaksPath: string
  /** Pack into this folder and stop there (the benchmark). Without it the fix goes beside the original. */
  /** Strict installs only what it can prove whole. Best effort installs a candidate unless it keeps unchecked assets
   *  (uncheckedAssets): then the run fails and the mod stays as it was */
  policy?: 'strict' | 'bestEffort'
  outputDir?: string
  turnOffOriginal?: boolean
  /** The update takes the mod's name and the original becomes <name>_BROKEN (the default). Off: the update is <name>_UPDATED. */
  keepName?: boolean
  /** The original goes to Recently deleted (off, so a restore never clashes with the update) */
  trashOriginal?: boolean
  /** A run that proves the original crashes the game (its files match the game, but in the old layout) turns it off
   *  unless this is false. A failed run never does: the mod stays as it was */
  safeOff?: boolean
  filter?: ColorFilter
  log?: (message: string, type?: 'info' | 'success' | 'warning' | 'error') => void
  onStep?: (s: { step: number; title: string }) => void
  /** Keep mods encrypted (Advanced): an encrypted mod's update is encrypted again, and none is decrypted. Off (the default):
   *  every update comes out unencrypted, and an encrypted mod that needs nothing else is decrypted in place */
  keepEncrypted?: boolean
  /** Its only finding is that it is encrypted (xtra_broken.rs ENCRYPTED): decrypted at once, with no rebuild attempt
   *  (about half a second, where a rebuild attempt reads every file first) */
  decryptOnly?: boolean
  /** Progress inside a step that runs here (reading files); Rust steps send vfx_progress events */
  onProgress?: (current: number, total: number, message: string) => void
  /** Checked between steps and files: true stops the run once the call in flight returns */
  cancelled?: () => boolean
}

/** xtra_broken.rs UsmapWait, while the USMAP is older than the game: its game build, the installed game's, and how many
 *  of the files the update decodes the newer patch rewrote (the update waits when that is not 0). */
export type UsmapWait = { usmap: number; game: number; changed: number }
/** Why an update waits. A patch can insert properties into a class, and an older USMAP then reads every later one under
 *  the wrong name without any error. Files the patch left alone read right, so only a mod whose files it changed waits. */
export const usmapWaitText = (w: UsmapWait) =>
  `The game update changed ${plural(w.changed, 'file')} it rebuilds, and the saved USMAP (game build ${w.usmap}) would read ${w.changed === 1 ? 'it' : 'them'} wrong. It can be updated once the USMAP for game build ${w.game} is out.`

type Dirs = { modExtract: string; modJson: string; editedJson: string; finalUassets: string; stage: string; vanillaExtract: string; vanillaJson: string; vanillaIndex: string }
type Detected = { kind: 'material_instance' | 'blueprint' | 'maybe' | 'other'; class: string | null; error: string | null }
type VanillaIndex = { have: string[] } // an older index's "absent" list is not read (see step 4)
type NiagaraRun = { ready: boolean; why?: string | null; oldBuild?: number | null; files: { file: string; edits: number; error?: string | null; retry?: boolean }[] }

class Cancelled extends Error {}

const slash = (p: string) => p.replace(/\\/g, '/')
/** Comparison key: forward slashes, no leading slash or extension, lowercase. */
export const assetKey = (rel: string) => slash(rel).replace(/^\/+/, '').replace(/\.(uasset|json)$/i, '').toLowerCase()
/** `path` relative to `base`, tolerant of mixed slashes and case. */
export function relativeTo(path: string, base: string) {
  const p = slash(path), b = slash(base).replace(/\/+$/, '')
  return (p.toLowerCase().startsWith(`${b.toLowerCase()}/`) ? p.slice(b.length + 1) : p).replace(/^\/+/, '')
}
const fileName = (p: string) => slash(p).split('/').pop() ?? p
const stem = (p: string) => fileName(p).replace(/\.[^.]+$/, '')

/** Niagara systems and emitters, textures and meshes: never edited, and reading their type parses them whole (about a
 *  second each, most of a run for a typical VFX mod), so they pass through by their Unreal name prefix.
 *  shortcut: trusts the prefix convention, an asset misnamed with one of these passes through unedited. */
export const PASS_BY_NAME = /^(NS|NE|T|SK|SM)_/i

/** Niagara systems, emitters and curve atlases: copied as they are, and one cooked before a patch that renumbered Niagara
 *  properties crashes the game (3962284), so step 7 rebuilds it or it is left out. shortcut: by name prefix, like
 *  PASS_BY_NAME. */
export const NIAGARA_BY_NAME = /^(NS_|NE_|CurveAtlas_)/i
/** The upstream name: without its _<priority>_P suffix, spaces as underscores (xtra_vfx.rs fixed_stem matches). */
export const fixedName = (modPath: string) => {
  const b = stem(modPath).replace(/(_\d+)?_P$/i, '').trim().replace(/\s+/g, '_')
  const v = b.match(/^(.+)_UPDATED(?:_V(\d+))?$/i) // an update of an update is its next version
  return v ? `${v[1]}_UPDATED_V${(Number(v[2]) || 1) + 1}_9999999_P` : `${b}_UPDATED_9999999_P`
}

async function mapLimit<T, R>(items: T[], limit: number, worker: (item: T, i: number) => Promise<R>): Promise<R[]> {
  const out = new Array<R>(items.length)
  let next = 0
  await Promise.all(Array.from({ length: Math.max(1, Math.min(limit, items.length)) }, async () => {
    while (next < items.length) { const i = next++; out[i] = await worker(items[i], i) }
  }))
  return out
}

const plural = (n: number, word: string, many = `${word}s`) => `${n.toLocaleString()} ${n === 1 ? word : many}`

/** Whether a refusal from the backend is the never-touch one (xtra_never_touch.rs, tagged [never]): no retry, the rest
 *  go on. */
export const neverTouched = (e: unknown) => /\[refused\] \[never\] /.test(String(e))

if (import.meta.env.DEV) {
  console.assert(neverTouched('[refused] [never] The Mod Updater never changes a screen shake or FOV slider mod, so it left this one as it is.') && !neverTouched('[refused] The game is running.'), 'the never-touch refusal is told apart by its tag')
  console.assert(refusal('[refused] [never] Left as it is.') === 'Left as it is.', 'its tag is never shown')
}

/** What the Mod Updater says when it refuses a screen shake or FOV slider mod (xtra_never_touch.rs REFUSED). */
export const NEVER_TOUCH = 'The Mod Updater never changes a screen shake or FOV slider mod, so it left this one as it is.'
/** What it says when it could not check (xtra_never_touch.rs UNSURE): refused, with Try again. */
export const NEVER_UNSURE = "The Mod Updater could not read this mod's files to make sure it is no screen shake or FOV slider mod, so it left it as it is. Try again."

/** One mod as the Mod Updater sees it (xtra_never_touch.rs Answer): unknown when it cannot be told now. */
export type NeverState = 'never' | 'ordinary' | 'unknown'
/** Each of `paths`, one answer per path: a call that fails is unknown for every one, never a "no". */
export const neverStates = async (paths: string[]): Promise<Map<string, NeverState>> => {
  const answers = await invoke<{ path: string; state: NeverState }[]>('xtra_vfx_never_touch', { modPaths: paths }).catch(() => [])
  return new Map(paths.map(p => [p, answers.find(a => a.path === p)?.state ?? 'unknown']))
}
/** The ones of `paths` to leave out, by their answers: the never-touch ones. Unknown ones go on, and the pipeline's own
 *  door refuses each of them alone (Try again). Pure. */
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

/** An encrypted mod the update found nothing else to do for: decrypted in place (Season 11's file check reports
 *  encrypted mods, and Project Galacta skips them), unless Keep mods encrypted is on. */
export async function fixVfxMod(o: FixOptions): Promise<VfxReport> {
  // repakxtra: the door, before anything is read or changed (a decrypt only too): never a screen shake or FOV slider mod
  const never = await neverTouch(o.modPath)
  if (never !== false) {
    const why = never ? NEVER_TOUCH : NEVER_UNSURE
    o.log?.(why, 'warning')
    return { mod: o.modPath, name: stem(o.modPath).replace(/(_\d+)?_P$/i, ''), status: 'refused', ...(never ? { never } : {}), error: why, assets: [], warnings: [],
      counts: { updated: 0, same: 0, added: 0, passed: 0, left: 0, ownGame: 0, unreadable: 0, changes: 0, relaid: 0 }, ms: 0, steps: [] }
  }
  const direct = Boolean(o.decryptOnly) && !o.keepEncrypted && !o.outputDir
  const t0 = performance.now()
  const report: VfxReport = direct
    ? { mod: o.mainPath ?? o.modPath, name: stem(o.modPath).replace(/(_\d+)?_P$/i, ''), status: 'nothing', assets: [], warnings: [],
        counts: { updated: 0, same: 0, added: 0, passed: 0, left: 0, ownGame: 0, unreadable: 0, changes: 0, relaid: 0 }, ms: 0, steps: [] }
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
  const log = o.log ?? (() => {})
  try {
    report.output = await invoke<string>('xtra_decrypt_mod', { modPath: o.modPath })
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
    report.error = `Not decrypted: ${String(e).replace(/[.!]?\s*$/, '')}. The mod was not changed. Try again later.`
    log(report.error, 'warning')
    await invoke('xtra_vfx_outcome', { modPath: o.modPath, status: 'failed', error: report.error, next: 'again', usmap: o.usmapPath, game: null }).then(() => { report.kept = true }, () => {})
    void recordActivity('update_failed', [], [o.modPath])
  }
  // only a decrypt that worked says how long it took: a failed one never counts as a rebuild's time (ms 0 is never recorded)
  if (direct && report.decrypted) report.ms = performance.now() - t0
  return report
}

async function rebuild(o: FixOptions): Promise<VfxReport> {
  const filter = o.filter ?? DEFAULT_FILTER
  const log = o.log ?? (() => {})
  const t0 = performance.now()
  const report: VfxReport = { mod: o.mainPath ?? o.modPath, name: stem(o.modPath).replace(/(_\d+)?_P$/i, ''), status: 'failed', assets: [], warnings: [],
    counts: { updated: 0, same: 0, added: 0, passed: 0, left: 0, ownGame: 0, unreadable: 0, changes: 0, relaid: 0 }, ms: 0, steps: [] }
  let step = 0, stepAt = t0
  let layoutsTold = false // the layout pass told every file it was given (animations too) and none is unreadable
  const enter = (n: number) => {
    if (o.cancelled?.()) throw new Cancelled()
    const now = performance.now()
    if (step) report.steps.push({ step, ms: now - stepAt })
    step = n; stepAt = now
    o.onStep?.({ step: n, title: STEPS[n - 1] })
  }
  const check = () => { if (o.cancelled?.()) throw new Cancelled() }
  const relaid = new Set<string>() // file names rewritten in today's layout
  const asset = (path: string, kind: AssetKind, detail: string) => {
    if ([...relaid].some(k => assetKey(path).endsWith('/' + k))) detail = detail.replace(/kept as it was/i, m => `${m[0]}ept, rewritten in the new game build's layout`)
    report.assets.push({ name: stem(path), path, kind, detail }); if (kind in report.counts) report.counts[kind as keyof typeof report.counts]++
  }
  const warn = (w: string) => { report.warnings.push(w); log(w, 'warning') }
  let runId: string | undefined // its work folder, removed when the run ends (placed or dropped by then)
  let niagaraEarly: Promise<NiagaraRun> | undefined // the Niagara rebuild started before step 7
  const strict = o.policy !== 'bestEffort'
  let buildAt = 0 // the game build the run read (0: not read yet, or not known)
  const changePolicy = 'Retry in Best effort installs what could be rebuilt.'

  try {
    // ---- 1: extract and sort ----
    enter(1)
    // the game as it is now, before anything is judged: an update that lands mid-run makes this one stale, so placing
    // and the outcome check it again
    buildAt = await invoke<{ updated: number }>('xtra_game_build').then(b => b.updated)

    // an earlier update starts again from the original beside it (_BROKEN, _ORIGINAL, or the one an _UPDATED copy was
    // named after): it can lack what it left out, or carry what an older updater got wrong
    const src = await invoke<string>('xtra_vfx_source', { modPath: o.modPath })
    if (src !== o.modPath) log(`Starting from its original, ${stem(src)}.`)
    // files this game cannot load as they are (xtra_vfx.rs class marks). 'damaged': an earlier update left an export
    // without its class and the game crashes on it, so this run reads the original that update put in Recently deleted
    // instead (from). 'moved': it names a class a game update moved, which the extract repoints, so it counts as
    // rewritten below and is packed
    // null: the container could not be listed, so nothing is known about it
    const classMarks = (modPath: string) => invoke<Record<string, string> | null>('xtra_vfx_class_marks', { modPath, gamePaks: o.gamePaksPath }).catch(() => null)
    const damagedIn = (m: Record<string, string>) => Object.values(m).filter(v => v === 'damaged').length
    let from = src, marks = await classMarks(src) ?? {}
    // a class check that could not be made (a game container that could not be opened, 0029): what an update would fix is not
    // known, so nothing is changed and nothing kept, never "Nothing to update"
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
      for (const original of await invoke<string[]>('xtra_vfx_trashed_originals', { modPath: o.modPath }).catch(() => [] as string[])) {
        const m = await classMarks(original)
        unsure ||= Boolean(m && unsureIn(m))
        if (m && !damagedIn(m) && !unsureIn(m)) { sound = original; marks = m; break } // one that cannot be listed is not known to be sound
      }
      if (!sound) {
        // an original that is there but could not be checked: Try again, never "no longer in Recently deleted"
        report.error = unsure ? unsureText : `Not updated: an earlier update left ${plural(damaged, 'file')} without a game class, so the game crashes on it, and its original is no longer in Recently deleted. Install the mod again from where you got it.`
        log(report.error, 'warning')
        return report
      }
      // repakxtra: the door on the original it would start from, before it is read: never a screen shake or FOV slider
      // mod (xtra_never_touch.rs), refused like the mod itself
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
    runId = `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`
    const dirs = await invoke<Dirs>('xtra_vfx_dirs', { gamePaks: o.gamePaksPath, runId, usmapPath: o.usmapPath }) // the game files' cache is per USMAP too
    const extracted = await invoke<string[]>('vfx_extract_mod_assets', { gamePaks: o.gamePaksPath, modPath: from, outputDir: dirs.modExtract })
    check()
    // a hybrid mod's .pak half: its packages are read and checked like the rest, its raw files (audio banks, configs)
    // go along into the update's .pak. Without it the update would lose them
    const half = await invoke<string[]>('xtra_vfx_pak_half', { modPath: from, modExtract: dirs.modExtract })
      .catch(e => { throw new Error(`Its .pak half could not be read (${e}), and an update without it would lose part of the mod`) })
    const raw = half.filter(p => !/\.(uasset|umap)$/i.test(p))
    extracted.push(...half.filter(p => /\.(uasset|umap)$/i.test(p)))
    if (half.length) log(`Read its .pak half too: ${plural(half.length - raw.length, 'package')} and ${plural(raw.length, 'other file')}.`)
    if (!extracted.length) throw new Error('No assets could be read from the mod. Check the game folder in Setup and that the mod is a .utoc mod.')
    const rel = (p: string) => relativeTo(p, dirs.modExtract)
    const manifest = extracted.map(rel)
    // by name, unless the mod's listing says a file named like a texture or mesh is a material or blueprint
    const classes = await invoke<Record<string, string> | null>('xtra_vfx_classes', { modPath: from, gamePaks: o.gamePaksPath }).catch(() => null)
    const passes = (p: string) => PASS_BY_NAME.test(fileName(p)) && !/^(MaterialInstance|.*BlueprintGeneratedClass$|DataTable$|StringTable$)/i.test(classes?.[assetKey(rel(p))] ?? '')
    const ask = extracted.filter(p => !passes(p))
    // a patch that inserts properties into a class moves every later one (3984769: material overrides), and a file cooked
    // before it crashes the game and reads as nothing to change. Rewritten in today's layout here, every step below reads it
    const older = ask.filter(p => !NIAGARA_BY_NAME.test(fileName(p))).map(p => rel(p).replace(/\.uasset$/i, ''))
    let held = false // a game file another program holds: nothing about the mod or its mappings
    const re = older.length ? await invoke<{ files: string[]; failed: string[]; unread: string[]; untold: string[]; complete: boolean; oldBuild: number | null; noUsmap: boolean }>('xtra_vfx_relayout', { modPath: from, gamePaks: o.gamePaksPath, usmapPath: o.usmapPath, modExtract: dirs.modExtract, files: older, stageDir: dirs.stage })
      .catch(e => { warn(`Could not check its material layout (${e}).`); held = GAME_UNREAD.test(String(e)); return undefined }) : null
    check()
    layoutsTold = re === null || Boolean(re && re.complete && !re.unread.length)
    re?.files.forEach(f => relaid.add(assetKey(f)))
    // one that named a class the game moved came out of the extract pointing at its new place: rewritten too
    const repointed = Object.keys(marks).filter(k => marks[k] === 'moved')
    repointed.forEach(k => relaid.add(k))
    report.counts.relaid = relaid.size
    if (repointed.length) log(`Pointed ${plural(repointed.length, 'file')} at a game class a game update moved.`, 'warning')
    // not checked, or in the old layout and not rewritten: passed on as they are they can crash the game, so the mod stays
    // as it was before any step can pack it
    const unrewritten = re?.failed.length ?? 0
    // a material read in no layout, or not told for want of an older USMAP: not known to be safe either. Only materials:
    // what the layout patch moved is theirs, and widgets and blueprints keep exports the tool never reads in any layout
    // (the game's own KO prompt does), which the class check judges instead
    const isMaterial = (r: string) => /^MaterialInstance/i.test(classes?.[assetKey(r)] ?? '') || /^MI_/i.test(r.split('/').pop() ?? '')
    const untold = re ? [...re.unread, ...re.untold].filter(isMaterial).length : 0
    if (re === undefined || unrewritten || untold) {
      // no older USMAP could be had at all (offline, or GitHub out of lookups for now): the connection, not the USMAP
      const offline = Boolean(re?.noUsmap) && !unrewritten
      const why = held ? "one of the game's files could not be read" : re === undefined ? 'its material layout could not be checked'
        : unrewritten ? `${plural(unrewritten, 'file')} could not be rewritten in the new game build's layout`
          : offline ? `checking the layout of ${plural(untold, 'material or blueprint', 'materials and blueprints')} needs an older game build's USMAP, and none could be downloaded`
            : `the layout of ${plural(untold, 'material or blueprint', 'materials and blueprints')} could not be told (no older USMAP read ${untold === 1 ? 'it' : 'them'})`
      report.error = `Not updated: ${why}. The mod was not changed. ${held ? "Close what uses the game's files, or verify them in Steam" : offline ? 'Check the internet connection' : 'Check the USMAP in Advanced'}, then try again.`
      log(report.error, 'warning')
      return report // failed: Try again stays
    }
    if (re?.files.length) log(`Rewrote ${plural(re.files.length, 'file')} cooked in an older game build's layout${re.oldBuild ? ` (build ${re.oldBuild})` : ''}.`, 'warning')
    log(`Read ${plural(extracted.length, 'asset')}. Reading the type of ${ask.length}.`)
    const found = ask.length ? await invoke<Record<string, Detected>>('xtra_vfx_detect', { usmapPath: o.usmapPath, paths: ask }) : {}
    check()
    // a class read as __ScriptImport_<hash>__: the extract could not name the game's classes, so every material would
    // read as something else and the run would wrongly find Nothing to update. xtra_uat_cli.rs already reads such an
    // extract again one-shot: this is when that did not help either
    if (Object.values(found).some(d => d.class?.startsWith('__ScriptImport_'))) throw new Error("The mod's files were read without the game's class names, so what to rebuild is not known. Try again")
    const types = new Map(Object.entries(found).map(([p, d]) => [assetKey(slash(p)), d]))
    let editable: string[] = [], keep: string[] = []
    const maybe = new Map<string, string>()
    for (const p of extracted) {
      // a material rewritten in today's layout is still rebuilt on the game's copy below: it carries shader data cooked
      // for the old game, which the game draws gray (2026-11-13: YellowColoredVFX kept as it was came out gray all over)
      const d = passes(p) ? undefined : types.get(assetKey(slash(p)))
      if (d && d.kind !== 'other') { editable.push(p); if (d.kind === 'maybe') maybe.set(assetKey(rel(p)), d.class ?? ''); continue }
      keep.push(p)
      if (d?.error) asset(p, 'unreadable', `Could not be read (${d.error}). Kept as it was.`)
      else if (!d && !passes(p)) asset(p, 'unreadable', 'Its type could not be read. Kept as it was.')
      else asset(p, 'passed', d?.class ? `${d.class}, kept as it was.` : 'Kept as it was.')
    }
    // Niagara files a game update rewrote after the mod was made are still cooked for the old game and can crash it. They
    // are left out here (the game uses its own), and step 7 puts back each one it can rebuild
    const niagara = keep.filter(p => NIAGARA_BY_NAME.test(fileName(p)))
    let staleList = niagara.length ? await invoke<string[]>('xtra_vfx_stale', { modPath: from, gamePaks: o.gamePaksPath, files: niagara.map(rel) }) : []
    // newer than the update but still in the old layout (an earlier update made with an old USMAP, an old mod installed
    // again): its date says current, so one of its Niagara systems is decoded to tell (xtra_niagara.rs)
    if (niagara.length && !staleList.length) {
      const told = await invoke<string[]>('xtra_vfx_old_layout', { modPath: from, gamePaks: o.gamePaksPath, usmapPath: o.usmapPath, files: niagara.map(rel), modExtract: dirs.modExtract }).catch(e => String(e))
      // not checked is not "none stale": passed on unchecked, an old Niagara file can crash the game
      if (typeof told === 'string') { report.error = `Not updated: its Niagara layout could not be checked (${told}). The mod was not changed.`; log(report.error, 'warning'); return report }
      staleList = told
      if (staleList.length) log(`Its Niagara files are in an older game build's layout, although the mod is newer. Rebuilding ${plural(staleList.length, 'Niagara file')}.`, 'warning')
    }
    const stale = new Set(staleList.map(assetKey))
    const staleFiles = niagara.filter(p => stale.has(assetKey(rel(p))))
    if (stale.size) {
      for (const a of report.assets) if (stale.has(assetKey(rel(a.path)))) {
        report.counts.passed--; report.counts.left++
        a.kind = 'left'; a.detail = 'Made for an older game build. Left out, so the game uses its own.'
      }
      keep = keep.filter(p => !stale.has(assetKey(rel(p))))
      log(`Leaving out ${plural(stale.size, 'Niagara file')} made for an older game build.`, 'warning')
    }
    // Animation Blueprints the game cooked again since the mod was made (3984769 moved how they are stored): nothing here
    // rebuilds them, so they are left out and the game's own play. shortcut: by date, like the Niagara files above
    const anims = keep.filter(p => /^ABP_/i.test(fileName(p)) || /^AnimBlueprint/i.test(types.get(assetKey(slash(p)))?.class ?? ''))
    const staleAnims = new Set((anims.length ? await invoke<string[]>('xtra_vfx_stale', { modPath: from, gamePaks: o.gamePaksPath, files: anims.map(rel) }) : []).map(assetKey))
    if (staleAnims.size) {
      for (const a of report.assets) if (staleAnims.has(assetKey(rel(a.path)))) {
        report.counts.passed--; report.counts.ownGame++
        a.kind = 'left'; a.detail = "An Animation Blueprint the game rebuilt since the mod was made. Left out, so the game's own plays: nothing here can rebuild it."
      }
      keep = keep.filter(p => !staleAnims.has(assetKey(rel(p))))
      log(`Leaving out ${plural(staleAnims.size, 'Animation Blueprint')} the game rebuilt since the mod was made.`, 'warning')
    }
    // DataTables and StringTables the game rewrote since the mod was made: the mod's values go onto the game's current
    // table (xtra_tables.rs), so the rows, keys and fields the update added stay. One that cannot be merged is kept as it was
    const tables = keep.filter(p => /^(DataTable|CompositeDataTable|StringTable)$/i.test(types.get(assetKey(slash(p)))?.class ?? ''))
    const staleTables = tables.length ? await invoke<string[]>('xtra_vfx_stale', { modPath: from, gamePaks: o.gamePaksPath, files: tables.map(rel) }) : []
    let tablesUpdated = 0
    if (staleTables.length) {
      const merged = await invoke<{ file: string; carried: number; added: number; kept: number; error?: string | null }[]>('xtra_vfx_merge_tables', {
        gamePaks: o.gamePaksPath, usmapPath: o.usmapPath, modExtract: dirs.modExtract, files: staleTables.map(f => f.replace(/\.uasset$/i, '')), out: dirs.finalUassets, stageDir: dirs.stage,
      }).catch(e => { if (GAME_UNREAD.test(String(e))) throw e; warn(`Could not merge its tables (${e}). They are kept as they were.`); return [] })
      const done = new Map(merged.filter(m => !m.error).map(m => [assetKey(m.file), m]))
      for (const m of merged.filter(m => m.error)) warn(`${m.file.split('/').pop()}: could not be merged onto the game's table (${m.error}). Kept as it was.`)
      for (const a of report.assets) {
        const m = done.get(assetKey(rel(a.path)))
        if (!m) continue
        report.counts.passed--; report.counts.updated++; tablesUpdated++; report.counts.changes += m.carried + m.added
        a.kind = 'updated'
        if (m.kept) warn(`${a.name}: ${m.kept} object references replaced with the game's references.`)
        a.detail = `Merged onto the game's new table: ${plural(m.carried, 'value')} carried, ${plural(m.added, 'row or key', 'rows and keys')} of its own added${m.kept ? `, ${plural(m.kept, 'object reference')} left as the game's` : ''}.`
      }
      keep = keep.filter(p => !done.has(assetKey(rel(p))))
      if (done.size) log(`Merged ${plural(done.size, 'table')} onto the game's new ${done.size === 1 ? 'one' : 'ones'}.`)
    }
    const allStale = () => `Not updated: everything it changes is ${plural(report.counts.left + report.counts.ownGame, 'file')} made for an older game build that could not be rebuilt, and the game can crash on them. Turn the mod off until its author updates it.`
    // only stale files the old mappings cannot rebuild: it waits for the new ones (never a failure) when they are behind
    const staleOrWait = () => { if (wait) { report.status = 'mappings'; report.error = `Not updated yet. Its Niagara files can be rebuilt once the USMAP for game build ${wait.game} is out.`; log(report.error, 'warning') } else report.error = allStale() }
    if (keep.length) await invoke('vfx_copy_uasset_files', { sourcePaths: keep, sourceBaseDir: dirs.modExtract, destBaseDir: dirs.finalUassets })
    // the .pak half's raw files, as they are (the pack puts them in the update's .pak)
    if (raw.length) await invoke('vfx_copy_uasset_files', { sourcePaths: raw, sourceBaseDir: dirs.modExtract, destBaseDir: dirs.finalUassets })

    // ---- 7 (after 6, or early when the mod changes only Niagara files): rebuild the stale Niagara files ----
    const gameBulk: string[] = []
    let niagaraDone = 0, niagaraUpdated = 0 // carried, and of those the ones counted as updated (the rest match the game)
    // quiet: started early (below), its progress lines would take the place of the step the row shows
    const niagaraRun = (quiet: boolean) => invoke<NiagaraRun>('xtra_vfx_niagara', { gamePaks: o.gamePaksPath, usmapPath: o.usmapPath, modExtract: dirs.modExtract, files: staleFiles.map(rel),
      finalUassets: dirs.finalUassets, stageDir: dirs.stage, vanillaExtract: dirs.vanillaExtract, quiet })
    const rebuildNiagara = async () => {
      if (!staleFiles.length) return
      enter(7)
      const r = await (niagaraEarly ?? niagaraRun(false))
      if (!r.ready) { log(`The Niagara files stay left out: ${r.why}.`, 'warning'); return }
      const results = new Map(r.files.map(f => [assetKey(f.file), f]))
      for (const a of report.assets) {
        const f = a.kind === 'left' ? results.get(assetKey(rel(a.path))) : undefined
        if (!f) continue
        // rebuilt with today's USMAP or not at all: no later USMAP changes that, so it is final and the update stays full
        // a reason that may pass keeps it left out, so the update is partial, its original stays, and it is tried again
        if (f.error && f.retry) { a.detail = `Made for an older game build. Not rebuilt this time (${f.error}), so it is left out and tried again on the next update.`; continue }
        if (f.error) { report.counts.left--; report.counts.ownGame++; a.detail = `Made for an older game build and could not be carried (${f.error}). Left out, so the game uses its own.`; continue }
        gameBulk.push(rel(a.path))
        report.counts.left--; niagaraDone++
        if (f.edits) { a.kind = 'updated'; report.counts.updated++; niagaraUpdated++; report.counts.changes += f.edits; a.detail = `Rebuilt on the game's new file with ${plural(f.edits, 'edit')}.` }
        else { a.kind = 'same'; report.counts.same++; a.detail = "Matches the game: the game's own new file is used." }
      }
      const stuck = r.files.filter(f => f.error).length
      log(`Rebuilt ${plural(niagaraDone, 'Niagara file')}${r.oldBuild ? `, reading the mod's as build ${r.oldBuild}` : ''}${stuck ? `. ${stuck} stay left out` : ''}.`, stuck ? 'warning' : 'info')
    }

    // ---- 9 (also reached early when the mod changes only Niagara files): pack and place ----
    const packAndPlace = async () => {
      // while the USMAP is older than the game only a whole update goes in: one with files left out would not look the
      // same in the game, so it waits for the USMAP instead
      // ownGame: a Niagara file whose edits could not be carried, so the game's own plays instead of the mod's
      const missing = incompleteAssets(report)
      // rebuilt from Recently deleted because an earlier update damaged the installed copy: an incomplete result would
      // keep that damaged copy beside it as its original, and the next update would start from it again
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
      const buildNow = await invoke<{ updated: number }>('xtra_game_build').then(b => b.updated)
      // 0: the game build could not be read (a mods folder outside Paks), so there is nothing to compare
      if (buildAt && buildNow !== buildAt) { report.error = 'Not updated: the game updated while this ran, so the update was made from old game files. Update it again.'; log(report.error, 'warning'); return }
      // what was rebuilt must read back whole with today's USMAP: one that does not would crash the game (Niagara files
      // are checked by their own step, and decoding them again is slow)
      // each is held to the JSON it came from: the edited one for a rebuild, and under Strict the mod's own for the
      // materials and blueprints it keeps (files never decoded are the mod's bytes, not rebuilt)
      const verify = (kinds: (a: AssetResult) => boolean, jsonDir: string) => invoke<string[]>('xtra_vfx_verify', { usmapPath: o.usmapPath, dir: dirs.finalUassets, stageDir: dirs.stage, jsonDir,
        rels: report.assets.filter(a => kinds(a) && !NIAGARA_BY_NAME.test(fileName(a.path))).map(a => rel(a.path).replace(/\.uasset$/i, '')) })
      const decoded = new Set(editable.map(p => assetKey(rel(p))))
      const unread = [...await verify(a => a.kind === 'updated', dirs.editedJson),
        ...(strict ? await verify(a => a.kind !== 'updated' && a.kind !== 'same' && a.kind !== 'left' && decoded.has(assetKey(rel(a.path))), dirs.modJson) : [])]
      if (unread.length) {
        report.error = `Not updated: ${plural(unread.length, 'rebuilt file')} ${unread.length === 1 ? 'does' : 'do'} not read back with the new game build's USMAP (${unread.slice(0, 3).map(r => r.split('/').pop()).join(', ')}${unread.length > 3 ? ', and more' : ''}). The mod was not changed.`
        log(report.error, 'warning')
        return
      }
      const base = o.outputDir ? `${slash(o.outputDir)}/${fixedName(o.modPath)}` : `${dirs.stage}/fixed`
      const utoc = await invoke<string>('vfx_pack_to_iostore', { usmapPath: o.usmapPath, inputDir: dirs.finalUassets, outputBase: base, allowedAssets: manifest })
      // a mod that had such files is listed again once packed: none may be left that the game cannot load, and a
      // listing that fails proves nothing
      const packed = Object.keys(marks).length ? await classMarks(utoc) : {}
      const unsound = packed ? Object.keys(packed).length : -1
      if (unsound) {
        report.error = packed && unsureIn(packed) ? unsureText : unsound < 0 ? 'Not updated: the update could not be listed to check its class references, so it is not known to be safe. The mod was not changed.'
          : `Not updated: ${plural(unsound, 'file')} of the update still ${unsound === 1 ? 'has' : 'have'} a class reference the game cannot load, so it could crash the game. The mod was not changed.`
        log(report.error, 'warning')
        return
      }
      // Keep mods encrypted: an encrypted mod's update is encrypted too, in the run's folder before anything is placed
      if (o.keepEncrypted && !o.outputDir && await invoke<boolean>('xtra_mod_encrypted', { modPath: src })) {
        const failed = await invoke('xtra_encrypt_staged', { utoc }).then(() => null, e => { if (refusal(e)) throw e; return String(e) })
        if (failed) { report.error = `Not updated: the update could not be encrypted like the mod (${failed}). The mod was not changed.`; log(report.error, 'warning'); return }
      }
      const unchecked = uncheckedAssets(report)
      if (o.policy === 'bestEffort' && !o.outputDir && unchecked) {
        report.error = `Not updated: ${plural(unchecked, 'material or blueprint', 'materials and blueprints')} could not be rebuilt or read, and the game can crash on ${unchecked === 1 ? 'it' : 'them'}. The mod was not changed.${report.assets.some(a => /game's copy could not be read/.test(a.detail)) ? " Try again: the game's files are read again." : ''}`
        log(report.error, 'warning')
        return // failed: the mod stays as it was
      }
      const omitted = report.assets.filter(a => a.kind === 'left' || a.kind === 'same' && !stale.has(assetKey(rel(a.path)))).map(a => rel(a.path))
      try {
        const warning = await invoke<string | null>('xtra_vfx_check_bundle', { source: from, staged: utoc, omitted, gameBulk })
        if (warning && !o.outputDir) {
          report.status = 'refused'
          report.error = 'Not updated: some files in the original mod have no names, so the updater could not check that it kept them. The mod was not changed. Export the update instead, or install the mod again from where you got it'
          log(report.error, 'warning')
          return
        }
        if (warning) warn(warning)
      } catch (e) { report.error = `Not updated: ${e instanceof Error ? e.message : String(e)}`; log(report.error, 'warning'); return }
      const packedBuild = await invoke<{ updated: number }>('xtra_game_build').then(b => b.updated)
      if (buildAt && packedBuild !== buildAt) { report.error = 'Not updated: the game updated while this ran, so the update was made from old game files. Update it again.'; log(report.error, 'warning'); return }
      if (o.outputDir) report.output = utoc
      else {
        // turned off earlier because it could crash: the safe update goes in on, as the mod was before
        const kept = await invoke<string | null>('xtra_safe_off_kept', { modPath: src }).catch(() => null)
        check() // the last moment a cancel keeps the original as it was
        // assets the update could not rebuild: the original stays (off), since a later update starts from it. A review
        // warning alone follows Originals like any update (Recently deleted keeps it 7 days). The partial marker queues a
        // Niagara retry and keeps its _ORIGINAL (xtra_vfx.rs place)
        // (the copy an earlier update damaged is never kept as the original: it goes to Recently deleted)
        const retainOriginal = missing > 0
        report.placed = await invoke<Placed>('xtra_vfx_place', { source: src, stagedBase: base, turnOffOriginal: retainOriginal || (o.turnOffOriginal ?? true), keepName: o.keepName ?? true, trashOriginal: !retainOriginal && (from !== src || (o.trashOriginal ?? false)), partial: report.counts.left > 0 })
        if (kept && /\.bak_repak$/i.test(report.placed.fixed) && await invoke('xtra_vfx_turn_on', { modPath: report.placed.fixed }).then(() => true, e => { log(`It stays off: ${refusal(e) ?? String(e)}`, 'warning'); return false })) { // its door (xtra_never_touch guarded)
          report.placed.fixed = flippedPath(report.placed.fixed)
          log('It was off because it could crash the game: the update is on.')
        }
        report.output = report.placed.fixed
        // what it was made for, so a copy or repack later never looks older than this game (xtra_stamp.rs)
        await invoke('xtra_vfx_stamp', { modPath: report.placed.fixed, gamePaks: o.gamePaksPath, usmapPath: o.usmapPath, gameUpdated: buildAt || null }).catch(e => log(`Could not stamp the update: ${e}`, 'warning'))
        if (report.placed.warning) warn(report.placed.warning)
      }
      report.status = 'fixed'
      log(`${repairOutcome(report)}: ${fileName(report.output)}`, incompleteAssets(report) || report.warnings.length ? 'warning' : 'success')
    }

    if (!editable.length) {
      if (report.counts.unreadable && strict) {
        if (wait) { report.status = 'mappings'; report.error = `Not updated yet. With the saved USMAP (game build ${wait.usmap}) ${plural(report.counts.unreadable, 'asset')} could not be read. It can be updated once the USMAP for game build ${wait.game} is out.`; log(report.error, 'warning'); return report }
        report.error = `${plural(report.counts.unreadable, 'asset')} could not be read, so it is not known whether ${report.counts.unreadable === 1 ? 'it needs' : 'they need'} rebuilding. If the USMAP in Advanced is current, a newer copy of the mod may be needed.`
        return report // failed: the mod stays as it was
      }
      if (report.counts.left || report.counts.ownGame || report.counts.relaid || tablesUpdated || (o.policy === 'bestEffort' && report.counts.unreadable)) {
        await rebuildNiagara()
        // the rebuilt Niagara files, or at least the rest without the stale ones, which no longer crashes the game
        if (keep.length || niagaraDone || tablesUpdated) await packAndPlace()
        else staleOrWait()
        return report
      }
      report.status = 'nothing'
      report.error = 'Nothing to update: the mod has no materials or blueprints to rebuild.'
      return report
    }
    // convert only these, in place (the extract's list names every asset)
    await invoke('vfx_write_json_file', { path: `${dirs.modExtract}/uasset_list.txt`, content: editable.map(p => rel(p).replace(/\.uasset$/i, '')).join('\n') })

    // ---- 2: the mod's editable assets to JSON ----
    enter(2)
    const modJson = await invoke<string[]>('vfx_convert_uassets_to_json', { usmapPath: o.usmapPath, inputDir: dirs.modExtract, outputDir: dirs.modJson })
    log(`Converted ${plural(modJson.length, 'material or blueprint', 'materials and blueprints')} to JSON.`)

    // The Niagara rebuild reads and writes only the Niagara files, and steps 3 to 6 run here in the window, where the
    // tool sits idle (it takes one call at a time): started now, it runs beside them (about 8 s of a 45 s update) and
    // step 7 only waits for the rest of it. Not under Strict, where a run that stops at step 6 never needs it
    if (!strict && staleFiles.length) { niagaraEarly = niagaraRun(true); niagaraEarly.catch(() => {}) }

    // ---- 3: what to carry ----
    enter(3)
    const edits = new Map<string, { params: ModParam[]; colors: ColorProp[]; packages: Set<string> }>()
    const notMine = new Set<string>()
    let read = 0
    await mapLimit(modJson, 6, async path => {
      check()
      const key = assetKey(relativeTo(path, dirs.modJson))
      try {
        const json = JSON.parse(await invoke<string>('vfx_read_json_file', { path }))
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
      keep.push(...pass)
      editable = editable.filter(p => !notMine.has(assetKey(rel(p))))
    }
    const params = [...edits.values()].reduce((n, e) => n + e.params.length, 0), colors = [...edits.values()].reduce((n, e) => n + e.colors.length, 0)
    log(`Found ${plural(params, 'material parameter')} and ${plural(colors, 'color property', 'color properties')} to carry.`)

    // ---- 4: the game's own copies, cached per game build ----
    enter(4)
    let index: VanillaIndex = { have: [] }
    try { index = JSON.parse(await invoke<string>('vfx_read_json_file', { path: dirs.vanillaIndex })) } catch { /* first run on this game build */ }
    // only what was extracted is kept between runs: a file one extract missed (a container Steam held a moment, a package
    // that failed to convert) is asked for again next time, never saved as "not in the game" for the whole build
    const have = new Set(index.have), absent = new Set<string>()
    const wanted = editable.map(p => assetKey(rel(p)))
    const missing = editable.filter((p, i) => !have.has(wanted[i]) && !absent.has(wanted[i]))
    let fresh: string[] = []
    if (missing.length) {
      log(`Extracting ${plural(missing.length, 'game file')} (${wanted.length - missing.length} already extracted).`)
      // material instances come without their dependencies: their JSON is the same, and those were most of the extract.
      // Blueprints and the rest keep theirs (a parent class's properties can come from another asset)
      const noDeps = missing.filter(p => types.get(assetKey(slash(p)))?.kind === 'material_instance').map(p => rel(p).replace(/\.uasset$/i, ''))
      const got = await invoke<string[]>('vfx_extract_vanilla_assets', { gamePaks: o.gamePaksPath, outputDir: dirs.vanillaExtract, filterPatterns: missing.map(p => rel(p).replace(/\.uasset$/i, '')), noDeps })
      const asked = new Set(missing.map(p => assetKey(rel(p))))
      fresh = [...new Set(got.map(p => assetKey(relativeTo(p, dirs.vanillaExtract))).filter(k => asked.has(k)))]
      for (const k of asked) if (!fresh.includes(k)) absent.add(k)
    } else log(`All ${plural(wanted.length, 'game file')} already extracted.`)

    // ---- 5: those to JSON ----
    enter(5)
    if (fresh.length) {
      // the extract wrote the list of exactly these, so only they convert (the dependencies stay for schemas)
      const converted = new Set((await invoke<string[]>('vfx_convert_uassets_to_json', { usmapPath: o.usmapPath, inputDir: dirs.vanillaExtract, outputDir: dirs.vanillaJson }))
        .map(p => assetKey(relativeTo(p, dirs.vanillaJson))))
      fresh.filter(k => converted.has(k)).forEach(k => have.add(k))
    }
    const saveIndex = () => invoke('vfx_write_json_file', { path: dirs.vanillaIndex, content: JSON.stringify({ have: [...have] }) })
    await saveIndex()

    // ---- 6: carry the edits ----
    enter(6)
    const own: string[] = []
    let done = 0, lost = false, swapped = 0 // swapped: kept for references an update cannot carry
    await mapLimit(editable, 6, async p => {
      check()
      const r = rel(p), key = assetKey(r)
      const e = edits.get(key)
      const jsonRel = r.replace(/\.uasset$/i, '.json')
      const json = have.has(key) && e ? await invoke<string>('vfx_read_json_file', { path: `${dirs.vanillaJson}/${jsonRel}` }).then(JSON.parse).catch(() => null) : null
      if (absent.has(key)) { own.push(p); asset(p, 'added', 'Not in the game: the mod\'s own, kept as it was.') }
      else if (!e) { own.push(p); asset(p, 'failed', 'Its JSON could not be read: the mod\'s copy is kept, unfixed.') }
      else if (!json) {
        // gone from the cache (a temp folder cleanup): extracted again by the next try, not trusted from the index
        if (have.delete(key)) lost = true
        own.push(p); asset(p, 'failed', 'The game\'s copy could not be read: the mod\'s copy is kept, unfixed.')
      }
      else if (uncarriedPackages(e.packages, json, e.params).length) {
        // it points at another parent material, mesh or material than the game's: rebuilding it on the game's copy would
        // lose that, so the mod's own copy stays (a skin's material swap, a Blueprint's mesh)
        const extra = uncarriedPackages(e.packages, json, e.params).map(k => k.split('/').pop())
        // one cooked for an older game build keeps that build's shader data, which the game may draw gray: said, so the
        // report and a review show it
        if (relaid.has(key) || [...relaid].some(k => key.endsWith('/' + k))) warn(`${stem(p)}: kept with its own parent material and the shader data of an older game build. It may show gray in the game.`)
        swapped++; own.push(p); asset(p, 'passed', `Kept as it was: it uses ${namesMore(extra.map(String))} where the game's file does not, which an update cannot carry.`)
      }
      else {
        const changed: string[] = [], notes: string[] = []
        for (const prm of e.params) {
          const res = portParam(json, prm)
          if (res === 'changed') changed.push(prm.id.name)
          else if (res === 'missing') notes.push(`${prm.id.name} is no longer in the game's material`)
          else if (res === 'unportable') notes.push(`${prm.id.name} points at a texture inside the mod's own file, which cannot be carried`)
        }
        for (const c of e.colors) {
          const res = applyColor(json, c)
          if (res === 'changed') changed.push(c.label)
          else if (res === 'missing') notes.push(`${c.label} is no longer in the game's file`)
        }
        notes.forEach(n => warn(`${stem(p)}: ${n}.`))
        if (!changed.length && notes.length) {
          // its edits had nowhere to go: the game's file is not known to match the mod's
          own.push(p); asset(p, 'failed', `Its edits could not be carried (${notes.slice(0, 2).join(', ')}${notes.length > 2 ? ', and more' : ''}): the mod's copy is kept, unfixed.`)
        } else if (changed.length) {
          warn(`${stem(p)}: rebuilt on vanilla using supported parameters. Other creator edits are not proven preserved.`)
          await invoke('vfx_write_json_file', { path: `${dirs.editedJson}/${jsonRel}`, content: JSON.stringify(json) })
          report.counts.changes += changed.length
          if (notes.length) report.lost = (report.lost ?? 0) + 1 // known edits left behind: partial, not whole
          asset(p, 'updated', `Rebuilt on the game's file with ${plural(changed.length, 'edit')}: ${changed.slice(0, 6).join(', ')}${changed.length > 6 ? `, and ${changed.length - 6} more` : ''}.${notes.length ? ` ${plural(notes.length, 'edit')} could not be carried.` : ''} Other creator edits are not proven preserved.`)
        } else {
          warn(`${stem(p)}: supported parameters match, but replacing the original with vanilla may lose other creator edits.`)
          asset(p, 'same', 'Supported parameters match the game. Original asset omitted, so vanilla is used. Other creator edits are not proven preserved.')
        }
      }
      o.onProgress?.(++done, editable.length, `Carrying the edits over: ${done} of ${editable.length} assets`)
    })
    if (lost) await saveIndex()
    if (own.length) await invoke('vfx_copy_uasset_files', { sourcePaths: own, sourceBaseDir: dirs.modExtract, destBaseDir: dirs.finalUassets })
    log(`Rebuilt ${plural(report.counts.updated, 'asset')} with ${plural(report.counts.changes, 'edit')}, ${report.counts.same} match the game, ${report.counts.added} are the mod's own.`)

    // an incomplete rebuild is not placed: one failed or unread asset may be the one that broke, so the mod stays as it was
    const failedN = report.assets.filter(a => a.kind === 'failed').length
    if ((failedN || report.counts.unreadable || report.warnings.length) && strict) {
      // failed or unread with mappings older than the game: it waits for them, as Best effort does (packAndPlace)
      // or Niagara files the old mappings cannot rebuild: whole only once the new ones are out
      if (wait && (failedN || report.counts.unreadable || staleFiles.length)) {
        report.status = 'mappings'
        report.error = `Not updated yet. With the saved USMAP (game build ${wait.usmap}) ${plural(failedN + report.counts.unreadable + staleFiles.length, 'file')} of it cannot be rebuilt whole. It can be updated once the USMAP for game build ${wait.game} is out.`
        log(report.error, 'warning')
        return report
      }
      report.strictOnly = !failedN && !report.counts.unreadable && Boolean(report.counts.updated || report.counts.added || report.assets.some(a => relaid.has(assetKey(rel(a.path))) && a.kind !== 'same')) // Best effort would install it (a match alone it would not)
      const why = [failedN && plural(failedN, 'material or blueprint', 'materials and blueprints') + ' could not be rebuilt', report.counts.unreadable && plural(report.counts.unreadable, 'asset') + ' could not be read', report.warnings.length && `Strict found ${plural(report.warnings.length, 'warning')}`].filter(Boolean).join(', and ')
      report.error = `Not updated: ${why}. The mod was not changed. ${report.strictOnly ? changePolicy : failedN || report.counts.unreadable ? 'If the USMAP in Advanced is current, a newer copy of the mod may be needed.' : 'Its creator edits could not be proven preserved.'}${report.assets.some(a => /game's copy could not be read/.test(a.detail)) ? " Try again: the game's files are read again." : ''}`
      log(report.error, 'warning')
      return report // failed: the mod stays as it was
    }

    await rebuildNiagara()

    // ---- 8: back to assets ----
    enter(8)
    // rewritten in today's layout and still in the update (one that matches the game is left out)
    const relaidKept = report.assets.filter(a => relaid.has(assetKey(rel(a.path))) && a.kind !== 'same').length
    // merged tables are already in the update's folder (xtra_tables.rs): only the edited JSON converts here
    if (report.counts.updated > niagaraUpdated + tablesUpdated) {
      const built = await invoke<string[]>('vfx_convert_json_to_uassets', { usmapPath: o.usmapPath, inputDir: dirs.editedJson, outputDir: dirs.finalUassets })
      const expected = keep.length + own.length + report.counts.updated - niagaraUpdated
      // a short rebuild leaves the game's own copy, or nothing, where the mod's was: never placed
      if (built.length < expected) { report.error = `Not updated: only ${built.length} of ${expected} assets came out of the rebuild. The mod was not changed.`; log(report.error, 'warning'); return report }
    }
    // nothing rebuilt or left out, only kept: the "update" would be the original again, under a new name
    if (swapped && !report.counts.updated && !report.counts.same && !report.counts.left && !niagaraDone && !relaidKept) {
      report.status = 'nothing'
      report.error = "Nothing to update: its materials and blueprints use other materials or meshes than the game's, which an update cannot carry, so the original stays as it is."
      return report
    }
    if (!report.counts.updated && !report.counts.added && !niagaraDone && !relaidKept && !((report.counts.left || report.counts.ownGame) && keep.length)) {
      if (report.counts.left || report.counts.ownGame) { staleOrWait(); return report }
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
    const refused = refusal(e)
    if (e instanceof Cancelled) { report.status = 'cancelled'; report.error = 'Cancelled.' }
    else if (refused) { report.status = 'refused'; report.error = refused; if (neverTouched(e)) report.never = true; log(refused, 'warning') }
    else {
      // a tool's own message, said as what it is: the run stopped on it (the log keeps it word for word)
      const why = String(e instanceof Error ? e.message : e).replace(/^\[VFX\]\s*/, '').replace(/[.!]?\s*$/, '')
      report.status = 'failed'; report.error = `Stopped on an unexpected problem: ${why}.`; log(report.error, 'error')
    }
  } finally {
    const now = performance.now()
    if (step) report.steps.push({ step, ms: now - stepAt })
    report.ms = now - t0
    // a run that stopped before step 7 (a cancel, a failure): its early Niagara rebuild still writes in the work folder
    await niagaraEarly?.catch(() => {})
    if (runId) await invoke('xtra_vfx_run_done', { runId }).catch(() => {})
    // a run that saw the game update says nothing about the new build: nothing is recorded, and a failure or a wait says
    // to update it again
    const sameBuild = !buildAt || await invoke<{ updated: number }>('xtra_game_build').then(b => b.updated === buildAt, () => false)
    if (!sameBuild && (report.status === 'failed' || report.status === 'mappings' || report.status === 'nothing')) {
      report.status = 'failed'; report.strictOnly = false; report.error = 'Not updated: the game updated while this ran, so what it found was for the old game files. Update it again.'
    }
    // here, where the early returns pass too: Needs VFX update stops flagging it until the mod or the game changes (xtra_broken.rs)
    // not when its materials were rewritten: the original stays installed in the old layout and still needs turning off
    if (sameBuild && report.status === 'nothing' && !report.counts.relaid) await invoke('xtra_vfx_no_update', { modPath: o.modPath, animsTold: layoutsTold, game: buildAt || null }).catch(e => log(`Could not note that it needs nothing: ${e}`, 'warning'))
    if (!sameBuild && report.status === 'fixed') { const w = 'The game updated while this update was installed, so it is flagged for the new game version. Update it again.'; report.warnings.push(w); log(w, 'warning') }
    for (const modPath of sameBuild ? repairedPaths(report) : []) { // installed during a patch: it stays flagged for the new build
      // the original: kept off by xtra_safe_off.rs first (Turn on anyway still works), so a later switch-on warns
      if (modPath !== report.placed!.fixed && !await invoke('xtra_vfx_turn_off', { modPath, reason: 'Its update replaced it. It was made for an older game build and can crash the game.' }).then(() => true, () => false)) continue
      await invoke('xtra_vfx_no_update', { modPath, game: buildAt || null }).catch(e => {
        const message = `The mod was updated, but its compatibility status could not be saved: ${e}. Recheck it in the Mod Updater.`
        report.warnings.push(message); log(message, 'warning')
      })
    }
    // A failed or cancelled run leaves the mod's files exactly as they were (a failure only clears Needs update, through
    // its kept outcome below). Only a run that proved the original crashes the game (every file matches the game, but in the old layout) takes
    // it out, as Safety says: off, never deleted, and its Needs update flag stays so the Library still says why
    if (report.status === 'nothing' && report.counts.relaid > 0 && o.safeOff !== false && !o.outputDir) {
      // the container, not the picked copy: the copy the game loads must go off even when the off copy was the one ticked
      const out = await retireUnsafe(o.modPath, report.error ?? 'It was made for an older game build and can crash it.')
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
    // a finished attempt that left the mod as it was, kept until the mod, the game or the mappings change (xtra_broken.rs
    // Outcome): Failed stops Needs update, Waiting reads Waiting for mappings. Any other result forgets the last one
    // (one that a game file could not be read for is over once it can be: the next try. A refused run says nothing about the mod: whatever was kept before it stays as it was. Nothing to update: fixVfxMod)
    if (!o.outputDir && !['cancelled', 'refused', 'nothing'].includes(report.status) && sameBuild && !/game updated (while|during)/.test(report.error ?? '') && !GAME_UNREAD.test(report.error ?? '')) {
      const failed = report.status === 'failed'
      await invoke('xtra_vfx_outcome', failed || report.status === 'mappings'
        ? { modPath: o.modPath, status: failed ? 'failed' : 'waiting', error: report.error ?? null, next: failed ? failedNext(report) : null, usmap: o.usmapPath, game: buildAt || null }
        : { modPath: o.modPath, status: null, error: null, next: null, usmap: null, game: null }).then(() => { report.kept = failed || report.status === 'mappings' }, e => log(`Could not save how the update ended: ${e}`, 'warning'))
    }
    // What changed? before a crash (crashTimeline.ts): an installed update, or an attempt that left the mod as it was
    if (!o.outputDir && report.status === 'fixed' && report.placed) void recordActivity('update', [report.placed.fixed], [], repairOutcome(report) === 'Partially updated' ? 'partial' : '')
    else if (!o.outputDir && report.status === 'failed') void recordActivity('update_failed', [], [o.modPath])
  }
  return report
}

if (import.meta.env.DEV) {
  const sample: VfxReport = { mod: '', name: '', status: 'fixed', assets: [], warnings: [], counts: { updated: 0, same: 0, added: 0, passed: 1, left: 0, ownGame: 0, unreadable: 0, changes: 0, relaid: 1 }, ms: 0, steps: [] }
  const placed = { fixed: 'updated.pak', source: 'old.pak', original: 'old.bak_repak', turnedOff: true, replaced: true }
  console.assert(repairedPaths({ ...sample, placed }).join() === 'updated.pak,old.bak_repak', 'an installed update clears itself and its original')
  console.assert(!repairedPaths(sample).length && !repairedPaths({ ...sample, placed, status: 'failed' }).length, 'uninstalled and failed repairs clear nothing here')
  console.assert(repairedPaths({ ...sample, placed, warnings: ['unverified'] }).length === 2 && repairedPaths({ ...sample, placed: { ...placed, trashed: true } }).join() === 'updated.pak', 'reviewed repairs clear too, a trashed original is gone')
  console.assert(repairedPaths({ ...sample, placed: { ...placed, original: 'old.pak' } }).join() === 'updated.pak', 'an original left on keeps its flag')
  console.assert(uncheckedAssets({ ...sample, counts: { ...sample.counts, left: 2, ownGame: 1 } }) === 0 && uncheckedAssets({ ...sample, counts: { ...sample.counts, unreadable: 1 }, assets: [{ name: 'a', path: 'a', kind: 'failed', detail: '' }] }) === 2, 'left-out Niagara files are safe, unread and unfixed assets are not')
  console.assert(refusal('[refused] Close it.') === 'Close it.' && refusal(new Error('[refused] A. B.')) === 'A. B.' && refusal('Not a container') === null, 'only a marked refusal is one')
  console.assert(plainToastError('Not updated: x. If the USMAP in Advanced is current, a newer copy of the mod may be needed.') === 'Not updated: x. If the game mappings are current, a newer copy of the mod may be needed.'
    && !/USMAP/.test(plainReportError("2 rebuilt files do not read back with the new game build's USMAP").text) && plainReportError('Check the USMAP in Advanced, then try again.').text === 'Check the game mappings in Advanced, then try again.', 'errors say game mappings, and the main window has no Advanced')
  console.assert(repairOutcome(sample) === 'Updated', 'preserved structural repair')
  console.assert(repairOutcome({ ...sample, counts: { ...sample.counts, ownGame: 1 } }) === 'Partially updated', 'permanent omission is partial')
  console.assert(repairOutcome({ ...sample, warnings: ['lost parameter'] }) === 'Updated', 'warnings alone are still Updated')
  console.assert(repairOutcome({ ...sample, status: 'failed' }) === 'Failed' && repairOutcome({ ...sample, status: 'mappings' }) === 'Waiting for mappings', 'failed is never repaired, waiting never failed')
  console.assert(failedNext({ status: 'failed', strictOnly: true, error: 'Not updated: Strict' }) === 'best' && failedNext({ status: 'failed', error: 'Stopped on an unexpected problem: x.' }) === 'again'
    && failedNext({ status: 'failed', error: 'Not updated: none of its materials or blueprints could be rebuilt. If the USMAP in Advanced is current, a newer copy of the mod may be needed.' }) === 'page'
    && failedNext({ status: 'failed', error: "Not updated: 1 material or blueprint could not be rebuilt or read, and the game can crash on it. The mod was not changed. Try again: the game's files are read again." }) === 'again'
    && failedNext({ status: 'failed', error: 'Not updated: x. Check the internet connection, then try again.' }) === 'again', 'what a Failed row offers')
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
  console.assert(PASS_BY_NAME.test('NS_Fire.uasset') && !PASS_BY_NAME.test('MI_NS_Fire.uasset'), 'only the prefix passes by name')
}
