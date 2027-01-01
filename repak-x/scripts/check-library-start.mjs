// Exercise the same hooks as startup with a fake clock and storage, without starting a game.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import ts from 'typescript'
import { lazy } from 'react'

function load(name, bindings) {
  const source = readFileSync(new URL('../src/custom/' + name + '.ts', import.meta.url), 'utf8')
    .replace(/^import .*$/gm, '').replaceAll('import.meta.env.DEV', 'false')
  const code = ts.transpileModule(source, { compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.CommonJS } }).outputText
  const exports = {}
  Function('exports', ...Object.keys(bindings), code)(exports, ...Object.values(bindings))
  return exports
}

for (const reason of ['failed listing', 'empty listing', 'storage full']) {
  test('discard the last Library snapshot on ' + reason, () => {
    const data = new Map()
    const localStorage = {
      getItem: k => data.get(k),
      removeItem: k => data.delete(k),
      setItem: (k, v) => data.set(k, v),
    }
    let current
    const { useSavedList } = load('savedList', {
      localStorage, modsRoot: () => 'c:/mods', modKey: p => p, loadoutable: () => true,
      useState: () => [current, value => { current = value }], requestAnimationFrame: fn => fn(), console: { warn() {} },
    })
    const render = () => useSavedList(() => {})
    render().finish([{ path: 'C:/mods/gone.pak', enabled: true }])
    render().show()
    assert.equal(render().rows.length, 1)
    if (reason === 'storage full') localStorage.setItem = () => { throw new Error('full') }
    render().finish(reason === 'failed listing' ? undefined : reason === 'empty listing' ? [] : [{ path: 'C:/mods/live.pak', enabled: false }])
    assert.equal(render().rows, null)
    render().show()
    assert.equal(render().rows, null, 'a new launch must not show the old rows')
  })
}

test('startup waits for setup with a saved path and skips the Library with no path', async () => {
  const app = readFileSync(new URL('../src/App.tsx', import.meta.url), 'utf8')
  const start = app.indexOf('const loadInitialData =')
  const end = app.indexOf('await listed.catch(', start)
  const startup = app.slice(start, end)
  const data = startup.indexOf('const characters =')
  const splash = startup.lastIndexOf('requestAnimationFrame(hideSplash)')
  assert.ok(start > 0 && end > start && data > 0 && splash > data)
  const source = startup.slice(0, data) + startup.slice(splash) + '} catch (e) { throw e } }'
  const js = ts.transpileModule(source, { compilerOptions: { target: ts.ScriptTarget.ES2022 } }).outputText
  for (const [path, first] of [['', true], ['', false], ['mods', true], ['mods', false]]) {
    const calls = []
    const noop = () => {}
    let resume
    const setup = new Promise(resolve => { resume = resolve })
    const bindings = {
      invoke: async name => { assert.equal(name, 'get_game_path'); return path },
      setModsRoot: noop, setGamePath: noop, setGamePathLoaded: noop, shownList: { current: null },
      saved: { show: () => calls.push('saved') }, firstLaunch: () => first,
      listMods: () => { calls.push('list'); return Promise.resolve([]) },
      showMods: listed => { calls.push('show'); return listed },
      requestAnimationFrame: noop, hideSplash: noop, modsRoot: noop, setFiltersReadFor: noop,
      waitForSetup: () => first ? setup : Promise.resolve(),
    }
    const run = Function(...Object.keys(bindings), js + '\nreturn loadInitialData()')(...Object.values(bindings))
    await new Promise(resolve => setImmediate(resolve))
    assert.deepEqual(calls, path && !first ? ['saved', 'list', 'show'] : [])
    resume()
    await run
    assert.deepEqual(calls.filter(c => c !== 'saved'), path ? ['list', 'show'] : [])
  }
})

test('an install that reads the listing on its way to the screen lists the folder once', async () => {
  const app = readFileSync(new URL('../src/App.tsx', import.meta.url), 'utf8')
  const start = app.indexOf('const showMods = async')
  const source = app.slice(start, app.indexOf('} catch (error)', start)) + '} finally {} }'
  const check = app.match(/const reload = (!list \|\| newestListing[^\n]*) \? loadMods\(\) : null/)[1]
  const js = ts.transpileModule(source, { compilerOptions: { target: ts.ScriptTarget.ES2022 } }).outputText
  const noop = () => {}
  const list = [{ path: 'C:/mods/new.pak', enabled: true }], listed = Promise.resolve(list)
  const shownList = { current: null }, newestListing = { current: listed }, loadModsSeq = { current: 0 }
  const bindings = {
    loadModsSeq, loadsRunning: { current: 0 }, shownList, console: { log: noop }, setIsModsLoading: noop, setModLoadingProgress: noop, setStatus: noop,
    invoke: () => new Promise(noop), // the other installs' names, still being read
  }
  const show = Function(...Object.keys(bindings), js + '\nreturn showMods')(...Object.values(bindings))
  const again = () => Function('list', 'listed', 'newestListing', 'shownList', 'return ' + check)(list, listed, newestListing, shownList)
  void show(listed)
  await listed
  assert.equal(again(), false)
  shownList.current = newestListing.current = null // a row changed meanwhile
  assert.equal(again(), true)
  newestListing.current = listed
  void show(listed)
  loadModsSeq.current++ // a newer load began
  await listed
  assert.equal(shownList.current, null)
})

test('a part loaded ahead shows without a loading step, and still loads on its first opening when it was not', async () => {
  const later = readFileSync(new URL('../src/custom/later.tsx', import.meta.url), 'utf8')
  const start = later.indexOf('export function held')
  const source = later.slice(start, later.indexOf('\n}', start) + 2).replace('export ', '')
  const js = ts.transpileModule(source, { compilerOptions: { target: ts.ScriptTarget.ES2022 } }).outputText
  const held = Function('lazy', js + '\nreturn held')(lazy)
  const Panel = () => null
  const make = () => held(async () => ({ default: Panel }))
  const read = p => p._init(p._payload) // what React calls to draw it: throws the promise it waits for
  const ahead = make()
  await ahead.get()
  assert.equal(read(ahead.Part), Panel)
  const { Part } = make()
  let waits
  try { read(Part) } catch (e) { waits = e }
  assert.ok(waits, 'a part nobody loaded waits for its code')
  await waits
  assert.equal(read(Part), Panel)
})

test('only the exact, unsuperseded switch consumes a rename, once', () => {
  const names = load('loadoutIdentity', {})
  const { setRowHooks, changeRows, settleRow, acceptRename, withPending } = load('optimisticRows', { ...names, ...load('ownChanges', names) })
  const from = 'M/A/Same.bak_repak', path = 'M/A/Same.pak'
  const before = [from, 'M/B/Same.bak_repak'].map(path => ({ path, enabled: false, custom_name: 'Same' }))
  let rows = before
  setRowHooks({ rows: apply => { rows = apply(rows) } })
  const toggle = () => changeRows(rows, [{ path: from, set: { path, enabled: true } }])
  const cancelled = toggle()
  assert.equal(rows[0].enabled, true)
  assert.equal(rows[1], before[1])
  cancelled.undo()
  assert.deepEqual(rows, before)
  const flip = toggle()
  const receipt = { from, path, enabled: true, listing: 1, retire: flip.retire }
  const exact = [from, path]
  assert.equal(acceptRename(receipt, exact, rows, 1), false)
  settleRow(path, path, { enabled: true })
  flip.done()
  for (const change of [undefined, [], [from], [path, from], [before[1].path, path], [...exact, 'another']]) {
    assert.equal(acceptRename(receipt, change, rows, 1), false)
  }
  assert.equal(acceptRename(receipt, exact, rows, 2), false)
  assert.equal(acceptRename(receipt, exact, before, 1), false)
  const confirmed = rows
  assert.equal(acceptRename(receipt, exact, rows, 1), true)
  assert.equal(acceptRename(receipt, exact, rows, 1), false)
  assert.equal(rows, confirmed)
  assert.equal(withPending(before), before)
})

test('the backend path wins for a legacy double ending, even across an older listing', () => {
  const names = load('loadoutIdentity', {})
  const { setRowHooks, changeRows, settleRow, markListing, withPending } = load('optimisticRows', { ...names, ...load('ownChanges', names) })
  const from = 'M/X.pak.bak_repak', predicted = names.flippedPath(from), actual = 'M/X.pak.pak'
  const before = [{ path: from, enabled: false }], older = {}
  let rows = before
  setRowHooks({ rows: apply => { rows = apply(rows) } })
  markListing(older)
  const flip = changeRows(rows, [{ path: from, set: { path: predicted, enabled: true } }])
  settleRow(predicted, actual, { enabled: true })
  flip.done()
  assert.deepEqual(rows, [{ path: actual, enabled: true }])
  assert.deepEqual(withPending(before, older), rows)
})

test('fast process checks still catch short sessions, delayed crash reports, resume and exit', async () => {
  let now = 0, next, resume, running = false, reads = 0
  const crashes = []
  const document = { hidden: false, addEventListener: (_, fn) => { resume = fn }, removeEventListener() {} }
  const { gamePoll } = load('gamePoll', {
    document, Date: { now: () => now }, clearTimeout: () => { next = undefined },
    window: { setTimeout(fn, ms) { next = { fn, ms } } },
  })
  const poll = gamePoll(async processOnly => {
    reads++
    if (!running && !processOnly) crashes.push(now)
    return running
  })
  const tick = async () => { now += next.ms; await next.fn() }
  const stop = poll.start()
  await poll.check()
  poll.launched()
  await poll.check()
  for (let i = 0; i < 40; i++) await tick()
  assert.equal(reads, 42)
  assert.deepEqual(crashes, [0, 5000, 10000, 15000, 20000])
  assert.equal(next.ms, 5000)
  poll.launched()
  await poll.check()
  document.hidden = true
  resume()
  assert.equal(next, undefined)
  now += 1000
  document.hidden = false
  resume()
  await poll.check()
  assert.equal(crashes.at(-1), now)
  running = true
  await tick()
  assert.equal(crashes.length, 6)
  assert.equal(next.ms, 5000)
  running = false
  await tick()
  assert.equal(crashes.at(-1), now)
  const last = now
  now += 4700
  poll.launched()
  await poll.check()
  assert.equal(next.ms, 300)
  await tick()
  assert.equal(crashes.at(-1), last + 5000)
  for (let i = 0; i < 40; i++) await tick()
  assert.deepEqual(crashes.slice(-5), [1, 2, 3, 4, 5].map(n => last + n * 5000))
  stop()
})

test('the checks make way for a new mod\'s update once they flagged it, and go on after it', async () => {
  const noop = () => {}, later = async () => {}, names = load('loadoutIdentity', {})
  const store = { getItem: () => null, setItem: noop, removeItem: noop, length: 0, key: noop }
  const path = 'C:/m/~mods/New_9999999_P.pak', old = 'C:/m/~mods/Old_9999999_P.pak'
  const calls = [], ended = [], heard = {}, live = { read: () => ({}), subscribe: noop, endStale: noop }
  let start
  const mods = load('brokenMods', {
    useEffect: f => f(), useSyncExternalStore: noop, localStorage: store, console: { warn: (...m) => assert.fail(m.join(' ')) },
    invoke: async (cmd, a) => {
      calls.push(cmd)
      if (cmd === 'xtra_broken_mods') return { verdicts: a.modPaths.includes(path) ? [{ path, kind: 'vfx', reason: 'x' }] : [], judged: a.modPaths }
      return { xtra_made_mods: [], xtra_scan_stopped: false, previews_available: true, vfx_check_usmap_update: {} }[cmd] ?? 0
    },
    emit: later, emitTo: later, listen: async (n, f) => { heard[n] = f; return noop }, window: { addEventListener: noop, removeEventListener: noop },
    isModLoader: () => false, releaseScan: later, scanEnded: (...e) => ended.push(e), scanHeld: () => false, scanPlan: noop, scanStage: noop, scanStarted: noop, unlessHeld: p => p,
    modBase: names.modBase, modStem: names.modStem, ownCode: async () => ({ scans: true, fallback: true }), settled: later, ownStart: () => () => true, startCheck: (own, wait, ready, go) => { start = go; return noop },
    dismissedIn: () => false, dismissals: live, noticeKey: p => p.toLowerCase(), reasonHash: noop,
  })
  const run = async list => { mods.useBrokenWatch(list.map(path => ({ path })), later); start(); await until(() => ended.length) }
  const until = async done => { for (let i = 0; i < 500 && !done(); i++) await new Promise(r => setImmediate(r)); assert.ok(done(), String(calls)) }
  await run([old])
  assert.deepEqual([ended.pop(), calls.includes('run_texcheck')], [[true, true], true], 'no new mod: the whole run')
  calls.length = 0
  mods.addNewMod({ path }, [], null)
  await run([old, path])
  assert.deepEqual(ended.pop(), [true, false], 'it ends early, so the update can start')
  assert.ok(!calls.includes('vfx_check_usmap_update') && !calls.includes('run_texcheck') && calls.at(-1) === 'xtra_scan_release', String(calls))
  assert.ok([...mods.newMods.values()][0].early && mods.isUpdating(path) && !mods.scannedYet({ path }), 'told, and still to be scanned')
  calls.length = 0
  mods.scanOn()
  await until(() => ended.length)
  assert.deepEqual([ended.pop(), calls.includes('run_texcheck'), mods.scannedYet({ path })], [[true, true], true, true], 'the rest runs after it, and only once does it make way')
})

// both modules as the app joins them, one new mod installed: how often the checks start by themselves
async function installed({ game = false, locked = false, flagged = false }) {
  const noop = () => {}, later = async () => {}, names = load('loadoutIdentity', {})
  const path = 'C:/m/~mods/New_9999999_P.pak', list = [{ path, modified_date: 1 }], heard = {}, done = []
  const state = { game, locked, checks: 0, updates: 0 }
  const window = { addEventListener: (n, f) => { if (n === 'scan') done.push(f) }, removeEventListener: noop }
  const invoke = async (cmd, a) => {
    await new Promise(r => setImmediate(r))
    if (cmd === 'xtra_scan_stopped') return a?.start ? state.locked : state.game
    if (cmd === 'xtra_broken_mods') { if (state.game) throw 'read once the game is closed'; return { verdicts: flagged ? [{ path, kind: 'vfx', reason: 'x' }] : [], judged: [path] } }
    return { xtra_made_mods: [], xtra_vfx_put_in: 'x', check_game_running: state.game }[cmd] ?? 0
  }
  let start
  const mods = load('brokenMods', {
    useEffect: f => f(), useSyncExternalStore: noop, localStorage: { getItem: () => null }, console: { warn: noop }, invoke, window,
    emit: later, emitTo: later, listen: async (n, f) => { heard[n] = f; return noop }, isModLoader: () => false, releaseScan: later, scanHeld: () => false, scanPlan: noop, scanStage: noop,
    scanStarted: () => { state.checks++ }, scanEnded: () => done.forEach(f => f()), unlessHeld: p => p, modBase: names.modBase, modStem: names.modStem, ownCode: async () => ({ scans: true, fallback: true }),
    settled: later, ownStart: () => () => true, startCheck: (own, wait, ready, go) => { start = go; return noop }, dismissedIn: () => false, dismissals: { read: () => ({}), subscribe: noop, endStale: noop }, noticeKey: p => p.toLowerCase(), reasonHash: noop,
  })
  const auto = load('vfx/autoUpdate', {
    ...mods, useRef: v => ({ current: v }), useEffect: f => { f() }, invoke, namesMore: noop, SCAN_DONE: 'scan', UPDATE_FREE: 'free', RECENTLY_DELETED: {}, prefOn: () => true, useUiPref: () => true, onRunChange: () => noop, window, console,
    fileKey: p => names.modStem(p.replace(/\\/g, '/')).toLowerCase(), runLock: async () => state.locked ? {} : null,
    // an update that could not start
    vfxQuick: async () => ({ newBatch: () => ({ held: false }), endBatch: later, nameOf: p => p, cleanUpdate: () => false, updateVfxModInPlace: async () => { state.updates++; return 'later' } }),
  })
  auto.useAutoUpdate(list, {}, noop, game)
  mods.useBrokenWatch(list, later)
  auto.queueNewMods([path], list)
  start()
  for (let i = 0; i < 400; i++) await new Promise(r => setImmediate(r))
  return state
}
test('a new mod that waits never starts the checks over and over', async () => {
  assert.equal((await installed({ game: true })).checks, 1, 'the game is open')
  assert.equal((await installed({ locked: true })).checks, 1, 'another update runs')
  const { checks, updates } = await installed({ flagged: true })
  assert.deepEqual([checks, updates > 0], [2, true], 'a run that made way goes on once')
})
