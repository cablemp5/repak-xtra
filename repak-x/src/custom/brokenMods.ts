// repakxtra: mods that will not work in the installed game version (xtra_broken.rs decides), checked quietly in the
// background whenever the installed mods change. A mod row shows a Broken, Needs VFX update or May crash badge with the reason, and the
// Library's All / Enabled / Disabled switch gains Broken while any are.
import { useEffect, useSyncExternalStore } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { emit, listen } from '@tauri-apps/api/event'
import { isModLoader } from './loadoutStore'
import { releaseScan, scanEnded, scanHeld, scanPlan, scanStage, scanStarted, unlessHeld } from './scanProgress'
import { modBase, modStem } from './loadoutIdentity'
import { dismissedIn, live as dismissals, noticeKey, reasonHash, type Dismissals } from './updateDismiss'

/** usmapWait (Needs VFX update only): files it rebuilds that a patch newer than the saved USMAP changed. While it is not
 *  0 the update waits for that patch's USMAP (xtra_broken.rs changed_since_usmap). */
/** stamp: what a dismissal of this verdict is made against (xtra_broken.rs notice_stamp). neverTouch: a screen shake or
 *  FOV slider mod the Mod Updater never touches (xtra_never_touch.rs). */
export type Verdict = { path: string; kind: 'broken' | 'vfx' | 'risky' | 'unknown'; reason: string; usmapWait?: number; offOnly?: boolean; stamp?: string; neverTouch?: boolean }
/** A verdict's badge text. */
/** The start of an encrypted mod's Needs update reason (xtra_broken.rs ENCRYPTED): dropped while Keep mods encrypted
 *  is on (vfx/prefs.ts KEEP_ENCRYPTED, read here without importing the Mod Updater's code). */
export const ENCRYPTED = 'Encrypted: '
export const keepsEncrypted = (v: { reason: string }) => v.reason.startsWith(ENCRYPTED) && localStorage.getItem('repakxtra.vfx.keepEncrypted') === '1'
export const verdictLabel = (kind: Verdict['kind']) => (kind === 'broken' ? 'Broken' : kind === 'vfx' ? 'Needs update' : kind === 'unknown' ? 'Safety unknown' : 'May crash')

/** Mods the Mod Updater never offers: built-ins (another app's too, in .repakxtra-builtin) and project loaders
 *  (!Project<Name>_9999999_P, or a bare Project<Name>), which the app that made them keeps current.
 *  shortcut: by file name, a mod named exactly like Projectiles.pak is skipped too (Add .utoc still takes it). */
export const skipsUpdater = (path: string) =>
  /[\\/]\.repakxtra-builtin[\\/]/i.test(path) || /^(!project[a-z]+(-repacked)?(_\d+)?(_p)?|project[a-z]+(-repacked)?)$/i.test(modStem(path.split(/[\\/]/).pop()!))
/** A mod an older Mod Updater could not update and renamed <name>_UNSUPPORTED (today a failure keeps the mod as it was,
 *  and xtra_broken.rs keeps the outcome): the Mod Updater lists it under Failed without renaming it, and nothing counts
 *  it as needing an update (Update can still retry it from there). Pure. */
const stemOf = (path: string) => modStem(path.split(/[\\/]/).pop()!)
export const isUnsupported = (path: string) => /_unsupported(?=_|$)/i.test(stemOf(path))
/** The name rename_mod takes (no priority suffix) for this mod: marked _UNSUPPORTED, or with that mark taken off. Pure. */
export const unsupportedName = (path: string, on: boolean) => {
  const bare = stemOf(path).replace(/(_\d+_P)+$/i, '').replace(/_unsupported(?=_|$)/ig, '')
  return on ? `${bare}_UNSUPPORTED` : bare
}
/** The verdicts the app shows: not an encrypted mod's while Keep mods encrypted is on, nor a Failed mod's Needs update. */
export const keptVerdict = (v: { path: string; kind: string; reason: string; usmapWait?: number }) => !keepsEncrypted(v) && !(v.kind === 'vfx' && isUnsupported(v.path) && !v.usmapWait)
/** What the Library's notice and the Mod Updater's Needs an update both count: a mod that needs an update, or one that
 *  may crash and is on (Update turns it off), never one it skips. */
export const needsUpdater = (path: string, v?: { kind: string; neverTouch?: boolean }, on = !/\.bak_repak$/i.test(path)) =>
  Boolean(v) && !v!.neverTouch && !skipsUpdater(path) && (v!.kind === 'vfx' || (v!.kind === 'risky' && on))

/** One spelling per mod: slashes and case may differ between the mod list and the backend, and turning a mod on or off
 *  renames .bak_repak to .pak (or back), so the badge stays put through a switch instead of waiting for the next check. */
const norm = (path: string) => modBase(path.replace(/\//g, '\\').toLowerCase())

/** The update beside an original the Mod Updater renamed (norm keys): A_BROKEN_9999999_P beside A_9999999_P,
 *  A_ORIGINAL_9999999_P beside A_PARTIAL_9999999_P. The key itself for any other mod. Pure. */
export const updateBeside = (k: string) => k.replace(/_broken(?=(_\d+)?_p$)/, '').replace(/_original(?=(_\d+)?_p$)/, '_partial')

// A single installed copy keeps its badge through a toggle until the next check arrives.
function indexVerdicts(paths: string[], findings: Verdict[]) {
  const seen = new Set<string>(), paired = new Set<string>()
  for (const path of paths) {
    const stem = norm(path)
    if (seen.has(stem)) paired.add(stem)
    seen.add(stem)
  }
  const exact = new Map(findings.map(v => [noticeKey(v.path), v]))
  const single = new Map(findings.filter(v => !paired.has(norm(v.path))).map(v => [norm(v.path), v]))
  return { get: (path: string) => exact.get(noticeKey(path)) ?? single.get(norm(path)), values: () => exact.values() }
}
let verdicts = indexVerdicts([], [])
/** Mods the Mod Updater made for the installed game (xtra_stamp.rs): their Updated or Partly updated tag. */
let made = new Map<string, { partial: boolean; current: boolean }>()
function materialScanPaths(regular: string[], scoped: string[], legacy: Set<string>) {
  return [...new Set([...regular, ...scoped.filter(p => legacy.has(norm(p)))])]
}
let legacyMaterials = new Set<string>()
let version = 0
const listeners = new Set<() => void>()
const subscribe = (l: () => void) => { listeners.add(l); return () => { listeners.delete(l) } }

/** What changes a verdict without changing a mod's file (Check for VFX update, Nothing to update, xtra_broken.rs's record):
 *  any window sends it, the Library checks again. */
export const VERDICTS_CHANGED = 'xtra-verdicts-changed'
export const verdictsChanged = () => emit(VERDICTS_CHANGED).catch(() => {})

/** Scan (Refresh list, Ctrl+Shift+R) sends it: the Library runs every check again, the background ones too. `force`:
 *  mods the Mod Updater's Check wants read fresh (their records already dropped), its own updates included. */
export const VERDICTS_RESCAN = 'xtra-verdicts-rescan'
export const rescanVerdicts = () => emit(VERDICTS_RESCAN, []).catch(() => {})
export const rescanForced = (force: string[]) => emit(VERDICTS_RESCAN, force).catch(() => {})
/** The mods of a Mod Updater Scan that stopped with mods left: Resume (and the window's focus) scans them again. Any
 *  other run (Refresh list, a game update, a new USMAP) scans every mod and drops them. */
let stoppedScope: string[] = []
/** The header's Resume: the stopped run again, only its mods when it was a Mod Updater Scan. */
export const resumeScan = () => { stoppedScope.forEach(p => forced.add(norm(p))); return emit(VERDICTS_RESCAN, null).catch(() => {}) } // never `fresh`: what it read stays read. null: not a whole run
/** Mods a manual Check asked for: checked first, even when the Mod Updater made them, until a run finishes with them. */
let forced = new Set<string>()
/** Of those, the ones whose check records the next run drops first (in the run: a scan in flight would write them back). */
let fresh = new Set<string>()
/** Mods installed or changed and not scanned yet: a run scans only them (the header counts them, not the whole library),
 *  and they stay until a run finishes with them (a run the library outdated or the game stopped leaves them for the next).
 *  Unlike `forced`, the Mod Updater's own updates among them stay skipped. */
let scope = new Set<string>()
/** The next run scans every mod: at launch, after Refresh list or a game update, and until a whole run finishes. */
let whole = true
/** A game update or Refresh list asked for every mod: even a Mod Updater Scan waiting its turn reads them all. */
let asked = false
/** The mods (path, date, size) the Library listed last, to tell which ones a change added. */
let seen: Set<string> | null = null

/** The game's mappings, fetched when there are newer ones. One fetch at a time: a run resumed while a paused one's still
 *  downloads waits for that one, or it would go on with the old ones. */
let fetching: Promise<void> | null = null
const mappings = () => (fetching ??= invoke<{ updated?: boolean }>('vfx_check_usmap_update', { force: false }).catch(() => null)
  .then(u => { fetching = null; if (u?.updated) void verdictsChanged() })) // the Library and an open Mod Updater both read them again

/** The records a Mod Updater Scan asked to drop, being dropped: a run waits for it, whichever asked. */
let forgetting: Promise<unknown> = Promise.resolve()

/** Full scans run one at a time: the backend's background checks skip a call while one runs (they answer 0), so a scan
 *  started beside another would end early with half the answers. Each waits for the one before it. */
let queue: Promise<unknown> = Promise.resolve()
let runFull: (() => Promise<boolean>) | null = null
const queued = (run: () => Promise<boolean>) => { const next = queue.then(run, run); queue = next; return next }
/** Runs every check again once the scan in flight (if any) is done. True when it ran to its end, false when it failed,
 *  stopped with mods left (the game, an update or a check took over), or the library changed under it. Null when no
 *  library is watched yet (no mods loaded). gameUpdate.ts waits on it. */
export const fullScan = (): Promise<boolean> | null => (runFull ? ((whole = asked = true), runFull()) : null)
/** Each quick check's turn: a slower, older answer never replaces a newer one (one that waited on the game's asset list
 *  could bring back a flag Nothing to update just cleared). */
let checkSeq = 0
/** How many mods carry a verdict now. */
export const flaggedCount = () => [...verdicts.values()].filter(v => shown(v)).length
/** Of those, how many need an update that waits for the USMAP of the installed game build. */
export const waitingCount = () => [...verdicts.values()].filter(v => shown(v) && v.usmapWait).length

/** One mod as the watch sees it: a new date or size is a changed mod. */
const entry = (m: { path: string; modified_date?: number; file_size?: number; files_stamp?: string }) => `${norm(m.path)}|${m.modified_date ?? ''}|${m.file_size ?? ''}|${m.files_stamp ?? ''}`

/** Re-checks a moment after mods are added, removed or replaced, at every launch and on every Scan (the first run after a
 *  game update reads the game's asset list, which takes a while: the badges appear when it is done). */
export function useBrokenWatch(mods: { path: string; modified_date?: number; file_size?: number; files_stamp?: string }[]) {
  const key = mods.map(entry).sort().join('\n')
  useEffect(() => {
    if (!key) { if (seen) seen = new Set(); return } // the last mod went: putting it back counts as new (not the empty list before the first)
    let live = true
    // what this change added or changed waits in `scope` (a second install within the wait below adds to it)
    if (seen) mods.filter(m => !seen!.has(entry(m)) && !isModLoader(m.path)).forEach(m => scope.add(norm(m.path)))
    seen = new Set(mods.map(entry))
    // the mods that are on first: their answers matter before a play session, the off ones can wait. Never a mod loader
    const paths = mods.map(m => m.path).filter(p => !isModLoader(p)).sort((a, b) => Number(/\.bak_repak$/i.test(a)) - Number(/\.bak_repak$/i.test(b)))
    const check = () => {
      const turn = ++checkSeq
      return Promise.all([invoke<{ verdicts: Verdict[]; judged: string[]; material_rechecks?: string[] }>('xtra_broken_mods', { modPaths: paths, judged: true }), invoke<{ path: string; partial: boolean; current: boolean }[]>('xtra_made_mods', { modPaths: paths }).catch(() => [])])
        // every verdict is kept: a dismissed one only stops showing (shown), what Update and Turn off may do reads it whole.
        // Dismissals made against another verdict (the mod's files or the game changed) end here
        // only the mods the check judged end a dismissal on no verdict: one it left out unread says nothing
        .then(([answer, m]) => { const r = answer.verdicts; if (live && turn === checkSeq) { legacyMaterials = new Set((answer.material_rechecks ?? []).map(norm)); dismissals.endStale(r, checkedPaths(answer)); verdicts = indexVerdicts(paths, r.filter(keptVerdict)); made = new Map(m.map(x => [norm(x.path), x])); version++; listeners.forEach(l => l()) } return true })
        // the badges so far stay (the game runs and its file list is not read yet, or the call failed)
        .catch(e => { console.warn('[brokenMods] check failed', e); return false })
    }
    // then VFX mods newer than the update whose Niagara files may still be in the old layout: decoded once each in the
    // background (xtra_niagara.rs), and checked again when one is. Then the mods the date calls current: their materials
    // checked once each per game update (xtra_vfx_check.rs), so one made before the update, or installed before
    // repakxtra kept made dates, is flagged too. Both need the game's USMAP: fetched first (an ETag check when it has
    // it), so a library whose VFX Updater was never opened is checked as well. Last, the Blueprint mods: their classes
    // compared with the game's once each per game update (xtra_layout.rs). One the update changed gets May crash with
    // what changed. A badge only comes from what a check found, never from a date (xtra_broken.rs), so a mod gets its
    // badge once checked and never loses one a later check disproves
    // `first`: the quick check just started at launch, reused so the chain does not run the same check beside it
    // `finished` is false when a scan stopped with mods left (xtra_scan_stopped, read and cleared at both ends)
    // a run the library outdated before it began checked nothing: not finished (gameUpdate.ts asks the new one instead)
    // never the Mod Updater's own updates for this game (xtra_stamp.rs): they were checked as they were made. Nor the
    // original it renamed beside one (a new path, so no record): it is off and kept, the update is what loads
    let scanPaths = paths, list = paths
    let ticked: string[] = [], mine: string[] = [], wasForced: string[] = [], idle = false, planned = false
    // the four scans (vfx: the VFX and Blueprint ones, meshes: the mesh one), each followed by the badges when it found something.
    // A scan skips a mod it already checked as this file in this game, so a list can be scanned twice cheaply
    // `at`: the progress step its first scan is (scanProgress.ts; the four scans and the deep pass are five steps in a row),
    // null for a manual Check's mods first, which move no step. `weights`: what each of the run's steps weighs (about the
    // mods it reads), `scanned`: how many mods it scans
    let weights = [1], scanned = 0, passes: string[][][] = []
    const step = (at: number | null, i: number) => { if (at !== null && !scanHeld()) scanStage(at + i, weights, scanned) }
    // Pause and Cancel end the run here: each scan ends in the middle of its mod (xtra_vfx.rs unless_stopped), and none
    // after it starts
    const on = () => live && !scanHeld()
    const scans = (vfx: string[], meshes: string[], materials: string[], at: number | null) => Promise.resolve()
      .then(() => { step(at, 0); return on() ? invoke<number>('xtra_vfx_layout_scan', { modPaths: vfx }) : 0 })
      .then(found => (live && found ? unlessHeld(check()) : undefined))
      // materials that match no current game copy wait for the deep pass at the end (deep, below)
      .then(() => { step(at, 1); return on() ? invoke<number>('xtra_vfx_check_scan', { modPaths: materials, defer: true }) : 0 })
      .then(found => (live && found ? unlessHeld(check()) : undefined))
      .then(() => { step(at, 2); return on() ? invoke<number>('xtra_layout_scan', { modPaths: vfx }) : 0 })
      .then(checked => (live && checked ? unlessHeld(check()) : undefined))
      // and mesh mods whose skeleton the game rebuilt: more bones than it has gets May crash (xtra_mesh.rs)
      .then(() => { step(at, 3); return on() ? invoke<number>('xtra_mesh_scan', { modPaths: meshes }) : 0 })
      .then(checked => (live && checked ? unlessHeld(check()) : undefined))
    // the slow part last: the materials check's search of the game's older containers, once every mod has its badges
    const deep = (vfx: string[], at: number | null) => Promise.resolve()
      .then(() => { step(at, 4); return on() ? invoke<number>('xtra_vfx_check_scan', { modPaths: vfx, defer: false }) : 0 })
      .then(found => (live && found ? unlessHeld(check()) : undefined))
    // last, textures the game cannot read (the preview kit's texture check, kit 19 and newer; xtra_viewer.rs): 5 mods a
    // run, so a Generate preview clicked meanwhile waits seconds, not minutes. The kit keeps each mod's answer until its
    // files change, so later runs cost little. Stops at the first refusal: previews running, no kit, or an older kit
    const textures = async (list: string[]) => {
      if (!on() || !(await invoke<boolean>('previews_available').catch(() => false))) return
      const mods = list.filter(p => !isModLoader(p))
      let found = 0
      // 40 a run: the kit starts (and mounts the game) once per run, and a click on Rotate in 3D or Generate preview
      // stops it after its current mod (xtra_viewer.rs reserve_waiting), so it never waits on a whole run
      const BATCH = 40
      for (let i = 0; i < mods.length && on(); i += BATCH) {
        scanStage(weights.length - 1, weights, scanned || mods.length, { at: i, total: mods.length, path: mods[i] })
        try { found += await invoke<number>('run_texcheck', { paths: mods.slice(i, i + BATCH) }) } catch { break }
      }
      if (live && found) await unlessHeld(check())
    }
    const chain = (first?: Promise<boolean>): Promise<boolean> => !live ? Promise.resolve(false) : (planned = false, ticked = [], wasForced = [], scanStarted(), invoke('xtra_scan_stopped').catch(() => false))
      .then(() => (scanHeld() ? first ?? check() : unlessHeld(first ?? check()))) // (held already: the badges all the same)
      .then(ok => { if (!ok) throw new Error('the first check failed') })
      .then(() => {
        // a Scan from the Mod Updater (its ticked mods, the ones that are on, or all) scans only the mods it asked for
        // (installed mods waiting in `scope` likewise). A whole run reads every mod, the forced ones included
        wasForced = paths.filter(p => forced.has(norm(p)))
        mine = paths.filter(p => scope.has(norm(p)))
        ticked = asked ? [] : wasForced.length ? [...new Set([...wasForced, ...mine])] : whole ? [] : mine
        // nothing left to scan (a run before this one, such as a Refresh list, already read the install it was queued for)
        idle = !ticked.length && !whole && !asked
        planned = true
        if (live && !idle) { asked = false; if (!ticked.length) whole = true } // until it finishes
        list = idle ? [] : ticked.length ? ticked : paths
        scanPaths = list.filter(p => forced.has(norm(p)) || !(made.get(norm(p))?.current || made.get(updateBeside(norm(p)))?.current))
        // the run's plan, known before a manual Check's mods go first: the mods that are on, through every scan, then the
        // ones that are off (what loads in the game gets its badges soonest)
        const isOn = (p: string) => !/\.bak_repak$/i.test(p)
        passes = [[scanPaths.filter(isOn), list.filter(isOn)], [scanPaths.filter(p => !isOn(p)), list.filter(p => !isOn(p))]].filter(([v, m]) => v.length || m.length)
        scanned = list.length
        // reading the game's files and the textures weigh a few mods' worth each; a scan step weighs its mods
        weights = [Math.max(1, Math.round(scanned / 20)), ...passes.flatMap(([v, m]) => Array(5).fill(Math.max(1, v.length, m.length))), Math.max(1, Math.round(scanned / 10))]
        scanPlan(weights, scanned)
        const forget = paths.filter(p => fresh.has(norm(p)))
        if (!live) return
        fresh = new Set() // a run the library outdated leaves them for the next one. `forced` stays until a run finishes with them
        if (forget.length) {
          forgetting = forgetting.then(() => invoke('xtra_scan_forget', { modPaths: forget }))
            .catch(e => { forgetting = Promise.resolve(); forget.forEach(p => fresh.add(norm(p))); throw e }) // the run ends here, the next one drops them
        }
        return unlessHeld(forgetting) // also one a paused run's Scan asked for: it would drop what this run finds
      })
      // new mappings change which mods wait for them (Waiting for mappings): the badges are read again
      .then(() => (live ? unlessHeld(mappings()) : undefined))
      // every mod for meshes: an update carries the original's meshes as they were, and nothing in the Mod Updater checks them
      // the passes planned above, each through every scan
      .then(() => {
        return passes.reduce<Promise<unknown>>((r, [v, m], i) => {
          const materials = materialScanPaths(v, m, legacyMaterials)
          return r.then(() => scans(v, m, materials, 1 + 5 * i)).then(() => deep(materials, 1 + 5 * i))
        }, Promise.resolve())
      })
      .then(() => textures(list))
      // (nothing was left to read: it ended by itself, held or not)
      .then(() => (live && (idle || !scanHeld()) ? invoke<boolean>('xtra_scan_stopped').catch(() => false) : true))
      .then(stopped => live && !stopped, e => { if (!scanHeld()) console.warn('[brokenMods] background scan failed', e); return live && planned && idle && scanHeld() })
      // runs take turns (queued), so this one's end is never another's. One the library outdated is not "paused":
      // the new list's own run follows
      // a run that stopped first (the game, a held scan, an old USMAP) keeps a manual Check's mods for the next one
      .then(finished => {
        if (finished && !idle) { (ticked.length ? mine : paths).forEach(p => scope.delete(norm(p))); wasForced.filter(p => !fresh.has(norm(p))).forEach(p => forced.delete(norm(p))); /* asked again meanwhile: kept for the next run */ if (!ticked.length && !asked) whole = false } // a Refresh asked meanwhile still wants its own
        unfinished = !finished; stoppedScope = finished ? [] : wasForced; if (!finished && live && planned && !ticked.length) asked = true; /* a stopped whole run resumes whole, its forced mods still forced */ scanEnded(finished || !live, finished); void invoke('xtra_scan_release').catch(() => {}); return finished })
    let unfinished = false
    // one run waiting its turn is enough: a focus, a Rescan and the game update notice asking meanwhile all get that one
    let waiting: Promise<boolean> | null = null
    const full = (first?: Promise<boolean>) => waiting ?? (waiting = queued(() => { waiting = null; return chain(first) }))
    runFull = full
    // the quick check at once (1.5 s after the list stops changing: an install renames and reloads it a few times),
    // never behind a background scan in flight (one can run for many minutes after a game update), so new mods get
    // their badges in the Library and on loadouts right away. The chain starts from it
    // After an install or a removal only what changed is scanned (a scan would skip the rest, but the header counted and
    // named every mod), unless a whole run is due. Nothing waiting: the quick check alone
    const t = setTimeout(() => { if (whole || paths.some(p => forced.has(norm(p)) || scope.has(norm(p)))) void full(check()); else void check() }, 1500)
    // only a run that stopped with mods left goes on when the window is back (the game, an update or a check took
    // over: xtra_vfx.rs background_may_run). Nothing changed, nothing runs. A game update is gameUpdate.ts's to start
    let lastResume = 0
    const resume = () => { if (unfinished && !scanHeld() && Date.now() - lastResume > 30_000) { lastResume = Date.now(); stoppedScope.forEach(p => forced.add(norm(p))); void full() } }
    window.addEventListener('focus', resume)
    const unlocked = listen('vfx_lock_changed', e => {
      if (live && e.payload == null && !scanHeld() && (whole || scope.size || forced.size)) void full()
    })
    const again = listen(VERDICTS_CHANGED, () => { void check() })
    // a Refresh list or Resume: checks the header paused or cancelled run again
    const rescan = listen<string[] | null>(VERDICTS_RESCAN, e => { for (const p of e.payload ?? []) { forced.add(norm(p)); fresh.add(norm(p)) } if (e.payload && !e.payload.length) whole = asked = true; void releaseScan().then(() => full()) })
    return () => { live = false; window.removeEventListener('focus', resume); if (runFull === full) runFull = null; clearTimeout(t); void unlocked.then(f => f()); void again.then(f => f()); void rescan.then(f => f()) }
  }, [key]) // eslint-disable-line react-hooks/exhaustive-deps
}

/** Only a path the backend judged can end a dismissal on a clean scan. */
export const checkedPaths = (answer: { judged?: string[] }) => answer.judged ?? []

/** The dismissals the verdicts are shown against (updateDismiss.ts): the saved ones, or a self-check's own. */
let savedNow: () => Dismissals = dismissals.read
// a dismissal made or ended in any window: every badge, count and filter shows it at once
dismissals.subscribe(() => { version++; listeners.forEach(l => l()) })
/** A verdict as the app shows it: none while the user dismissed the mod's notices, whatever its kind (Needs update, May
 *  crash, Broken, or Safety unknown). Display only (badges, the strip and its count, the yellow dot, the Problems filter,
 *  the details panel, Needs an update, and what gets ticked): what Update, Turn off and the wait for mappings may do
 *  reads the verdict itself (rawVerdictOf). */
// `path`: the row asking (an on and an off copy of one mod are two rows, each with its own dismissal)
const shown = (v?: Verdict, path = v?.path) => (v && !dismissedIn(savedNow(), { ...v, path: path ?? v.path }) ? v : undefined)
/** Dismisses this mod's notices for the verdict it has now. False when there is none to dismiss. */
export function dismissUpdateNotice(path: string) {
  const v = verdicts.get(path)
  if (!dismissible(v)) return false
  dismissals.dismiss(path, v!.stamp!, v!.kind, v!.reason)
  void verdictsChanged()
  return true
}
/** Show notices again: its badge is back at once. */
export function restoreUpdateNotice(path: string) {
  dismissals.showAgain(path)
  void verdictsChanged()
}
/** Whether a dismissal can hide this verdict: any kind, judged with a stamp (the files and game build it ends with). */
export const dismissible = (v?: { kind: string; stamp?: string }) => Boolean(v && v.stamp)

/** This mod's verdict, if it will not work or may crash, as shown (none while its notice is dismissed). */
export const useVerdict = (path: string) => useSyncExternalStore(subscribe, () => shown(verdicts.get(path), path))
/** This mod's verdict whatever the user dismissed, and whether that notice is dismissed now. */
export const useNotice = (path: string) => {
  const v = useSyncExternalStore(subscribe, () => verdicts.get(path))
  const dismissed = useSyncExternalStore(subscribe, () => Boolean(v && dismissedIn(savedNow(), { ...v, path })))
  return { verdict: v, dismissed }
}
/** Re-renders when the verdicts change. */
export const useBrokenVersion = () => useSyncExternalStore(subscribe, () => version)
/** As shown: none while its notice is dismissed. */
export const verdictOf = (path: string) => shown(verdicts.get(path), path)
/** The verdict itself, dismissed or not: for what Update, Turn off and the wait for mappings may do. */
export const rawVerdictOf = (path: string) => verdicts.get(path)

/** DEV self-checks only (quick.ts): these verdicts and dismissals in place of the app's, then back (`restore`). */
export const devSeed = import.meta.env.DEV ? (vs: Verdict[], saved: Dismissals) => {
  const was = [verdicts, savedNow] as const
  verdicts = indexVerdicts(vs.map(v => v.path), vs); savedNow = () => saved; version++
  return () => { [verdicts, savedNow] = was; version++ }
} : undefined
/** Made by the Mod Updater, whether it left files out, and whether for the installed game. */
export const useMade = (path: string) => useSyncExternalStore(subscribe, () => made.get(norm(path)))

if (import.meta.env.DEV) {
  console.assert(verdictLabel('unknown') === 'Safety unknown', 'inconclusive checks do not claim a confirmed crash risk')
  console.assert(verdictLabel('risky') === 'May crash', 'confirmed risks keep their warning')
  console.assert(norm('C:/Games/~mods/A_9999999_P.pak') === norm('c:\\games\\~MODS\\a_9999999_p.pak'), 'broken paths match across slashes and case')
  console.assert(norm('C:/Games/~mods/A_9999999_P.pak') === norm('C:/Games/~mods/A_9999999_P.bak_repak'), 'a mod keeps its verdict on and off')
  console.assert(skipsUpdater('C:/G/~mods/!ProjectFoo_9999999_P.pak') && skipsUpdater('C:/G/~mods/ProjectFoo.bak_repak') && skipsUpdater('C:/G/~mods/!ProjectFoo_9999999_P.pak.bak_repak') && skipsUpdater('C:/G/~mods/.repakxtra-builtin/repakxtra-a_9999999_P.pak')
    && !skipsUpdater('C:/G/~mods/Project Hail Mary Skin_9999999_P.pak') && !skipsUpdater('C:/G/~mods/A_9999999_P.pak'), 'loaders and built-ins only')
  console.assert(updateBeside('a_broken_9999999_p') === 'a_9999999_p' && updateBeside('a_original_9999999_p') === 'a_partial_9999999_p'
    && updateBeside('broken_glass_9999999_p') === 'broken_glass_9999999_p', 'the update beside a renamed original')
  console.assert(isUnsupported('C:/m/Cool_UNSUPPORTED_9999999_P.bak_repak') && isUnsupported('C:/m/Cool_UNSUPPORTED_UPDATED_9999999_P.pak') && !isUnsupported('C:/m/Unsupported Skin_9999999_P.pak'), 'the Failed mark')
  console.assert(unsupportedName('C:/m/Cool_9999999_P.pak', true) === 'Cool_UNSUPPORTED' && unsupportedName('C:/m/Cool_UNSUPPORTED_UPDATED_9999999_P.pak', false) === 'Cool_UPDATED', 'mark and unmark')
  console.assert(needsUpdater('a.pak', { kind: 'risky' }) && !needsUpdater('a.bak_repak', { kind: 'risky' }) && needsUpdater('a.bak_repak', { kind: 'vfx' }) && !needsUpdater('a.pak', { kind: 'broken' }), 'needs the updater')
  // a screen shake or FOV slider mod's May crash stays as a badge, but no banner count or yellow dot: the updater refuses it
  console.assert(!needsUpdater('a.pak', { kind: 'risky', neverTouch: true }), 'never a screen shake or FOV slider mod')
  // a dismissed mod shows no notice of any kind, and every action guard still reads the verdict itself
  for (const kind of ['vfx', 'risky', 'broken', 'unknown'] as const) {
    const p = `C:/G/~mods/Dismissed_${kind}_9999999_P.pak`
    const restore = devSeed!([{ path: p, kind, reason: 'x', stamp: 's' }], { [noticeKey(p)]: { stamp: 's', kind, reason: reasonHash('x') } })
    console.assert(verdictOf(p) === undefined && flaggedCount() === 0 && dismissible(rawVerdictOf(p)), `a dismissed ${verdictLabel(kind)} mod shows nothing`)
    console.assert(rawVerdictOf(p)?.kind === kind, `rawVerdictOf keeps the ${verdictLabel(kind)} verdict`)
    restore()
  }
  // an on and an off copy side by side: dismissing the on one never hides the off one's notice (each its own row)
  {
    const on = 'C:/G/~mods/Pair_9999999_P.pak', off = 'C:/G/~mods/Pair_9999999_P.bak_repak'
    const restore = devSeed!([{ path: on, kind: 'risky', reason: 'x', stamp: 's' }], { [noticeKey(on)]: { stamp: 's', kind: 'risky', reason: reasonHash('x') } })
    console.assert(verdictOf(on) === undefined && verdictOf(off)?.kind === 'risky', 'the other copy keeps its badge')
    restore()
  }
  {
    const on: Verdict = { path: 'C:/m/Pair.pak', kind: 'risky', reason: 'mesh', stamp: 'on' }
    const off: Verdict = { path: 'C:/m/Pair.bak_repak', kind: 'vfx', reason: ENCRYPTED, stamp: 'off' }
    const restore = devSeed!([on, off], { [noticeKey(off.path)]: { stamp: 'off', kind: off.kind, reason: reasonHash(off.reason) } })
    console.assert(verdictOf(on.path) === on && !verdictOf(off.path) && rawVerdictOf(off.path) === off && flaggedCount() === 1, 'paired copies keep independent verdicts and badge counts')
    restore()
    console.assert(!indexVerdicts([on.path, off.path], [off]).get(on.path), 'a clean installed sibling never borrows a verdict')
  }
  // a mod the check left out unread (a locked file, classes not read yet) was not judged: its dismissal stays
  console.assert(checkedPaths({ judged: ['a'] }).join() === 'a', 'only what the check judged is checked clean')
  // a change to the .utoc or .ucas only (the main file's date and size the same) is a changed mod: checked again
  const row = { path: 'C:/G/~mods/A_9999999_P.pak', modified_date: 1, file_size: 2 }
  console.assert(entry({ ...row, files_stamp: '|5.1|9.1' }) !== entry({ ...row, files_stamp: '|5.1|9.2' }), 'a companion-only rewrite changes what the watch sees')
}
