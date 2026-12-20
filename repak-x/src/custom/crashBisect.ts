// repakxtra: find the crashing mod by launch tests: baseline, halve, confirm, reproduce; each run is saved before any file changes
import { invoke } from '@tauri-apps/api/core'
import { type KeepDeps, flipAll, stem as modStem } from './keepOne'
import { isModLoader, nameKey } from './loadoutStore'
import { APP_NAME, MOD_LOADERS } from './edition'

type Mod = { path: string; enabled?: boolean }
export type Phase = 'baseline' | 'halve' | 'confirm' | 'reproduce'
/** start: mods on at the start; off: suspects off this test; found: other crashing mods kept off; prev: the test before */
export type Bisect = { root?: string; start: string[]; candidates: string[]; off: string[]; phase: Phase; tests: number; found?: string[]; ok?: string[]; likely?: string[]; at?: number; prev?: Bisect; restoring?: boolean; outcome?: Diagnosis }
type Diagnosis =
  | { kind: 'found'; culprits: string[] }   // turning these off stopped the crash
  | { kind: 'not-mods' }                    // it crashed with every suspect off
  | { kind: 'unsure'; culprit: string }     // still crashed with every suspect but this one ruled out: an unsteady crash
  | { kind: 'no-repro'; culprit: string }   // no crash with the last suspect back on either: the crash did not come back
type Decision = Diagnosis | { kind: 'run'; run: Bisect }
export type Outcome = { kind: 'run'; run: Bisect } | { kind: 'partial'; missing: string[] } | (Diagnosis & { missing?: string[] })

const folderKey = (path: string) => path.replace(/\\/g, '/').replace(/^\/\/\?\/UNC\//i, '//').replace(/^\/\/\?\//, '').replace(/\/+$/, '').toLowerCase()
// Compare saved and scanned files by the same Windows key. Pass the original path to the switch.
export const testStem = (path: string) => folderKey(modStem(path))
const inFolder = (root: string, paths: string[]) => Boolean(root) && paths.every(p => folderKey(p).startsWith(folderKey(root) + '/'))

async function completeList(b: Bisect) {
  // Older saved tests have absolute paths but no root. Check those paths before accepting a scan.
  const testRoot = b.root ?? await invoke<string>('get_game_path')
  if (!inFolder(testRoot, b.start)) throw new Error('Select the original mods folder in Settings > General, then try again.')
  return invoke<Mod[]>('get_pak_files', { testRoot })
}

const KEY = 'repakxtra.bisect'
export const OPEN_BISECT = 'repakxtra-crash-bisect'

/** The first half (rounded up) stays on, the rest turns off. */
export const halve = (c: string[]): [on: string[], off: string[]] => {
  const n = Math.ceil(c.length / 2)
  return [c.slice(0, n), c.slice(n)]
}

/** The `likely` mods among `c`, when testing them first finds a cause among them in fewer tests than halving `c`. */
export const likelyIn = (c: string[], likely: string[] = []) => {
  const l = c.filter(p => likely.includes(p))
  return l.length && roundsLeft(l.length) + 1 < roundsLeft(c.length) ? l : []
}

/** The part that turns off in a halving test: the likely mods when there are any, else the second half. */
const split = (c: string[], likely?: string[]) => {
  const l = likelyIn(c, likely)
  return l.length ? l : halve(c)[1]
}

/** Worst-case halving tests to get from n suspects to one. */
export const roundsLeft = (n: number) => (n <= 1 ? 0 : Math.ceil(Math.log2(n)))

/** Worst-case tests to name one of n suspects by halving: the halvings and the last test (confirm or reproduce). */
const cost = (n: number) => roundsLeft(n) + 1
/** The same for these suspects, splitting them the way the search will (the likely ones first where that is faster). */
const worst = (c: string[], likely?: string[]): number => {
  if (c.length <= 1) return 1
  const off = new Set(split(c, likely))
  return 1 + Math.max(worst(c.filter(p => off.has(p)), likely), worst(c.filter(p => !off.has(p)), likely))
}
/** Worst-case tests when the `likely` mods (this many) hold the cause: the first test, theirs, then the search among them. */
export const estimateLikely = (likely: number) => 2 + cost(likely)

/** Tests in this run so far plus the ones still to come in the worst case (this one included). */
export const estimate = (b: Bisect) => b.tests + (
  b.phase === 'baseline' ? 1 + worst(b.candidates, b.likely)
  : b.phase === 'halve' ? 1 + Math.max(worst(b.candidates.filter(p => b.off.includes(p)), b.likely), worst(b.candidates.filter(p => !b.off.includes(p)), b.likely))
  : 1)

/** the mods off in a test: for confirm, the suspect and the found ones; otherwise all but the proven fine and the half on */
export function testOff(b: Bisect) {
  if (b.phase === 'confirm') return [...b.candidates, ...(b.found ?? [])]
  const on = new Set([...(b.ok ?? []), ...b.candidates.filter(p => !b.off.includes(p))])
  return b.start.filter(p => !on.has(p))
}

/** The first test: every suspect off. `likely`: the ones the newest crash report points at, tested first. */
export const firstTest = (on: string[], likely?: string[]): Bisect => ({ start: on, candidates: on, off: on, phase: 'baseline', tests: 0, ...(likely?.length ? { likely } : {}) })

/** What one answer leads to. Pure: the file changes happen in the async steps below. */
export function next(b: Bisect, crashed: boolean): Decision {
  const found = b.found ?? []
  const ok = b.ok ?? []
  const run = (phase: Phase, candidates: string[], off: string[], f: string[], k: string[]): Decision =>
    ({ kind: 'run', run: { root: b.root, start: b.start, candidates, off, phase, tests: b.tests + 1, found: f, ok: k, likely: b.likely, at: b.at, prev: b } })
  // halve the rest, or test the last mod; a setup that already played fine is never repeated, so reproduce turns the last one on
  const search = (rest: string[], f: string[], k: string[], hit: boolean): Decision => {
    if (rest.length > 1) return run('halve', rest, split(rest, b.likely), f, k)
    const [x] = rest
    if (!b.start.every(p => p === x || f.includes(p) || k.includes(p))) return run('confirm', rest, rest, f, k)
    return hit ? { kind: 'found', culprits: [...f, x] } : run('reproduce', rest, [], f, k)
  }
  if (b.phase === 'baseline') return crashed ? { kind: 'not-mods' } : search(b.candidates, found, ok, false)
  if (b.phase === 'confirm') {
    const [c] = b.candidates
    if (!crashed) return { kind: 'found', culprits: [...found, c] }
    // it crashed with this one off too: another mod crashes it. This one stays off while the rest are searched.
    const rest = b.start.filter(p => p !== c && !found.includes(p) && !ok.includes(p))
    return rest.length ? search(rest, [...found, c], ok, true) : { kind: 'unsure', culprit: c }
  }
  if (b.phase === 'reproduce') {
    const [x] = b.candidates
    if (crashed) return { kind: 'found', culprits: [...found, x] }
    // the setup with the ones found off played fine before too: they stand, this one is cleared
    return found.length ? { kind: 'found', culprits: found } : { kind: 'no-repro', culprit: x }
  }
  const off = new Set(b.off)
  const onHalf = b.candidates.filter(p => !off.has(p))
  // no crash: every mod that was on is fine
  return crashed ? search(onHalf, found, ok, true) : search(b.candidates.filter(p => off.has(p)), found, [...ok, ...onHalf], false)
}

export const readBisect = (): Bisect | null => {
  try { return JSON.parse(localStorage.getItem(KEY) ?? 'null') } catch { return null }
}
const save = (b: Bisect | null) => {
  try {
    if (b) localStorage.setItem(KEY, JSON.stringify(b))
    else localStorage.removeItem(KEY)
    return b !== null || localStorage.getItem(KEY) === null
  } catch { return false }
}

/** The game process itself (not the app's game lock, which a setting can bypass). Throws when it cannot be checked. */
export const gameRunning = () => invoke<boolean>('check_game_running').then(Boolean)

/** what changed in the mod list since the start, or null: added or removed mods make the answers mean something else */
export function drift(now: Mod[], b: Bisect): string | null {
  const have = new Set(now.map(m => testStem(m.path)))
  const start = new Set(b.start.map(testStem))
  const gone = b.start.filter(p => !have.has(testStem(p))).length
  const added = now.filter(m => m.enabled !== false && !isModLoader(m.path) && !start.has(testStem(m.path))).length // a loader is never tested
  if (!gone && !added) return null
  return [gone && `${gone} of the tested mods ${gone === 1 ? 'is' : 'are'} gone`, added && `${added} other mod${added === 1 ? ' was' : 's were'} turned on`]
    .filter(Boolean).join(' and ') + '.'
}

/** mods with two files in the folder (an on and an off copy of one name): the test refuses them rather than guess */
export function duplicates(now: Mod[], start: string[]) {
  const want = new Set(start.map(testStem))
  const count = new Map<string, number>()
  for (const m of now) if (want.has(testStem(m.path))) count.set(testStem(m.path), (count.get(testStem(m.path)) ?? 0) + 1)
  return [...new Set(now.filter(m => (count.get(testStem(m.path)) ?? 0) > 1).map(m => nameKey(m.path)))]
}

/** Start mods whose on/off state is not what this test (its `off`) needs. */
const mismatched = (now: Mod[], b: Bisect, off: string[]) => {
  const offStems = new Set(off.map(testStem))
  const start = new Set(b.start.map(testStem))
  return now.filter(m => start.has(testStem(m.path)) && (m.enabled !== false) === offStems.has(testStem(m.path))).length
}

/** Is the mod setup on disk the one this test needs? The answer only means something then. Null when it is. */
export async function verify(b: Bisect) {
  let now: Mod[]
  try { now = await completeList(b) } catch (e) { return `The mod list could not be read: ${e instanceof Error ? e.message : String(e)}` }
  const hand = mismatched(now, b, testOff(b))
  const changed = drift(now, b) ?? (hand ? `${hand === 1 ? '1 mod was' : `${hand} mods were`} switched by hand.` : null)
  return changed && `Your mods changed during this test: ${changed} Stop and restore mods, then start testing again.`
}

/** switches mods so exactly those not in off are on, all or none; steps run one at a time so none starts from a stale state */
let busy: Promise<unknown> = Promise.resolve()
const serial = <A extends unknown[], R>(fn: (...a: A) => Promise<R>) => (...a: A): Promise<R> => {
  const run = busy.then(() => fn(...a))
  busy = run.catch(() => {})
  return run
}

async function planSwitch(b: Bisect, off: string[], mode: 'start' | 'test' | 'restore') {
  const want = new Map(b.start.map(p => [testStem(p), true]))
  for (const p of off) want.set(testStem(p), false)
  let now: Mod[]
  try { now = await completeList(b) } catch (e) { return `The mod list could not be read: ${e instanceof Error ? e.message : String(e)}` }
  const twice = duplicates(now, b.start)
  if (twice.length) return `${twice.join(', ')} ${twice.length === 1 ? 'is' : 'are'} in the mods folder twice, once on and once off. Delete the extra copy, then try again.`
  const changed = mode === 'restore' ? null : drift(now, b)
  if (mode === 'start' && (changed || mismatched(now, b, []))) return 'The enabled mods changed. Close this window and check your Library before starting.'
  if (changed) return `Your mods changed during this test: ${changed} Stop and restore mods, then start testing again.`
  return now.filter(m => want.has(testStem(m.path)) && (m.enabled !== false) !== want.get(testStem(m.path)))
}

async function apply(d: KeepDeps, plan: Mod[] | string) {
  if (typeof plan === 'string') return plan
  const refused = await flipAll(plan)
  await d.reload()
  return refused
}

/** True (and said in a toast) while the game runs, or when that cannot be checked: mods never switch under it. */
export const gameOpen = async (d: KeepDeps) => {
  let running: boolean
  try { running = await gameRunning() } catch { d.alert.warning('Nothing changed', `${APP_NAME} could not check whether the game is running. Try again in a moment.`); return true }
  if (running) d.alert.warning('Game running', 'Close the game first. Mods can only change while it is closed.')
  return running
}

/** Read the entire folder before saving anything. Save before the first switch so a restart can undo it. */
async function goTo(d: KeepDeps, from: Bisect | null, to: Bisect) {
  const plan = await planSwitch(to, testOff(to), from ? 'test' : 'start')
  if (typeof plan === 'string') { d.alert.warning('Nothing changed', plan); return null }
  if (!save(to)) { d.alert.warning('Nothing changed', 'The test could not be saved, so no mods were switched.'); return null }
  const refused = await apply(d, plan)
  if (!refused) return to
  // the saved run goes back only when the files did too: otherwise it stays, so Stop and restore mods can still fix them
  const now = await completeList(to).catch(() => null)
  const back = now && mismatched(now, to, from ? testOff(from) : []) === 0
  if (back) save(from)
  d.alert.warning(back ? 'Nothing changed' : 'Some mods did not switch', back ? refused : `${refused} Stop and restore mods to put them all back.`)
  return null
}

// An unfinished test stays saved while the player returns to Settings.
let paused = false
export function pauseBisect() { paused = true }

export const resumeBisect = serial(async (d: KeepDeps, b: Bisect): Promise<{ refused?: string; changed: boolean }> => {
  paused = false
  const saved = readBisect()
  if (!saved || saved.restoring) return { refused: 'This test was already stopped.', changed: false }
  if (!(await verify(b))) return { changed: false }
  if (await gameOpen(d)) return { refused: 'Close the game, then reopen this.', changed: false }
  const refused = await apply(d, await planSwitch(b, testOff(b), 'test'))
  return { refused: refused ?? undefined, changed: true }
})

/** The mods a search tests: the ones on now, never a mod loader (every mod made for it needs it on). */
export const suspects = (mods: Mod[]) => mods.filter(m => m.enabled && !isModLoader(m.path))

/** Starts from the mods that are on now: the first test turns them all off. */
export const startBisect = serial(async (d: KeepDeps, mods: Mod[], likely?: string[]) => {
  const on = suspects(mods).map(m => m.path)
  if (!on.length) { d.alert.warning('No mods are on', 'Turn on the mods you played with when it crashed, then try again.'); return null }
  if (await gameOpen(d)) return null
  const root = await invoke<string>('get_game_path')
  return goTo(d, null, { ...firstTest(on, likely?.filter(p => on.includes(p))), root, at: Date.now() })
})

/** One answer: the next test, or the outcome with every mod already back as it was. Null when nothing changed. */
export const answerBisect = serial(async (d: KeepDeps, b: Bisect, crashed: boolean): Promise<Outcome | null> => {
  const saved = readBisect()
  if (!saved || saved.restoring) return null   // stopped while this answer waited its turn
  if (await gameOpen(d)) return null
  const wrong = await verify(b)
  if (wrong) { d.alert.warning('Answer not counted', wrong); return null }
  const o = next(b, crashed)
  if (o.kind === 'run') { const r = await goTo(d, b, o.run); return r && o }
  const missing = await restore(d, { ...b, outcome: o })
  return missing && { ...o, missing }
})

/** Back to a test: Undo last answer (its `prev`), or from the outcome the last test again (mods were already back). */
export const returnTo = serial(async (d: KeepDeps, from: Bisect | null, to: Bisect) => {
  // an Undo that waited its turn behind Stop (or another answer) must not bring that test back
  if (from && JSON.stringify(readBisect()) !== JSON.stringify(from)) return null
  if (await gameOpen(d)) return null
  return goTo(d, from, to)
})

/** When the last test ended (ms). The game poll can find a test's own crash only after the answer put every mod back. */
let ended = 0
let began = 0   // when that test started (ms); 0 for a run saved without it
type Listed = { id?: string; time: number }
/** whether a crash belongs to a test: while one runs, or made before the last one ended, so the toast stays quiet */
export async function crashOfTest(folder?: string | null) {
  const saved = readBisect()
  if (saved) return !saved.restoring && !paused
  const end = ended, begin = began   // read before the wait: a test ending meanwhile says nothing about this crash
  if (!end) return false
  const id = folder?.split(/[\\/]/).pop()
  const c = (await invoke<Listed[]>('xtra_recent_crashes').catch(() => [] as Listed[])).find(x => x.id === id)
  // shortcut: a crash that cannot be looked up stays quiet only in the 2 minutes after a test, when it is most likely its own
  return c ? c.time * 1000 <= end && c.time * 1000 + 999 >= begin : Date.now() - end < 120_000   // time: whole seconds
}

function missingMods(now: Mod[], start: string[]) {
  const installed = new Set(now.map(m => testStem(m.path)))
  return start.filter(p => !installed.has(testStem(p)))
}

export const restoreBisect = serial((d: KeepDeps, b: Bisect) => restore(d, b))
async function restore(d: KeepDeps, b: Bisect) {
  // Save a diagnosis before checking the game again. A failed check must not lose the last answer.
  if (!b.restoring && !save({ ...b, restoring: true, prev: b.outcome ? b.prev : undefined })) {
    d.alert.warning('Could not save the restore request', 'No mods changed. Free up some storage and try again.')
    return null
  }
  if (await gameOpen(d)) return null
  const refused = await apply(d, await planSwitch(b, [], 'restore'))
  if (refused) { d.alert.warning('Mods not restored yet', refused); return null }
  const now = await completeList(b).catch(() => null)
  if (!now || duplicates(now, b.start).length || mismatched(now, b, [])) {
    d.alert.warning('Could not verify the restored mods', 'Check the mods folder and try again.')
    return null
  }
  const missing = missingMods(now, b.start)
  if (!save(null)) {
    d.alert.warning('Could not clear the saved test', 'Try again to finish. The test will stay stopped.')
    return null
  }
  ended = Date.now()
  began = b.at ?? 0
  return missing
}

if (import.meta.env.DEV) {
  console.assert(inFolder('C:/Game/~mods/', ['C:\\Game\\~mods\\sub\\a.pak']) && !inFolder('C:/Game/~mods', ['C:/Game/~mods2/a.pak']), 'saved test folder boundary')
  const original = 'C:\\Mods\\sub\\A.pak'
  const saved = firstTest([original])
  const off = [{ path: 'c:/mods/sub/A.pak_disabled', enabled: false }]
  console.assert(!drift(off, saved) && !missingMods(off, saved.start).length && mismatched(off, saved, []) === 1, 'a changed Windows path spelling still needs restoring')
  console.assert(duplicates([...off, { path: original }], saved.start).length === 1, 'one on and off pair across separator styles')
  const mods = Array.from({ length: 30 }, (_, i) => `m${i}.pak`)
  console.assert(missingMods([{ path: 'a.pak' }], ['a.pak', 'b.pak']).join() === 'b.pak', 'report missing mods after restoring the others')
  console.assert(halve(['a', 'b', 'c']).join('|') === 'a,b|c', 'odd counts keep the bigger half on')
  // this edition's own loader (another edition's is an ordinary mod)
  console.assert(drift([{ path: `C:/g/~mods/!${MOD_LOADERS[0]}_9999999_P.pak`, enabled: true }, { path: 'C:/g/~mods/a.pak', enabled: true }], firstTest(['C:/g/~mods/a.pak'])) === null, 'an enabled loader is no drift')
  // a player who answers truthfully: the game crashes while `cause` is on
  const play = (cause: (on: (p: string) => boolean) => boolean, start = mods, likely?: string[]) => {
    let b = firstTest(start, likely)
    for (let i = 0; i < 40; i++) {
      const off = new Set(testOff(b))
      const o = next(b, cause(p => start.includes(p) && !off.has(p)))
      if (o.kind !== 'run') return { o, tests: b.tests + 1, est: estimate(firstTest(start, likely)) }
      b = o.run
    }
    return null
  }
  for (const culprit of mods) {
    const r = play(on => on(culprit))
    console.assert(r?.o.kind === 'found' && r.o.culprits.join() === culprit && r.tests <= r.est && r.tests <= 7, `finds ${culprit} within 7 tests`, r)
  }
  console.assert(play(() => true)?.o.kind === 'not-mods', 'a crash with every mod off blames no mod')
  // the crash report points at one of 30 mods: right, 3 tests
  const hit1 = play(on => on('m7.pak'), mods, ['m7.pak'])
  console.assert(hit1?.o.kind === 'found' && hit1.o.culprits.join() === 'm7.pak' && hit1.tests === 3 && hit1.tests <= estimateLikely(1), 'a right one-mod crash report finds it in 3 tests', hit1)
  // the crash report points at two of 30 mods: right, 4 tests instead of 7, wrong, at most 8
  const likely = ['m7.pak', 'm21.pak']
  const hit = play(on => on('m21.pak'), mods, likely)
  console.assert(hit?.o.kind === 'found' && hit.o.culprits.join() === 'm21.pak' && hit.tests === 4 && hit.tests === estimateLikely(2) && hit.est === 8, 'a right crash report finds it in 4 tests', hit)
  for (const culprit of mods) {
    const r = play(on => on(culprit), mods, likely)
    console.assert(r?.o.kind === 'found' && r.o.culprits.join() === culprit && r.tests <= r.est, `with a crash report hint, finds ${culprit} within the estimate`, r)
  }
  for (const bad of [['m7.pak', 'm20.pak'], ['m3.pak', 'm9.pak'], ['m7.pak', 'm21.pak']]) {
    const r = play(on => bad.some(on), mods, likely)?.o
    console.assert(r?.kind === 'found' && [...r.culprits].sort().join() === [...bad].sort().join(), `with a crash report hint, names every mod that crashes it alone: ${bad}`, r)
  }
  console.assert(likelyIn(['a', 'b', 'c', 'd'], ['a', 'b']).length === 0 && likelyIn(['a', 'b', 'c', 'd'], ['a']).join() === 'a'
    && likelyIn(mods, mods.slice(0, 8)).length === 8 && likelyIn(mods, mods.slice(0, 9)).length === 0, 'likely mods lead only when that is faster when they are right')
  // the progress total never grows while the first crashing mod is looked for, with any hint size
  for (const n of [1, 2, 5, 8, 9, 15]) for (const culprit of ['m0.pak', 'm14.pak', 'm29.pak']) {
    let b = firstTest(mods, mods.slice(0, n))
    const top = estimate(b)
    for (let i = 0; i < 40; i++) {
      const o = next(b, !testOff(b).includes(culprit))
      if (o.kind !== 'run') { console.assert(b.tests + 1 <= top, 'never more tests than the first estimate', n, culprit); break }
      console.assert(estimate(o.run) <= top, 'the total never grows', n, culprit, o.run)
      b = o.run
    }
  }
  // two mods that only crash together: either one is a true answer (turning it off stops the crash)
  const pair = play(on => on('m3.pak') && on('m20.pak'))?.o
  console.assert(pair?.kind === 'found' && pair.culprits.length === 1 && ['m3.pak', 'm20.pak'].includes(pair.culprits[0]), 'two mods crashing together: names one that stops it', pair)
  // two (or three) mods that each crash it on their own: every one is named, each kept off while the next is found
  for (const bad of [['m3.pak', 'm20.pak'], ['m0.pak', 'm1.pak'], ['m5.pak', 'm17.pak', 'm29.pak'], ['m2.pak', 'm9.pak', 'm16.pak', 'm23.pak']]) {
    const r = play(on => bad.some(on))?.o
    console.assert(r?.kind === 'found' && [...r.culprits].sort().join() === [...bad].sort().join(), `names every mod that crashes it alone: ${bad}`, r)
  }
  const one = play(on => on('m0.pak'), ['m0.pak'])
  console.assert(one?.o.kind === 'found' && one.tests === 2 && one.est === 2, 'one mod on: all off, then back on', one)
  // a crash that never comes back names no mod (every answer No crash), with or without a crash report hint
  for (const [start, hint] of [[mods, undefined], [mods.slice(0, 4), ['m2.pak']], [['m0.pak'], undefined]] as const) {
    const r = play(() => false, [...start], hint && [...hint])
    console.assert(r?.o.kind === 'no-repro' && r.tests <= r.est, 'a crash that never comes back names no mod', r)
  }
  // no test repeats the setup of the test before it
  {
    let b = firstTest(mods, ['m7.pak'])
    for (let i = 0; i < 40; i++) {
      const o = next(b, ['m7.pak', 'm12.pak'].some(p => !testOff(b).includes(p)))
      if (o.kind !== 'run') break
      console.assert(testOff(o.run).join() !== testOff(b).join(), 'a test never repeats the one before', b, o.run)
      b = o.run
    }
  }
  console.assert(duplicates([{ path: 'a.bak_repak', enabled: false }, { path: 'a.pak_disabled', enabled: false }, { path: 'b.pak', enabled: true }], ['a.pak', 'b.pak']).join() === 'a',
    'an on copy and an off copy of one mod are refused')
  console.assert(duplicates([{ path: 'a.pak', enabled: true }, { path: 'b.pak_disabled', enabled: false }], ['a.pak']).length === 0, 'one file per mod is fine')
  const b = firstTest(['a.pak', 'zz.pak'])
  console.assert(drift([{ path: 'a.pak', enabled: true }], b) === '1 of the tested mods is gone.', 'a removed mod is drift')
  console.assert(drift([{ path: 'a.pak_disabled', enabled: false }, { path: 'zz.pak', enabled: true }, { path: 'new.pak', enabled: true }], b) === '1 other mod was turned on.', 'a new mod turned on is drift, a switched one is not')
}
