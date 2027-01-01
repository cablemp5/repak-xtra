// repakxtra: mod previews from xtra_previews.rs; one run at a time (the generator holds a lock), later requests queue behind it
import { useEffect, useRef, useState, useSyncExternalStore } from 'react'
import { convertFileSrc, invoke } from '@tauri-apps/api/core'
import { emit, listen } from '@tauri-apps/api/event'
import { blenderPreviews, onPreviewChoice } from './uiPrefs'
import { setPreviewSounds } from './emoteSound'
import { Dance, dances } from './viewer3d/Dance'
import { ListPlus, WandSparkles, X } from 'lucide-react'
import { play } from 'cuelume'
import { useAlert } from '../components/AlertHandler'
import { type Loadout, coverFills, displayName, memberName, modKey, nameKey, patchLoadout, pickCover, readLoadouts } from './loadoutStore'
import { revealOnLoad } from './motion'
import { EGG_MS, stepEgg, stepText } from './previewStages'
import { ordinal, plural } from './modName'
import { blend, forText, learn, leftText, typical } from './eta'
import { animatedUrls, coverStills, isIdle, rest } from './idlePause'
import { smallClipAway, smallCopyAway } from './thumbWorker'
import { prepareKo } from './ko/koPreview'
import { checkKoMod, knownKoMod } from './ko/openMod'
import { verdictOf } from './brokenMods'
import { APP_NAME } from './edition'
import { fixInUpdater } from './vfx/handoff'
import { KO_BEAT } from './ko/beat'
import { Rotate3DButton, Viewer3D, shows3d, use3dPossible, usePrepare3d } from './viewer3d/Rotate3D'
import { modStem } from './loadoutIdentity'
import { scanRunning } from './scanProgress'
import { inLine } from './modOpLine'

const NOTHING = 'Nothing to show for this mod: previews cover skins, meshes, textures, animations, UI icons, VFX colors, and sounds.'
const FAILED = 'The last render failed. The full error is in Logs.'
const SET_FAILED = 'The last loadout render failed. The full error is in Logs.'
const BUSY = 'Another preview generator is running (a manual run or an earlier app session).'

const revs = new Map<string, number>() // key -> bump count, so a re-rendered preview reloads
const pending = new Set<string>()       // mod keys still waiting in the current run (a loadout's set key is not one)
const outcome = new Map<string, string>() // key (mod or set) -> message from its last render
export type Covers = { covers: string[]; members: string[] | null } // members is null when the render did not record it
// Mods whose last render had nothing to show, kept across restarts: a loadout of only those counts as done, not missing
const NONE_KEY = 'repakxtra.previewNoneByRenderer'
let generatingWithBlender = false
const noneKey = (key: string, blender: boolean) => (blender ? 'blender:' : 'three:') + key
const none = new Set<string>((() => { try { return JSON.parse(localStorage.getItem(NONE_KEY) ?? '[]') as string[] } catch { return [] } })())
const markNone = (name: string, on: boolean) => {
  const key = noneKey(name, generatingWithBlender)
  if (none.has(key) === on) return
  if (on) none.add(key); else none.delete(key)
  filesVersion++
  try { localStorage.setItem(NONE_KEY, JSON.stringify([...none])) } catch { /* storage full or off: only this session knows */ }
}
/** stale: failed mods that need an update, since a game update is the likely cause; full errors are in the Logs */
type Failure = { name: string; failed: number; setFailed: boolean; stale: string[] }
const failureListeners = new Set<(f: Failure) => void>()
/** The main window (mainWindow.tsx) starts the previews. The other windows load this file too, and there it reads and hears nothing. */
export let startPreviews = () => {}
const started = new Promise<void>(resolve => { startPreviews = resolve })
const hear: typeof listen = (event, handler) => started.then(() => listen(event, handler))
/** Opens Setup at its Mod previews card (SetupPanel.tsx listens). */
export const openPreviewSetup = () => window.dispatchEvent(new CustomEvent('repakxtra-open-setup', { detail: 'previews' }))
const loadoutOf = (setKey: string) => readLoadouts().find(x => previewSetKey(x.id) === setKey)
/** a finished render shows on its card when asked for (show) or when the card had nothing else; the image, capture and text stay one click away */
const showPreviewCover = (setKey: string, show: boolean) => {
  const l = loadoutOf(setKey)
  if (l && l.cover !== 'preview' && (show || pickCover(l, coverFills(l, false)) === null)) patchLoadout(l.id, { cover: 'preview' }, false)
}
// entries belong to one revision: a read finishing after its revision changed is dropped, so old images never come back
const urls = new Map<string, { rev: number; url: string }>() // preview key -> object URL of its PNG
const urlLoads = new Map<string, { rev: number; p: Promise<string | null | undefined> }>()
// Card-sized copies (loadThumb), cached and dropped with the full ones
const thumbs = new Map<string, { rev: number; url: string }>()
const thumbLoads = new Map<string, { rev: number; p: Promise<string | null | undefined> }>()
/** Forget a key's cached image and covers (its revision changed, or it has none now). */
const dropCached = (key: string) => {
  const u = urls.get(key)
  if (u) { URL.revokeObjectURL(u.url); videoUrls.delete(u.url); loopClips.delete(u.url); boosted.delete(u.url); clipStills.delete(u.url); animatedUrls.delete(u.url); dances.delete(u.url) }
  const s = u && coverStills.get(u.url)
  if (s) { URL.revokeObjectURL(s); coverStills.delete(u.url) }
  const t = thumbs.get(key)
  if (t && t.url !== u?.url) { URL.revokeObjectURL(t.url); videoUrls.delete(t.url); loopClips.delete(t.url); boosted.delete(t.url) }
  if (t) clipStills.delete(t.url)
  thumbs.delete(key)
  thumbLoads.delete(key)
  urls.delete(key)
  urlLoads.delete(key)
}
/** a run's mods, the loadout's combined render key, a name to show, and force (render even when nothing changed) */
// quiet: ends without a summary or failure toast (a background render). redraw: a preview drawn in an older look, unseen and first to give way
type Job = { paths: string[]; set?: string; name: string; force?: boolean; show?: boolean; quiet?: boolean; redraw?: boolean }
type QueuedJob = Job & { id: string }
/** identity is the loadout render key, else the mods in any order; the name is display only, since a loadout can be renamed mid-run */
export const jobId = (j: { paths: string[]; set?: string }) => j.set ?? `mods:${JSON.stringify([...new Set(j.paths.map(nameKey))].sort())}`
const keysOf = (j: Job) => [...new Set(j.paths.map(nameKey)), ...(j.set ? [j.set] : [])]
const queue: QueuedJob[] = []
/** deletes renders of loadouts gone for good; one in Recently deleted keeps its render, so Restore brings the picture back */
const dropLoadoutPreviews = (gone: string[]) => {
  if (!gone.length) return
  invoke<number>('delete_loadout_previews', { keys: gone }).then(() => { void syncPreviewList(true) }).catch(() => undefined)
}
/** The loadout render keys among preview keys, one per loadout (its before picture and other forms fold into it). */
export const loadoutRenderKeys = (keys: string[]) => [...new Set(keys.filter(k => k.startsWith('loadout-')).map(k => k.split(/[.@]/)[0]))]
void started.then(() => window.addEventListener('repakxtra-loadouts-kept', e => {
  const keep = (e as CustomEvent<Set<string>>).detail
  invoke<string[]>('list_mod_previews')
    .then(keys => dropLoadoutPreviews(loadoutRenderKeys(keys).filter(k => !keep.has(k.slice('loadout-'.length)))))
    .catch(() => undefined)
}))
void started.then(() => window.addEventListener('repakxtra-loadouts-gone', e => dropLoadoutPreviews((e as CustomEvent<string[]>).detail.map(id => `loadout-${id}`))))
let active = false // a run was accepted and its done event has not arrived yet
let batchDone = 0  // jobs finished since the queue was last empty, for Home's "3 of 21"
// The batch's own pace, for its time left (previewLeft): when it started and how many mods its finished jobs had
let batchStart = 0, batchMods = 0, runStart = 0
// shortcut: one time per mod for every kind, the batch's own pace corrects it; upgrade to per kind if a mixed batch's estimate reads far off
const PREVIEW_MS = 20_000 // fallback until this PC has finished 3 runs: about 20 seconds per mod
const perMod = () => typical('preview') ?? PREVIEW_MS
type SetResult = 'ok' | 'none' | 'failed' | undefined
let run = { id: '', total: 0, made: 0, none: 0, failed: 0, stopping: false, summary: '', set: undefined as string | undefined, name: '', setResult: undefined as SetResult, busy: '',
  show: false, step: undefined as string | undefined, quiet: false, redraw: false }
let runPaths = new Map<string, string>() // the run's mods by preview key, for the failure toast
let version = 0      // anything changed, a render's step too
let filesVersion = 0 // what the saved previews show changed
let places: Map<string, number> | null = null // each queued job's place in line, counted once per change
const listeners = new Set<() => void>()
const notify = () => { version++; places = null; listeners.forEach(l => l()); saveLeft() }
const placeOf = (id: string) => (places ??= new Map(queue.map((q, i) => [q.id, i + 1]))).get(id)
const subscribe = (l: () => void) => { listeners.add(l); return () => listeners.delete(l) }

/** reads which previews exist; drops the @2 images a run deleted, since nothing else reports them gone */
let listed = false // the saved previews are known: until then a card with none shows a skeleton, not "No preview yet"
export const previewsListed = () => listed
type Engine = 'three' | 'blender'
type PreviewFiles = {
  dir: string
  files: Record<string, [string, number, (string | null)?, (Engine | null)?]>
  effects?: Record<string, [string, number]>
  covers: Record<string, Covers>
  anim?: Record<string, string[]>
  audio?: Record<string, [string, string[]]>
  stale?: string[] // Three.js previews drawn in an older look (xtra_previews.rs stale_previews)
}
let catalog: PreviewFiles = { dir: '', files: {}, covers: {} }
let catalogText = ''
let olderLook = new Set<string>()
let listing = 0
let reading: Promise<void> | null = null
let nextRead: Promise<void> | null = null
export const previewEngine = (key: string) => catalog.files[key]?.[3]
/** One read at a time, and all who ask during it share the next. `moved`: what a read under way finds is out of date, never shown. */
function syncPreviewList(moved = false): Promise<void> {
  if (moved) listing++
  if (!reading) return reading = readPreviewList().finally(() => { reading = null })
  return nextRead ??= reading.then(() => { nextRead = null; return syncPreviewList() })
}
async function readPreviewList() {
  const mine = listing
  try {
    const next = await invoke<PreviewFiles>('list_preview_files', { blender: blenderPreviews() })
    if (mine !== listing || !next?.files) return
    const text = JSON.stringify(next), before = lastRev
    const wasRevs = revs.size
    for (const k of revs.keys()) {
      if (!Object.prototype.hasOwnProperty.call(next.files, k)) { revs.delete(k); dropCached(k) }
    }
    for (const [k, file] of Object.entries(next.files)) {
      const prev = catalog.files[k]
      const prevFx = catalog.effects?.[k]
      const nextFx = next.effects?.[k]
      const fxChanged = Boolean(prevFx) !== Boolean(nextFx) || (prevFx && nextFx && (prevFx[0] !== nextFx[0] || prevFx[1] !== nextFx[1]))
      if (!revs.has(k) || !prev || file.some((part, i) => prev[i] !== part) || fxChanged || next.dir !== catalog.dir) {
        dropCached(k)
        revs.set(k, ++lastRev)
      }
    }
    if (text !== catalogText || lastRev !== before || revs.size !== wasRevs) filesVersion++
    catalogText = text
    catalog = next
    olderLook = new Set(next.stale)
    setPreviewSounds(next.anim, next.audio)
  } catch (error) {
    console.warn('Could not read saved previews', error)
  } finally {
    if (mine === listing) { if (!listed) filesVersion++; listed = true; notify(); if (!nextRead) nextRedraw() }
  }
}
void started.then(() => {
  onPreviewChoice(() => { filesVersion++; void syncPreviewList(true) })
  void syncPreviewList()
})
/** Refreshes the in-memory preview cache after a Special (!) rename moved files on disk. */
export const refreshPreviewsAfterRename = (oldKey: string, newKey: string) => refreshPreviewsAfterRenames([[oldKey, newKey]])
/** The same for many keys at once: one look at the previews folder, one re-render. */
const refreshPreviewsAfterRenames = (pairs: [string, string][]) => {
  const moved = pairs.filter(([from, to]) => from && to && from !== to)
  if (!moved.length) return
  const ko = moved.filter(([from]) => koKeys.has(from)) // a KO preview stays one under its new key
  if (ko.length) { ko.forEach(([from, to]) => { koKeys.delete(from); koKeys.add(to) }); localStorage.setItem(KO_KEYS, JSON.stringify([...koKeys])) }
  for (const base of moved.flat()) {
    revs.delete(base)
    dropCached(base)
    for (let n = 2; n <= 8; n++) { const fk = `${base}@${n}`; revs.delete(fk); dropCached(fk) }
  }
  void syncPreviewList(true)
}
// a scan moved the previews of mods renamed outside the app (spaces to "_", xtra_respace.rs) to their new names
hear<[string, string][]>('repakxtra-previews-relinked', e => refreshPreviewsAfterRenames(e.payload)).catch(() => undefined)
/** A character's other forms (Magik's Darkchylde, Hulk's other two), or an animation mod's other emotes: <key>@2, <key>@3 beside <key>. */
export const formKeys = (key: string) => [2, 3, 4, 5, 6, 7, 8].map(n => `${key}@${n}`).filter(k => revs.has(k))
// No generator on this PC (a friend's copy without the preview kit): Generate buttons stay hidden, existing previews still show
let available = false
/** Asks the backend again (after the preview kit was installed or removed in Setup). */
export const refreshPreviewsAvailable = () => invoke<boolean>('previews_available').then(v => { available = v; notify() }).catch(() => undefined)
const firstLook = started.then(refreshPreviewsAvailable)
export const usePreviewsAvailable = () => useSyncExternalStore(subscribe, () => available)
let warmedAt = -Infinity
/** Starts the preview reader ahead of a likely Generate (its control in view or pointed at, an install that will get a
 *  preview, the app's launch), so the first export skips most of the game's 2 to 3 s mount. At most every 20 s, quiet. */
export const warmPreviews = () => {
  if (!available || active || performance.now() - warmedAt < 20_000) return
  warmedAt = performance.now()
  void invoke('warm_preview_reader', { blender: blenderPreviews() }).catch(() => undefined)
}
/** warmPreviews for one mod's Generate: a KO prompt is recorded in the app, so it readies only the KO converter, and the
 *  kit's reader never takes the CPU from the click */
export const warmPreviewFor = (path: string) => {
  if (!available) return
  const known = knownKoMod(path)
  void (known === undefined ? checkKoMod(path) : Promise.resolve(known)).then(ko => ko ? invoke('xtra_ko_ready') : warmPreviews()).catch(() => undefined)
}
/** A dance's shaders compile while its clips export. A still's only at idle: during its export they cost what they saved. */
const warmDraw = (stage: string) => {
  if (generatingWithBlender || (stage !== 'read' && stage !== 'clips')) return
  if (stage === 'read') void import('./ko/encodeClip').then(m => m.encoderSupported(m.GLOW)).catch(() => undefined)
  void import('./viewer3d/gpuWarm').then(m => {
    m.recordDraw(stage === 'clips' ? 'dance' : 'still')
    if (stage === 'clips' && !gameOn) void m.warmPipelines('dance')
  }).catch(() => undefined)
}
let gameOn = false
/** The game gets the graphics memory of the shaders kept ready (App.tsx's game check): the next draw makes them again. */
export const previewsGame = (running: boolean) => {
  if (running && !gameOn) void import('./viewer3d/gpuWarm').then(m => m.dropWarm()).catch(() => undefined)
  gameOn = running
  rest.game(running)
}
/** Heavier work the idle warm-up gives way to: the game, a preview run, a scan, or an install or update in line. */
const busyForWarm = () => gameOn || active || scanRunning() || inLine() > 0
/** Once the app is idle after launch recent shaders compile and the reader started at launch is kept, so an early Generate skips both. */
const warmWhenIdle = () => {
  // oxlint-disable-next-line no-restricted-properties -- a real delay: busy has three sources with no shared end event, checked again shortly
  if (busyForWarm()) { window.setTimeout(warmWhenIdle, IDLE_RETRY_MS); return }
  warmPreviews()
  if (blenderPreviews()) return
  void import('./viewer3d/draw').catch(() => undefined) // three and the scene code load now, not at the first draw
  void import('./viewer3d/gpuWarm').then(m => m.warmPipelines(undefined, busyForWarm)).catch(() => undefined)
}
const IDLE_WARM_MS = 3000, IDLE_RETRY_MS = 2000
let idleArmed = false
/** The main window (App.tsx), once, when this PC can make previews: the reader starts at launch, beside the mod scan (a
 *  Generate during the scan waited 2 s on the game's mount, the scan takes about 0.6 s longer), and the shaders once idle. */
export const warmPreviewsWhenIdle = () => {
  if (idleArmed) return
  idleArmed = true
  // oxlint-disable-next-line no-restricted-properties -- a real delay: the window's own start-up work goes first
  void firstLook.then(() => { if (available) { warmPreviews(); window.setTimeout(warmWhenIdle, IDLE_WARM_MS) } })
}
let lastRev = 0 // one counter for every key, so a key deleted and rendered again never gets back a revision it had
hear<string>('mod-preview-draw', async ({ payload: key }) => {
  if (!/^draw-[a-f0-9]{32}$/.test(key)) return
  const event = 'preview-drawn-' + key.slice(5)
  try {
    const { drawPoster } = await import('./viewer3d/draw')
    await emit(event, await drawPoster('draw:' + key, false, batch => emit(event, batch), keepDrawnCopy))
    void import('./viewer3d/gpuWarm').then(m => m.savePipelines()).catch(() => undefined)
  } catch (error) {
    await emit(event, { error: 'Three.js could not draw the preview. ' + String(error).slice(0, 300) })
  }
}).catch(error => console.error('Preview renderer unavailable', error))

hear<string>('mod-preview-ready', e => {
  // The catalog owns the filename, tracks and revision. Refresh them together.
  void syncPreviewList()
  outcome.delete(e.payload)
  markNone(e.payload, false)
  // The loadout's own render is done: its card shows it now, not after the mods it does not cover render one by one
  if (active && e.payload === run.set) { run.setResult = 'ok'; if (!run.stopping) showPreviewCover(run.set, run.show) }
  if (active && pending.delete(e.payload)) run.made++
  notify()
}).catch(() => undefined)
hear<string>('mod-preview-stage', e => { // what the generator is doing now (previewStages.ts)
  if (!active || run.step === e.payload) return
  warmDraw(e.payload)
  run.step = e.payload
  notify()
}).catch(() => undefined)
hear<string>('mod-preview-in', e => { // shown in the loadout's combined render instead of its own
  outcome.delete(e.payload)
  if (active && pending.delete(e.payload)) run.made++
  notify()
}).catch(() => undefined)
hear<string>('mod-preview-none', e => {
  void syncPreviewList()
  if (e.payload.startsWith(previewSetKey(''))) { // a loadout render with nothing to combine: its mods render one by one
    if (active && e.payload === run.set) run.setResult = 'none'
    outcome.delete(e.payload)
  } else {
    outcome.set(e.payload, NOTHING)
    markNone(e.payload, true)
    if (active && pending.delete(e.payload)) run.none++
  }
  notify()
}).catch(() => undefined)
hear<string>('mod-preview-failed', e => { // its last good preview stays
  if (!active || run.redraw) return
  if (e.payload === run.set) {
    run.setResult = 'failed'
    outcome.set(e.payload, SET_FAILED)
  } else {
    outcome.set(e.payload, FAILED)
    if (pending.delete(e.payload)) run.failed++
  }
  notify()
}).catch(() => undefined)
// a mod the generator could not read (encrypted with another key): the window that started the run says so
const warnListeners = new Set<(key: string) => void>()
hear<string>('mod-preview-warn', e => { if (active && !run.quiet) warnListeners.forEach(l => l(e.payload)) }).catch(() => undefined)
hear('mod-previews-busy', () => { // the generator refused: another one holds its lock. Nothing starts until done
  if (!active || run.redraw) return
  leftPending = unfinished()
  if (resuming) { active = false; launched = false; pending.clear(); queue.length = 0; retryLater(); return } // the last session's generator, still ending
  run.busy = BUSY
  for (const k of [...pending, ...(run.set ? [run.set] : []), ...queue.flatMap(keysOf)]) outcome.set(k, BUSY)
  pending.clear()
  queue.length = 0
  notify()
}).catch(() => undefined)
// a done counts only for a run the backend took from us; an earlier run's done would end ours as failed
let launched = false
// a done that arrives before the backend's yes is kept and taken then, or the queue sticks
let asking = false
let earlyDone: boolean | null = null
hear<boolean>('mod-previews-done', e => { if (launched) finish(e.payload); else if (asking) earlyDone = e.payload }).catch(() => undefined)
/** A run's end: the kit's done event, or the KO renderer's when the kit had nothing to do (ok: it ran through). */
function finish(ok: boolean) {
  if (!active) return // a window that did not start this run (Asset Explorer, VFX Updater) stays quiet
  active = false
  launched = false
  runsEnded++
  if (run.redraw) { // no sound, summary, or pace. One that gave way to a click redraws later, a failed one keeps its old preview
    pending.clear()
    if (run.stopping && current) { redrawTried.delete(current.id); redrawWanted.unshift(current) }
    run = { ...run, stopping: false }
    return settle()
  }
  if (!run.busy) resuming = false // a picked-up batch is under way: later refusals are ordinary ones again
  const left = pending.size
  pending.forEach(k => outcome.set(k, run.stopping ? 'Stopped before this mod.' : FAILED))
  pending.clear()
  if (run.set && run.setResult === undefined && !run.busy) { // the run ended without a word on the loadout render
    if (run.stopping) outcome.set(run.set, 'Stopped before the loadout render.')
    else { run.setResult = 'failed'; outcome.set(run.set, SET_FAILED) }
  }
  const failed = run.failed + (run.stopping ? 0 : left)
  const parts = [`${run.made} made`, run.none && `${run.none} with nothing to show`, failed && `${failed} failed`,
    run.stopping && left && `${left} skipped`, run.setResult === 'failed' && '1 loadout render failed']
  // Stopped before anything was made is a stop, not a failure
  const stoppedEarly = run.stopping && !run.made && !run.none && !run.failed
  const summary = run.quiet ? '' : run.busy || (stoppedEarly ? 'Stopped' : ok || run.made || run.none || run.failed ? parts.filter(Boolean).join(' · ') : FAILED)
  const stopped = run.stopping
  run = { ...run, stopping: false, summary }
  // Previews made for a loadout become what its card shows when asked for (not on Stop: the user ended it)
  if (run.set && !stopped && (run.setResult === 'ok' || run.made > 0)) showPreviewCover(run.set, run.show)
  if (!run.quiet && !run.busy && (failed || run.setResult === 'failed')) {
    const stale = [...runPaths].filter(([k]) => run.setResult === 'failed' || outcome.get(k) === FAILED).map(([, p]) => p).filter(p => {
      const verdict = verdictOf(p)
      return verdict?.kind === 'vfx' && !verdict.usmapWait
    })
    failureListeners.forEach(f => f({ name: run.name, failed, setFailed: run.setResult === 'failed', stale }))
  }
  if (!run.quiet) play(run.busy ? 'warning' : stoppedEarly ? 'close' : run.made && !failed && run.setResult !== 'failed' ? 'ready' : run.made ? 'warning' : 'error')
  // a run that went through teaches this PC's time per mod (KO prompts and unchanged mods take no time: they count too)
  if (ok && !stopped && !run.busy && run.total > 0 && run.made + run.none > 0) { const ms = (Date.now() - runStart) / run.total; if (ms >= 2000) learn('preview', ms) } // under 2 s a mod: kept unchanged, not rendered
  if (!run.busy && !run.quiet) { batchDone++; batchMods += run.total }
  settle()
}
/** After a run: the saved previews read again (a redraw waits for them) and the next queued job. */
function settle() {
  notify()
  syncPreviewList()
  startNext()
  if (!active) { batchDone = 0; batchMods = 0; batchStart = 0; void import('./viewer3d/draw').then(m => m.disposePosterRenderer()).catch(() => undefined) }
}

/** Renders again when the saved previews change, never for a run's steps or its queue. */
export const usePreviewVersion = () => useSyncExternalStore(subscribe, () => filesVersion)
const useRunVersion = () => useSyncExternalStore(subscribe, () => version)
let runsEnded = 0 // the kit writes what it found of each mod by the end of its run
/** Changes when Rotate in 3D's answer for these previews can: one was made or found empty, or a run ended. Never for a run's steps. */
const viewerRev = (keys: string[]) => `${runsEnded}|${keys.map(k => revs.get(k) ?? (none.has(noneKey(k, generatingWithBlender)) ? '-' : '')).join()}`
export const useViewerRev = (keys: string[]) => useSyncExternalStore(subscribe, () => viewerRev(keys))
export const hasPreview = (key: string) => revs.has(key)
// Mods the KO renderer makes previews for: the kit never sees them, so a loadout's combined render was not made for them
const KO_KEYS = 'repakxtra.koPreviews'
const koKeys = new Set<string>((() => { try { return JSON.parse(localStorage.getItem(KO_KEYS) || '[]') } catch { return [] } })())
export const isKoPreview = (key: string) => koKeys.has(key)
/** Key of a loadout's combined character render. */
export const previewSetKey = (loadoutId: string) => `loadout-${loadoutId}`
/** a loadout has previews when its combined render or any mod's own exists; VFX, UI or sound-only loadouts never get a combined render */
export const loadoutHasPreview = (l: { id: string; on: string[] }) => {
  const set = previewSetKey(l.id)
  const covered = new Set(hasPreview(set) ? catalog.covers[set]?.covers : [])
  const keys = [set, ...l.on.flatMap(namesOf).filter(k => !covered.has(k))].filter(hasPreview)
  const engine = blenderPreviews() ? 'blender' : 'three'
  return keys.length ? keys.every(k => isKoPreview(k) || previewEngine(k) === engine) : noPreviewPossible(l)
}
/** A loadout's previews exist: its combined render, or any of its mods' own. */
export const previewMade = (l: { id: string; on: string[] }) => hasPreview(previewSetKey(l.id)) || l.on.some(k => namesOf(k).some(hasPreview))
/** What a loadout's card shows (loadoutStore.ts pickCover), with its previews as they are now. */
export const coverOf = (l: Loadout) => pickCover(l, coverFills(l, previewMade(l)))
/** Every mod of the loadout rendered with nothing to show (sounds, unknown types): there is no preview to make. */
export const noPreviewPossible = (l: { on: string[] }) => l.on.length > 0 && l.on.every(k => namesOf(k).some(n => none.has(noneKey(n, blenderPreviews()))))
/** The preview names a loadout member may be cached under (previews are by file name, which keeps a priority-zero "!"). */
const namesOf = (k: string) => { const n = memberName(k); return n.startsWith('!') ? [n] : [n, `!${n}`] }
/** a loadout's combined render, with the mods it shows and was rendered for; undefined until read, once per revision */
export function useCovers(setKey: string, visible = true): Covers | undefined {
  usePreviewVersion()
  return visible && hasPreview(setKey) ? catalog.covers[setKey] : undefined
}

const fileOf = async (key: string) => {
  const list = catalog
  const f = list.files[key]
  if (!f) return null
  const fx = list.effects?.[key]
  return {
    url: `${convertFileSrc(list.dir + '\\' + f[0])}?t=${f[1]}`,
    name: f[0],
    dance: f[2],
    effectsUrl: fx ? `${convertFileSrc(list.dir + '\\' + fx[0])}?t=${fx[1]}` : undefined,
  }
}
const videoUrls = new Set<string>()
// boosted: the preview boost is drawn into the copy, so the card needs no CSS filter (theme.css pv-kit), one less surface per card
const loopClips = new Set<string>()
const boosted = new Set<string>()
/** theme.css .pv-kit's --pv-boost: keep the two the same. */
const BOOST = 'contrast(1.05) saturate(1.1)'
/** This preview URL is a card's looping video of an animated preview: it plays in a plain looping video. */
export const isLoopClip = (url: string | null | undefined) => Boolean(url && loopClips.has(url))
const clipStills = new Map<string, string>()
/** the still under a card's looping video, shown alone while the video is out of rendering (idlePause.ts) */
export const clipStill = (url: string | null | undefined) => (url ? clipStills.get(url) : undefined)
/** This preview URL already has the preview boost drawn in: its picture takes no pv-kit class. */
export const isBoosted = (url: string | null | undefined) => Boolean(url && boosted.has(url))
/** The preview at this URL is a video (a KO prompt mod's): it plays in a BeatVideo, not an img. */
export const isVideoPreview = (url: string | null | undefined) => Boolean(url && videoUrls.has(url))

/** plays on the next beat of one shared clock, so every such card shows the same frame; a shorter recording rests on its last frame */
export function BeatVideo({ src, beat, card }: { src: string; beat: number; card?: boolean }) {
  const ref = useRef<HTMLVideoElement>(null)
  useEffect(() => {
    const v = ref.current
    if (!v) return
    let t: number | undefined
    let visible = false
    const active = () => visible && !isIdle() // idlePause.ts: also paused while another window has focus
    const next = () => {
      clearTimeout(t)
      if (active()) t = window.setTimeout(() => { v.currentTime = 0; v.play().catch(() => undefined) }, beat * 1000 - (Date.now() % (beat * 1000)))
    }
    // a card that appears mid-beat joins at the clock's point instead of waiting for the next one
    const join = () => {
      clearTimeout(t)
      if (!active()) { v.pause(); return }
      // a card's video is not rendered, and paused it holds no frame (it stays at HAVE_METADATA): its length is enough to join
      if (v.readyState < (card ? HTMLMediaElement.HAVE_METADATA : HTMLMediaElement.HAVE_CURRENT_DATA)) return
      const at = (Date.now() % (beat * 1000)) / 1000
      if (at < v.duration - 0.1) { v.currentTime = at; v.play().catch(() => undefined) } else next()
    }
    const observer = new IntersectionObserver(entries => {
      const nextVisible = entries.some(e => e.isIntersecting)
      if (nextVisible !== visible) { visible = nextVisible; join() }
    })
    observer.observe(card ? v.previousElementSibling ?? v : v) // a card's video is never rendered and has no box: its canvas
    v.addEventListener('ended', next)
    v.addEventListener(card ? 'loadedmetadata' : 'loadeddata', join)
    document.addEventListener('visibilitychange', join)
    window.addEventListener('blur', join)
    window.addEventListener('focus', join)
    return () => { clearTimeout(t); observer.disconnect(); v.pause(); v.removeEventListener('ended', next); v.removeEventListener(card ? 'loadedmetadata' : 'loadeddata', join); document.removeEventListener('visibilitychange', join); window.removeEventListener('blur', join); window.removeEventListener('focus', join) }
  }, [src, beat, card])
  // `card`: on a loadout card the frames are drawn onto a canvas and the video is not rendered (idlePause.ts, as LoopClip)
  const video = <video ref={ref} src={src} muted playsInline preload="auto" crossOrigin="anonymous" data-poster={card ? '' : undefined} />
  return card ? <span className="lo-clip-box"><canvas className="lo-clip" aria-hidden="true" />{video}</span> : video
}


const had = new Set<string>() // keys that have shown a picture: their next one is a replacement
const decodedUrls = new Set<string>()
/** The picture at this URL decoded, so an image given it shows in its first frame. */
async function decode(url: string) {
  if (decodedUrls.has(url)) return
  const img = new Image()
  img.src = url
  await img.decode().catch(() => undefined)
  decodedUrls.add(url)
}
/** a preview's object URL at this revision, read once however many cards ask; undefined when the revision changed before it finished */
function loadUrl(key: string, rev: number): Promise<string | null | undefined> {
  const c = urls.get(key)
  if (c?.rev === rev) return Promise.resolve(c.url)
  const f = urlLoads.get(key)
  if (f?.rev === rev) return f.p
  const p: Promise<string | null | undefined> = fileOf(key).then(async file => {
    const stale = () => urlLoads.get(key)?.p !== p || revs.get(key) !== rev
    if (stale()) return undefined // dropped unused
    if (!file) { urlLoads.delete(key); return null }
    const { url: stillUrl, name, effectsUrl } = file
    const url = effectsUrl ?? stillUrl
    if (effectsUrl) {
      videoUrls.add(effectsUrl)
      loopClips.add(effectsUrl)
      if (!isKoPreview(key)) boosted.add(effectsUrl)
      clipStills.set(effectsUrl, stillUrl)
    } else if (name.endsWith('.webm')) {
      videoUrls.add(url) // a KO prompt mod's recording
    }
    if (file.dance) dances.set(url, file.dance)
    else if (!effectsUrl && name.endsWith('.webp')) animatedUrls.add(url) // idlePause.ts shows it still while the window is in the background
    // a picture made again is decoded first, so it takes the old one's place in the same frame instead of blanking the card
    if (had.has(key) && !effectsUrl && !name.endsWith('.webm')) { await decode(url); if (stale()) return undefined }
    urlLoads.delete(key)
    had.add(key)
    urls.set(key, { rev, url })
    return url
  }, () => {
    if (urlLoads.get(key)?.p !== p) return undefined
    urlLoads.delete(key)
    return null
  })
  urlLoads.set(key, { rev, p })
  return p
}
/** a looping clip kept in Cache storage under the picture's SHA-1, width and boost, so a re-made preview never gets an old clip */
const CLIPS = 'repakxtra-clips-3' // Material clips have a separate key so ordinary cards keep their cached copies.
for (const old of ['repakxtra-clips-1', 'repakxtra-clips-2']) void globalThis.caches?.delete(old).catch(() => undefined) // the 60 a second ones: never read again
const CLIPS_MOST = 300 // past this many, the 50 kept longest ago go
const STILLS_MOST = 600 // still thumbnails are tiny (~15-30 KB each), keep more so large libraries stay hot
/** card width in 32 px steps, max 400: wider decoded pixels nobody sees. shortcut: read when made, a zoom keeps old clips until next launch */
const clipWidth = () => {
  const card = document.querySelector('.lo-card-image')?.clientWidth ?? 0
  return card ? Math.min(THUMB_W, Math.ceil(card * devicePixelRatio / 32) * 32) : THUMB_W
}
/** a WebP's first 21 bytes (its kind and animation flag), read by range so a large file is not read whole */
async function headOf(url: string) {
  const bytes = new Uint8Array(await (await fetch(url, { headers: { Range: 'bytes=0-20' } })).arrayBuffer())
  return bytes.subarray(0, 21)
}
async function fingerprint(blob: Blob) {
  const sha = new Uint8Array(await crypto.subtle.digest('SHA-1', await blob.arrayBuffer()))
  return [...sha].map(x => x.toString(16).padStart(2, '0')).join('')
}
async function keptCopy(hash: string | undefined, width: number, boost: string, make: () => Promise<Blob | null>, still = false): Promise<Blob | null> {
  let cache: Cache | undefined, name = ''
  try {
    if (!hash) return make()
    name = `/clip/${hash}-${width}-${encodeURIComponent(boost)}`
    cache = await caches.open(still ? 'repakxtra-stills-1' : CLIPS)
    const hit = await cache.match(name)
    if (hit) return await hit.blob()
  } catch { cache = undefined }
  const clip = await make()
  if (clip && cache) {
    const c = cache
    const limit = still ? STILLS_MOST : CLIPS_MOST
    void c.put(name, new Response(clip, { headers: { 'content-type': clip.type || (still ? 'image/webp' : 'video/webm') } }))
      .then(() => c.keys()).then(keys => { if (keys.length > limit) return Promise.all(keys.slice(0, 50).map(k => c.delete(k))) })
      .catch(() => undefined)
  }
  return clip
}

/** the card copy's width: cards show a 640 px render under 200 px, and drawn pictures stay decoded at full size */
const THUMB_W = 400
/** Card copies of drawn posters by the PNG's SHA-1, made while the generator saves and publishes it. */
const drawnCopies = new Map<string, Promise<Blob | null>>()
function keepDrawnCopy(png: Uint8Array<ArrayBuffer>) {
  const copy = smallCopyAway(new Blob([png], { type: 'image/png' }), THUMB_W, false, BOOST).catch(() => null)
  void fingerprint(new Blob([png])).then(sha => {
    drawnCopies.set(sha, copy)
    for (const old of drawnCopies.keys()) if (drawnCopies.size > 4) drawnCopies.delete(old)
  })
}
const takeDrawnCopy = (sha: string) => {
  const copy = drawnCopies.get(sha)
  drawnCopies.delete(sha)
  return copy
}
/** a card-sized copy made once from the full picture, which is decoded only for that moment; the full URL when it is a video or the copy fails */
function loadThumb(key: string, rev: number): Promise<string | null | undefined> {
  const c = thumbs.get(key)
  if (c?.rev === rev) return Promise.resolve(c.url)
  const f = thumbLoads.get(key)
  if (f?.rev === rev) return f.p
  const again = had.has(key) // a replacement: its card-sized copy is decoded before it is handed over too
  const p: Promise<string | null | undefined> = loadUrl(key, rev).then(async full => {
    if (!full || videoUrls.has(full) || dances.has(full)) {
      if (thumbLoads.get(key)?.p !== p || revs.get(key) !== rev) return undefined
      thumbLoads.delete(key)
      if (full) thumbs.set(key, { rev, url: full })
      return full
    }
    let url = full
    try {
      const entry = typeof catalog !== 'undefined' ? catalog.files[key] : undefined
      const boost = isKoPreview(key) ? '' : BOOST // a kit render: the boost its picture gets is drawn into the copy
      // Still PNGs: look up persisted card-sized thumbnail by [relativePath, mtime] before fetching the full PNG.
      if (entry && !entry[0].endsWith('.webp')) {
        const stillKey = `still-${encodeURIComponent(entry[0])}-${entry[1]}`
        const small = await keptCopy(stillKey, THUMB_W, boost, async () => {
          const blob = await (await fetch(full)).blob()
          const drawn = boost === BOOST ? await takeDrawnCopy(await fingerprint(blob)) : undefined
          return drawn ?? smallCopyAway(blob, THUMB_W, false, boost)
        }, true)
        if (small) {
          const copy = URL.createObjectURL(small)
          url = copy
          if (boost) boosted.add(copy)
        }
      } else {
        const head = await headOf(full)
        // an animated WebP would freeze as its first-frame copy, so the full one plays and its first-frame copy holds while the grid scrolls
        const animated = new TextDecoder().decode(head.subarray(12, 16)) === 'VP8X' && (head[20] & 0x02) !== 0
        const effects = animated && previewEngine(key) === 'three' && !isKoPreview(key)
        let read: Promise<Blob> | undefined
        const whole = () => read ??= fetch(full).then(r => r.blob())
        // kept copies are found by file and revision, so a launch with them reads no whole animation (an old effect one is 300 MB)
        const hash = animated && entry ? `${encodeURIComponent(entry[0])}-${entry[1]}` : animated ? await fingerprint(await whole()).catch(() => undefined) : undefined
        // Play the same source as the detail page while a long effect is converted (never while a kept clip is read: it costs seconds to show).
        const showFull = () => { if (thumbLoads.get(key)?.p === p && revs.get(key) === rev) { thumbs.set(key, { rev, url: full }); notify() } }
        const width = animated ? clipWidth() : 0
        const clipHash = effects && hash ? `effects60-${hash}` : hash
        let converting!: () => void
        const missed = new Promise<undefined>(r => { converting = () => r(undefined) })
        const clip = animated ? keptCopy(clipHash, width, boost, async () => { if (effects) { showFull(); converting() } return smallClipAway(await whole(), width, boost, effects) }).catch(() => null) : null
        const clipUrl = (made: Blob) => {
          const u = URL.createObjectURL(made)
          videoUrls.add(u); loopClips.add(u); if (boost) boosted.add(u)
          const still = coverStills.get(full)
          if (still) clipStills.set(u, still)
          return u
        }
        const make = async () => smallCopyAway(await whole(), THUMB_W, animated, animated ? '' : boost)
        const small = animated ? await keptCopy(hash, THUMB_W, '', make, true) : await make()
        if (small) {
          const copy = URL.createObjectURL(small)
          if (!animated) { url = copy; if (boost) boosted.add(copy) }
          else if (urls.get(key)?.url === full) {
            coverStills.set(full, copy)
            if (!effects) url = copy
            void decode(copy)
          }
          else URL.revokeObjectURL(copy) // the preview changed meanwhile
        }
        // a kept effect clip is the card's first picture: the full animation never mounts for it
        if (effects && clip) { const made = await Promise.race([clip, missed]); if (made) url = clipUrl(made) }
        // an animated one also gets a card-sized looping video, kept between launches: making them all took 15 s of each launch
        if (clip && !loopClips.has(url)) void p.then(ready => ready ? clip : undefined).then(clip => {
          if (clip === undefined) return
          if (thumbs.get(key)?.url !== url || revs.get(key) !== rev) return
          if (!clip) { thumbs.set(key, { rev, url: full }); notify(); return }
          thumbs.set(key, { rev, url: clipUrl(clip) })
          notify()
        }, () => undefined)
      }
    } catch { /* the full picture then */ }
    if (again && !videoUrls.has(url)) await decode(url)
    if (thumbLoads.get(key)?.p !== p || revs.get(key) !== rev) { if (url !== full) { URL.revokeObjectURL(url); boosted.delete(url); videoUrls.delete(url); loopClips.delete(url) } return undefined }
    thumbLoads.delete(key)
    thumbs.set(key, { rev, url })
    return url
  })
  thumbLoads.set(key, { rev, p })
  return p
}
/** The cached URL of a preview at its current revision, if it has been read (`thumb`: its card-sized copy). */
export const cachedPreviewUrl = (key: string | undefined, thumb = false) => {
  const rev = key !== undefined ? revs.get(key) : undefined
  const c = key !== undefined ? (thumb ? thumbs : urls).get(key) : undefined
  return rev !== undefined && c?.rev === rev ? c.url : null
}

/** Whether this URL's picture is already decoded: its image can show at once, without the blur-in. */
export const isDecoded = (url: string | null | undefined) => Boolean(url && decodedUrls.has(url))
/** A preview read and its picture decoded, so a carousel turns onto an image that is already there (no blank frame). */
export async function readyPreview(key: string | undefined, thumb = false): Promise<void> {
  const rev = key !== undefined ? revs.get(key) : undefined
  if (key === undefined || rev === undefined) return
  const url = await (thumb ? loadThumb : loadUrl)(key, rev)
  if (url && !videoUrls.has(url)) await decode(url)
}

/** object URL of the mod's preview, null while none exists; shared, so unmounting never revokes it */
export function usePreviewUrl(key: string | undefined, thumb = false) {
  useSyncExternalStore(subscribe, () => key === undefined ? '' : `${revs.get(key)}|${cachedPreviewUrl(key, thumb)}`)
  const rev = key !== undefined ? revs.get(key) : undefined
  const cached = cachedPreviewUrl(key, thumb)
  const [shown, setShown] = useState<{ key?: string; rev?: number; url: string | null }>({ key, rev, url: cached })
  useEffect(() => {
    if (key === undefined || rev === undefined) { setShown({ key, url: null }); return }
    let live = true
    ;(thumb ? loadThumb : loadUrl)(key, rev).then(url => { if (live && url !== undefined) setShown({ key, rev, url }) })
    return () => { live = false }
  }, [key, rev, thumb])
  const keep = shown.url && !shown.url.startsWith('blob:') && !catalog.files[key ?? '']?.[2] && !/\.webm\?/i.test(shown.url)
  return cached ?? (shown.key === key && rev !== undefined && (rev === shown.rev || keep) ? shown.url : null)
}

// Only the main window owns the journal. An interrupted job repeats, but finished jobs stay finished.
const LEFT_KEY = 'repakxtra.previewQueue'
type Left = { jobs: Job[]; done: number }
let current: QueuedJob | null = null
let leftArmed = false
let leftSaved: string | undefined
let leftSeen: unknown[] = []
let leftPending: Left | null = null
// a generator left running by the closed session refuses starts: retry every few seconds, since fast retries fail the whole batch
let resuming = false
let retryAt = 0
let tries = 0
const RETRY_MS = 4000
const TRIES = 30 // two minutes, then it waits for the next start of the app
let gaveUp = false // the last try was refused: the batch stays saved for the next start of the app, nothing tries this session
function retryLater() {
  if (++tries >= TRIES) { resuming = false; gaveUp = true; return }
  retryAt = Date.now() + RETRY_MS
  setTimeout(notify, RETRY_MS + 50)
  notify()
}
function readLeft(text: string | null): Left | null {
  try {
    const value = JSON.parse(text ?? 'null')
    if (!value || !Number.isSafeInteger(value.done) || value.done < 0 || !Array.isArray(value.jobs) || !value.jobs.length) return null
    if (!value.jobs.every((j: Job) => j && Array.isArray(j.paths) && j.paths.length > 0 && j.paths.every(p => typeof p === 'string' && p.length > 0)
      && typeof j.name === 'string' && (j.set === undefined || typeof j.set === 'string')
      && [j.force, j.show, j.quiet].every(v => v === undefined || typeof v === 'boolean'))) return null
    return value
  } catch { return null }
}
function unfinished(): Left {
  return { jobs: (active && current && !run.stopping ? [current, ...queue] : [...queue])
    .filter(j => !j.quiet).map(({ paths, set, name, force, show }) => ({ paths, set, name, force, show })), done: batchDone }
}
function saveLeft() {
  if (!leftArmed) return
  // a queued job is never edited in place: the same ones in the same order are saved already
  const seen = [leftPending, active && !run.stopping && current, batchDone, ...queue]
  if (seen.length === leftSeen.length && seen.every((x, i) => x === leftSeen[i])) return
  const left = leftPending ?? unfinished()
  const text = left.jobs.length ? JSON.stringify(left) : ''
  try {
    if (text !== leftSaved) { if (text) localStorage.setItem(LEFT_KEY, text); else localStorage.removeItem(LEFT_KEY) }
    leftSaved = text
    leftSeen = seen
  } catch { /* Retry on the next progress event if storage is temporarily unavailable. */ }
}
function armLeft() {
  if (leftArmed) return
  try { leftPending = readLeft(localStorage.getItem(LEFT_KEY)) } catch { /* storage unavailable */ }
  leftArmed = true
}

/** A run the user can see: a redraw (redrawIfOlderLook) is not one. `active` counts every run */
const running = () => active && !run.redraw
/** The run going now: done of total counts its mods (a loadout's combined render is not one of them). */
const doneOf = () => Math.min(run.total - pending.size + 1, run.total)

// Saved Three.js previews drawn in an older look redraw one at a time as they come into view, behind anything asked for
const REDRAW_AFTER_MS = 60_000 // never at launch: the start-up scans have the reader then
const REDRAW_RETRY_MS = 60_000 // the reader was busy or the game running: the redraw waits instead of failing
const redrawWanted: QueuedJob[] = []
const redrawTried = new Set<string>() // a redraw runs once a session, so a failed one is never retried in a loop
let redrawArmed = false // the main window only (usePreviewFailureToast), as with the saved queue
let redrawAt = 0
let redrawTimer = 0
/** A preview's card or details came into view: when one of `keys` was drawn in an older look, its job redraws later. */
export const redrawIfOlderLook = (keys: string[], job: Job) => {
  if (blenderPreviews() || !keys.some(k => olderLook.has(k) && !isKoPreview(k))) return
  const id = jobId(job)
  if (redrawTried.has(id) || redrawWanted.some(j => j.id === id)) return
  redrawWanted.push({ ...job, id, force: false, show: false, quiet: true, redraw: true })
  nextRedraw()
}
/** The details panel's mod: its own preview. */
export const isOlderLook = (key: string) => olderLook.has(key)
/** A loadout's card: its combined render and the mods' own previews it shows beside it. */
export const redrawLoadoutIfOlderLook = (l: LoadoutList[number], mods: { path: string }[]) => {
  const job = loadoutJobs([l], mods, 'all')[0]
  const covered = new Set(catalog.covers[previewSetKey(l.id)]?.covers)
  if (job) redrawIfOlderLook([previewSetKey(l.id), ...l.on.flatMap(namesOf).filter(k => !covered.has(k))], job)
}
function nextRedraw() {
  if (!redrawArmed || !available || active || queue.length || leftPending?.jobs.length || blenderPreviews()) return
  const wait = Math.max(REDRAW_AFTER_MS - performance.now(), redrawAt - Date.now())
  if (wait > 0) {
    // oxlint-disable-next-line no-restricted-properties -- a real delay: nothing redraws in the first minute or right after a refusal
    redrawTimer ||= window.setTimeout(() => { redrawTimer = 0; nextRedraw() }, wait)
    return
  }
  let job = redrawWanted.shift()
  while (job && !keysOf(job).some(k => olderLook.has(k))) job = redrawWanted.shift() // drawn since it was asked for
  if (!job) return
  redrawTried.add(job.id)
  void start(job)
}
/** The backend did not take the redraw (the reader busy, the game running): it waits its turn again, behind the others. */
function redrawRefused(job: QueuedJob) {
  active = false
  pending.clear()
  redrawTried.delete(job.id)
  redrawWanted.push(job)
  redrawAt = Date.now() + REDRAW_RETRY_MS
  notify()
  if (queue.length) startNext() // a user's Generate queued while this one was asked
  else nextRedraw()
  return null
}

/** renders now or queues behind the running job; returns the reason it could not start, or null when started or queued */
export const generatePreviews = (...jobs: Job[]): Promise<string | null> => {
  const asked: QueuedJob[] = jobs.map(job => ({ ...job, id: jobId(job) }))
  const [first, ...rest] = asked
  if (!first) return Promise.resolve(null)
  const fresh = (from: QueuedJob[]) => { // each job once, and none that waits already
    const ids = new Set(queue.map(x => x.id))
    return from.filter(q => !ids.has(q.id) && ids.add(q.id))
  }
  if (active && (run.redraw || (run.quiet && !first.quiet))) { // deliberate requests take priority over background work
    queue.unshift(...fresh(asked))
    if (!run.stopping) { run.stopping = true; invoke('cancel_mod_previews').catch(() => undefined) }
    notify()
    return Promise.resolve(null)
  }
  if (leftPending && !active) {
    batchDone = leftPending.done
    queue.push(...fresh([...leftPending.jobs.map(j => ({ ...j, id: jobId(j) })), ...asked]))
    leftPending = null
    return start(queue.shift()!)
  }
  if (!running()) {
    queue.push(...fresh(rest)) // before the start, whose notify saves the whole batch at once
    return start(first)
  }
  const added = fresh(asked)
  if (added.length) { queue.push(...added); notify() }
  return Promise.resolve(null)
}

/** A start that was refused or threw: this job and everything queued behind it get the reason; nothing else starts. */
const refuse = (job: Job, reason: string) => {
  if (job.quiet) {
    active = false
    pending.clear()
    settle()
    return reason
  }
  leftPending = unfinished()
  active = false
  batchStart = 0; batchMods = 0 // a retry's wait is not the batch's pace
  if (resuming) { pending.clear(); queue.length = 0; retryLater(); return reason } // the batch waits and tries again, quietly
  pending.clear()
  for (const j of [job, ...queue]) keysOf(j).forEach(k => outcome.set(k, reason))
  queue.length = 0
  run.summary = reason
  notify()
  return reason
}

/** sets active before its first await, so jobs asked in the same tick queue behind it */
const start = async (job: QueuedJob): Promise<string | null> => {
  const jobs = [...new Map(job.paths.map(p => [nameKey(p), [p.replace(/[/\\][^/\\]+$/, ''), nameKey(p)] as [string, string]])).values()]
  if (jobs.length === 0) return null
  active = true
  launched = false
  current = job
  jobs.forEach(([, k]) => { pending.add(k); outcome.delete(k) })
  if (job.set) outcome.delete(job.set)
  const paths = runPaths = new Map(job.paths.map(p => [nameKey(p), p]))
  runStart = Date.now()
  if (!batchStart && !job.redraw) batchStart = runStart
  run = { id: job.id, total: jobs.length, made: 0, none: 0, failed: 0, stopping: false, summary: job.redraw ? run.summary : '', set: job.set, name: job.name, setResult: undefined, busy: '',
    show: Boolean(job.show), step: undefined, quiet: Boolean(job.quiet), redraw: Boolean(job.redraw) }
  notify()
  // KO prompt mods: the KO Editor's renderer plays theirs into an animated WebP (custom/ko/koPreview.ts), the kit the rest
  const kit: typeof jobs = []
  const mine = run
  // the next mod is read while this one records: one never waits on the other
  const read = (at: number) => {
    const k = jobs[at]?.[1], path = k && paths.get(k) // of two mods with one name, the same one the kit gets
    return k && path ? prepareKo(path, k, () => { if (run === mine) { run.step = 'ko'; notify() } }, Boolean(job.force)).then(ready => ({ ready }), error => ({ error })) : undefined
  }
  let ahead = read(0)
  for (const [i, [dir, k]] of jobs.entries()) {
    const got = await ahead
    if (!got || run.stopping) break
    ahead = read(i + 1)
    try {
      if ('error' in got) throw got.error
      const ko = typeof got.ready === 'function' ? await got.ready() : got.ready
      if (!ko) kit.push([dir, k])
      else {
        if (!koKeys.has(k)) filesVersion++
        koKeys.add(k); localStorage.setItem(KO_KEYS, JSON.stringify([...koKeys]))
        if (ko === 'kept' && pending.delete(k)) { run.made++; notify() } // unchanged: no ready event comes for it
      }
    } catch (e) {
      console.warn(`KO preview of ${k} failed:`, e)
      outcome.set(k, FAILED)
      if (pending.delete(k)) run.failed++
      notify()
    }
  }
  if (run.stopping || !kit.length) {
    if (job.set && !run.stopping) run.setResult = 'none' // nothing left for a combined render to show
    finish(true)
    return null
  }
  run.step = undefined
  try {
    asking = true
    earlyDone = null
    generatingWithBlender = blenderPreviews()
    const took = await invoke<boolean>('generate_mod_previews', { jobs: kit, set: job.set ?? null, force: Boolean(job.force), blender: generatingWithBlender, background: Boolean(job.redraw) }).finally(() => { asking = false })
    if (took) {
      launched = true
      // the poster renderer builds while the reader mounts and exports: the main thread waits on it then. Never for a refused run (the game is on)
      if (!generatingWithBlender) void import('./viewer3d/draw').then(m => m.preparePosterRenderer()).catch(() => undefined)
      // a Stop sent while this start was asked counted for nothing: the backend resets it when a run starts
      if (run.stopping) invoke('cancel_mod_previews').catch(() => undefined)
      if (earlyDone !== null) finish(earlyDone)
      return null
    }
    return job.redraw ? redrawRefused(job) : refuse(job, 'Another preview run is still going.')
  } catch (e) {
    return job.redraw ? redrawRefused(job) : refuse(job, String(e))
  }
}

/** After a run: the next queued job that has mods. */
const startNext = () => {
  let next: QueuedJob | undefined
  while (!active && (next = queue.shift())) start(next)
}

/** Reserve an unpublished loadout id until the matching pak has actually landed. */
export function prepareInstallPreview(path: string) {
  const id = crypto.randomUUID()
  const set = previewSetKey(id)
  let committed = false
  const pending = () => (active && run.set === set) || queue.some(j => j.set === set)
  const after = (done: () => void) => {
    if (!pending()) return done()
    const off = subscribe(() => { if (!pending()) { off(); done() } })
  }
  let discarded = false
  const stopAtStart = stopVersion
  queueMicrotask(() => {
    if (!discarded) void generatePreviews({ paths: [path], set, name: nameKey(path), quiet: true })
  })
  const discard = () => {
    if (discarded) return
    discarded = true
    unqueue(set)
    after(() => dropLoadoutPreviews([set]))
  }
  return {
    id, path,
    commit: () => { committed = true },
    cancel: () => { if (!committed) discard() },
    discard,
    finish: (retry: () => void) => after(() => {
      void syncPreviewList().then(() => {
        if (stopAtStart === stopVersion && !hasPreview(set) && !hasPreview(nameKey(path)) && loadoutOf(set)) retry()
      })
    }),
  }
}

/** once its combined render lands the card is done; mods it does not show (emotes, UI, sound) run on without this card's steps */
export function usePreviewState(set: string) {
  const at = useSyncExternalStore(subscribe, () => stateOf(set))
  return at === 'running' ? { kind: 'running' as const } : at !== undefined ? { kind: 'queued' as const, at } : null
}
/** 'running', its place in line, or undefined: a plain value, so a card renders again only when its own changes. */
const stateOf = (set: string) => (running() && run.set === set && run.setResult !== 'ok' ? 'running' as const : placeOf(set))

/** the generator's step for the current mod in words; an easter-egg step shows first for EGG_MS (previewStages.ts) */
export function usePreviewStage(on: boolean) {
  useSyncExternalStore(subscribe, () => on ? `${run.id}:${doneOf()}:${run.step}:${run.stopping}` : '')
  const seed = on ? `${run.id}:${doneOf()}:${run.step}` : ''
  const egg = on && run.step ? stepEgg(seed) : null
  const [eggDone, setEggDone] = useState('')
  useEffect(() => {
    if (!egg) return
    const id = setTimeout(() => setEggDone(seed), EGG_MS)
    return () => clearTimeout(id)
  }, [egg, seed])
  if (!on) return ''
  // every line trails off ("Rendering in Blender…"): it is still going
  const line = run.stopping ? 'Stopping' : egg && eggDone !== seed ? egg : stepText(run.step)
  return line.endsWith('…') ? line : `${line}…`
}

/** time left in ms for the batch: this PC's time per mod, blended with the batch's own pace once a mod is done */
const previewLeft = (now = Date.now()) => {
  const done = batchMods + run.total - pending.size
  const left = pending.size + queue.reduce((n, j) => n + new Set(j.paths.map(nameKey)).size, 0)
  const live = done > 0 && batchStart ? (now - batchStart) / done : undefined
  return left * (blend(perMod(), live, done / (done + left)) ?? perMod())
}

/** The run going now and how many wait behind it (Home's status line); null when idle. */
export function usePreviewBatch() {
  const shown = () => running() && !run.quiet
  useSyncExternalStore(subscribe, () => shown() ? `${batchDone}:${queue.length}:${run.stopping}:${run.name}` : '')
  if (!shown()) return null
  return { name: run.name, left: queue.length, stopping: run.stopping, job: batchDone + 1, jobs: batchDone + 1 + queue.length }
}
/** The generator's step now and the batch's time left, in the running Generate button's menu. */
export function PreviewBatchStatus() {
  const stage = usePreviewStage(true)
  const left = run.stopping ? '' : leftText(previewLeft())
  return <><span>{stage}</span>{left && <span>{left}</span>}</>
}
/** "about 4 minutes" for `mods` mods not started yet, at this PC's pace. */
export const previewsTake = (mods: number) => forText(mods * perMod())

/** The last run's result line ("4 made · 1 failed"), kept until the next run starts or it is dismissed. */
export function usePreviewSummary() {
  return useSyncExternalStore(subscribe, () => running() ? '' : run.summary)
}
export const dismissPreviewSummary = () => { run.summary = ''; notify() }

/** queues each loadout's combined render: missing only, or all re-rendered; returns how many, or the reason the first could not start */
type LoadoutList = { id: string; name: string; on: string[] }[]
const loadoutJobs = (loadouts: LoadoutList, mods: { path: string }[], which: 'missing' | 'all') => {
  const byKey = new Map(mods.map(m => [modKey(m.path), m.path]))
  return loadouts
    .filter(l => which === 'all' || !loadoutHasPreview(l))
    .map(l => ({ paths: l.on.map(k => byKey.get(displayName(k))).filter((x): x is string => Boolean(x)), set: previewSetKey(l.id), name: l.name, force: which === 'all' }))
    .filter(j => j.paths.length > 0)
}
/** "about 12 minutes" for Generate all previews' `which`, at this PC's pace. */
export const loadoutsTake = (loadouts: LoadoutList, mods: { path: string }[], which: 'missing' | 'all') =>
  previewsTake(loadoutJobs(loadouts, mods, which).reduce((n, j) => n + new Set(j.paths.map(nameKey)).size, 0))
export async function generateAllLoadouts(loadouts: LoadoutList, mods: { path: string }[], which: 'missing' | 'all' = 'all') {
  const jobs = loadoutJobs(loadouts, mods, which)
  const error = await generatePreviews(...jobs) // the first starts, the rest queue behind it
  return { count: error ? 0 : jobs.length, error }
}

/** Stops the run now (the generator is ended mid-render) and drops everything queued behind it. */
export const stopPreviews = () => stop()
let stopVersion = 0
const stop = () => { stopVersion++; leftPending = null; queue.length = 0; run.stopping = true; notify(); invoke('cancel_mod_previews').catch(() => undefined) }
const unqueue = (id: string) => {
  const i = queue.findIndex(q => q.id === id)
  if (i >= 0) { queue.splice(i, 1); notify() }
}

/** one toast per run with failures, mounted once in the main window (LoadoutsScreen, whichever view it opens on); its Open logs button opens the log drawer (App.tsx) */
export function usePreviewFailureToast(alert: ReturnType<typeof useAlert>) {
  useEffect(() => {
    const show = (f: Failure) => {
      if (f.stale.length) {
        // a game update broke them, not the preview kit: the Mod Updater is the fix, not the log
        const n = f.stale.length
        const id = alert.warning('Previews need updated mods', `${plural(n, 'mod')} ${n === 1 ? 'needs' : 'need'} an update before previews can generate. Update ${n === 1 ? 'it' : 'them'} first.${f.failed > n ? ` ${plural(f.failed - n, 'other preview')} failed too, the full error is in Logs.` : ''}`, {
          duration: 15000,
          action: { label: 'Open Mod Updater', onClick: () => { alert.dismissAlert(id); fixInUpdater(f.stale, false, true) } },
        })
        return
      }
      const n = f.failed + (f.setFailed ? 1 : 0)
      const what = f.setFailed && !f.failed ? `The ${f.name} render failed.` : `${plural(n, 'preview')} for ${f.name} failed.`
      const id = alert.error('Preview failed', `${what} The full error is in Logs. If it keeps happening, export the log there and send it to cable on Discord.`, {
        duration: 15000,
        action: { label: 'Open logs', onClick: () => { alert.dismissAlert(id); window.dispatchEvent(new Event('repakxtra-open-logs')) } },
      })
    }
    armLeft()
    redrawArmed = true
    nextRedraw()
    let told = false // one toast for the whole pickup, however many tries it takes
    const resume = () => {
      if (!leftPending || !available || active || gaveUp || Date.now() < retryAt) return
      if (!resuming && (run.busy || run.summary)) return // a batch this session started and ended is not picked up again
      if (!resuming) { resuming = true; tries = 0; void invoke('cancel_mod_previews').catch(() => undefined) }
      const left = leftPending
      leftPending = null
      batchDone = left.done
      // Stage the whole batch before starting, so the first save cannot drop the remaining jobs.
      const ids = new Set(queue.map(q => q.id))
      for (const j of left.jobs) {
        const id = jobId(j)
        if (!ids.has(id)) { ids.add(id); queue.push({ ...j, id }) }
      }
      startNext()
      if (told) return
      told = true
      const n = left.jobs.length
      const id = alert.info('Previews resumed', `${left.done ? `${plural(left.done, 'preview job')} finished before ${APP_NAME} closed. ` : ''}Resuming ${plural(n, 'remaining job')}. The one that was running starts again.`, {
        duration: 10000, action: { label: 'Stop them', onClick: () => { alert.dismissAlert(id); stop() } },
      })
    }
    const unsubscribeResume = subscribe(resume)
    resume()
    saveLeft()
    const warn = (key: string) => alert.warning('Preview may not match the game', key.startsWith(previewSetKey(''))
      ? `A mod in ${run.name} is encrypted with a key other than the game's, so the loadout's preview was made without it.`
      : `${key} is encrypted with a key other than the game's, so its files could not be read for a preview.`, { duration: 15000 })
    failureListeners.add(show)
    warnListeners.add(warn)
    return () => { unsubscribeResume(); failureListeners.delete(show); warnListeners.delete(warn) }
  }, [alert])
}

/** A missing reader still leaves cached previews and the optional Blender route available. */
export function PreviewsUnavailable({ className }: { className: string }) {
  return (
    <button type="button" className={`${className} is-unavailable`} onClick={openPreviewSetup}
      title="The preview reader is missing. Reinstall the app, or open Setup for optional Blender previews.">
      <WandSparkles size={16} /><span className="bulk-btn-label">Preview setup</span>
    </button>
  )
}

/** "Electric Blue · preview 2 of 9", shimmering while it works. */
const progressText = () => `${run.name} · preview ${doneOf()} of ${run.total}`
const Shimmer = ({ text }: { text: string }) => <span className="t-shimmer">{text}</span>

/** Starts or queues a job from a button and shows why when it could not start. */
const ask = async (alert: ReturnType<typeof useAlert>, job: Job) => {
  const error = await generatePreviews(job)
  if (error) alert.warning('Previews not started', error)
}

/** Preview block for the mod details panel: the image (if any) and a Generate / Regenerate button. */
export function ModPreview({ path, categories = [] }: { path: string; categories?: (string | null | undefined)[] }) {
  useRunVersion()
  const alert = useAlert()
  const canGenerate = usePreviewsAvailable()
  const key = nameKey(path)
  const url = usePreviewUrl(key)
  const id = jobId({ paths: [path] })
  const busy = running() && pending.has(key)
  const queued = queue.some(q => q.id === id)
  const older = isOlderLook(key)
  useEffect(() => { if (older) redrawIfOlderLook([key], { paths: [path], name: key }) }, [older, key, path])
  const message = outcome.get(key)
  const forms = formKeys(key)
  const stage = usePreviewStage(busy)
  const [threeD, setThreeD] = useState(false) // Rotate in 3D: the model in this frame instead of the image
  useEffect(() => setThreeD(false), [key])
  const can3d = use3dPossible(key, path, useViewerRev([key])) && shows3d(categories) // a mesh, retexture, or material mod
  usePrepare3d(can3d, key, [path], null)
  const unmade = canGenerate && !hasPreview(key)
  useEffect(() => { // its Generate preview in view for a second: likely the next click
    if (!unmade) return
    // oxlint-disable-next-line no-restricted-globals -- a real delay: a mod only passed over never starts the reader
    const t = setTimeout(() => warmPreviewFor(path), 1000)
    return () => clearTimeout(t)
  }, [key, unmade, path])
  return (
    <div className="detail-section mod-preview">
      {threeD && <div className="mod-preview-frame is-3d"><Viewer3D viewKey={key} paths={[path]} name={modStem(path.split(/[\\/]/).pop()!).replace(/_\d+_P$/i, '')} /></div>}
      {!threeD && url && (
        <div className={`mod-preview-frame${forms.length ? ' has-forms' : ''}`}>
          {dances.has(url) ? <Dance key={url} src={url} /> : isLoopClip(url) ? <video className={isBoosted(url) ? undefined : 'pv-kit'} src={url} poster={clipStill(url)} autoPlay loop muted playsInline crossOrigin="anonymous" /> : isVideoPreview(url) ? <BeatVideo src={url} beat={KO_BEAT} /> : <img className={isKoPreview(key) ? undefined : 'pv-kit'} src={url} alt="Generated preview" onLoad={revealOnLoad} crossOrigin="anonymous" />}
          {forms.map(k => <FormImage key={k} k={k} />)}
        </div>
      )}
      {!canGenerate && <div className="mod-preview-bar"><PreviewsUnavailable className="mod-preview-btn" /></div>}
      {canGenerate && <div className="mod-preview-bar">
        {(can3d || threeD) && <Rotate3DButton on={threeD} hasImage={Boolean(url)} onClick={() => setThreeD(v => !v)} className="mod-preview-btn" />}
        <button type="button" className="mod-preview-btn" disabled={busy} onPointerEnter={() => warmPreviewFor(path)} onFocus={() => warmPreviewFor(path)}
          onClick={() => (queued ? unqueue(id) : ask(alert, { paths: [path], name: key, force: Boolean(url) }))}
          title={queued ? 'Remove from the preview queue' : running() ? `Queue it: previews for ${run.name} are generating` : 'Render this mod on its character in the lobby look (about 10 to 40 seconds)'}>
          {queued ? <X size={14} /> : running() && !busy ? <ListPlus size={14} /> : <WandSparkles size={14} />}
          {busy ? <Shimmer text={stage || 'Generating preview'} /> : queued ? 'Queued' : running() ? 'Queue preview' : url ? 'Regenerate preview' : 'Generate preview'}
        </button>
        {running() && !busy && <span className="mod-preview-note">Generating <Shimmer text={progressText()} /></span>}
        {!running() && message && <span className="mod-preview-note">{message}</span>}
      </div>}
    </div>
  )
}

/** Another form's image beside the first in the details panel. */
function FormImage({ k }: { k: string }) {
  const src = usePreviewUrl(k)
  if (src && dances.has(src)) return <Dance key={src} src={src} />
  if (src && isLoopClip(src)) return <video className={isBoosted(src) ? undefined : 'pv-kit'} src={src} poster={clipStill(src)} autoPlay loop muted playsInline crossOrigin="anonymous" />
  return src ? <img className={isKoPreview(k) ? undefined : 'pv-kit'} src={src} alt="Generated preview, another form" onLoad={revealOnLoad} crossOrigin="anonymous" /> : null
}

/** previews for a set of mods, with progress and Stop; while another run goes it offers to queue this one; with set, character mods render as one image */
export function GeneratePreviewsButton({ paths, set, name, className = 'btn-ghost bulk-previews', label = 'Previews', stopOnly = false }: {
  /** stopOnly: while it runs, only its Stop button (a loadout page, whose card already shows the progress) */
  paths: string[]; set?: string; name?: string; className?: string; label?: string; stopOnly?: boolean
}) {
  useRunVersion()
  const alert = useAlert()
  const canGenerate = usePreviewsAvailable()
  const n = new Set(paths.map(modKey)).size
  // A loadout that already has its preview: the button renders it again, even when nothing changed
  const again = Boolean(set && (hasPreview(set) || paths.some(p => hasPreview(nameKey(p)))))
  const job: Job = { paths, set, name: name ?? `${n} selected mod${n === 1 ? '' : 's'}`, force: again, show: Boolean(set) }
  const text = again ? label.replace(/^Generate/, 'Regenerate') : label
  if (!canGenerate) return <PreviewsUnavailable className={className} />
  const id = jobId(job)
  if (running() && run.id === id) {
    // stopOnly on a loadout card: a chip like its others, with the small stop square and one word
    const stopBtn = stopOnly
      ? <button type="button" className={className} onClick={stop} disabled={run.stopping}
          title={queue.length ? `Stop generating previews, and clear the ${queue.length} queued` : 'Stop generating previews'}>
          <span className="stop-glyph" aria-hidden="true" />{run.stopping ? 'Stopping…' : 'Stop'}
        </button>
      : <button type="button" className={`${className} run-stop-btn`} onClick={stop} disabled={run.stopping}
          title={queue.length ? `Stop now, and clear the ${queue.length} queued` : 'Stop now'}>
          <span className="stop-glyph" aria-hidden="true" />Stop
        </button>
    if (stopOnly) return stopBtn
    return (
      <span className="run-group">
        <span className={`${className} is-running`} role="status" title={run.stopping ? undefined : leftText(previewLeft())}>
          {run.stopping ? 'Stopping…' : <Shimmer text={`Generating ${doneOf()} of ${run.total}`} />}
        </span>
        {stopBtn}
      </span>
    )
  }
  if (running()) {
    const at = queue.findIndex(q => q.id === id)
    return (
      <>
        {at >= 0
          ? <button type="button" className={`${className} is-queued`} onClick={() => unqueue(id)} title="Remove from the preview queue">
              <X size={14} /><span className="bulk-btn-label">Queued, {ordinal(at + 1)} in line</span>
            </button>
          : <button type="button" className={className} disabled={n === 0} onClick={() => ask(alert, job)}
              title={`Previews for ${run.name} are generating; this starts when they finish`}>
              <ListPlus size={16} /><span className="bulk-btn-label">Queue previews</span>
              {n > 0 && <span className="bulk-num">{n}</span>}
            </button>}
      </>
    )
  }
  return (
    <button type="button" className={className} disabled={n === 0} onClick={() => ask(alert, job)} onPointerEnter={warmPreviews} onFocus={warmPreviews}
      title={run.summary ? `Last run: ${run.summary}` : again ? `Render this loadout's previews again (${previewsTake(n)})` : `Render previews for these ${n} mods (${previewsTake(n)})`}>
      <WandSparkles size={16} />
      <span className="bulk-btn-label">{text}</span>
      {n > 0 && <span className="bulk-num">{n}</span>}
    </button>
  )
}

if (import.meta.env.DEV) {
  // A job is the same job whatever order its mods come in, and a loadout's job survives a rename
  console.assert(jobId({ paths: ['C:/m/A_9999999_P.pak', 'B.bak_repak'] }) === jobId({ paths: ['C:/x/B.pak', 'A.pak', 'A.pak'] }), 'jobId: same mods, any order')
  console.assert(jobId({ paths: ['A.pak'] }) !== jobId({ paths: ['A.pak', 'B.pak'] }), 'jobId: different mods')
  console.assert(jobId({ paths: ['A.pak'], set: 'loadout-x' }) === jobId({ paths: ['B.pak'], set: 'loadout-x' }), 'jobId: a loadout keeps its id')
  console.assert(loadoutRenderKeys(['loadout-a', 'loadout-a.vanilla', 'loadout-a@2', 'loadout-b', 'Mod', 'Mod@2']).join() === 'loadout-a,loadout-b', 'loadoutRenderKeys')
}
