// repakxtra: mods that will not work in the installed game version, checked in the background when installed mods change
import { useEffect, useSyncExternalStore } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { emit, emitTo, listen } from '@tauri-apps/api/event'
import { isModLoader } from './loadoutStore'
import { releaseScan, scanEnded, scanHeld, scanPlan, scanStage, scanStarted, unlessHeld } from './scanProgress'
import { modBase, modStem } from './loadoutIdentity'
import { ownCode } from './ownCode'
import { settled } from './optimisticRows'
import { ownStart, startCheck } from './ownChanges'
import { dismissedIn, live as dismissals, noticeKey, reasonHash, type Dismissals } from './updateDismiss'

/** usmapWait: files a newer patch changed, so the update waits for its mappings; stamp: what a dismissal is made against */
export type Verdict = { path: string; kind: 'broken' | 'vfx' | 'risky' | 'unknown'; reason: string; usmapWait?: number; offOnly?: boolean; crash?: boolean; stamp?: string; neverTouch?: boolean }
/** the start of an encrypted mod's Needs update reason, dropped while Keep mods encrypted is on */
export const ENCRYPTED = 'Encrypted: '
export const keepsEncrypted = (v: { reason: string }) => v.reason.startsWith(ENCRYPTED) && localStorage.getItem('repakxtra.vfx.keepEncrypted') === '1'
export function verdictLabel(kind: Verdict['kind'], usmapWait?: number) {
  switch (kind) {
    case 'vfx': return usmapWait ? 'Waiting for mappings' : 'Needs update'
    case 'broken': return 'Broken'
    case 'unknown': return 'Safety unknown'
    case 'risky': return 'May crash'
  }
}

/** built-ins and project loaders the Mod Updater never offers. shortcut: matched by file name, so Projectiles.pak is skipped too */
export const skipsUpdater = (path: string) =>
  /[\\/]\.repakxtra-builtin[\\/]/i.test(path) || /^(!project[a-z]+(-repacked)?(_\d+)?(_p)?|project[a-z]+(-repacked)?)$/i.test(modStem(path.split(/[\\/]/).pop()!))
/** a mod an older Mod Updater renamed to _UNSUPPORTED: listed under Failed, never counted as needing an update */
const stemOf = (path: string) => modStem(path.split(/[\\/]/).pop()!)
export const isUnsupported = (path: string) => /_unsupported(?=_|$)/i.test(stemOf(path))
/** The name rename_mod takes (no priority suffix) for this mod: marked _UNSUPPORTED, or with that mark taken off. Pure. */
export const unsupportedName = (path: string, on: boolean) => {
  const bare = stemOf(path).replace(/(_\d+_P)+$/i, '').replace(/_unsupported(?=_|$)/ig, '')
  return on ? `${bare}_UNSUPPORTED` : bare
}
/** The verdicts the app shows: not an encrypted mod's while Keep mods encrypted is on, nor a Failed mod's Needs update. */
export const keptVerdict = (v: { path: string; kind: string; reason: string; usmapWait?: number }) => !keepsEncrypted(v) && !(v.kind === 'vfx' && isUnsupported(v.path) && !v.usmapWait)
/** what the notice and Needs an update both count: a mod that needs an update, or may crash and is on */
export const needsUpdater = (path: string, v?: { kind: string; neverTouch?: boolean }, on = !/\.bak_repak$/i.test(path)) =>
  Boolean(v) && !v!.neverTouch && !skipsUpdater(path) && (v!.kind === 'vfx' || (v!.kind === 'risky' && on))

/** one spelling per mod, so a switch (which renames the file) keeps its badge until the next check */
const norm = (path: string) => modBase(path.replace(/\//g, '\\').toLowerCase())

/** the update beside a mod the Mod Updater renamed: A_BROKEN beside A_9999999_P, A_ORIGINAL beside A_PARTIAL */
export const updateBeside = (k: string) => k.replace(/_broken(?=(_\d+)?_p$)/, '').replace(/_original(?=(_\d+)?_p$)/, '_partial')

type Row = { path: string; utoc_path?: string | null; modified_date?: number; file_size?: number; files_stamp?: string }
/** The Library's rows as they are now, set as they render: a switch changes a row's path and nothing the watch below goes by. */
let rows = new Map<string, Row>()
/** which listing of the mods folder an array of rows is, by the order they were read in, and the one on screen */
const listings = new WeakMap<object, number>()
let reads = 0, shownAt = 0
/** `of`: the listing these rows show, when they are not one just read. */
export const noteListing = <T extends object>(list: T, of?: object): T => { listings.set(list, of ? listings.get(of) ?? 0 : ++reads); return list }
const rowsOf = (mods: Row[]) => new Map(mods.map(m => [noticeKey(m.path), m]))
/** The mods a check reads, by the paths they have now: the ones that are on first, since their answers matter before a play session. Never a mod loader. */
const readable = () => [...rows.values()].map(m => m.path).filter(p => !isModLoader(p)).sort((a, b) => Number(/\.bak_repak$/i.test(a)) - Number(/\.bak_repak$/i.test(b)))
/** Whether the files at `path` changed since `v` was found (a verdict's stamp is the game, then files_stamp). */
const replaced = (path: string, v: Verdict) => { const now = rows.get(noticeKey(path))?.files_stamp; return Boolean(v.stamp && now && !v.stamp.endsWith(now)) }
/** Whether the row at `path` is another file than the one `v` was found in: that one is still listed beside it, or the files differ. */
const another = (path: string, v: Verdict) => rows.has(noticeKey(path)) && (rows.has(noticeKey(v.path)) || replaced(path, v))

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
  const switched = (path: string) => { const v = single.get(norm(path)); return v && another(path, v) ? undefined : v }
  const at = (path: string) => { const v = exact.get(noticeKey(path)); return v && replaced(path, v) ? undefined : v ?? switched(path) }
  return { get: at, values: () => [...exact.values()].filter(v => !replaced(v.path, v)) }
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

const tell = () => { version++; listeners.forEach(l => l()) }

/** A mod just installed, from then to the end of its one automatic update (autoUpdate.ts) and the check after it. files: which file it is (entry), from: the listing it was found in, early: a run of the checks made way for it, ended: the last check begun before its end */
export type NewMod = { key: string; files: string; from: number; putIn: Promise<string | null>; early: boolean; runs: boolean; ended?: number }
export const newMods = new Map<string, NewMod>()
/** What the installed `m` of `listed` waits with. An older listing never takes the place of a newer install. */
export const addNewMod = (m: Row, listed: object, putIn: NewMod['putIn']) => {
  const key = norm(m.path), from = listings.get(listed) ?? 0
  if ((newMods.get(key)?.from ?? 0) <= from) newMods.set(key, { key, files: entry(m), from, putIn, early: false, runs: false })
  tell()
}
/** Only itself: a newer install of the same mod keeps its own. */
export const takeOut = (n: NewMod) => { if (newMods.get(n.key) === n) { newMods.delete(n.key); tell() } }
export const isWaiting = (n: NewMod) => newMods.get(n.key) === n && !n.runs && n.ended === undefined
export const rowOf = (n: NewMod) => [...rows.values()].find(m => entry(m) === n.files)
/** The ones still to be tried whose file is gone from a listing as new as their own, or every one (automatic updating was turned off). */
export const dropWaiting = (every = false) => { for (const n of [...newMods.values()]) if (isWaiting(n) && (every || (shownAt >= n.from && !rowOf(n)))) takeOut(n) }
/** the mods an update by hand is on its way to, by path without the extension: null until it ended, then as NewMod.ended */
const byHand = new Map<string, number | null>()
/** Returns the ones it added: another update that has one already ends it itself. */
export const startUpdates = (paths: string[]) => { const added = paths.filter(p => byHand.get(norm(p)) !== null); added.forEach(p => byHand.set(norm(p), null)); tell(); return added }
/** `checked`: a check follows, and until its answer the old verdict is not shown */
export const endUpdate = (path: string, checked: boolean) => { const k = norm(path); if (byHand.get(k) !== null) return; if (checked) byHand.set(k, checkSeq); else byHand.delete(k); tell() }
/** What ended before this check began shows its answer. */
const checkedNow = (turn: number) => {
  for (const [k, ended] of byHand) if (ended !== null && ended < turn) byHand.delete(k)
  for (const [k, n] of newMods) if (n.ended !== undefined && n.ended < turn) newMods.delete(k)
}
/** Whether an update would take a mod with this verdict now. Pure. */
export const updatesNow = (path: string, v?: Verdict) => Boolean(v && !v.usmapWait && !v.offOnly && needsUpdater(path, v))
const isQueued = (path: string) => { const n = newMods.get(norm(path)), m = rows.get(noticeKey(path)); return Boolean(n && m && n.files === entry(m)) && updatesNow(path, undismissed(path)) }
/** Whether this mod shows as updating, in place of a badge that asks for an update. */
export const isUpdating = (path: string) => byHand.has(norm(path)) || isQueued(path)
/** The same for the Mod Updater page, which shows how its own mods ended. */
export const onItsWay = (path: string) => byHand.get(norm(path)) === null || isQueued(path)
/** Whether a new mod has an update to run that no run of the checks made way for yet: each one's is asked once. */
const makesWay = () => {
  const ready = [...newMods.values()].filter(n => { const m = rowOf(n); return m && isWaiting(n) && !n.early && updatesNow(m.path, undismissed(m.path)) })
  ready.forEach(n => { n.early = true })
  return ready.length > 0
}
const WAY = new Error('an automatic update goes first')

/** what changes a verdict without changing a mod's file, so any window sends it and the Library checks again */
export const VERDICTS_CHANGED = 'xtra-verdicts-changed'
export const verdictsChanged = () => emit(VERDICTS_CHANGED).catch(() => {})
export const mappingsChanged = async () => {
  await emit(VERDICTS_CHANGED, 'mappings').catch(() => {})
  await rescanAfterMappings()
}

/** Scan sends it: the Library runs every check again; force names the mods whose records were dropped and must be read fresh */
export const VERDICTS_RESCAN = 'xtra-verdicts-rescan'
export const rescanVerdicts = () => emit(VERDICTS_RESCAN, []).catch(() => {})
export const rescanAfterMappings = () => emit(VERDICTS_RESCAN, 'mappings').catch(() => {})
export const rescanForced = (force: string[]) => emit(VERDICTS_RESCAN, force)
export const SCAN_FINDINGS = 'repakxtra-scan-findings'
/** a Mod Updater Scan that stopped with mods left: Resume scans those again; any other run scans every mod and drops them */
let stoppedScope: string[] = []
/** The header's Resume: the stopped run again, only its mods when it was a Mod Updater Scan. */
export const resumeScan = () => emit(VERDICTS_RESCAN, null).catch(() => {})
/** Mods a manual Check asked for: checked first, even when the Mod Updater made them, until a run finishes with them. */
let forced = new Set<string>()
/** Of those, the ones whose check records the next run drops first (in the run: a scan in flight would write them back). */
let fresh = new Set<string>()
/** mods installed or changed and not scanned yet: a run scans only them, and they stay until a run finishes with them */
let scope = new Set<string>()
/** The next run scans every mod: at launch, after a forced refresh (Ctrl+Shift+R) or a game update, and until a whole run finishes. */
let whole = true
/** A game update or a forced refresh asked for every mod: even a Mod Updater Scan waiting its turn reads them all. */
let asked = false
/** The mods (path, date, size) the Library listed last, to tell which ones a change added. */
let seen: Set<string> | null = null

/** the game's mappings, fetched one at a time: a resumed run waits for a fetch still downloading, or it uses old ones */
let fetching: Promise<boolean> | null = null
const mappings = () => (fetching ??= invoke<{ updated?: boolean }>('vfx_check_usmap_update', { force: false }).catch(() => null)
  .then(u => { fetching = null; if (u?.updated) void mappingsChanged(); return !!u?.updated })) // the Library and an open Mod Updater both read them again

/** The records a Mod Updater Scan asked to drop, being dropped: a run waits for it, whichever asked. */
let forgetting: Promise<unknown> = Promise.resolve()

/** full scans run one at a time, since a scan started beside another ends early with half the answers */
let queue: Promise<unknown> = Promise.resolve()
let runFull: (() => Promise<boolean>) | null = null
const queued = (run: () => Promise<boolean>) => { const next = queue.then(run, run); queue = next; return next }
/** runs every check again after the scan in flight: true at its end, false if it failed or stopped with mods left */
export const fullScan = (): Promise<boolean> | null => (runFull ? ((whole = asked = true), runFull()) : null)
/** a run made way for an update, and none started since */
let gaveWay = false
/** The run that made way for an update goes on, once. */
export const scanOn = () => { if (gaveWay && runFull && !scanHeld()) { gaveWay = false; void runFull() } }
/** a slower, older check never replaces a newer answer, so a flag cleared by Nothing to update stays cleared */
let checkSeq = 0
export const checksBegun = () => checkSeq
export const flaggedCount = () => [...verdicts.values()].filter(v => shown(v)).length
/** Of those, how many need an update that waits for the USMAP of the installed game build. */
export const waitingCount = () => [...verdicts.values()].filter(v => shown(v) && v.usmapWait).length

/** One mod as the watch sees it: a new date or size is a changed mod. */
const entry = (m: { path: string; modified_date?: number; file_size?: number; files_stamp?: string }) => `${norm(m.path)}|${m.modified_date ?? ''}|${m.file_size ?? ''}|${m.files_stamp ?? ''}`

/** What the next run reads of `paths`: a Mod Updater Scan only its mods and what changed, a whole run every mod (`ticked` empty). */
const wanted = (paths: string[]) => {
  const wasForced = paths.filter(p => forced.has(norm(p))), mine = paths.filter(p => scope.has(norm(p)))
  const ticked = asked ? [] : wasForced.length ? [...new Set([...wasForced, ...mine])] : whole ? [] : mine
  return { wasForced, mine, ticked, every: !ticked.length && (whole || asked) }
}

/** Whether the checks finished with this mod's file as it is now, so having no verdict means nothing was found. */
export const scannedYet = (m: Parameters<typeof entry>[0]) => !whole && !scope.has(norm(m.path)) && !forced.has(norm(m.path)) && Boolean(seen?.has(entry(m)))

const ownChange = ownStart(1500)
/** re-checks after mods are added, removed or replaced, at each launch and each Scan */
export function useBrokenWatch(mods: Row[], details: () => Promise<void>) {
  rows = rowsOf(mods)
  shownAt = listings.get(mods) ?? shownAt
  const key = mods.map(entry).sort().join('\n')
  useEffect(() => {
    const own = ownChange(mods.map(entry))
    if (!key) {
      if (seen) seen = new Set()
      // A cancelled scan can outlive the last mod. Resume must still release the backend hold.
      const off = listen(VERDICTS_RESCAN, e => { if (e.payload !== 'mappings' || !scanHeld()) void releaseScan().then(() => scanEnded(true, false)) })
      return () => { void off.then(f => f()) }
    }
    let live = true
    const firstList = !seen
    // what this change added or changed waits in `scope` (a second install within the wait below adds to it)
    if (seen) mods.filter(m => !seen!.has(entry(m)) && !isModLoader(m.path)).forEach(m => scope.add(norm(m.path)))
    seen = new Set(mods.map(entry))
    let paths = readable()
    const check = () => {
      const turn = ++checkSeq, asked = paths = readable()
      return invoke<{ verdicts: Verdict[]; judged: string[]; material_rechecks?: string[]; made?: { path: string; partial: boolean; current: boolean }[] }>('xtra_broken_mods', { modPaths: asked, judged: true })
        // every verdict is kept, and a dismissal ends only for mods the check judged and that changed under it
        .then(answer => {
          if (live && turn === checkSeq) {
            legacyMaterials = new Set((answer.material_rechecks ?? []).map(norm))
            dismissals.endStale(answer.verdicts, checkedPaths(answer))
            const findings = answer.verdicts.filter(keptVerdict)
            verdicts = indexVerdicts(asked, findings)
            made = new Map((answer.made ?? []).map(x => [norm(x.path), x]))
            checkedNow(turn)
            tell()
            void emitTo('main', SCAN_FINDINGS, findings).catch(() => {})
          }
          return true
        })
        // the badges so far stay (the game runs and its file list is not read yet, or the call failed)
        .catch(e => { console.warn('[brokenMods] check failed', e); if (live && turn === checkSeq) { checkedNow(turn); tell() } return false })
    }
    // the rest of a run (mappings, textures, the older scans) can wait for a new mod's update, which cannot run beside it
    let way = false
    const makeWay = () => { if (live && !scanHeld() && makesWay()) { way = gaveWay = true; throw WAY } }
    // VFX, mesh and Blueprint checks run once per game update; a badge comes only from what a check found, never a date
    let scanPaths = paths, list = paths
    let ticked: string[] = [], mine: string[] = [], wasForced: string[] = [], idle = false, planned = false
    // the one read ran through, and nothing it reads or saved has changed since
    let readAll = false
    // the mods the one read was asked for (null: every one)
    let read: Set<string> | null = null
    // UAssetTool may not read what the app's own scan leaves, and whether that scan failed
    let alone = false, failed = false
    // the four scans, each followed by its badges; a scan skips a mod it already checked for this file in this game
    let weights = [1], scanned = 0, passes: string[][][] = []
    const step = (at: number | null, i: number) => { if (at !== null && !scanHeld()) scanStage(at + i, weights, scanned) }
    // Pause and Cancel stop each scan mid-mod, and none starts after it
    const on = () => live && !scanHeld()
    const scans = (vfx: string[], meshes: string[], materials: string[], at: number | null) => Promise.resolve()
      .then(() => { step(at, 0); return on() ? invoke<number>('xtra_vfx_layout_scan', { modPaths: vfx }) : 0 })
      .then(found => (live && found ? unlessHeld(check()) : undefined))
      // materials that match no current game copy wait for the deep pass at the end (deep, below)
      .then(() => { step(at, 1); return on() ? invoke<number>('xtra_vfx_check_scan', { modPaths: materials, defer: true }) : 0 })
      .then(found => (live && found ? unlessHeld(check()) : undefined))
      .then(() => { step(at, 2); return on() ? invoke<number>('xtra_layout_scan', { modPaths: meshes }) : 0 })
      .then(checked => (live && checked ? unlessHeld(check()) : undefined))
      // and mesh mods whose skeleton the game rebuilt: more bones than it has gets May crash (xtra_mesh.rs)
      .then(() => { step(at, 3); return on() ? invoke<number>('xtra_mesh_scan', { modPaths: meshes }) : 0 })
      .then(checked => (live && checked ? unlessHeld(check()) : undefined))
    // the slow part last: the materials check's search of the game's older containers, once every mod has its badges
    const deep = (vfx: string[], at: number | null) => Promise.resolve()
      .then(() => { step(at, 4); return on() ? invoke<number>('xtra_vfx_check_scan', { modPaths: vfx, defer: false }) : 0 })
      .then(found => (live && found ? unlessHeld(check()) : undefined))
    // textures the kit cannot read, 5 mods a run so a Generate preview waits seconds; stops at the first refusal
    const textures = async (list: string[]) => {
      if (!on() || !(await invoke<boolean>('previews_available').catch(() => false))) return
      const mods = list.filter(p => !isModLoader(p))
      let found = 0
      // 40 mods a run, since the kit starts once per run and a preview click stops it after its current mod
      const BATCH = 40
      for (let i = 0; i < mods.length && on(); i += BATCH) {
        scanStage(weights.length - 1, weights, scanned || mods.length, { at: i, total: mods.length, path: mods[i] })
        try { found += await invoke<number>('run_texcheck', { paths: mods.slice(i, i + BATCH) }) } catch { break }
      }
      if (live && found) await unlessHeld(check())
    }
    // behind REPAKXTRA_SCAN_NATIVE (xtra_switches.rs): answers what it can of the scans below in one read, and they skip those mods
    const native = async () => {
      readAll = failed = false
      if (!on()) return 0
      const own = await ownCode()
      alone = own.scans && !own.fallback
      if (!on()) return 0
      if (!own.scans) return invoke<number>('xtra_scan_native', { modPaths: [], scanPaths: [], only: null }) // turned off in Settings: what it saved goes first
      const now = new Map((await invoke<{ path: string; current: boolean }[]>('xtra_made_mods', { modPaths: paths })).map(m => [norm(m.path), m.current]))
      const scanPaths = paths.filter(p => forced.has(norm(p)) || !(now.get(norm(p)) || now.get(updateBeside(norm(p)))))
      if (!on()) return 0
      const { ticked: only, every } = wanted(paths)
      read = every ? null : new Set(only)
      const n = await invoke<number>('xtra_scan_native', { modPaths: paths, scanPaths, only: every ? null : only })
      readAll = on()
      return n
    }
    const answered = () => unlessHeld(native().catch(e => { failed = true; console.warn('[brokenMods] the one-read scan failed', e); return 0 }))
    // the scans below skip what it answered, so its own answers bring their badges
    const answeredAgain = () => answered().then(n => (live && n ? unlessHeld(check()) : undefined))
    const chain = (): Promise<boolean> => !live ? Promise.resolve(false) : (planned = way = gaveWay = false, ticked = [], wasForced = [], paths = readable(), scanStarted(), invoke<boolean>('xtra_scan_stopped', { start: true }))
      .then(blocked => {
        if (blocked) return check().then(() => false) // refresh badges only while a repair owns the files
        return scanHeld() ? check() : answered().then(() => unlessHeld(check()))
      })
      .then(ok => { if (!ok) throw new Error('the first check failed'); makeWay() })
      .then(() => {
        // a Mod Updater Scan checks only its mods; a whole run reads every mod, the forced ones included
        const now = wanted(paths)
        ;({ wasForced, mine, ticked } = now)
        // nothing left to scan (a run before this one, such as a forced refresh, already read the install it was queued for)
        idle = !ticked.length && !now.every
        planned = true
        if (live && !idle) { asked = false; if (!ticked.length) whole = true } // until it finishes
        list = idle ? [] : ticked.length ? ticked : paths
        if (read && list.some(p => !read!.has(p))) readAll = false // asked for since the one read began
        scanPaths = list.filter(p => forced.has(norm(p)) || !(made.get(norm(p))?.current || made.get(updateBeside(norm(p)))?.current))
        // the run's plan: the mods that are on go through every scan first, then the off ones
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
          readAll = false
          forgetting = forgetting.then(() => invoke('xtra_scan_forget', { modPaths: forget }))
            .catch(e => { forgetting = Promise.resolve(); forget.forEach(p => fresh.add(norm(p))); throw e }) // the run ends here, the next one drops them
        }
        return unlessHeld(forgetting) // also one a paused run's Scan asked for: it would drop what this run finds
      })
      // new mappings change which mods wait for them (Waiting for mappings): the badges are read again
      .then(() => (live ? unlessHeld(mappings().then(updated => { if (updated) readAll = false })) : undefined))
      // again, for the records a Scan dropped and mappings that came: nothing is read twice
      .then(() => (readAll || idle ? undefined : answeredAgain()))
      // meshes are checked on every mod, since an update carries the original's meshes and the Mod Updater never checks them
      .then(() => {
        if (alone && failed) throw new Error('the one-read scan failed, and UAssetTool is off')
        if (alone) return
        return passes.reduce<Promise<unknown>>((r, [v, m], i) => {
          const materials = materialScanPaths(v, m, legacyMaterials)
          return r.then(() => scans(v, m, materials, 1 + 5 * i)).then(() => deep(materials, 1 + 5 * i))
        }, Promise.resolve())
      })
      .then(() => { makeWay(); return textures(list) })
      // (nothing was left to read: it ended by itself, held or not)
      .then(() => (live && (idle || !scanHeld()) ? invoke<boolean>('xtra_scan_stopped').catch(() => false) : true))
      .then(stopped => live && !stopped, e => { if (e !== WAY && !scanHeld()) console.warn('[brokenMods] background scan failed', e); return live && planned && idle && scanHeld() })
      // runs take turns, so each run's end is its own; a run the library outdated is not paused, its new run follows
      .then(async finished => {
        if (finished && !idle) { (ticked.length ? mine : paths).forEach(p => scope.delete(norm(p))); wasForced.filter(p => !fresh.has(norm(p))).forEach(p => forced.delete(norm(p))); /* asked again meanwhile: kept for the next run */ if (!ticked.length && !asked) whole = false } // a Refresh asked meanwhile still wants its own
        unfinished = !finished
        stoppedScope = finished ? [] : wasForced
        if (!finished && live && planned && !ticked.length) asked = true
        await invoke('xtra_scan_release').catch(() => {})
        scanEnded(finished || !live || way, finished)
        return finished
      })
    let unfinished = false
    // one run waiting its turn is enough: a focus, a Rescan and the game update notice asking meanwhile all get that one
    let waiting: Promise<boolean> | null = null
    const full = () => waiting ?? (waiting = queued(() => { waiting = null; return chain() }))
    runFull = full
    // Let the Library finish reading the same archives first. Keep batching later installs.
    const start = () => {
      if (!live) return
      if (whole || paths.some(p => forced.has(norm(p)) || scope.has(norm(p)))) void full()
      else void check()
    }
    const cancel = startCheck(own, firstList ? 150 : 1500, settled, () => { void details().then(start, start) })
    // a stopped run resumes when the window is back, never when nothing changed; a game update is gameUpdate.ts's to start
    let lastResume = 0
    const resume = () => { if (unfinished && !scanHeld() && Date.now() - lastResume > 30_000) { lastResume = Date.now(); stoppedScope.forEach(p => forced.add(norm(p))); void full() } }
    window.addEventListener('focus', resume)
    const unlocked = listen('vfx_lock_changed', e => {
      if (live && e.payload == null && !scanHeld() && (whole || scope.size || forced.size)) void full()
    })
    const again = listen(VERDICTS_CHANGED, () => { void check() })
    // a forced refresh or Resume: checks the header paused or cancelled run again
    const rescan = listen<string[] | 'mappings' | null>(VERDICTS_RESCAN, e => {
      if (e.payload === 'mappings' && scanHeld()) return
      // The Library owns the stopped scope even when Resume was clicked in Mod Updater.
      if (e.payload === null) stoppedScope.forEach(p => forced.add(norm(p)))
      else if (e.payload === 'mappings' || !e.payload.length) whole = asked = true
      else for (const p of e.payload) { forced.add(norm(p)); fresh.add(norm(p)) }
      void releaseScan().then(() => full())
    })
    return () => { live = false; window.removeEventListener('focus', resume); if (runFull === full) runFull = null; cancel(); void unlocked.then(f => f()); void again.then(f => f()); void rescan.then(f => f()) }
  }, [key]) // eslint-disable-line react-hooks/exhaustive-deps
}

/** Only a path the backend judged can end a dismissal on a clean scan. */
export const checkedPaths = (answer: { judged?: string[] }) => answer.judged ?? []

/** The dismissals the verdicts are shown against (updateDismiss.ts): the saved ones, or a self-check's own. */
let savedNow: () => Dismissals = dismissals.read
// a dismissal made or ended in any window: every badge, count and filter shows it at once
dismissals.subscribe(tell)
const kept = (v?: Verdict, path = v?.path) => (v && !dismissedIn(savedNow(), { ...v, path: path ?? v.path }) ? v : undefined)
/** This mod's verdict unless its notice is dismissed, also while it updates: what an automatic update goes by. */
export const undismissed = (path: string) => kept(verdicts.get(path), path)
/** a verdict as shown: none while its notices are dismissed or it updates; Update and Turn off read rawVerdictOf instead */
const shown = (v?: Verdict, path = v?.path) => (path !== undefined && isUpdating(path) ? undefined : kept(v, path))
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
export const useBrokenVersion = () => useSyncExternalStore(subscribe, () => version)
/** As shown: none while its notice is dismissed. */
export const verdictOf = (path: string) => shown(verdicts.get(path), path)
/** The verdict itself, dismissed or not: for what Update, Turn off and the wait for mappings may do. */
export const rawVerdictOf = (path: string) => verdicts.get(path)

export const useUpdating = (path?: string | null) => useSyncExternalStore(subscribe, () => Boolean(path && isUpdating(path)))

/** DEV self-checks only (quick.ts): these verdicts and dismissals in place of the app's, then back (`restore`). */
export const devSeed = import.meta.env.DEV ? (vs: Verdict[], saved: Dismissals) => {
  const was = [verdicts, savedNow] as const
  verdicts = indexVerdicts(vs.map(v => v.path), vs); savedNow = () => saved; version++
  return () => { [verdicts, savedNow] = was; version++ }
} : undefined
/** Made by the Mod Updater, whether it left files out, and whether for the installed game. */
export const useMade = (path: string) => useSyncExternalStore(subscribe, () => made.get(norm(path)))

if (import.meta.env.DEV) {
  console.assert(verdictLabel('vfx', 1) === 'Waiting for mappings', 'a missing mapping is a wait, not an update warning')
  console.assert(verdictLabel('vfx', 0) === 'Needs update', 'an update that can run keeps its label')
  console.assert(verdictLabel('risky', 1) === 'May crash' && verdictLabel('broken', 1) === 'Broken', 'a wait cannot hide an independent finding')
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
  // a never-touch mod's May crash stays as a badge, but no banner count or yellow dot: the updater refuses it
  console.assert(!needsUpdater('a.pak', { kind: 'risky', neverTouch: true }), 'never one the updater never touches')
  // a dismissed mod shows no notice of any kind, and every action guard still reads the verdict itself
  for (const kind of ['vfx', 'risky', 'broken', 'unknown'] as const) {
    const p = `C:/G/~mods/Dismissed_${kind}_9999999_P.pak`
    const restore = devSeed!([{ path: p, kind, reason: 'x', stamp: 's' }], { [noticeKey(p)]: { stamp: 's', kind, reason: reasonHash('x') } })
    console.assert(verdictOf(p) === undefined && flaggedCount() === 0 && dismissible(rawVerdictOf(p)), `a dismissed ${verdictLabel(kind)} mod shows nothing`)
    console.assert(rawVerdictOf(p)?.kind === kind, `rawVerdictOf keeps the ${verdictLabel(kind)} verdict`)
    restore()
  }
  // a new mod an automatic update takes shows as updating, from its install to the check after the update
  {
    const p = 'C:/G/~mods/New_9999999_P.pak', v: Verdict = { path: p, kind: 'vfx', reason: 'x', stamp: 's' }
    const restore = devSeed!([v], {}), wasRows = rows
    rows = rowsOf([{ path: p }])
    console.assert(verdictOf(p) === v && !isUpdating(p) && !makesWay(), 'automatic updating off: its badge')
    const add = (m: Row, listed = {}) => { addNewMod(m, listed, Promise.resolve('x')); return newMods.get(norm(m.path))! }
    let told = 0
    const stop = subscribe(() => { told++ })
    const first = add({ path: p })
    stop()
    console.assert(told === 1, 'the Library hears of it at once')
    console.assert(!verdictOf(p) && isUpdating(p) && flaggedCount() === 0 && undismissed(p) === v, 'waiting: updating, no badge, not counted')
    console.assert(makesWay() && first.early && !makesWay(), 'a run of the checks makes way for it once')
    first.ended = 4
    checkedNow(4)
    console.assert(isUpdating(p) && !makesWay(), 'ended: the old verdict is not shown before a check that began after it')
    checkedNow(5)
    console.assert(verdictOf(p) === v, 'an update that could not do it: its badge')
    add({ path: p }); dropWaiting(true)
    console.assert(verdictOf(p) === v, 'nor one waiting when automatic updating is turned off')
    const other = add({ path: p, file_size: 1 })
    console.assert(verdictOf(p) === v && !isUpdating(p) && !makesWay(), 'another file in the place of the one that waits has its own badge')
    takeOut(first)
    console.assert(newMods.get(other.key) === other, 'the end of an earlier copy never ends the wait of the one there now')
    takeOut(other)
    startUpdates([p])
    console.assert(!verdictOf(p) && onItsWay(p) && isUpdating(p.replace('.pak', '.bak_repak')), 'an update by hand')
    endUpdate(p, true)
    console.assert(!verdictOf(p) && !onItsWay(p), 'until the check after it')
    checkedNow(checkSeq + 1)
    console.assert(verdictOf(p) === v)
    restore()
    for (const x of [{ usmapWait: 2 }, { offOnly: true }, { kind: 'broken' }, { neverTouch: true }] as Partial<Verdict>[]) {
      const back = devSeed!([{ ...v, ...x }], {})
      const n = add({ path: p })
      console.assert(Boolean(verdictOf(p)) && !isUpdating(p) && !makesWay(), 'one no update takes now keeps its badge', x)
      takeOut(n)
      back()
    }
    rows = wasRows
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
  // before the next check: a switched mod keeps its badge, another file under its name gets none
  {
    const on = 'C:/m/Solo.pak', off = 'C:/m/Solo.bak_repak', files = '|5.1|9.1,8.1'
    const found = indexVerdicts([off], [{ path: off, kind: 'broken', reason: 'x', stamp: `game${files}` }])
    rows = rowsOf([{ path: on, files_stamp: files }])
    console.assert(found.get(on)?.kind === 'broken', 'a switched mod keeps its badge until the next check')
    console.assert(readable().join() === on, 'and the next check asks for it by its new path')
    rows = rowsOf([{ path: off, files_stamp: files }, { path: on, files_stamp: '|6.2|9.2,8.2' }])
    console.assert(!found.get(on) && found.get(off)?.kind === 'broken', 'a copy put beside it has none of its own yet')
    rows = rowsOf([{ path: on, files_stamp: '|6.2|9.2,8.2' }])
    console.assert(!found.get(on), 'nor one put in its place')
    rows = rowsOf([{ path: off, files_stamp: '|6.2|9.2,8.2' }])
    console.assert(!found.get(off) && ![...found.values()].length, 'nor one that replaced it at the same path, and no count has it')
    rows = rowsOf([{ path: off }])
    console.assert(found.get(off)?.kind === 'broken', 'a row whose files were not stamped keeps it')
    rows = new Map()
  }
  // a mod the check left out unread (a locked file, classes not read yet) was not judged: its dismissal stays
  console.assert(checkedPaths({ judged: ['a'] }).join() === 'a', 'only what the check judged is checked clean')
  // a change to the .utoc or .ucas only (the main file's date and size the same) is a changed mod: checked again
  const row = { path: 'C:/G/~mods/A_9999999_P.pak', modified_date: 1, file_size: 2 }
  console.assert(entry({ ...row, files_stamp: '|5.1|9.1' }) !== entry({ ...row, files_stamp: '|5.1|9.2' }), 'a companion-only rewrite changes what the watch sees')
}
