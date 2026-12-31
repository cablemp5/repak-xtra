// A new mod from its install to its automatic update: the app's own checks, queue, and update run against a made-up mods folder.
// Everything that takes time ends in a random order. Usage: node scripts/check-new-mods.mjs [rounds] [src folder] [seed]
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import { pathToFileURL } from 'node:url'
import ts from 'typescript'

const src = process.argv[3] ? pathToFileURL(process.argv[3] + '/') : new URL('../src/', import.meta.url)
const compiled = new Map()
function load(name, bindings) {
  if (!compiled.has(name)) {
    const text = readFileSync(new URL('custom/' + name + '.ts', src), 'utf8').replace(/^import .*$/gm, '').replaceAll('import.meta.env.DEV', 'false')
    compiled.set(name, Function('exports', 'env', 'with (env) {' + ts.transpileModule(text, { compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.CommonJS } }).outputText.replace('"use strict";', '') + '\n}'))
  }
  const exports = {}
  compiled.get(name)(exports, bindings)
  return exports
}
const names = load('loadoutIdentity', {})
const noop = () => {}

function world(seed) {
  let s = seed
  const random = () => { s = (s + 0x6d2b79f5) | 0; let t = Math.imul(s ^ (s >>> 15), 1 | s); t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t; return ((t ^ (t >>> 14)) >>> 0) / 4294967296 }
  const pick = n => Math.floor(random() * n)
  const w = { random, pick, disk: new Map(), receipts: new Map(), checked: new Set(), tries: new Map(), said: new Set(), installs: [], game: false, lock: null, scanning: false, stops: false, stopped: false, auto: true, scans: 0, log: [], pending: false }

  // ---- what takes time: each ends when it is picked
  const ops = []
  w.after = (work = noop, front = false) => new Promise((ok, no) => ops.push({ front, go: async () => { try { ok(await work()) } catch (e) { no(e) } } }))
  const settle = async () => { for (let i = 0; i < 25; i++) await null }
  w.step = async () => { if (!ops.length) return false; const [op] = ops.splice(pick(ops.length), 1); await op.go(); await settle(); return true }
  w.first = async () => { const [op] = ops.splice(0, 1); await op?.go(); await settle(); return Boolean(op) }
  w.drain = async () => { for (let n = 0; ops.length || await new Promise(r => setImmediate(() => r(ops.length))); ) { assert.ok(++n < 6000, 'it never comes to rest'); await w.step() } }

  // ---- events
  const heard = new Map()
  const listen = async (n, f) => { const l = heard.get(n) ?? new Set(); heard.set(n, l); l.add(f); return () => { l.delete(f) } }
  const emit = async (n, payload) => { void w.after(() => [...heard.get(n) ?? []].forEach(f => f({ payload }))) }
  const window = { addEventListener: (n, f) => { void listen('window ' + n, f) }, removeEventListener: (n, f) => { heard.get('window ' + n)?.delete(f) } }
  const setLock = to => { w.lock = to; void emit('vfx_lock_changed', to) }

  // ---- the folder and the backend
  const base = path => names.modStem(path.replace(/\\/g, '/').split('/').pop()).toLowerCase()
  const pathOf = d => `C:/m/~mods/${d.name}_9999999_P.${d.on ? 'pak' : 'bak_repak'}`
  const at = path => [...w.disk.values()].find(d => base(pathOf(d)) === base(path))
  let ids = 0
  w.put = (name, old, on = true) => { const d = { name, old, on, id: ++ids }; w.disk.set(name, d); return d }
  const answers = {
    xtra_scan_stopped: a => { if (!a?.start) { const was = w.stopped; w.stopped = false; return was } if (w.lock) return true; w.scanning = true; w.stopped = false; return false },
    xtra_scan_release: () => { w.scanning = false },
    xtra_scan_native: a => { if (w.game || w.stops) { w.stopped = true; return 0 } for (const p of a.only ?? a.modPaths) { const d = at(p); if (d) w.checked.add(d.id); else w.stopped = true } return 1 },
    xtra_broken_mods: a => { if (w.game) throw 'read once the game is closed'
      const there = a.modPaths.filter(at)
      return { judged: there, verdicts: there.filter(p => at(p).old && w.checked.has(at(p).id)).map(path => ({ path, kind: 'vfx', reason: 'old', stamp: `g|${at(path).id}` })) } },
    xtra_made_mods: () => [], previews_available: () => false, vfx_check_usmap_update: () => ({}),
    xtra_vfx_put_in: a => w.receipts.get(base(a.modPath)) ?? null, check_game_running: () => w.game,
    xtra_vfx_never_touch: a => a.modPaths.map(path => ({ path, state: 'ordinary' })), xtra_vfx_ready: () => { if (w.game) throw { kind: 'locked' } },
    get_game_path: () => 'C:/m/~mods', vfx_get_settings: () => ({ usmapPath: 'u' }), vfx_usmap_exists: () => true,
  }
  const invoke = (cmd, a) => w.after(() => answers[cmd]?.(a) ?? 0)
  // an update: from the files that are there, and only of what the install put in
  const fixVfxMod = async o => {
    const d = at(o.modPath), id = d?.id
    const no = (status, error) => ({ status, error, warnings: [], counts: { left: 0, ownGame: 0 }, name: o.modPath })
    if (!d || (o.installedAs && o.installedAs !== id)) return no('refused', 'another copy')
    if (o.automatic) w.tries.set(id, (w.tries.get(id) ?? 0) + 1)
    await w.after()
    if (w.game || at(o.modPath)?.id !== id) return no('refused', 'changed')
    if (random() < 0.3) return no('failed', 'x')
    Object.assign(d, { id: ++ids, old: false })
    void w.loadMods() // the folder watcher
    return { ...no('fixed'), placed: { source: pathOf(d), fixed: pathOf(d), original: pathOf(d) } }
  }

  // ---- the modules
  const events = { listen, emit, emitTo: async () => {}, window, invoke, localStorage: { getItem: () => null, setItem: noop }, console: { warn: noop, error: (...e) => { throw Error(e.join(' ')) } }, Date: { now: () => 0 } }
  const hooks = { slots: [], at: 0, effects: [] }
  const useRef = v => (hooks.slots[hooks.at++] ??= { current: v })
  const useEffect = (run, deps) => { const slot = (hooks.slots[hooks.at++] ??= {}); if (!slot.deps || !deps || deps.some((d, i) => d !== slot.deps[i])) { slot.deps = deps ?? []; hooks.effects.push(() => { slot.end?.(); slot.end = run() }) } }
  const SCAN_DONE = 'scan-done'
  const mods = load('brokenMods', { ...events, ...names, useEffect, useSyncExternalStore: noop, isModLoader: () => false, releaseScan: async () => {}, scanHeld: () => false, scanPlan: noop, scanStage: noop,
    scanStarted: () => { w.pending = true; w.scans++ }, scanEnded: done => { w.pending = !done; [...heard.get('window ' + SCAN_DONE) ?? []].forEach(f => f()) }, unlessHeld: p => p, ownCode: async () => ({ scans: true, fallback: true }), settled: async () => {},
    ownStart: () => () => true, startCheck: (own, wait, ready, go) => { let over = false; void w.after(() => { if (!over) go() }); return () => { over = true } },
    dismissedIn: () => false, dismissals: { read: () => ({}), subscribe: noop, endStale: noop }, noticeKey: p => p.replace(/\\/g, '/').toLowerCase(), reasonHash: noop })
  w.mods = mods
  const claimRun = token => w.after(() => { if (w.scanning || (w.lock && w.lock.token !== token)) return false; if (!w.lock) setLock({ token }); return true })
  const releaseRun = token => w.after(() => { if (w.lock?.token === token) setLock(null) })
  const runLock = () => w.after(() => w.lock)
  const quick = load('vfx/quick', { ...events, ...mods, ...names, scanPending: () => w.pending, opKind: e => e?.kind, opText: String, runOp: async (_, ask) => { await ask(); return { value: 1 } }, ENCRYPTED: 'Encrypted: ', modKey: p => p, nameKey: p => p, renameModKey: noop, renameSource: noop,
    readFilter: noop, utocOf: p => p, openUpdater: noop, sendReport: noop, fixInUpdater: noop, NEVER_TOUCH: '', NEVER_UNSURE: '', plainToastError: String, readAhead: async () => false, readAheadDone: async () => {}, STEPS: ['x'], fixVfxMod, isPartialRepair: () => false, omittedText: () => '', repairOutcome: () => '', failText: () => ({ text: '' }),
    claimRun, releaseRun, runLock, newRunToken: () => `t${++ids}`, readKeepEncrypted: () => false, readNaming: () => 'broken', readOriginals: () => 'trash', readRepairPolicy: () => 'bestEffort', readSafety: () => 'off', updateFree: () => { void emit('window free') }, markOwn: noop, fileName: p => p.split('/').pop(), RECENTLY_DELETED: '', openSettings: noop })
  const auto = load('vfx/autoUpdate', { ...events, ...mods, useRef, useEffect, namesMore: noop, SCAN_DONE, RECENTLY_DELETED: '', prefOn: () => w.auto, useUiPref: () => w.auto, onRunChange: f => { void listen('vfx_lock_changed', e => f(e.payload)); return noop }, runLock, UPDATE_FREE: 'free',
    vfxQuick: async () => quick, fileKey: p => names.modStem(p.replace(/\\/g, '/')).toLowerCase() })
  w.queue = (d, list) => { w.receipts.set(base(pathOf(d)), d.id); auto.queueNewMods([pathOf(d)], list) }

  // ---- the app: its list, its listings, and its renders
  const note = mods.noteListing ?? (x => x), alert = { showAlert: () => 1, updateToast: noop, dismissAlert: noop, warning: title => { w.said.add(title[0]) }, info: noop }
  let shown = [], seq = 0, running = false, reading = Promise.resolve(), drawn = true, drawnRows = []
  const render = () => { hooks.at = 0; drawnRows = shown; mods.useBrokenWatch(shown, async () => {}); auto.useAutoUpdate(shown, alert, w.loadMods, running); hooks.effects.splice(0).forEach(f => f()) }
  const draw = () => { if (drawn) { drawn = false; void w.after(() => { drawn = true; render() }) } }
  const set = next => { shown = next; draw() }
  const listMods = () => { const mine = reading.then(() => w.after(() => note([...w.disk.values()].map(d => ({ path: pathOf(d), files_stamp: `|${d.id}` }))))); reading = mine; return mine }
  const showMods = async listing => { const mine = ++seq, list = await listing; await w.after(); if (mine === seq) set(note([...list], list)); return list }
  w.listMods = listMods
  w.loadMods = () => showMods(listMods())
  render()

  // ---- what happens to it
  const NAMES = ['A', 'B', 'C'], some = () => NAMES[pick(3)], redraw = () => { void w.loadMods() }
  w.gone = new Set()
  w.act = {
    install: async (name = some(), old = random() < 0.8) => {
      const before = w.disk.get(name), d = w.put(name, old), file = pathOf(d)
      if (before) w.gone.add(before.id)
      w.receipts.set(base(file), d.id)
      const install = { id: d.id, name, auto: w.auto }
      w.installs.push(install)
      const listed = listMods()
      if (random() < 0.6) void showMods(listed)
      void w.after().then(() => w.after(redraw)) // the folder watcher
      const list = await listed
      for (let i = pick(4); i > 0; i--) await w.after()
      if (random() < 0.4) redraw()
      auto.queueNewMods([file], list)
      if (!w.auto) install.auto = false
    },
    replace: () => { const d = w.disk.get(some()); if (!d) return; w.gone.add(d.id); w.put(d.name, random() < 0.7, d.on); redraw() },
    remove: () => { const d = w.disk.get(some()); if (!d) return; w.gone.add(d.id); w.disk.delete(d.name); redraw(); // undone once it is off the list
      if (random() < 0.5) void w.after().then(() => w.after()).then(() => w.after(() => { if (!w.disk.has(d.name) && !drawnRows.some(m => base(m.path) === base(pathOf(d)))) { w.disk.set(d.name, d); redraw() } })) },
    toggle: () => { const d = w.disk.get(some()); if (!d || w.game) return; const was = pathOf(d); d.on = !d.on; set(shown.map(m => m.path === was ? { ...m, path: pathOf(d) } : m)); redraw() },
    byHand: () => { const m = shown[pick(shown.length || 1)]; if (m) void quick.updateVfxModInPlace(m, alert, w.loadMods) },
    // the Mod Updater page's run, by the calls it makes (check-updater-run.mjs runs the page's own)
    batch: async () => {
      const list = shown.filter(() => random() < 0.7), token = `b${++ids}`
      if (!list.length || w.pending || !await claimRun(token)) return
      mods.startUpdates?.(list.map(m => m.path))
      for (const m of list) { const r = random() < 0.2 ? null : await fixVfxMod({ modPath: m.path }); mods.endUpdate?.(m.path, Boolean(r?.placed)) }
      await releaseRun(token)
      redraw()
      await emit('xtra-verdicts-changed')
    },
    game: (on = !w.game) => { w.game = on; void w.after(() => { running = w.game; draw(); if (!w.game && w.pending) void emit('xtra-verdicts-rescan', null) }) },
    lock: () => { if (!w.lock && !w.scanning) setLock({ token: 'other' }); else if (w.lock?.token === 'other') setLock(null) },
    stops: () => { w.stops = !w.stops },
    setting: (on = !w.auto) => { w.auto = on; if (!on) w.installs.forEach(i => { i.auto = false }); draw() },
  }
  w.rest = async () => {
    if (w.game) w.act.game(false)
    if (w.lock?.token === 'other') setLock(null)
    w.stops = false
    await w.drain()
    if (w.pending) { void emit('xtra-verdicts-rescan', null); await w.drain() }
    void emit('window focus')
    await w.drain()
    const left = [...w.disk.values()], paths = left.map(pathOf)
    assert.deepEqual(shown.map(m => m.path + m.files_stamp).sort(), left.map(d => `${pathOf(d)}|${d.id}`).sort(), 'the list shows the folder')
    for (const [i, d] of left.entries()) {
      assert.ok(!mods.isUpdating(paths[i]), `${d.name} shows as updating for good`)
      assert.equal(Boolean(mods.verdictOf(paths[i])), d.old, `${d.name} ${d.old ? 'still needs an update and does not say so' : 'needs none and says so'}`)
    }
    for (const { id, name, auto } of w.installs) {
      const tries = w.tries.get(id) ?? 0
      // one put in before an earlier install of the same mod was told of can get that one's try too
      assert.ok(tries <= w.installs.filter(i => i.name === name && i.id <= id).length && (tries <= 1 || w.installs.some(i => i.name === name && i.id < id && !w.tries.get(i.id))), `an install was tried ${tries} times`)
      const d = left.find(x => x.id === id)
      if (auto && d?.old && !w.gone.has(id)) assert.ok(tries || w.said.has(name), `${name} was installed, never tried, and nothing said so`)
    }
  }
  return w
}

const told = []
const check = async (what, run) => { try { await run(); console.log('PASS', what) } catch (e) { told.push(what); console.log('FAIL', what + ':', String(e.message).split('\n')[0]) } }
const from = Number(process.argv[4]) || 1, rounds = Number(process.argv[2]) || 3000
const start = async seed => { const w = world(seed); w.put('Z', false); void w.loadMods(); await w.drain(); return w }

await check('a mod installed again while another one is being updated gets its own update', async () => {
  for (let seed = 1; seed <= 40; seed++) {
    const w = await start(seed)
    void w.act.install('A', true); void w.act.install('B', true)
    for (let i = 0; i < 400 && !w.tries.size; i++) await w.step()
    void w.act.install('B', true)
    await w.rest()
  }
})
await check('an install told by a listing older than the one on screen never waits for good', async () => {
  for (let seed = 1; seed <= 40; seed++) {
    const w = await start(seed)
    const put = w.put('A', true), listed = w.listMods()
    await w.drain()
    w.gone.add(put.id)
    w.put('A', false)
    void w.loadMods()
    await w.drain()
    w.queue(put, await listed)
    await w.drain()
    w.disk.set('A', put) // the first file comes back later, by hand
    void w.loadMods()
    await w.rest()
    assert.equal(w.tries.size, 0, 'the one that was replaced still waited')
  }
})
let scans = 0
await check(`${rounds} random rounds come to rest with every mod told right`, async () => {
  for (let seed = from; seed < from + rounds; seed++) {
    const w = await start(seed), acts = Object.keys(w.act), done = []
    try {
      for (let i = 4 + w.pick(16); i > 0; i--) {
        const act = w.random() < 0.35 ? 'install' : acts[w.pick(acts.length)]
        done.push(act)
        void w.act[act]()
        for (let n = w.pick(14); n > 0; n--) await w.step()
      }
      await w.rest()
      // each change, update, lock, and game may ask for a few runs, and nothing else may
      const causes = done.length + w.tries.size + 2
      assert.ok(w.scans <= causes * 8, `${w.scans} runs of the checks for ${causes} causes`)
      scans += w.scans
    } catch (e) { throw Error(`seed ${seed}, ${done.join(' ')}: ${e.message}`) }
  }
})
if (told.length) process.exit(1)
console.log(`PASS new mods: ${rounds} rounds, ${(scans / rounds).toFixed(1)} runs of the checks a round`)
