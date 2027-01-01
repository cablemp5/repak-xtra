// Drives the Mod Updater page's own run with everything around it stood in for: Cancel, an open game, and the engine on and off
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import vm from 'node:vm'
import { fileURLToPath } from 'node:url'
import ts from 'typescript'

const file = fileURLToPath(new URL('../src/custom/vfx/VfxUpdaterWindow.tsx', import.meta.url))
const tree = ts.createSourceFile(file, readFileSync(file, 'utf8'), ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX)
const parts = new Map()
const visit = node => {
  if (ts.isVariableDeclaration(node) && node.initializer) { const n = node.name.getText(tree); if (!parts.has(n)) parts.set(n, node.initializer.getText(tree)) }
  if (ts.isFunctionDeclaration(node) && node.name) parts.set(node.name.text, node.getText(tree))
  ts.forEachChild(node, visit)
}
visit(tree)
const pipeline = ts.createSourceFile('pipeline.ts', readFileSync(new URL('../src/custom/vfx/pipeline.ts', import.meta.url), 'utf8'), ts.ScriptTarget.Latest, true)
for (const statement of pipeline.statements.filter(ts.isVariableStatement)) for (const decl of statement.declarationList.declarations) {
  const name = decl.name.getText(pipeline)
  if (['omittedEffects', 'omittedAssets', 'incompleteAssets', 'isPartialRepair'].includes(name)) parts.set(name, decl.initializer.getText(pipeline))
}
const part = name => { assert.ok(parts.has(name), `${name} exists`); return parts.get(name) }

// Closing Advanced detaches the log without losing new entries or changing a published snapshot.
{
  const code = ts.transpileModule(part('updaterLog') + '\nupdaterLog()', { compilerOptions: { target: ts.ScriptTarget.ES2022 } }).outputText
  const log = vm.runInNewContext(code)
  let changed = 0
  const close = log.subscribe(() => changed++)
  log.add('first', 'warning')
  const first = log.read()
  assert.equal(first[0].type, 'warning')
  assert.equal(first, log.read())
  close()
  for (let i = 1; i <= 1001; i++) log.add(String(i))
  assert.equal(changed, 1)
  assert.equal(first.length, 1)
  assert.equal(log.read().length, 1000)
  assert.equal(log.read()[0].text, '2')
  assert.equal(log.read().at(-1).text, '1001')
  assert.equal(new Set(log.read().map(l => l.id)).size, 1000)
}

const code = ts.transpileModule([
  part('runGroups'), ...['fileName', 'rowKey', 'isDone', 'bareReport', 'omittedEffects', 'omittedAssets', 'incompleteAssets', 'isPartialRepair', 'settled'].map(n => `const ${n} = ${part(n)}`), `globalThis.run = ${part('run')}`,
].join('\n'), { compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.CommonJS } }).outputText

const norm = p => p.replace(/\\/g, '/').toLowerCase()
const counts = { updated: 1, same: 0, added: 0, passed: 0, left: 0, ownGame: 0, animations: 0, unreadable: 0, changes: 1, relaid: 0 }
const mod = (name, more = {}) => ({ path: `C:/mods/${name}_9999999_P.pak`, utoc: `C:/mods/${name}_9999999_P.utoc`, enabled: true, name, ...more })

/** One run over `mods`. `fix` answers for each. */
async function go({ mods, job = {}, needs = mods, verdicts = [], saved = new Map(), waits = new Map(), engine = false, fix = () => 'fixed', ready = () => null, during = () => {}, retire = () => null, asked = () => {}, scope: more = {} }) {
  const said = { moved: [], progress: [], fixed: [], jobs: [], retired: [], busy: false, released: 0, dropped: 0, done: 0, runs: {}, batch: null, log: [], ended: [], onWay: [] }
  const cancel = { current: false }, ref = current => ({ current })
  const fixVfxMod = async o => {
    said.fixed.push(o.modPath)
    said.onWay.push([...onWay].map(p => mods.find(m => m.path === p).name).join(''))
    await during(said, cancel, o)
    const status = o.cancelled() ? 'cancelled' : fix(o)
    return { ...(status === 'fixed' ? { placed: { source: o.modPath, fixed: o.modPath + ' new', original: o.modPath } } : {}), mod: o.modPath, name: o.modPath, status, assets: [], warnings: [], counts, ms: 1, steps: [], ...(status === 'failed' ? { next: 'page', error: 'x' } : {}) }
  }
  const nothing = () => {}, onWay = new Set() // what the Library shows as updating
  const scope = vm.createContext({
    console, Date, Map, Set, Promise, setTimeout, performance, norm,
    useCallback: f => f, asking: ref(false), scanning: ref(false), incomplete: false, listedAt: 1, reload: 1, cancel, scanVersion: ref(0),
    modsRef: ref(mods), waitsRef: ref(waits), savedRef: ref(saved), verdictsRef: ref(verdicts), usmapRef: ref('u'), myToken: ref(null), calledOff: ref(0),
    usmap: 'u', paks: 'p', originals: 'off', keepName: true, safeOff: true, safety: 'off', keepEncrypted: false, repairPolicy: 'bestEffort',
    actNeeds: new Map(needs.map(m => [norm(m.path), 'old'])), ENCRYPTED: 'Encrypted:', NEVER_TOUCH: 'never', WAITS: 'waits', PARTLY: 'partly', FIXED_EVENT: 'f', modKey: p => p, nameKey: p => p, renameSource: nothing, renameModKey: (from, to) => said.moved.push([from, to, said.released]),
    setJob: j => said.jobs.push(typeof j === 'function' ? j(null) : j), setHolding: nothing, setCancelling: nothing, setBusy: on => { said.busy = on }, setChosen: nothing, setTicks: nothing, setFlipped: nothing,
    setOffError: nothing, setHeld: nothing, setAtRisk: nothing, setOpen: nothing, setSaved: nothing, setWaits: nothing, moveTo: nothing, cue: nothing, rememberTime: nothing,
    setRuns: f => { said.runs = f(said.runs) }, setBatch: b => { said.batch = typeof b === 'function' ? b(said.batch) : b },
    patch: (k, p) => { said.runs[k] = { ...said.runs[k], ...p } }, publish: p => said.progress.push(p), addLog: t => said.log.push(t),
    keepAsked: ks => ks, dismissedNow: () => new Map(), withoutNeverTouch: async ps => { asked(said, cancel); return ps }, plural: (n, w) => `${n} ${w}`, progressText: () => ({ head: '', sub: '' }),
    invoke: async (name, a) => { if (name === 'xtra_vfx_ready') { const e = ready(a, cancel); if (e) throw e } }, runOp: async (_, work) => { await work(); return { value: null } },
    opKind: e => e?.kind, opText: e => String(e?.text ?? e),
    retireUnsafe: async (path, _, snapshot) => { said.retired.push([path, snapshot ?? null]); const e = retire(snapshot); if (e) throw e; return path.replace('.pak', '.bak_repak') },
    refusal: e => (/^\[refused\] /.test(String(e?.message ?? e)) ? String(e?.message ?? e).slice(10) : null), neverTouched: () => false,
    newRunToken: () => 't', claimRun: async () => true, runLock: async () => null, releaseRun: async () => { said.released++ }, readFilter: () => ({}),
    startUpdates: ps => { const added = ps.filter(p => !onWay.has(p)); added.forEach(p => onWay.add(p)); return added }, endUpdate: (p, changed) => { onWay.delete(p); said.ended.push([p, changed]) },
    readAhead: async () => engine, readAheadDone: async () => { said.done++ }, fixVfxMod,
    runsAhead: () => ({ take: o => { said.took = (said.took ?? 0) + 1; return fixVfxMod(o) }, drop: async () => { said.dropped++ } }),
    canRetry: r => r.status === 'cancelled' || (r.status === 'refused' && !r.never) || r.next === 'again', failText: () => ({ text: '' }), isUnsupported: () => false, emit: async () => {}, emitTo: async () => {}, verdictsChanged: async () => {},
    ...more,
  })
  vm.runInContext(code, scope)
  await scope.run({ keys: mods.map(m => norm(m.path)), own: true, ...job })
  said.last = said.progress.at(-1)
  assert.equal(onWay.size, 0, 'no mod of a run that ended shows as updating')
  return said
}
const [a, b, c] = ['A', 'B', 'C'].map(n => mod(n)), key = m => norm(m.path)
const same = (got, want, text) => assert.deepEqual(JSON.parse(JSON.stringify(got)), want, text)

const partial = await go({ mods: [a, b], scope: {
  fixVfxMod: async o => ({ mod: o.modPath, name: o.modPath, status: 'fixed', counts: { ...counts, ownGame: Number(o.modPath === a.utoc) }, assets: [], warnings: [], ms: 1, steps: [] }),
} })
same([partial.last.fixed, partial.last.partial, partial.batch.get(key(a)), partial.batch.get(key(b))], [2, 1, 'partial', 'full'], 'the row and the finish line both show the partial update')

// A fast run sends every loadout change. Folder reads are grouped, then the final list is requested even on Cancel.
for (const stop of [true, false]) {
  let now = 10
  const fixes = [], lists = []
  const result = await go({ mods: [a, b, c], nexus: null, scope: {
    performance: { now: () => now },
    fixVfxMod: async o => {
      const m = [a, b, c].find(x => x.utoc === o.modPath)
      return { mod: m.utoc, name: m.name, status: stop && m === c ? 'cancelled' : 'fixed', counts, assets: [], warnings: [], ms: 1, steps: [],
        placed: stop && m === c ? undefined : { source: m.path, fixed: m.path, original: m.path + '.old' } }
    },
    emitTo: async (target, event, data) => {
      if (target === 'main' && event === 'f') { fixes.push([data.from, data.deferReload]); now += 550 }
    },
    emit: async event => { if (event === 'mods_dir_changed') lists.push(event) },
  } })
  same(fixes, [[a.path, false], [b.path, true], [c.path, false]].slice(0, stop ? 2 : 3), 'each update is announced, with the folder reads grouped')
  same([result.released, lists.length], [1, 1], 'one final folder refresh')
}

for (const engine of [false, true]) {
  const how = engine ? 'engine on' : 'engine off'
  const all = await go({ mods: [a, b, c], engine, fix: o => o.modPath === b.utoc ? 'failed' : 'fixed' })
  same([all.last.phase, all.last.fixed, all.last.failed], ['failed', 2, 1], `${how}: one that failed is counted as one that can't be updated`)
  assert.equal(all.batch.get(key(b)), 'todo', `${how}: and never shown as updated`)
  same([all.onWay, all.ended.map(e => e[1])], [['ABC', 'BC', 'C'], [true, true, true]], `${how}: the Library shows each as updating until it ended, and no old badge before the next check`)
  assert.equal(all.took ?? 0, engine ? 3 : 0, `${how}: runs come from ${engine ? 'the ones started ahead' : 'the plain route'}`)
  assert.deepEqual([all.released, all.done, all.dropped], [1, 1, engine ? 1 : 0], `${how}: the lock and what was read ahead are let go`)
  const stopped = await go({ mods: [a, b, c], engine, during: (said, cancel, o) => { if (o.modPath === b.utoc) cancel.current = true } })
  same([stopped.fixed.length, stopped.last.phase, stopped.batch.get(key(a)), stopped.batch.get(key(b)), stopped.batch.get(key(c))], [2, 'idle', 'full', 'todo', 'todo'], `${how}: Cancel keeps what went in and starts nothing more`)
  assert.deepEqual([stopped.released, stopped.done], [1, 1], `${how}: and lets go of the lock`)
  const gone = await go({ mods: [a, b], engine, during: () => { throw new Error('gone') } })
  same([gone.released, gone.done, gone.busy, gone.last.phase, gone.last.retry], [1, 1, false, 'failed', 2], `${how}: an unexpected error lets go of the lock, says so, and leaves the page usable`)
}
for (const [what, scope] of [['the time could not be saved', { rememberTime: () => { throw new Error('full') } }], ['before the first mod', { readFilter: () => { throw new Error('full') } }], ['what was read ahead', { readAheadDone: async () => { throw new Error('full') } }]]) {
  const thrown = await go({ mods: [a], scope })
  same([thrown.released, thrown.busy, thrown.last.phase], [1, false, thrown.fixed.length && what !== 'the time could not be saved' ? 'done' : 'failed'], `${what}: the lock is let go`)
  if (what === 'the time could not be saved') assert.equal(thrown.batch.get(key(a)), 'full', 'the completed row survives a timing error')
}
for (const scope of [{}, { rememberTime: () => { throw new Error('full') } }, { emitTo: async () => { throw new Error('gone') } }])
  same((await go({ mods: [a], nexus: null, scope })).moved, [[a.utoc, a.utoc + ' new', 0]], 'the loadouts hold the update before the lock goes, whatever fails after it')
const unready = await go({ mods: [a], scope: { claimRun: async () => { throw new Error('gone') } } })
same([unready.last.phase, unready.busy], ['blocked', false], 'an error before the start says the update did not start')

// a mod that can only be turned off: the copy that was checked, never one put in its place
const crasher = mod('D', { risky: 'old bones', checked: 'was' })
const offNow = await go({ mods: [a, crasher] })
same([offNow.retired, offNow.last.off], [[[crasher.path, 'was']], 1], 'the copy that was checked is turned off')
const swapped = await go({ mods: [a, crasher], retire: was => (was === 'was' ? new Error('[refused] The mod changed.') : null) })
same([swapped.last.off ?? 0, swapped.runs[key(crasher)].status, swapped.last.fixed], [0, 'refused', 1], 'one replaced meanwhile stays on')
let questions = 0
const late = await go({ mods: [a, crasher], asked: (_, cancel) => { if (++questions === 2) cancel.current = true } })
same([late.retired, late.last.off ?? 0], [[], 0], 'Cancel while the last question is asked turns nothing off')
const unread = await go({ mods: [mod('D', { risky: 'old bones' })] })
same([unread.retired, unread.last.phase, unread.last.retry], [[], 'failed', 1], 'one whose files could not be read is not turned off either')

const stopping = await go({ mods: [a], ready: (_, cancel) => { cancel.current = true; return null } })
same([stopping.fixed.length, stopping.jobs.length, stopping.last.phase], [0, 0, 'idle'], 'Cancel while the update gets ready changes no mod')

// a refusal about one mod leaves the rest to go on, one that covers all mods stops them
for (const engine of [false, true]) {
  const changed = await go({ mods: [a, b, c], engine, fix: o => o.modPath === b.utoc ? 'refused' : 'fixed' })
  same([changed.fixed, changed.last.fixed, changed.last.retry, changed.last.failed], [[a.utoc, b.utoc, c.utoc], 2, 1, 0], 'the mod after a refused one is still updated')
  same([changed.runs[key(b)].status, changed.batch.get(key(b))], ['refused', 'todo'], 'and the refused one can be updated again')
  let shut = false
  const all = await go({ mods: [a, b, c], engine, fix: o => { shut = o.modPath === b.utoc; return shut ? 'refused' : 'fixed' }, ready: () => shut ? { kind: 'busy' } : null })
  same([all.fixed, all.last.fixed, all.last.retry], [[a.utoc, b.utoc], 1, 2], 'a reason that covers all mods stops the rest')
}

// one container in two rows, and a game that is open
const off2 = { ...a, path: a.path.replace('.pak', '.bak_repak'), enabled: false }
const twice = await go({ mods: [a, off2] })
assert.deepEqual(twice.fixed, [a.utoc], 'one mod in two rows is rebuilt once')
let open = 2
const game = await go({ mods: [a], ready: ask => !ask.run && open-- > 0 ? { kind: 'game_running' } : null })
same([game.progress.filter(p => p.phase === 'game').length, game.fixed.length], [2, 1], 'an open game is waited for, then the update starts by itself')
// a mod an automatic update takes is listed under Updating, and Update leaves it out
{
  const rows = [a, b, c], names = ['onItsWay', 'inRun', 'needing', 'waiting', 'ticked', 'neededRows', 'groupOf']
  const page = ts.transpileModule(`(() => { ${['rowKey', 'isDone', ...names].map(n => `const ${n} = ${part(n)}`).join('\n')}; ${readFileSync(file, 'utf8').match(/const todo = \[\.\.\.new Set.*/)[0]}; return [list.map(groupOf), todo.map(m => m.name)] })()`, { compilerOptions: { target: ts.ScriptTarget.ES2022 } }).outputText
  const shown = (taken, more = {}) => vm.runInNewContext(page, { norm, list: rows, sent: rows.filter(m => more.chosenKeys?.has(key(m))), needs: new Map([a, b].map(m => [key(m), 'old'])), waits: new Map(), failedRows: new Set(), runs: {}, chosenKeys: null, ticks: new Map(), open: new Set(), updated: new Map(), busy: false, updateOnItsWay: p => p === taken, ...more })
  same(shown(null), [['needs', 'needs', 'all'], ['A', 'B']], 'automatic updating off')
  same(shown(a.path), [['busy', 'needs', 'all'], ['B']], 'one on its way')
  same(shown(a.path, { busy: true, runs: { [key(b)]: { status: 'running' } } }), [['busy', 'busy', 'all'], ['B']], 'also while the page updates another')
  same(shown(a.path, { chosenKeys: new Set([key(a)]) }), [['busy', 'needs', 'all'], []], 'also one the user sent here')
}
console.log('PASS the updater page: Cancel, one mod in two rows, an open game, engine on and off')
