// Exercise the same hooks as startup with a fake clock and storage, without starting a game.
import { test } from 'node:test'
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import ts from 'typescript'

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

test('only the exact, unsuperseded switch consumes a rename, once', () => {
  const names = load('loadoutIdentity', {})
  const { setRowHooks, changeRows, settleRow, acceptRename, withPending } = load('optimisticRows', names)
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
  const { setRowHooks, changeRows, settleRow, markListing, withPending } = load('optimisticRows', names)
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
