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
  const api = { selection: { current: 0 }, dialog: { open: async () => 'B' },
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
{
  const src = source('src/custom/vfx/VfxUpdaterWindow.tsx')
  const body = compile(src.slice(src.indexOf('const automatic = !scanning'), src.indexOf('const failedNow =', src.indexOf('const automatic = !scanning'))))
  for (const edits of [0, 1]) {
    const previous = new Map([['waiting', 1]]), selected = []
    const ctx = {
      list: [{ path: 'waiting' }], scanning: { current: true }, incomplete: false, pickEditsRef: { current: edits },
      failed: false, seeded: { current: true }, waitsRef: { current: previous }, autoWaits: { current: previous },
      nowWaits: new Map(), n: new Set(['waiting']), norm: p => p, rowKey: m => m.path,
      pick: keys => selected.push(...keys), setWaits: value => { ctx.waitsRef.current = value },
    }
    vm.runInNewContext(body, { ...ctx })
    assert.deepEqual(selected, [])
    ctx.scanning.current = false
    vm.runInNewContext(body, { ...ctx })
    assert.deepEqual(selected, edits ? [] : ['waiting'], 'only an untouched selection gains newly eligible mods after the scan')
  }
}
assert.match(scanCode, /scans\(v, m, materials,.*deep\(materials,/s)
assert.match(scanCode, /'xtra_vfx_check_scan', \{ modPaths: materials, defer: true/)
// Each render has a separate closure. Only changed dependencies replace the memoized callback.
let cached
const useCallback = (fn, deps) => {
  if (!cached || deps.some((d, i) => !Object.is(d, cached.deps[i]))) cached = { fn, deps }
  return cached.fn
}
const stable = Object.fromEntries(['picked', 'usmap', 'paks', 'originals', 'keepName', 'safety', 'needs', 'actNeeds', 'keepEncrypted', 'addLog'].map(k => [k, {}]))
const run = declaration('src/custom/vfx/VfxUpdaterWindow.tsx', 'run')
const scanning = { current: true }
const render = (repairPolicy, listedAt = 1, incomplete = false) => vm.runInNewContext(compile(`globalThis.result = ${run}`), {
  incomplete, scanVersion: { current: 0 },
  ...stable, repairPolicy, useCallback, scanning, listedAt, reload: 1, asking: { current: false }, deletingRef: { current: null },
  get modsRef() { throw new Error('Repair started while the scan or its final list was pending') },
})
await render('strict')()
scanning.current = false
await render('strict', 0)()
await render('strict', 1, true)()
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
    runLock: async () => null, opText: String, claimRun: async () => true, setUpdating() {}, readOriginals: () => 'off', readNaming: () => 'broken', readSafeOff: () => true, readSafety: () => 'trash', readKeepEncrypted: () => false, readRepairPolicy: () => 'bestEffort',
    readFilter: () => ({}), verdictOf: () => kind ? { kind } : undefined, rawVerdictOf: () => kind ? { kind } : undefined, utocOf: p => p + '.utoc', STEPS: ['Read'],
    fixVfxMod: async o => { options = o; return { status: 'failed' } }, resultToast() {}, releaseRun: async () => {}, verdictsChanged: async () => {},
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

// a screen shake or FOV slider mod: refused before the readiness check (the game open dialog) or anything else runs
{
  const asked = []
  let fixed = false
  const scope = {
    runOp: async (what, op) => { asked.push(what); return { value: await op() } }, ENCRYPTED: 'Encrypted: ', scanPending: () => false,
    reserved: false, nameOf: () => 'Fixture', newRunToken: () => 'fixture', findUsmap: async () => 'fixture.usmap',
    runLock: async () => null, opText: String, claimRun: async () => true, setUpdating() {}, readOriginals: () => 'off', readNaming: () => 'broken', readSafeOff: () => true, readSafety: () => 'trash', readKeepEncrypted: () => false, readRepairPolicy: () => 'bestEffort',
    readFilter: () => ({}), verdictOf: () => undefined, rawVerdictOf: () => undefined, utocOf: p => p + '.utoc', STEPS: ['Read'], NEVER_TOUCH: 'never', NEVER_UNSURE: 'unsure',
    fixVfxMod: async () => { fixed = true; return { status: 'failed' } }, resultToast() {}, releaseRun: async () => {}, verdictsChanged: async () => {},
    invoke: async (cmd, a) => (cmd === 'xtra_vfx_never_touch' ? a.modPaths.map(path => ({ path, state: 'never' })) : 'C:/Fixture/Paks/~mods'),
  }
  vm.runInNewContext(compile(`globalThis.update = (${quick})`), scope)
  await scope.update({ path: 'Fixture.pak' }, { warning() {}, info() {}, showAlert: () => 1, dismissAlert() {} }, () => {})
  assert.deepEqual([asked, fixed], [[], false], 'a never-touch mod is refused first: no readiness check, no update')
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
  const mod = material(sameParameters ? 1 : 2, true)
  if (scenario.relayout) mod.Imports.push({ ObjectName: '/Game/CustomParent', ClassName: 'Package', OuterIndex: 0 })
  const calls = [], files = new Map([
    [dirs.modJson + '/' + rel + '.json', JSON.stringify(mod)],
    [dirs.vanillaJson + '/' + rel + '.json', JSON.stringify(material(1, false))],
  ])
  let placement, outcome, handOver, runId
  const activity = [], copied = [], clearances = []
  async function invoke(cmd, a = {}, options) {
    calls.push(cmd)
    switch (cmd) {
      case 'xtra_vfx_source': return scenario.retained ? 'Original.utoc' : a.modPath
      // a damaged mod whose class-clean original in Recently deleted is a screen shake or FOV slider mod
      case 'xtra_vfx_class_marks': return scenario.protectedOriginal ? (a.modPath === 'Fixture.utoc' ? { 'Marvel/Content/X/MI_A': 'damaged' } : {}) : null
      case 'xtra_vfx_trashed_originals': return scenario.protectedOriginal ? ['Original.utoc'] : []
      case 'xtra_vfx_never_touch': if (scenario.neverFails) throw new Error('the listing could not be read'); return a.modPaths.map(path => ({ path, state: scenario.neverUnknown ? 'unknown' : scenario.protectedOriginal && path.startsWith('Original') ? 'never' : 'ordinary' }))
      case 'xtra_vfx_usmap_wait': return scenario.wait ? { usmap: 1, game: 2, changed: scenario.wait === 'late' ? 0 : 3 } : null
      case 'xtra_game_build': return { updated: scenario.buildMoves && calls.includes('vfx_pack_to_iostore') ? 200 : 100, generation: scenario.noGeneration ? null : scenario.payloadMoves && calls.includes('vfx_pack_to_iostore') ? 'new' : 'initial' }
      case 'xtra_vfx_dirs': runId = a.runId; return dirs
      case 'xtra_vfx_snapshot':
        if (scenario.ambiguous) throw Error('Multiple companion .pak files')
        if (a.modPath === dirs.stage + '/fixed.utoc') return 'verified output'
        if (a.modPath === 'Original.utoc') return 'retained original'
        return scenario.replaceAfter && calls.includes(scenario.replaceAfter) ? 'replacement' : 'listed'
      case 'vfx_extract_mod_assets': return [dirs.modExtract + '/' + rel + '.uasset', ...(scenario.niagara ? [dirs.modExtract + '/NS_Fixture.uasset'] : []), ...(scenario.unreadable ? [dirs.modExtract + '/' + rel + 'B.uasset'] : []), ...(scenario.mixed ? [dirs.modExtract + '/Marvel/Content/X/SK_Extra.uasset'] : [])]
      case 'xtra_vfx_pak_half': return []
      case 'xtra_vfx_classes': return { [rel.toLowerCase()]: 'MaterialInstanceConstant' }
      case 'xtra_vfx_relayout':
        if (scenario.layout === 'throws') throw Error('Fixture relayout failed')
        return { files: scenario.relayout ? [rel] : [], failed: scenario.layout === 'failed' ? [rel] : [], unread: [], untold: ['untold', 'offline'].includes(scenario.layout) ? [rel] : [],
          complete: !scenario.layout, noUsmap: scenario.layout === 'offline' }
      case 'xtra_vfx_stale': return scenario.niagara === 'current' ? [] : ['NS_Fixture.uasset']
      case 'xtra_vfx_old_layout': return []
      case 'xtra_vfx_niagara': return { ready: true, files: [{ file: 'NS_Fixture.uasset', error: scenario.niagara === 'rebuilt' ? undefined : 'Fixture omission', edits: 1, retry: scenario.niagara === 'retry' }] }
      case 'xtra_vfx_detect': return { [dirs.modExtract + '/' + rel + '.uasset']: { kind: scenario.passOnly ? 'other' : 'material_instance', class: 'MaterialInstanceConstant' }, ...(scenario.unreadable ? { [dirs.modExtract + '/' + rel + 'B.uasset']: { kind: 'other', class: null, error: 'Fixture unreadable' } } : {}) }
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
      case 'xtra_vfx_check':
        assert.equal(a.modPath, 'Fixture.utoc')
        assert.ok(runId && a.repairRun === runId)
        return { why: scenario.stale ? 'layout' : 'names', staged: Boolean(scenario.shaderMatch) }
      case 'xtra_vfx_names':
        assert.equal(a.source, a.namesOnly ? 'Fixture.utoc' : '/fixture/fixed.utoc')
        if (scenario.nameFailure && a.namesOnly === scenario.current) throw Error('Invalid package name')
        if (a.outputBase !== dirs.stage + '/fixed') throw Error('Published before verification')
        return !a.namesOnly || Boolean(scenario.wrongName && !a.editable)
      case 'xtra_vfx_export':
        assert.equal(a.stagedSnapshot, 'verified output')
        assert.equal(a.gamePaks, 'fixture')
        assert.equal(a.gameUpdated, 100)
        assert.equal(a.gameGeneration, 'initial')
        if (scenario.patchDuringCopy) throw Error('The game changed during export')
        assert.equal(a.source, dirs.stage + '/fixed.utoc')
        assert.ok(calls.includes('xtra_vfx_check_bundle') && calls.at(-2) === 'xtra_game_build')
        return a.outputBase + '.utoc'
      case 'xtra_vfx_check_bundle':
        assert.equal(a.source, scenario.retained ? 'Original.utoc' : 'Fixture.utoc')
        assert.equal(a.gamePaks, 'fixture')
        if (!scenario.outputDir) assert.equal(a.staged, dirs.stage + '/fixed.utoc')
        assert.deepEqual(Array.from(a.omitted), scenario.niagara && !['rebuilt', 'current'].includes(scenario.niagara) ? ['NS_Fixture.uasset'] : [])
        assert.deepEqual(Array.from(a.gameBulk), scenario.niagara === 'rebuilt' ? ['NS_Fixture.uasset'] : [])
        if (scenario.unnamed) return 'Some files in the original mod have no names and could not be compared with the update.'
        if (scenario.missingPackage) throw Error('The update is missing FX/NS_Spark.uasset.')
        return
      case 'xtra_safe_off_kept': return null
      case 'xtra_vfx_place':
        assert.equal(a.stagedSnapshot, scenario.keep ? 'encrypted output' : 'verified output')
        assert.equal(a.sourceSnapshot, scenario.retained ? 'retained original' : 'listed')
        if (scenario.refused) throw scenario.refused
        placement = a; return { fixed: 'Fixture.pak', source: 'Fixture.pak', original: 'Fixture.bak_repak', fixedSnapshot: 'placed', originalSnapshot: 'kept' }
      case 'xtra_vfx_stamp': clearances.push(a.snapshot); assert.equal(a.generation, 'initial'); return
      case 'xtra_vfx_no_update':
        clearances.push(a.snapshot)
        assert.equal(a.generation, 'initial')
        assert.ok(['Fixture.pak', 'Fixture.bak_repak'].includes(a.modPath), 'clear the placed output and its original'); return
      case 'xtra_vfx_run_done': return
      case 'xtra_mod_encrypted': if (scenario.held) throw scenario.refused
        return Boolean(scenario.decrypt || scenario.keep)
      case 'xtra_decrypt_mod': throw scenario.refused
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
  const { fixVfxMod } = load(path.join(root, 'src/custom/vfx/pipeline.ts'))
  const report = await fixVfxMod({ modPath: 'Fixture.utoc', usmapPath: 'fixture.usmap', gamePaksPath: 'fixture', policy, safeOff: Boolean(scenario.safeOff),
    outputDir: scenario.outputDir, trashOriginal: true, turnOffOriginal: false, decryptOnly: Boolean(scenario.decrypt), keepEncrypted: Boolean(scenario.keep),
    cancelled: () => Boolean(scenario.cancel) && calls.includes('xtra_mod_encrypted') })
  return { report, calls, placement, outcome, activity, handOver, files, clearances }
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
  assert.equal(result.placement.partial, niagara === 'retry', 'only retryable Niagara omissions request the retry marker')
  assert.equal(result.placement.trashOriginal, false, 'omitted content retains its original')
  // strict: the same partial is refused, the mod stays as it was
  const strict = await repair('strict', false, { niagara })
  assert.equal(strict.report.status, 'failed')
  assert.ok(!strict.calls.includes('xtra_vfx_place') && strict.report.strictOnly, 'strict rejects a partial candidate, Retry in Best effort offered')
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
for (const why of ['Marvel Rivals is running. Close it, then try again. Nothing was changed.', 'The game has Fixture loaded: press F7 in the game to unload its mods, or close the game. Nothing was changed.',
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
