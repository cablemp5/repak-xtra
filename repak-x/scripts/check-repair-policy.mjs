import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import path from 'node:path'
import vm from 'node:vm'
import { fileURLToPath } from 'node:url'
import ts from 'typescript'

const root = fileURLToPath(new URL('..', import.meta.url))
const source = file => readFileSync(path.join(root, file), 'utf8')
const compile = code => ts.transpileModule(code, { compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.CommonJS } }).outputText
function declaration(file, name) {
  const tree = ts.createSourceFile(file, source(file), ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX)
  let found
  function visit(node) {
    if (ts.isVariableDeclaration(node) && node.name.getText(tree) === name) found = node.initializer.getText(tree)
    if (ts.isFunctionDeclaration(node) && node.name?.text === name) found = node.getText(tree).replace(/^export /, '')
    ts.forEachChild(node, visit)
  }
  visit(tree)
  assert.ok(found, `${name} exists`)
  return found
}

// The updater may finish a failed check with the path it read before Browse completed.
{
  const file = 'src/custom/vfx/VfxUpdaterWindow.tsx'
  const check = declaration(file, 'usmapCheck')
  const browse = declaration(file, 'browseUsmap').replace("await import('@tauri-apps/plugin-dialog')", "dialog")
  let finish, choice = 'A'
  const api = { selection: { current: 0 }, usmapRef: { current: 'A' }, dialog: { open: async () => 'B' },
    invoke: async name => name === 'vfx_check_usmap_update' ? new Promise(resolve => { finish = resolve }) : {},
    setChecking() {}, setUsmapInfo() {}, setReload() {}, mappingsChanged() {}, addLog() {}, setUsmap(path) { choice = path } }
  const ui = vm.runInNewContext(compile(`({check: ${check}, browse: ${browse}})`), api)
  const pending = ui.check(false)
  await ui.browse()
  finish({ localPath: 'A', message: 'offline' })
  await pending
  assert.equal(choice, 'B', 'A late refresh cannot undo Browse')
}

const materialPaths = declaration('src/custom/brokenMods.ts', 'materialScanPaths')
const selected = vm.runInNewContext(compile(`${materialPaths}; materialScanPaths(['ordinary'], ['ordinary', 'stamped', 'current'], new Set(['stamped']))`), { norm: p => p })
assert.deepEqual(Array.from(selected), ['ordinary', 'stamped'])

const scanCode = source('src/custom/brokenMods.ts')
// What the one-read scan answers after a Scan or new mappings brings its badges at once: the scans after it skip those mods.
for (const [n, live, checks] of [[3, true, 1], [0, true, 0], [3, false, 0]]) {
  let asked = 0
  const again = vm.runInNewContext(compile(`(${declaration('src/custom/brokenMods.ts', 'answeredAgain')})`), { live, answered: async () => n, unlessHeld: work => work, check: async () => { asked++ } })
  await again()
  assert.equal(asked, checks, `${n} answered, ${live ? 'live' : 'outdated'}`)
  assert.ok(scanCode.includes('idle ? undefined : answeredAgain()'))
}
assert.match(scanCode, /scans\(v, m, materials,.*deep\(materials,/s)
assert.match(scanCode, /'xtra_vfx_check_scan', \{ modPaths: materials, defer: true/)
// Each render has a separate closure. Only changed dependencies replace the memoized callback.
let cached
const useCallback = (fn, deps) => {
  if (!cached || deps.some((d, i) => !Object.is(d, cached.deps[i]))) cached = { fn, deps }
  return cached.fn
}
const stable = Object.fromEntries(['usmap', 'paks', 'originals', 'keepName', 'safety', 'actNeeds', 'keepEncrypted', 'addLog'].map(k => [k, {}]))
const run = declaration('src/custom/vfx/VfxUpdaterWindow.tsx', 'run')
const scanning = { current: true }
let waitingJob
const render = (repairPolicy, listedAt = 1, incomplete = false) => vm.runInNewContext(compile(`globalThis.result = ${run}`), {
  incomplete, scanVersion: { current: 0 },
  ...stable, repairPolicy, useCallback, scanning, listedAt, reload: 1, asking: { current: false }, setJob: next => { waitingJob = next(null) },
  get modsRef() { throw new Error('Repair started while the scan or its final list was pending') },
})
const pressed = { keys: ['mod'], own: true }
for (const [name, start] of [['a scan', () => render('strict')], ['a list being read', () => render('strict', 0)], ['a scan that stopped', () => render('strict', 1, true)]]) {
  scanning.current = name === 'a scan'
  waitingJob = undefined
  await start()(pressed)
  assert.equal(waitingJob, pressed, name + ': the update waits, it is never dropped')
}
const strictRun = render('strict')
assert.equal(render('strict'), strictRun)
assert.notEqual(render('bestEffort'), strictRun, 'switching policy must update the callback before Update is clicked')

const quick = declaration('src/custom/vfx/quick.ts', 'updateVfxModInPlace')
{
  let warned = false
  const scope = { nameOf: () => 'Fixture', scanPending: () => true }
  vm.runInNewContext(compile(`globalThis.update = (${quick})`), scope)
  await scope.update({ path: 'Fixture.pak' }, { warning() { warned = true } })
  assert.equal(warned, true, 'a right-click waits for the scan to finish too')
}
for (const kind of [undefined, 'unknown', 'broken', 'vfx', 'risky']) {
  let options
  const scope = {
    runOp: async (_what, op) => ({ value: await op() }), ENCRYPTED: 'Encrypted: ', scanPending: () => false,
    reserved: false, nameOf: () => 'Fixture', newRunToken: () => 'fixture', findUsmap: async () => 'fixture.usmap',
    runLock: async () => null, opText: String, claimRun: async () => true, startUpdates: ps => ps, endUpdate() {}, readOriginals: () => 'off', readNaming: () => 'broken', readSafeOff: () => true, readSafety: () => 'trash', readKeepEncrypted: () => false, readRepairPolicy: () => 'bestEffort',
    readFilter: () => ({}), verdictOf: () => kind ? { kind } : undefined, rawVerdictOf: () => kind ? { kind } : undefined, utocOf: p => p + '.utoc', STEPS: ['Read'],
    fixVfxMod: async o => { options = o; return { status: 'failed' } }, resultToast() {}, releaseRun: async () => {}, updateFree() {}, verdictsChanged: async () => {},
    invoke: async (cmd, a) => (cmd === 'xtra_vfx_never_touch' ? a.modPaths.map(path => ({ path, state: 'ordinary' })) : 'C:/Fixture/Paks/~mods'),
  }
  vm.runInNewContext(compile(`globalThis.update = (${quick})`), scope)
  await scope.update({ path: 'Fixture.pak' }, { warning() {}, info() {}, showAlert: () => 1, dismissAlert() {} }, () => {})
  assert.equal(options.safeOff, ['broken', 'vfx', 'risky'].includes(kind), `${kind}: only actionable warnings authorize disabling`)
  options = null
  let released = false
  scope.claimRun = async () => { scope.scanPending = () => true; return true }
  scope.releaseRun = async () => { released = true }
  await scope.update({ path: 'Fixture.pak' }, { warning() {}, showAlert: () => 1, dismissAlert() {} }, () => {})
  assert.equal(released, true)
  assert.equal(options, null, 'a scan started during the lock request stops a right-click repair')
  scope.scanPending = () => false
  scope.claimRun = async () => false
  let reason
  await scope.update({ path: 'Fixture.pak' }, { warning(_title, text) { reason = text } })
  assert.match(reason, /scan/i, 'an ending scan has no repair lock holder')
}

// a never-touch mod: refused before the readiness check (the game open dialog) or anything else runs
{
  const asked = []
  let fixed = false
  const scope = {
    runOp: async (what, op) => { asked.push(what); return { value: await op() } }, ENCRYPTED: 'Encrypted: ', scanPending: () => false,
    reserved: false, nameOf: () => 'Fixture', newRunToken: () => 'fixture', findUsmap: async () => 'fixture.usmap',
    runLock: async () => null, opText: String, claimRun: async () => true, startUpdates: ps => ps, endUpdate() {}, readOriginals: () => 'off', readNaming: () => 'broken', readSafeOff: () => true, readSafety: () => 'trash', readKeepEncrypted: () => false, readRepairPolicy: () => 'bestEffort',
    readFilter: () => ({}), verdictOf: () => undefined, rawVerdictOf: () => undefined, utocOf: p => p + '.utoc', STEPS: ['Read'], NEVER_TOUCH: 'never', NEVER_UNSURE: 'unsure',
    fixVfxMod: async () => { fixed = true; return { status: 'failed' } }, resultToast() {}, releaseRun: async () => {}, updateFree() {}, verdictsChanged: async () => {},
    invoke: async (cmd, a) => (cmd === 'xtra_vfx_never_touch' ? a.modPaths.map(path => ({ path, state: 'never' })) : 'C:/Fixture/Paks/~mods'),
  }
  vm.runInNewContext(compile(`globalThis.update = (${quick})`), scope)
  await scope.update({ path: 'Fixture.pak' }, { warning() {}, info() {}, showAlert: () => 1, dismissAlert() {} }, () => {})
  assert.deepEqual([asked, fixed], [[], false], 'a never-touch mod is refused first: no readiness check, no update')
}

// an update nobody clicked: a mod that would start from another file beside it stays as it is, and a click that ends without a run says its place is free
{
  const alert = { warning() {}, info() {}, showAlert: () => 1, dismissAlert() {} }, fixed = []
  let source = '', freed = 0
  const scope = {
    runOp: async () => null, ENCRYPTED: 'Encrypted: ', scanPending: () => false,
    reserved: false, nameOf: () => 'Fixture', newRunToken: () => 'fixture', findUsmap: async () => 'fixture.usmap',
    runLock: async () => null, opText: String, opKind: () => null, claimRun: async () => true, startUpdates: ps => ps, endUpdate() {}, readOriginals: () => 'off', readNaming: () => 'broken', readSafety: () => 'trash', readKeepEncrypted: () => false, readRepairPolicy: () => 'bestEffort',
    readFilter: () => ({}), rawVerdictOf: () => ({ kind: 'vfx' }), utocOf: p => p + '.utoc', STEPS: ['Read'], cleanUpdate: () => true,
    fixVfxMod: async o => { fixed.push(o.modPath); return { status: 'failed' } }, resultToast() {}, releaseRun: async () => {}, updateFree() { freed++ }, verdictsChanged: async () => {},
    invoke: async (cmd, a) => cmd === 'xtra_vfx_never_touch' ? a.modPaths.map(path => ({ path, state: 'ordinary' })) : cmd === 'xtra_vfx_source' ? source : 'C:/Fixture/Paks/~mods',
  }
  vm.runInNewContext(compile(`globalThis.update = (${quick})`), scope)
  const auto = () => scope.update({ path: 'A.pak' }, alert, () => {}, { token: 'fixture', paths: ['A.pak.utoc'] })
  source = 'A_BROKEN.utoc'
  await auto()
  assert.deepEqual([fixed.splice(0), scope.reserved], [['A.pak.utoc'], false], 'a newer mod is still updated with an older original beside it')
  source = 'A.pak.utoc'
  await auto()
  assert.deepEqual([fixed, freed], [['A.pak.utoc'], 0], 'one of its own is updated, and says nothing of its place: it would start itself again')
  await scope.update({ path: 'A.pak' }, alert, () => {})
  assert.deepEqual([fixed.length, freed], [1, 1], 'a click that is cancelled frees its place for the ones waiting')
}

// several new mods: one lock, one Library refresh, and one verdict refresh, also when one fails, throws, or the game stops the rest
for (const [stopAt, ran, told] of [[null, ['A', 'B', 'C', 'D'], 'Updated 2 new mods'], ['D', ['A', 'B', 'C'], 'done: A']]) {
  const log = [], listeners = {}
  let gate = stopAt, inUse = null, installedAs = 'as installed'
  const list = ['A', 'B', 'C', 'D'].map(n => ({ path: `${n}.pak`, modified_date: 1 }))
  const alert = { warning: t => log.push(t), info() {}, showAlert: a => { if (!a.isLoading) log.push(a.title); return 1 }, dismissAlert() {}, updateToast() {} }
  const count = name => async () => { log.push(name) }
  const scope = {
    ENCRYPTED: 'Encrypted: ', scanPending: () => false, reserved: false, nameOf: p => p[0], newRunToken: () => 'one', findUsmap: async () => 'u', runLock: async () => null, opText: String, opKind: e => e,
    claimRun: async (token, name) => { log.push(`claim ${token}`); return true }, startUpdates: ps => ps, endUpdate() {}, readOriginals: () => 'off', readNaming: () => 'broken', readSafety: () => 'trash', readKeepEncrypted: () => false, readRepairPolicy: () => 'bestEffort',
    readFilter: () => ({}), rawVerdictOf: () => ({ kind: 'vfx' }), utocOf: p => p.replace('.pak', '.utoc'), STEPS: ['Read'], cleanUpdate: r => r.status === 'fixed', modKey: p => p, nameKey: p => p, renameModKey: p => log.push(`kept ${p}`), renameSource() {},
    readAhead: async paths => { log.push(`ahead ${paths}`); return true }, readAheadDone: count('ahead done'), emit: count('emit'), markOwn: own => log.push(`own ${[...new Set(own)]}`), releaseRun: count('release'), verdictsChanged: count('verdicts'), updateFree() {}, resultToast: (r, name) => log.push(`${r.status === 'fixed' ? 'done' : 'failed'}: ${name}`),
    fixVfxMod: async o => {
      const n = o.mainPath[0]
      log.push(`run ${n}`)
      if (n === 'B') return { status: 'failed' }
      if (n === 'C') throw Error('fixture')
      return { status: 'fixed', placed: { source: n, fixed: n, original: n } }
    },
    invoke: async (cmd, a) => {
      if (cmd === 'xtra_vfx_never_touch') return a.modPaths.map(path => ({ path, state: 'ordinary' }))
      if (cmd === 'xtra_vfx_ready' && gate && a.rebuild[0].startsWith(gate)) throw 'locked'
      if (cmd === 'xtra_vfx_ready' && inUse && a.run && a.rebuild[0].startsWith(inUse)) throw 'locked'
      if (cmd === 'check_game_running') return false
      return cmd === 'xtra_vfx_source' ? a.modPath : 'C:/Fixture/Paks/~mods'
    },
  }
  const file = 'src/custom/vfx/quick.ts', names = ['newBatch', 'endBatch', 'updateVfxModInPlace']
  vm.runInNewContext(compile(names.map(n => `globalThis.${n} = (${declaration(file, n)})`).join('\n')), scope)
  // the queue as brokenMods.ts keeps it: check-new-mods.mjs runs the real one
  const newMods = new Map(), taken = [], isWaiting = n => newMods.get(n.key) === n && !n.runs && n.ended === undefined
  const queued = { newMods, isWaiting, rowOf: n => n.m, checksBegun: () => 0, dropWaiting: () => {}, takeOut: n => { taken.push(n.key); newMods.delete(n.key) }, addNewMod: (m, _, putIn) => { newMods.set(m.path[0], { key: m.path[0], m, putIn, early: false, runs: false }) } }
  const exports = {}, stubs = {
    react: { useRef: v => ({ current: v }), useEffect: f => { f() } }, '@tauri-apps/api/core': { invoke: async cmd => { if (cmd === 'check_game_running') return false; if (!installedAs) throw 'locked'; return installedAs } },
    '../brokenMods': { ...queued, keptVerdict: () => true, needsUpdater: () => true, scannedYet: () => true, undismissed: p => ({ path: p, kind: 'vfx' }), scanOn: () => {} }, '../crashTimeline': { namesMore: n => n.join() },
    '../scanProgress': { SCAN_DONE: 'scan' }, '../showInLibrary': {}, '../uiPrefs': { prefOn: () => true, useUiPref: () => true }, './prefs': { UPDATE_FREE: 'free', onRunChange: () => () => {}, runLock: async () => null },
    '../laterScreens': { vfxQuick: async () => scope }, './updating': { fileKey: p => p[0].toLowerCase() },
  }
  vm.runInNewContext(compile(source('src/custom/vfx/autoUpdate.ts').replaceAll('import.meta.env.DEV', 'false')), {
    exports, require: n => stubs[n], console: { error() {} }, window: { addEventListener: (n, f) => { listeners[n] = f }, removeEventListener() {} },
  })
  const settle = () => new Promise(r => setTimeout(r))
  exports.useAutoUpdate(list, alert, count('reload'), false)
  exports.queueNewMods(list.map(m => m.path), list)
  await settle()
  const of = what => log.filter(l => l.startsWith(what))
  assert.deepEqual(of('run ').map(l => l[4]), ran, 'each mod gets its turn')
  assert.deepEqual([...newMods.values()].map(isWaiting), list.map(m => !ran.includes(m.path[0])), 'one the game holds back goes on waiting, and the others wait for a check')
  for (const once of ['ahead A.utoc,B.utoc,C.utoc,D.utoc', 'ahead done', `own ${ran.filter(n => n === 'A' || n === 'D')}`, 'emit', 'reload', 'release', 'verdicts']) assert.equal(log.filter(l => l === once).length, 1, `${once} once for the whole run: ${log}`)
  assert.ok(log.indexOf('reload') > log.lastIndexOf(`run ${ran.at(-1)}`) && log.indexOf('verdicts') > log.indexOf('release') && log.indexOf('release') > log.indexOf('reload'), String(log))
  assert.deepEqual(of('kept ').map(l => l[5]), ran.filter(n => n === 'A' || n === 'D'), 'what worked keeps its loadouts right away')
  assert.deepEqual([of('failed: B').length, of('C was not updated').length, of(told).length], [1, 1, 1], `every one that failed is named: ${log}`)
  if (!stopAt) continue
  gate = null
  log.length = 0
  listeners.scan()
  await settle()
  assert.deepEqual([of('run '), of('ahead ').length, of('reload').length, of('verdicts').length], [['run D'], 0, 1, 1], 'the one the game held back is updated later, alone')
  // held by a program that is not the game: said once, and not tried again by itself
  inUse = 'A'
  log.length = 0
  exports.queueNewMods(['A.pak'], list)
  await settle()
  listeners.free()
  await settle()
  assert.deepEqual([of('A was not updated').length, of('claim').length, of('run ').length], [1, 1, 0], String(log))
  inUse = installedAs = null
  log.length = 0
  exports.queueNewMods(['A.pak'], list)
  await settle()
  assert.deepEqual([log, newMods.has('A'), taken.at(-1)], [[], false, 'A'], 'one whose files could not be read after the install waits for the user, with its badge')
}

const dirs = { modExtract: '/fixture/mod', modJson: '/fixture/modjson', editedJson: '/fixture/edited', finalUassets: '/fixture/final', stage: '/fixture/stage', vanillaExtract: '/fixture/game', vanillaJson: '/fixture/gamejson', vanillaIndex: '/fixture/index.json' }
const material = (glow, twoSided) => ({
  Imports: [{ ObjectName: 'MaterialInstanceConstant', ClassName: 'Class', OuterIndex: 0 }],
  Exports: [{ ClassIndex: -1, $type: 'NormalExport', Data: [
    { Name: 'ScalarParameterValues', Value: [{ Name: '0', Value: [{ Name: 'ParameterInfo', Value: [{ Name: 'Name', Value: 'Glow' }] }, { Name: 'ParameterValue', Value: glow }] }] },
    { Name: 'BasePropertyOverrides', Value: [{ Name: 'TwoSided', Value: twoSided }] },
  ] }],
})

async function repair(policy, sameParameters = false, scenario = {}) {
  const rel = scenario.wrongName ? 'Marvel/Content/X/MI_A_301' : 'Marvel/Content/X/MI_A'
  const mod = material(sameParameters ? 1 : 2, !scenario.moved)
  if (scenario.relayout) mod.Imports.push({ ObjectName: '/Game/CustomParent', ClassName: 'Package', OuterIndex: 0 })
  const calls = [], files = new Map([
    [dirs.modJson + '/' + rel + '.json', JSON.stringify(mod)],
    [dirs.vanillaJson + '/' + rel + '.json', JSON.stringify(material(1, false))],
  ])
  let placement, outcome, handOver, runId, decryptOf, linked
  const enabled = new Set(scenario.selection === 'on' ? ['old'] : [])
  const activity = [], copied = [], clearances = []
  async function invoke(cmd, a = {}, options) {
    calls.push(cmd)
    if (calls.length === scenario.failAt) throw Error('Fixture stopped')
    switch (cmd) {
      case 'xtra_vfx_source': return scenario.retained && !a.own ? 'Original.utoc' : a.modPath
      // a damaged mod whose class-clean original in Recently deleted is a never-touch mod
      case 'xtra_vfx_trashed_originals': return scenario.protectedOriginal ? ['Original.utoc'] : []
      case 'xtra_vfx_never_touch': if (scenario.neverFails) throw new Error('the listing could not be read'); return a.modPaths.map(path => ({ path, state: scenario.neverUnknown ? 'unknown' : scenario.protectedOriginal && path.startsWith('Original') ? 'never' : 'ordinary' }))
      case 'xtra_vfx_usmap_wait': return scenario.wait ? { usmap: 1, game: 2, changed: scenario.wait === 'late' ? 0 : 3 } : null
      case 'xtra_game_build': return { updated: scenario.buildMoves && calls.includes('vfx_pack_to_iostore') ? 200 : 100, generation: scenario.noGeneration ? null : scenario.payloadMoves && calls.includes('vfx_pack_to_iostore') ? 'new' : 'initial' }
      case 'xtra_vfx_dirs': runId = a.runId; return dirs
      case 'xtra_vfx_installed_as': return 'as installed'
      case 'xtra_vfx_snapshot':
        if (scenario.ambiguous) throw Error('Multiple companion .pak files')
        if (a.modPath === linked || a.modPath === dirs.stage + '/fixed.utoc') return 'verified output'
        if (a.modPath === 'Original.utoc') return 'retained original'
        return scenario.replaceAfter && calls.includes(scenario.replaceAfter) ? 'replacement' : 'listed'
      case 'vfx_extract_mod_assets': return [dirs.modExtract + '/' + rel + '.uasset', ...(scenario.niagara ? [dirs.modExtract + '/NS_Fixture.uasset'] : []), ...(scenario.animation ? [dirs.modExtract + '/ABP_Fixture.uasset'] : []), ...(scenario.unreadable ? [dirs.modExtract + '/' + rel + 'B.uasset'] : []), ...(scenario.mixed ? [dirs.modExtract + '/Marvel/Content/X/SK_Extra.uasset'] : [])]
      case 'xtra_vfx_pak_half': return []
      case 'xtra_vfx_classes':
        if (scenario.unlisted && calls.filter(c => c === cmd).length <= scenario.unlisted) return null
        return { classes: { [rel.toLowerCase()]: scenario.table ? 'DataTable' : 'MaterialInstanceConstant' }, marks: scenario.protectedOriginal && a.modPath === 'Fixture.utoc' ? { 'Marvel/Content/X/MI_A': 'damaged' } : {} }
      case 'xtra_vfx_merge_tables': return [{ file: rel, carried: 1, added: 0, kept: 0, leftOut: 0, error: null, ...scenario.table }]
      case 'xtra_vfx_relayout':
        if (scenario.layout === 'throws') throw Error('Fixture relayout failed')
        return { files: scenario.relayout ? [rel] : [], failed: scenario.layout === 'failed' ? [rel] : [], unread: [], untold: ['untold', 'offline'].includes(scenario.layout) ? [rel] : [],
          complete: !scenario.layout, noUsmap: scenario.layout === 'offline' }
      case 'xtra_vfx_stale': return scenario.table ? [rel + '.uasset'] : scenario.animation ? ['ABP_Fixture.uasset'] : scenario.niagara === 'current' ? [] : ['NS_Fixture.uasset']
      case 'xtra_vfx_old_layout': return []
      case 'xtra_vfx_niagara': return { ready: true, files: [{ file: 'NS_Fixture.uasset', error: scenario.niagara === 'rebuilt' ? undefined : 'Fixture omission', edits: 1, retry: scenario.niagara === 'retry' }] }
      case 'xtra_vfx_detect': return { [dirs.modExtract + '/' + rel + '.uasset']: scenario.table ? { kind: 'other', class: 'DataTable' } : { kind: scenario.passOnly ? 'other' : 'material_instance', class: 'MaterialInstanceConstant' }, ...(scenario.unreadable ? { [dirs.modExtract + '/' + rel + 'B.uasset']: { kind: 'other', class: null, error: 'Fixture unreadable' } } : {}), ...(scenario.animation ? { [dirs.modExtract + '/ABP_Fixture.uasset']: { kind: 'other', class: 'AnimBlueprintGeneratedClass' } } : {}) }
      // what the copy put in the final folder is what the tool lists back after the rebuild (a copy that lost it: absent)
      case 'vfx_copy_uasset_files': if (scenario.mixed !== 'dropped') copied.push(...a.sourcePaths.map(p => p.replace(a.sourceBaseDir, a.destBaseDir))); return []
      // the raw body is the file's bytes and its path is a header, like the real commands
      case 'vfx_write_json_file': assert.ok(a instanceof Uint8Array, 'the JSON goes as the raw body'); files.set(decodeURIComponent(options.headers.path), new TextDecoder().decode(a)); return
      case 'xtra_vfx_mod_json': handOver = a.handOver; return [a.outputDir + '/' + rel + '.json']
      case 'vfx_convert_uassets_to_json': return [a.outputDir + '/' + rel + '.json']
      case 'vfx_read_json_file': if (!files.has(a.path)) throw Error('Fixture file absent'); return new TextEncoder().encode(files.get(a.path)).buffer
      case 'vfx_extract_vanilla_assets': return [dirs.vanillaExtract + '/' + rel + '.uasset']
      case 'vfx_convert_json_to_uassets': return [dirs.finalUassets + '/' + rel + '.uasset', ...copied]
      case 'xtra_vfx_verify': return scenario.unverified ? [rel] : []
      case 'vfx_pack_to_iostore': return '/fixture/fixed.utoc'
      case 'xtra_vfx_verify_names':
        assert.equal(a.source, 'Fixture.utoc')
        if (scenario.wrongName) throw Error('Unresolved mismatch')
        return
      case 'xtra_moved_count':
        if (scenario.countFails) throw Error('cannot be written')
        return { value: scenario.moved === 'unread' ? null : scenario.moved ? 1 : 0, unread: scenario.unread ?? [] }
      case 'xtra_moved_relink':
        assert.equal(a.source, (scenario.asIs || scenario.passOnly && !scenario.wrongName) && !calls.includes('vfx_pack_to_iostore') ? 'Fixture.utoc' : dirs.stage + '/fixed.utoc')
        assert.equal(a.output, dirs.stage + '/relinked.utoc')
        assert.ok(a.apart)
        if (scenario.moved === 'fails') throw Error('too large')
        if (scenario.moved === 'torn') throw Error('A file of the mod could not be read. Try again.')
        if (scenario.moved === 'changed') throw Error('[refused] Your mods changed during the update, so this mod was left as it is. Run the update again.')
        if (scenario.moved === 'none') return { value: null, unread: [] }
        linked = a.output
        return { value: scenario.ownOnly ? [] : ['Marvel/Content/X/MI_Linked.uasset'], unread: scenario.relinkUnread ?? [] }
      case 'xtra_vfx_check':
        if (scenario.checkFails) throw Error('Fixture check failed')
        assert.equal(a.modPath, 'Fixture.utoc')
        assert.ok(runId && a.repairRun === runId)
        return { why: scenario.stale ? 'layout' : 'names', staged: Boolean(scenario.shaderMatch), verdict: scenario.asIs ? 'current' : 'outdated' }
      case 'xtra_vfx_names':
        assert.equal(a.source, a.namesOnly || scenario.passOnly ? 'Fixture.utoc' : '/fixture/fixed.utoc')
        if (scenario.nameFailure && a.namesOnly === scenario.current) throw Error('Invalid package name')
        if (a.outputBase !== dirs.stage + '/fixed') throw Error('Published before verification')
        return !a.namesOnly || Boolean(scenario.wrongName && !a.editable)
      case 'xtra_vfx_export':
        assert.equal(a.stagedSnapshot, 'verified output')
        assert.equal(a.gamePaks, 'fixture')
        assert.equal(a.gameUpdated, 100)
        assert.equal(a.gameGeneration, 'initial')
        if (scenario.patchDuringCopy) throw Error('The game changed during export')
        assert.equal(a.source, linked || dirs.stage + '/fixed.utoc')
        assert.ok(calls.includes('xtra_vfx_check_bundle') && calls.at(-2) === 'xtra_game_build')
        return a.outputBase + '.utoc'
      case 'xtra_vfx_check_bundle':
        assert.equal(a.source, scenario.retained && !scenario.own ? 'Original.utoc' : 'Fixture.utoc')
        assert.equal(a.gamePaks, 'fixture')
        if (!scenario.outputDir) assert.equal(a.staged, linked || dirs.stage + '/fixed.utoc')
        assert.deepEqual(Array.from(a.omitted), scenario.moved && sameParameters && !scenario.table && !scenario.passOnly && !scenario.current && !scenario.asIs ? [rel + '.uasset'] : scenario.animation ? ['ABP_Fixture.uasset'] : scenario.niagara && !['rebuilt', 'current'].includes(scenario.niagara) ? ['NS_Fixture.uasset'] : [])
        assert.deepEqual(Array.from(a.added), linked && !scenario.ownOnly ? ['Marvel/Content/X/MI_Linked.uasset'] : [])
        assert.deepEqual(Array.from(a.gameBulk), scenario.niagara === 'rebuilt' ? ['NS_Fixture.uasset'] : [])
        if (scenario.unnamed) return 'Some files in the original mod have no names and could not be compared with the update.'
        if (scenario.missingPackage) throw Error('The update is missing FX/NS_Spark.uasset.')
        return
      case 'xtra_safe_off_kept':
        assert.equal(a.modPath, 'Fixture.utoc', 'only a safety hold on the selected copy can restore it to on')
        return scenario.selection === 'safety' ? 'The updater turned it off' : null
      case 'xtra_vfx_place':
        assert.equal(a.stagedSnapshot, scenario.keep ? 'encrypted output' : 'verified output')
        assert.equal(a.sourceSnapshot, scenario.retained && !scenario.own ? 'retained original' : 'listed')
        assert.equal(a.automatic, Boolean(scenario.automatic), 'an update nobody asked for says so')
        if (scenario.refused) throw scenario.refused
        placement = a
        if (scenario.selection) {
          const on = enabled.delete('old')
          if (on) enabled.add('new')
          return { fixed: on ? 'Fixture.pak' : 'Fixture.bak_repak', source: 'Fixture.pak', original: 'Fixture.bak_repak', fixedSnapshot: 'placed', originalSnapshot: 'kept' }
        }
        return { fixed: 'Fixture.pak', source: 'Fixture.pak', original: 'Fixture.bak_repak', fixedSnapshot: 'placed', originalSnapshot: 'kept' }
      case 'xtra_vfx_turn_on':
        assert.equal(a.modPath, 'Fixture.bak_repak')
        assert.equal(a.snapshot, 'placed')
        assert.equal(enabled.size, 0, 'the old version was turned off before the repaired version can turn on')
        enabled.add('new')
        return 'enabled'
      case 'xtra_vfx_stamp':
        clearances.push(a.snapshot); assert.equal(a.generation, 'initial')
        if (scenario.animation || ['retry', 'permanent'].includes(scenario.niagara)) {
          assert.equal(a.repair.partial, true)
          assert.equal(a.repair.effectsOmitted, !scenario.animation)
          assert.equal(a.repair.retryEffects, scenario.niagara === 'retry')
        }
        return
      case 'xtra_vfx_no_update':
        clearances.push(a.snapshot)
        assert.equal(a.generation, 'initial')
        assert.ok(['Fixture.pak', 'Fixture.bak_repak'].includes(a.modPath), 'clear the placed output and its original'); return
      case 'xtra_vfx_run_done': return
      case 'xtra_mod_encrypted': if (scenario.held) throw scenario.refused
        return Boolean(scenario.decrypt || scenario.keep)
      case 'xtra_decrypt_mod': decryptOf = a.installedAs; throw scenario.refused
      case 'xtra_encrypt_staged':
        if (scenario.refused) throw scenario.refused
        assert.equal(a.stagedSnapshot, 'verified output')
        return 'encrypted output'
      case 'xtra_activity_record': activity.push(a.kind); return
      case 'xtra_vfx_outcome': outcome = a; return
      case 'xtra_vfx_turn_off': calls.push('turn_off:' + a.modPath); return null
      default: throw Error('Unexpected fixture command ' + cmd)
    }
  }
  const modules = new Map()
  function load(file) {
    file = path.resolve(file)
    if (modules.has(file)) return modules.get(file)
    const exports = {}
    modules.set(file, exports)
    vm.runInNewContext(compile(readFileSync(file, 'utf8').replaceAll('import.meta.env.DEV', 'false')), {
      exports, module: { exports }, require: n => n === '@tauri-apps/api/core' ? { invoke } : n === '@tauri-apps/api/event' ? { listen: async () => () => {} } : load(path.resolve(path.dirname(file), n + '.ts')),
      structuredClone, performance, console, TextEncoder, TextDecoder,
    })
    return exports
  }
  const { fixVfxMod, failedNext } = load(path.join(root, 'src/custom/vfx/pipeline.ts'))
  const report = await fixVfxMod({ modPath: 'Fixture.utoc', usmapPath: 'fixture.usmap', gamePaksPath: 'fixture', policy, safeOff: Boolean(scenario.safeOff),
    ownFilesOnly: scenario.own, automatic: scenario.automatic, installedAs: scenario.installedAs, outputDir: scenario.outputDir, trashOriginal: true, turnOffOriginal: false, decryptOnly: Boolean(scenario.decrypt), keepEncrypted: Boolean(scenario.keep),
    cancelled: () => scenario.cancelAt ? calls.length >= scenario.cancelAt : Boolean(scenario.cancel) && calls.includes('xtra_mod_encrypted') })
  return { report, next: failedNext(report), calls, placement, outcome, activity, handOver, files, clearances, decryptOf, enabled }
}

// an automatic update cancelled, or stopped by an error, at any point before its files go in leaves the mod as it was
{
  const how = { automatic: true, own: true, installedAs: 'as installed' }
  const whole = await repair('bestEffort', false, how), placedAt = whole.calls.indexOf('xtra_vfx_place') + 1
  assert.ok(whole.placement && placedAt > 15, String(whole.calls))
  const touches = calls => calls.filter(c => ['xtra_vfx_place', 'xtra_decrypt_mod'].includes(c) || c.startsWith('turn_off'))
  let failed = 0
  for (let at = 1; at < placedAt; at++) {
    const gone = await repair('bestEffort', false, { ...how, cancelAt: at })
    assert.deepEqual([touches(gone.calls), gone.report.placed, gone.outcome], [[], undefined, undefined], `cancelled after ${gone.calls[at - 1]}`)
    const broken = await repair('bestEffort', false, { ...how, failAt: at })
    // an answer the update can do without does not stop it
    if (broken.report.status === 'fixed') { assert.ok(broken.placement, broken.calls[at - 1]); continue }
    failed++
    assert.deepEqual([touches(broken.calls), broken.report.placed], [[], undefined], `an error in ${broken.calls[at - 1]}`)
  }
  assert.ok(failed > 10, `${failed} errors stopped it`)
}

for (const policy of ['strict', 'bestEffort']) {
  const unread = ['Damaged.pak']
  for (const plan of [{ unread }, { unread, moved: true, relinkUnread: unread }, { moved: true, relinkUnread: unread }]) {
    const kept = await repair(policy, true, { ...plan, table: { leftOut: 2 } })
    assert.ok(kept.placement && kept.report.status === 'fixed', 'an unreadable neighbor leaves independent updates intact')
    assert.equal(kept.report.warnings.filter(s => s.includes('Damaged.pak')).length, 1)
  }
  const unsupported = await repair(policy, true, { moved: 'none', table: { leftOut: 2 } })
  assert.ok(unsupported.placement && unsupported.report.status === 'fixed', 'an unsupported link layout keeps the ordinary update')
  const unwritable = await repair(policy, true, { countFails: true, table: { leftOut: 2 } })
  assert.ok(unwritable.placement && !unwritable.calls.includes('xtra_moved_relink'), 'links that can never be written leave the ordinary update')
  for (const scenario of [{ moved: 'unread' }, { moved: 'torn', asIs: true }, { moved: 'torn', table: { leftOut: 2 } }]) {
    const { report, next, calls } = await repair(policy, false, scenario)
    assert.deepEqual([report.status, next], ['failed', 'again'], 'an unreadable texture must stop the update')
    assert.ok(!['xtra_vfx_place', 'xtra_vfx_no_update', 'xtra_vfx_outcome'].some(c => calls.includes(c)), 'a failed read is not kept as a failed update')
  }
  for (const scenario of [{ asIs: true }, { table: { leftOut: 2 } }]) {
    const { report, calls } = await repair(policy, true, { ...scenario, moved: 'changed' })
    assert.deepEqual([report.status, report.never, report.error], ['refused', undefined, 'Your mods changed during the update, so this mod was left as it is. Run the update again.'])
    assert.ok(calls.includes('xtra_moved_relink') && !['xtra_vfx_place', 'xtra_vfx_no_update', 'xtra_vfx_outcome'].some(c => calls.includes(c)), 'mods that change meanwhile stop the update, and the mod still needs it')
  }
}
for (const wrongName of [false, true]) {
  const { calls, placement, report } = await repair('strict', true, { asIs: !wrongName, current: wrongName, moved: true, wrongName, shaderMatch: wrongName, ownOnly: !wrongName })
  assert.equal(report.status, 'fixed', report.error)
  assert.equal(placement.stagedBase, dirs.stage + '/relinked')
  assert.ok(!calls.includes('vfx_pack_to_iostore'), 'current materials keep their other edits')
}
{
  const { calls, report } = await repair('bestEffort', false, { moved: true, checkFails: true })
  assert.ok(calls.includes('vfx_pack_to_iostore') && report.status === 'fixed', report.error)
  const fallback = await repair('bestEffort', false, { moved: 'fails' })
  assert.ok(fallback.placement && fallback.report.warnings.length, 'an independent update survives a writer refusal')
  const strict = await repair('strict', true, { moved: true, mixed: 'kept' })
  assert.ok(strict.report.strictOnly && !strict.placement, 'Update the rest is available')
  const lost = await repair('bestEffort', true, { moved: 'none', mixed: 'kept' })
  assert.ok(!lost.placement && lost.report.status === 'failed', 'a repack alone is not an update')
  const table = await repair('strict', false, { moved: true, table: { error: 'Table changed' } })
  assert.ok(table.report.strictOnly && !table.placement, 'Strict with no editable assets still reports the warning')
}

// a mod is listed once for its classes and its marks, and again only when the first listing did not answer
for (const [installedAs, placed] of [['as installed', true], ['another copy', false]]) {
  const { report, calls } = await repair('bestEffort', false, { installedAs })
  assert.deepEqual([report.status, calls.includes('xtra_vfx_place')], [placed ? 'fixed' : 'refused', placed], 'a copy that took the place of the installed one is not updated by itself')
}
for (const [own, from] of [[true, 'Fixture.utoc'], [false, 'Original.utoc']]) {
  const { placement } = await repair('bestEffort', false, { retained: true, own, automatic: own })
  assert.equal(placement.automatic, own)
  assert.ok(placement.source.endsWith(from), 'a mod just installed is updated from itself, never from an older original beside it: ' + placement.source)
}
for (const [unlisted, asked] of [[0, 1], [1, 2], [2, 2]]) {
  const { report, calls } = await repair('bestEffort', false, { unlisted })
  assert.deepEqual([report.status, calls.filter(c => c === 'xtra_vfx_classes').length], ['fixed', asked], report.error)
}

// a table value the game's row has no place for is told in the details and stops nothing, a replaced reference stops Strict
{
  const { report, calls } = await repair('strict', true, { table: { leftOut: 2 } })
  assert.deepEqual([report.status, report.warnings.length, calls.includes('xtra_vfx_place')], ['fixed', 0, true], report.error)
  assert.match(report.assets[0].detail, /2 values left out/)
  const kept = await repair('strict', true, { table: { kept: 1 } })
  assert.deepEqual([kept.report.status, kept.report.warnings.length, kept.calls.includes('xtra_vfx_place')], ['failed', 1, false])
}

// one the check cannot tell (unknown, the call itself fine) leaves the mod as it is, with Try again
{
  const { report, calls } = await repair('bestEffort', false, { neverUnknown: true })
  assert.deepEqual([report.status, Boolean(report.never), calls.includes('vfx_extract_mod_assets')], ['refused', false, false], 'an unknown answer changes nothing')
}

// a never-touch check that cannot answer leaves the mod as it is, with Try again (never a guess that it is ordinary)
{
  const { report, calls } = await repair('bestEffort', false, { neverFails: true })
  assert.deepEqual([report.status, Boolean(report.never), calls.includes('vfx_extract_mod_assets')], ['refused', false, false], 'a never-touch check that fails changes nothing')
}

// the fallback source an update would start from (an original in Recently deleted) is asked too, before it is extracted
{
  const { report, calls } = await repair('bestEffort', false, { protectedOriginal: true })
  assert.deepEqual([report.status, Boolean(report.never), calls.includes('vfx_extract_mod_assets')], ['refused', true, false], 'a protected original in Recently deleted is never extracted')
}

for (const same of [false, true]) {
  const result = await repair('strict', same)
  assert.equal(result.report.status, 'failed')
  assert.ok(result.report.warnings.some(w => /creator edits/.test(w)))
  assert.ok(!result.calls.includes('xtra_vfx_place'), 'strict cannot install an unproven reconstruction')
  assert.ok(!result.calls.includes('xtra_vfx_no_update'), 'matching supported parameters cannot clear the original warning')
  // a rejection only Strict makes: kept as Failed (Needs update clears), its row offers Retry in Best effort
  // a rebuilt material Best effort would install is strict-only, a match alone is not (Best effort refuses it too)
  assert.equal(Boolean(result.report.strictOnly), !same, 'strict-only only when Best effort would install it')
  assert.deepEqual([result.outcome.status, result.outcome.next], ['failed', same ? 'page' : 'best'], 'the failure is kept with the next step that fits')
  assert.equal(result.outcome.snapshot, 'listed', 'a failed run stays tied to its selected bundle')
  assert.ok(!result.calls.some(c => c.startsWith('turn_off:')) && !result.calls.includes('rename_mod'), 'a failure never renames or turns off the mod')
}
// Best effort: a candidate that passes the checks goes in without asking, and clears the kept outcome
assert.equal((await repair('bestEffort', false, { niagara: 'rebuilt' })).report.status, 'fixed')
const accepted = await repair('bestEffort')
const unnamed = await repair('bestEffort', false, { unnamed: true })
assert.equal(unnamed.placement, undefined, 'unnamed source files prevent placement')
assert.match(unnamed.report.error, /Export the update instead/)
const unexamined = await repair('bestEffort', true, { passOnly: true, retained: true })
assert.ok(!unexamined.calls.includes('xtra_vfx_no_update'), 'a kept original cannot clear the selected copy')
const interruptedExport = await repair('bestEffort', false, { outputDir: '/export', patchDuringCopy: true })
assert.equal(interruptedExport.report.status, 'failed')
assert.ok(!interruptedExport.report.output)
const unnamedExport = await repair('bestEffort', false, { unnamed: true, outputDir: '/export' })
assert.equal(unnamedExport.report.status, 'fixed')
assert.ok(unnamedExport.report.warnings.some(w => w.includes('no names')))
const short = await repair('bestEffort', false, { missingPackage: true })
assert.equal(short.placement, undefined, 'a short packed archive must never replace the original')
assert.match(short.report.error, /missing FX\/NS_Spark/)
assert.equal(accepted.report.status, 'fixed')
assert.ok(accepted.calls.includes('xtra_vfx_place'), 'best effort places a verified candidate')
assert.equal(accepted.placement.partial, false, 'whole materials must not request the Niagara retry marker')
assert.equal(accepted.placement.trashOriginal, true, 'it follows Originals: the original goes to Recently deleted')
assert.equal(accepted.outcome.status, null, 'an installed update forgets the last failure')
assert.ok(accepted.calls.includes('turn_off:Fixture.bak_repak'), 'the original is kept off before its flag clears')
// a rewritten material that points at its own parent: kept with a warning that it may show gray. Strict stops, Best effort installs it
const relaidStrict = await repair('strict', false, { relayout: 'rewritten' })
assert.equal(relaidStrict.report.status, 'failed')
assert.ok(relaidStrict.report.warnings.some(w => /may show gray/.test(w)))
assert.ok(!relaidStrict.calls.includes('xtra_vfx_place'), 'a kept old-shader material cannot pass Strict')
const relaid = await repair('bestEffort', false, { relayout: 'rewritten' })
assert.ok(relaid.report.warnings.some(w => /may show gray/.test(w)) && relaid.calls.includes('xtra_vfx_place'), 'best effort installs it and says why')
for (const niagara of ['retry', 'permanent']) {
  const result = await repair('bestEffort', false, { niagara })
  assert.equal(result.report.status, 'fixed')
  assert.ok(result.calls.indexOf('xtra_vfx_no_update') > result.calls.indexOf('xtra_vfx_place'), 'an installed partial repair clears Needs update too')
  assert.equal(result.placement.partial, true, 'all Niagara omissions keep an original beside the partial')
  assert.equal(result.placement.trashOriginal, false, 'omitted content retains its original')
  // strict: the same partial is refused, the mod stays as it was
  const strict = await repair('strict', false, { niagara })
  assert.equal(strict.report.status, 'failed')
  assert.ok(!strict.calls.includes('xtra_vfx_place') && strict.report.strictOnly, 'strict rejects a partial candidate, Retry in Best effort offered')
}
const omittedBlueprint = await repair('bestEffort', false, { animation: true })
assert.equal(omittedBlueprint.report.status, 'fixed', omittedBlueprint.report.error)
assert.equal(omittedBlueprint.report.counts.animations, 1)
assert.equal(omittedBlueprint.report.counts.ownGame, 0)
assert.equal(omittedBlueprint.placement.partial, true)
for (const selection of ['safety', 'manual', 'on']) {
  const result = await repair('bestEffort', false, { niagara: 'permanent', selection })
  assert.equal(result.report.status, 'fixed')
  assert.equal(result.report.output, selection === 'manual' ? 'Fixture.bak_repak' : 'Fixture.pak', selection)
  assert.equal(result.calls.includes('xtra_vfx_turn_on'), selection === 'safety', selection)
  assert.deepEqual([...result.enabled], selection === 'manual' ? [] : ['new'], selection)
}
// verification fails: never installed (this fixture's warning stops Strict before it, so Best effort is the case)
for (const policy of ['bestEffort']) {
  const result = await repair(policy, false, { unverified: true })
  assert.equal(result.report.status, 'failed')
  assert.ok(!result.calls.includes('xtra_vfx_place') && !result.report.strictOnly, `${policy}: a file that does not read back is never installed`)
  assert.equal(result.outcome.status, 'failed')
}
// an unread asset blocks Best effort too, and leaves even a flagged mod as it was, on
// a proven crash turns off the container the game loads, never just the picked copy (an off copy beside an on one sharing a .utoc)
assert.match(source('src/custom/vfx/pipeline.ts'), /retireUnsafe\(o\.modPath, report\.error[^\n]+, selectedSnapshot\)/, 'the proven-crash turn-off acts on the container')
assert.match(source('src/custom/vfx/pipeline.ts'), /report\.counts\.relaid > 0 && [^\n]+ && !o\.cancelled\?\.\(\)\) \{/, 'a cancel keeps the original on')
assert.match(source('src/custom/vfx/pipeline.ts'), /if \(took && !refusal\(e\)\) throw new EngineOff\(\)/, 'an update of the app that fails the check is made again by UAssetTool')
const unsafe = await repair('bestEffort', false, { unreadable: true, safeOff: true })
assert.equal(unsafe.report.status, 'failed')
assert.ok(!unsafe.calls.includes('xtra_vfx_place'), 'an unread asset blocks placement')
assert.ok(!unsafe.calls.some(c => c.startsWith('turn_off:')), 'a failed update leaves even a flagged mod as it was, on')
// mappings older than the files it left out: Waiting under either policy, never Failed
for (const policy of ['strict', 'bestEffort']) {
  const late = await repair(policy, false, { wait: 'late', niagara: 'retry' })
  assert.equal(late.report.status, 'mappings', `${policy}: an incomplete rebuild with old mappings waits`)
  assert.ok(!late.calls.includes('xtra_vfx_place'))
}
for (const retained of [false, true]) {
  const mixed = await repair('bestEffort', false, { wrongName: true, retained, current: retained })
  assert.equal(mixed.report.status, 'fixed', mixed.report.error)
  assert.ok(mixed.calls.includes('xtra_vfx_mod_json'), 'no current shader clearance or a different original requires the material pass')
}
// the game build is asked for at the start, right before the update goes in, and before anything is noted about it
const buildAsks = r => r.calls.filter(c => c === 'xtra_game_build').length
assert.equal(accepted.calls.slice(accepted.calls.indexOf('xtra_vfx_check_bundle'), accepted.calls.indexOf('xtra_vfx_place')).filter(c => c === 'xtra_game_build').length, 1)
assert.deepEqual([buildAsks(accepted), buildAsks(await repair('bestEffort', false, { neverFails: true, protectedOriginal: true })), buildAsks(await repair('bestEffort', false, { unnamed: true }))], [3, 0, 1], 'a refused run notes nothing, so it does not ask again')
// a recolor whose texture the game moved: its files go in as they are with the linked materials, and a match with the game is no reason to stop
for (const policy of ['strict', 'bestEffort']) {
  const alone = await repair(policy, true, { moved: true, passOnly: true })
  assert.equal(alone.report.status, 'fixed', alone.report.error)
  assert.ok(!alone.calls.includes('vfx_pack_to_iostore') && alone.report.assets.some(a => a.name === 'MI_Linked' && a.kind === 'updated'))
  // strict refuses the warning any rebuilt or matching material gives
  for (const same of policy === 'strict' ? [] : [true, false]) {
    const beside = await repair(policy, same, { moved: true, mixed: true })
    assert.equal(beside.report.status, 'fixed', beside.report.error)
    assert.ok(beside.calls.indexOf('xtra_moved_relink') > beside.calls.indexOf('vfx_pack_to_iostore'))
  }
  const none = await repair(policy, true, { moved: 'none', passOnly: true })
  assert.equal(none.report.status, 'failed', 'a copy with nothing linked is no update')
  assert.ok(!none.calls.includes('xtra_vfx_place'))
  const named = await repair(policy, true, { moved: true, current: true, wrongName: true, shaderMatch: true })
  assert.equal(named.report.status, 'fixed', named.report.error)
  assert.ok(named.calls.includes('xtra_moved_relink') && !named.calls.includes('vfx_pack_to_iostore'), 'names and links alone keep every edit')
  const asIs = await repair(policy, true, { moved: true, asIs: true })
  assert.equal(asIs.report.status, 'fixed', asIs.report.error)
  assert.ok(asIs.calls.includes('xtra_moved_relink') && !asIs.calls.includes('vfx_pack_to_iostore'), 'current materials go in as they are, with every edit')
}
for (const moved of ['none', 'fails']) {
  const rest = await repair('bestEffort', false, { moved, asIs: true })
  assert.equal(rest.report.status, 'fixed', rest.report.error)
  assert.ok(rest.calls.includes('vfx_pack_to_iostore'), 'links that cannot go in as they are leave the usual update')
}
for (const policy of ['strict', 'bestEffort']) {
  const unread = await repair(policy, true, { moved: 'unread', passOnly: true })
  assert.deepEqual([unread.report.status, unread.calls.includes('xtra_vfx_no_update'), unread.calls.includes('xtra_vfx_place')], ['failed', false, false], 'an unread file is not nothing to update')
  assert.deepEqual([unread.next, unread.calls.includes('xtra_vfx_outcome')], ['again', false], 'a failed read is not kept as a failed update')
}
const refusedMatch = await repair('strict', true, { moved: true, mixed: true })
assert.ok(refusedMatch.report.strictOnly && !refusedMatch.calls.includes('xtra_vfx_place'), 'Update the rest is offered')
const refusedTable = await repair('strict', true, { moved: true, table: { error: 'Fixture merge failed' } })
assert.ok(refusedTable.report.status === 'failed' && refusedTable.report.strictOnly, 'a refused table is not nothing to update')
assert.equal((await repair('bestEffort', true, { moved: 'none', mixed: true })).report.status, 'failed', 'a match with nothing linked is no update')
for (const moved of ['none', 'fails']) assert.equal((await repair('bestEffort', false, { moved })).report.status, 'fixed', 'the rest of the update still goes in')
for (const failure of [{ missingPackage: true }, { buildMoves: true }, { payloadMoves: true }]) {
  const rejected = await repair('bestEffort', false, { ...failure, outputDir: '/export' })
  assert.equal(rejected.report.status, 'failed')
  assert.ok(!rejected.calls.includes('xtra_vfx_export') && !rejected.calls.includes('xtra_vfx_place'))
}
const unresolved = await repair('bestEffort', true, { wrongName: true, passOnly: true, retained: true })
assert.ok(unresolved.calls.includes('xtra_vfx_verify_names'), unresolved.report.error)
assert.equal(unresolved.report.status, 'failed', 'matching parameters cannot clear a known name fault')
assert.ok(!unresolved.calls.includes('xtra_vfx_no_update'))
for (const policy of ['strict', 'bestEffort']) {
  for (const niagara of ['current', undefined]) {
    const fresh = await repair(policy, true, { wrongName: true, shaderMatch: true, niagara })
    assert.equal(fresh.report.status, 'fixed', fresh.report.error)
    assert.ok(fresh.calls.includes('xtra_vfx_check') && !fresh.calls.includes('vfx_pack_to_iostore'))
    assert.ok(fresh.calls.indexOf('xtra_vfx_check_bundle') > fresh.calls.indexOf('xtra_vfx_check'))
  }
  for (const stale of [false, true]) {
    const uncertain = await repair(policy, true, { wrongName: true, stale, niagara: 'current' })
    assert.ok(uncertain.calls.includes('xtra_vfx_check') && !uncertain.calls.includes('xtra_vfx_place') && !uncertain.calls.includes('xtra_vfx_stamp'))
  }
}
const noProof = await repair('strict', true, { current: true, wrongName: true, stale: true })
for (const replaceAfter of ['xtra_vfx_pak_half', 'xtra_vfx_check_bundle']) {
  const r = await repair('strict', true, { wrongName: true, passOnly: true, replaceAfter })
  assert.equal(r.report.status, 'failed', 'a PAK replaced after ' + replaceAfter + ' cannot be installed')
  assert.ok(!r.calls.includes('xtra_vfx_place') && !r.calls.includes('xtra_vfx_stamp') && !r.calls.includes('xtra_vfx_no_update'))
}
const direct = await repair('strict', true, { wrongName: true, passOnly: true })
const changedAfter = await repair('strict', true, { wrongName: true, passOnly: true, replaceAfter: 'xtra_vfx_place' })
assert.deepEqual(changedAfter.clearances, ['placed', 'placed', 'kept'], 'a replacement cannot inherit the placement evidence')
assert.equal(direct.placement.selected, 'Fixture.utoc')
assert.equal(direct.placement.selectedSnapshot, 'listed')
assert.equal(direct.placement.stagedSnapshot, 'verified output')
assert.ok(direct.calls.indexOf('xtra_vfx_snapshot') < direct.calls.indexOf('xtra_vfx_source'))
assert.equal(direct.report.status, 'fixed', direct.report.error)
assert.ok(direct.calls.indexOf('xtra_vfx_snapshot') >= 0 && direct.calls.indexOf('xtra_vfx_snapshot') < direct.calls.indexOf('vfx_extract_mod_assets'))
assert.ok(noProof.calls.includes('xtra_vfx_check') && !noProof.calls.includes('xtra_vfx_place'), 'a saved clearance cannot prove the shaders still match')
const noGeneration = await repair('strict', true, { wrongName: true, shaderMatch: true, noGeneration: true })
assert.ok(!noGeneration.calls.includes('xtra_vfx_place') && !noGeneration.calls.includes('xtra_vfx_stamp'))
const names = await repair('strict', true, { current: true, wrongName: true, shaderMatch: true })
assert.ok(names.calls.includes('xtra_vfx_check'))
assert.equal(names.report.status, 'fixed', names.report.error)
assert.ok(!names.calls.includes('vfx_pack_to_iostore') && names.calls.includes('xtra_vfx_place'))
assert.ok(!names.calls.includes('xtra_vfx_mod_json'), 'header repair preserves custom material edits')
for (const current of [true, false]) {
  const r = await repair('bestEffort', current, { current, nameFailure: true })
  assert.equal(r.report.status, 'failed')
  assert.ok(!r.calls.includes('xtra_vfx_place') && !r.calls.includes('xtra_vfx_no_update'))
}
// the game updates while it packs: nothing is installed
const moved = await repair('bestEffort', false, { buildMoves: true })
assert.equal(moved.report.status, 'failed')
assert.ok(!moved.calls.includes('xtra_vfx_place') && /game updated/.test(moved.report.error), 'a candidate built for the previous patch is never installed')
// it needs the game's new mappings first: Waiting, never Failed, and nothing is read or changed
const waits = await repair('bestEffort', false, { wait: true })
assert.equal(waits.report.status, 'mappings')
assert.equal(waits.outcome.status, 'waiting', 'kept as Waiting for mappings')
assert.equal(waits.outcome.snapshot, 'listed')
const waitingPartial = await repair('bestEffort', false, { wait: true, retained: true })
assert.equal(waitingPartial.outcome.sourceSnapshot, 'retained original')
const ambiguous = await repair('bestEffort', false, { ambiguous: true })
assert.ok(!ambiguous.calls.includes('xtra_vfx_outcome'), 'an unidentified mod cannot keep a failure')
assert.ok(!waits.calls.includes('vfx_extract_mod_assets') && !waits.calls.includes('xtra_vfx_place'), 'a waiting mod is left alone')
// refused for the moment (xtra_ops.rs refused): never Failed, whatever refuses it, at either place. Nothing is saved, so
// Needs update stays, and it can be tried again
for (const why of ['Marvel Rivals is running. Close it, then try again. Nothing was changed.', 'The game has Fixture loaded. Press F7 in the game to unload its mods, or close the game. Nothing was changed.',
  'Fixture is open in the game or in another program. Try again in a moment, or close the game. Nothing was changed.',
  'Repak X is open too. Close it to change mods in repakxtra: both apps change the same files.', 'A backup or a storage cleanup is running. Wait for it to finish before changing mods.']) {
  for (const scenario of [{}, { decrypt: true }, { keep: true }]) {
    const r = await repair('bestEffort', false, { ...scenario, refused: '[refused] ' + why })
    const at = JSON.stringify(scenario) + ' ' + why
    assert.equal(r.report.status, 'refused', at)
    assert.equal(r.report.error, why, at)
    assert.ok(!r.calls.includes('xtra_vfx_outcome'), at + ': no outcome is saved')
    assert.ok(!r.activity.includes('update_failed'), at + ': no failed update is recorded')
    assert.ok(!r.calls.includes('xtra_vfx_no_update'), at + ': no clearance either')
  }
}
const encryptedUpdate = await repair('bestEffort', false, { keep: true })
assert.equal(encryptedUpdate.report.status, 'fixed', encryptedUpdate.report.error)
assert.equal(encryptedUpdate.placement.stagedSnapshot, 'encrypted output')
assert.ok(encryptedUpdate.calls.indexOf('xtra_encrypt_staged') < encryptedUpdate.calls.indexOf('xtra_vfx_check_bundle'))
const decryptPartial = await repair('bestEffort', false, { decrypt: true, retained: true, refused: 'disk full' })
assert.equal(decryptPartial.outcome.decryptOnly, true)
assert.equal(decryptPartial.outcome.snapshot, 'listed')
assert.equal((await repair('bestEffort', false, { decrypt: true, installedAs: 'as installed', refused: '[refused] Another copy took its place.' })).decryptOf, 'as installed', 'the decrypt is told which copy was installed')
const held = await repair('bestEffort', false, { decrypt: true, held: true, refused: '[refused] Another program is using this mod file.' })
assert.deepEqual([held.report.status, held.calls.includes('xtra_decrypt_mod'), held.calls.includes('xtra_vfx_outcome')], ['refused', false, false], 'a file that cannot be read is not "not encrypted"')
// Cancel while it is asked whether the mod is encrypted: nothing was done, so it is cancelled, never "Nothing to update"
for (const held of [false, true]) {
  const r = await repair('bestEffort', false, { decrypt: true, cancel: true, held, refused: '[refused] Another program is using this mod file.' })
  assert.deepEqual([r.report.status, r.calls.includes('xtra_decrypt_mod'), r.calls.includes('xtra_vfx_outcome')], ['cancelled', false, false], 'cancelled while it was asked')
}
// any other error at the same places is still a failure
for (const decrypt of [false, true]) {
  const r = await repair('bestEffort', false, { decrypt, refused: 'Could not put the update in place: disk full. The mod is as it was.' })
  assert.deepEqual([r.report.status, r.outcome.status, r.activity], ['failed', 'failed', ['update_failed']])
  assert.equal(r.outcome.snapshot, 'listed')
}
// missing or unusable older mappings, a material relayout could not rewrite, or relayout itself failing: never placed,
// never turned off, kept as Failed, under either policy
for (const layout of ['failed', 'untold', 'offline', 'throws']) {
  for (const policy of ['strict', 'bestEffort']) {
    const r = await repair(policy, false, { layout })
    const at = `${policy} ${layout}`
    assert.equal(r.report.status, 'failed', at)
    assert.match(r.report.error, layout === 'throws' ? /could not be checked/ : /The mod was not changed/, at)
    assert.ok(!r.calls.includes('xtra_vfx_place') && !r.calls.includes('vfx_pack_to_iostore'), at + ': nothing is packed or placed')
    assert.ok(!r.calls.some(c => c.startsWith('turn_off:')) && !r.calls.includes('xtra_vfx_no_update'), at + ': the original stays as it was')
  }
}
assert.match((await repair('bestEffort', false, { layout: 'offline' })).report.error, /internet connection/, 'no older mappings could be had: says so')
// step 2 takes relayout's decode only when relayout's folder held every file that could define a class: a mixed mod (a
// file relayout never read, of a class not known) decodes in full as before, and still installs
assert.equal(accepted.handOver, true, 'a mod of materials alone takes relayout\'s decode')
assert.equal(relaid.handOver, true, 'a rewritten material: the Rust side leaves its old decode out')
const mixed = await repair('bestEffort', false, { mixed: true })
assert.equal(mixed.handOver, false, 'a file outside relayout\'s folder of an unknown class: the full decode')
assert.equal(mixed.report.status, 'fixed', mixed.report.error)
// the same mixed mod whose kept package did not come out of the rebuild: refused, the original stays
const dropped = await repair('bestEffort', false, { mixed: 'dropped' })
assert.match(dropped.report.error ?? '', /only 1 of 2 assets/)
assert.ok(!dropped.calls.includes('xtra_vfx_place') && !dropped.calls.some(c => c.startsWith('turn_off:')), 'a partial candidate is never placed')
// the creator's own values go into the candidate (the mod's Glow 2, not the game's 1)
const edited = [...accepted.files].find(([p]) => p.startsWith(dirs.editedJson))
assert.ok(edited, 'the edited material is written')
assert.equal(JSON.parse(edited[1]).Exports[0].Data[0].Value[0].Value[1].Value, 2, 'the creator\'s parameter value is kept')
console.log('PASS repair policy: fresh selection, right-click safety, strict and best effort gates, verification, waiting for mappings, and kept outcomes')
