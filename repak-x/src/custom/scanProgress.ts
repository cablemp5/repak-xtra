// repakxtra: a background mod check's progress, shown once in the header: one count and one bar over every mod the run reads
import { useEffect, useSyncExternalStore } from 'react'
import { emit, listen } from '@tauri-apps/api/event'
import { invoke } from '@tauri-apps/api/core'
import { blend, learn, typical } from './eta'
import { modStem } from './loadoutIdentity'

/** classes: the game classes of the mods (xtra_broken.rs class_marks_of), read before the run's own steps. mods: the one read (xtra_scan_native.rs), also before them */
export type ScanStep = { step: 'classes' | 'mods' | 'effects' | 'materials' | 'blueprints' | 'meshes'; at: number; total: number; path: string }
/** Sent when a full run of the checks ends (finished, stopped for the game, or failed) */
export const SCAN_DONE = 'repakxtra-scan-done'
export const SCAN_STARTED = 'repakxtra-scan-started'
export const SCAN_QUERY = 'repakxtra-scan-query'

/** "C:/x/Cool Mod_9999999_P.bak_repak" is "Cool Mod". Pure. */
export const modLabel = (path: string) => modStem(path.split(/[\\/]/).pop() ?? path).replace(/_\d+_P$/i, '')
/** The mods scanned so far, out of every mod the run scans, as the whole run's share of its work: "57 of 200". Pure. */
export const modsDone = (pct: number, mods: number) => Math.min(mods, Math.max(1, Math.round((pct / 100) * mods)))
/** "Cool Mod (57 of 200)". Pure. */
export const progressLine = (path: string, pct: number, mods: number) => `${modLabel(path)} (${modsDone(pct, mods)} of ${mods})`
const SHOW_AFTER_MS = 1500

/** `shown`: the run has read mods for a moment; `paused`: the last run stopped with mods left; `held`: Pause or Cancel stopped it until Resume */
export type ScanRun = { running: boolean; shown: boolean; paused: boolean; last: ScanStep | null; read: number; held: 'paused' | 'cancelled' | null; stage: number; weights: number[]; mods: number; counting: boolean; from: number; pct: number; started: number; game: boolean }
let run: ScanRun = { running: false, shown: false, paused: false, last: null, read: 0, held: null, stage: 0, weights: [1], mods: 0, counting: false, from: 0, pct: 0, started: 0, game: false }
const units = (weights: number[]) => weights.reduce((a, w) => a + w, 0)
/** the run's time left in ms: this PC's time per unit of work from finished runs, else the run's own pace once 2% in */
export const scanLeft = (r: ScanRun, now = Date.now()) => {
  if (r.mods <= 0) return undefined // the plan is not known yet (weights is a placeholder until scanPlan)
  const per = typical('scan-unit')
  const prior = per === undefined ? undefined : per * units(r.weights) * (1 - r.pct / 100)
  // the run's own pace once it has gone 5 s and moved at all (the first steps are rough, it settles as it goes)
  const live = r.pct > 0 && r.started && now - r.started > 5000 ? (now - r.started) * (100 - r.pct) / r.pct : undefined
  return blend(prior, live, r.pct / 100)
}
const listeners = new Set<() => void>()
const set = (next: Partial<ScanRun>) => {
  run = { ...run, ...next }
  run.pct = Math.max(run.pct, run.counting ? past(run.from, runPercent(run.stage, run.weights, run.last)) : readPercent(run.last))
  listeners.forEach(l => l())
}
const subscribe = (l: () => void) => { listeners.add(l); return () => { listeners.delete(l) } }
export const useScanRun = () => useSyncExternalStore(subscribe, () => run)

/** the run's progress, 0 to 100: the steps before this one plus this step's share, each step by its weight */
export const runPercent = (stage: number, weights: number[], last: { at: number; total: number } | null) => {
  const all = weights.reduce((a, w) => a + w, 0)
  if (all <= 0) return 0
  const done = weights.slice(0, stage).reduce((a, w) => a + w, 0) + (weights[stage] ?? 0) * (last && last.total > 0 ? Math.min(1, last.at / last.total) : 0)
  return Math.min(100, (done / all) * 100)
}
/** How much of the bar opening the game's files may take, and where the one read of the mods ends: the planned steps take the rest */
const OPENED = 5, READ = 60
/** The one read's place in the bar. A mod is told as it begins, so the last one never counts as read. Pure. */
export const readPercent = (last: ScanStep | null) => last?.step === 'mods' && last.total > 0 ? OPENED + (READ - OPENED) * Math.min(1, Math.max(0, last.at - 1) / last.total) : 0
/** The planned steps' percent, in what is left of the bar after `from`. Pure. */
const past = (from: number, pct: number) => from + (100 - from) * pct / 100

let showTimer: number | undefined
let pending = false
export const scanPending = () => pending
export const scanRunning = () => run.running
/** Shows the header status once a run has gone on for a moment (a quick run never flashes it). */
const showSoon = () => {
  if (run.shown || showTimer !== undefined) return
  showTimer = window.setTimeout(() => { showTimer = undefined; if (run.running) set({ shown: true }) }, SHOW_AFTER_MS)
}
/** brokenMods.ts: a run of the checks starts, reading the game's files first (step 0). */
export const scanStarted = () => {
  pending = true
  set({ running: true, last: null, read: 0, stage: 0, weights: [1], mods: 0, counting: false, from: 0, pct: 0, started: Date.now() })
  run.pct = 0
  showSoon()
  void emit(SCAN_STARTED).catch(() => {})
}
/** brokenMods.ts: what the run's steps weigh and how many mods it scans, known before its first step counts. */
export const scanPlan = (weights: number[], mods: number) => set({ weights, mods })
/** a step of the run starts (its mods counted from 0); `count` is for textures, which the frontend counts itself */
export const scanStage = (stage: number, weights: number[], mods: number, count?: { at: number; total: number; path: string }) => {
  set({ stage, weights, mods, counting: true, from: run.counting ? run.from : run.pct, last: count ? { step: 'materials', ...count } : null })
  showSoon()
}
/** brokenMods.ts: the run ended. `finished`: false when it stopped with mods left to read, or failed. */
export const scanEnded = (finished: boolean, whole = finished) => {
  pending = !finished
  // a whole run teaches the time per unit (the dev copy is a debug build, several times slower than the app)
  if (whole && run.started && run.mods > 0 && !import.meta.env.DEV) learn('scan-unit', (Date.now() - run.started) / units(run.weights))
  set({ running: false, paused: !finished && run.held !== 'cancelled' })
  window.dispatchEvent(new Event(SCAN_DONE))
  void emit(SCAN_DONE, finished).catch(() => {}) // A paused scan cannot seed the updater selection.
}

/** Pause or Cancel: the checks stop even mid-mod, which the next run reads again; Cancel also hides the header status */
export const holdScan = (kind: 'paused' | 'cancelled') => {
  set({ held: kind, ...(kind === 'cancelled' && !run.running ? { paused: false } : {}) })
  return invoke('xtra_scan_hold', { on: true }).catch(() => undefined)
}
/** Resume, Refresh list or a Scan: the checks may run again (the caller starts them). */
export const releaseScan = () => {
  if (run.held) set({ held: null })
  return invoke('xtra_scan_hold', { on: false }).catch(() => undefined)
}
/** App.tsx's game poll. True when the game just closed on a scan it stopped, which the caller then resumes. */
export const scanGame = (on: boolean) => {
  const resume = run.game && !on && run.paused && !run.running && run.held === null
  if (run.game !== on) set({ game: on })
  return resume
}
/** The person stopped the checks: a focus does not start them again. */
export const scanHeld = () => run.held !== null
/** `work`, unless Pause or Cancel comes first: then it ends with an error. For parts that cannot stop midway, like a download */
export const unlessHeld = <T>(work: Promise<T>, held = scanHeld, listen = subscribe) => new Promise<T>((ok, no) => {
  const look = () => { if (held()) { off(); no(new Error('paused')) } }
  const off = listen(look)
  work.then(v => { off(); ok(v) }, e => { off(); no(e) })
  look()
})

/** The header button (ScanStatus.tsx) is the only sign of the checks: no toast. `shown` once a run has read mods for a moment. */
export function useScanProgress() {
  useEffect(() => {
    const off = listen<ScanStep>('mod-scan-progress', e => {
      // outside a run these would start one with nothing to end it, and they are not a count of the run's step
      if ((e.payload.step === 'classes' || e.payload.step === 'mods') && (!run.running || run.counting)) return
      // a mod being read means a run is on, whatever the start and end calls said
      set({ last: e.payload, read: run.read + 1, running: true, paused: false })
      showSoon()
    })
    const done = () => { clearTimeout(showTimer); showTimer = undefined; set({ shown: false, last: null, read: 0, stage: 0 }); run.pct = 0 }
    const query = listen(SCAN_QUERY, () => {
      if (run.running) void emit(SCAN_STARTED).catch(() => {})
      else if (pending) void emit(SCAN_DONE, false).catch(() => {})
    })
    window.addEventListener(SCAN_DONE, done)
    return () => {
      for (const un of [off, query]) void un.then(f => f()).catch(() => undefined)
      window.removeEventListener(SCAN_DONE, done)
    }
  }, [])
}

if (import.meta.env.DEV) {
  console.assert(modLabel('C:\\Paks\\~mods\\Cool Mod_9999999_P.bak_repak') === 'Cool Mod' && modLabel('a/b_P.pak') === 'b_P', 'mod label')
  console.assert(progressLine('x/Cyan_9999999_P.pak', 50, 200) === 'Cyan (100 of 200)' && progressLine('x/A_P.pak', 0, 200) === 'A_P (1 of 200)', 'progress line')
  // three mods on (five quick steps) and 200 off: the first pass is a sliver of the run, not five twelfths of it
  const w = [10, ...Array(5).fill(3), ...Array(5).fill(200), 20]
  console.assert(runPercent(0, w, null) === 0 && runPercent(6, w, null) < 5 && runPercent(11, w, { at: 9, total: 9 }) === 100, 'run percent by weight', runPercent(6, w, null))
  // a manual Check's mods first: their counts move nothing until the run's own first step
  const keep = run
  run = { ...run, running: true, stage: 0, weights: w, mods: 205, counting: false, pct: 0 }
  set({ last: { step: 'meshes', at: 9, total: 9, path: 'a' } })
  const before = run.pct
  scanStage(1, w, 205)
  console.assert(before === 0 && run.pct < 5, 'priority mods move nothing', before, run.pct)
  // the one read moves the bar, never to its end, and the plan after it goes on from there
  run = { ...keep, running: true, stage: 0, weights: [1], mods: 0, last: null, counting: false, from: 0, pct: 0 }
  console.assert(run.pct === 0, 'no progress before the first report')
  const seenPct = [0]
  for (let at = 1; at <= 200; at++) { set({ last: { step: 'mods', at, total: 200, path: 'a' } }); seenPct.push(run.pct) }
  console.assert(seenPct.every((p, i) => i === 0 || p > seenPct[i - 1]!) && run.pct < READ, 'one read: each mod moves the bar', run.pct)
  const readTo = run.pct
  scanPlan(w, 205)
  scanStage(0, w, 205)
  console.assert(run.pct === readTo, 'one read: the plan steps nothing back', run.pct)
  scanStage(6, w, 205)
  const midway = run.pct
  scanStage(11, w, 205, { at: 9, total: 9, path: 'a' })
  console.assert(midway > readTo && midway < 100 && run.pct === 100, 'one read: the planned steps fill the rest', midway, run.pct)
  // a scan the game stopped resumes when it closes, one the person paused does not
  run = { ...keep, running: false, paused: true, held: null, game: false }
  console.assert(!scanGame(true) && scanGame(false) && !scanGame(false), 'scanGame: resumes once when the game closes')
  run = { ...keep, running: false, paused: true, held: 'paused', game: true }
  console.assert(!scanGame(false), 'scanGame: Pause stays paused')
  run = keep
  // Pause ends a wait that cannot end by itself, and what it waited for still lands
  void (async () => {
    let held = false, landed = false
    const told = new Set<() => void>()
    const on = (l: () => void) => { told.add(l); return () => { told.delete(l) } }
    const ask = <T>(work: Promise<T>) => unlessHeld(work, () => held, on)
    const work = new Promise<void>(ok => setTimeout(() => { landed = true; ok() }, 0))
    const waited = ask(work).then(() => 'done', () => 'paused')
    held = true
    told.forEach(l => l())
    console.assert(await waited === 'paused' && !landed && told.size === 0, 'unlessHeld: Pause ends the wait')
    await work
    console.assert(landed, 'unlessHeld: the work goes on')
    console.assert(await ask(Promise.resolve(1)).catch(() => 'paused') === 'paused', 'unlessHeld: paused already')
    held = false
    console.assert(await ask(Promise.resolve(1)) === 1 && told.size === 0, 'unlessHeld: not paused')
  })()
}
