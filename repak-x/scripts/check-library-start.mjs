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
