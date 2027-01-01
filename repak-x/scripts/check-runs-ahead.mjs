// runsAhead (custom/vfx/pipeline.ts): the next mods run early, and nothing of theirs is told, recorded, or put in place before their turn.
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import path from 'node:path'
import vm from 'node:vm'
import { fileURLToPath } from 'node:url'
import ts from 'typescript'

const root = fileURLToPath(new URL('..', import.meta.url))
const compile = code => ts.transpileModule(code, { compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.CommonJS } }).outputText
const RECORDS = ['xtra_vfx_check', 'xtra_vfx_place', 'xtra_vfx_no_update', 'xtra_vfx_outcome', 'xtra_vfx_turn_off', 'xtra_vfx_stamp', 'xtra_activity_record', 'vfx_extract_mod_assets']

function app({ rest = [], unmapped = [], alone = false, numbered = false, namesOnly = false, gameUnread = false, packFails = false, probeFails = false, probe, direct, hold, stamping } = {}) {
  const calls = [], runs = new Map(), files = new Map(['A.utoc', 'B.utoc', 'C.utoc'].map(m => [m, `${m} 1`]))
  const ran = m => calls.filter(c => c[1] === m).map(c => c[0])
  const waited = []
  let last
  const invoke = async (cmd, a = {}) => {
    const mod = a.runId ? runs.get(a.runId) : (/([ABC])(\.utoc|\/|$)/.exec(a.modPath ?? a.source ?? a.outputBase ?? a.selected ?? '') ?? [])[1]
    if (cmd === 'xtra_vfx_dirs') { last = waited.shift(); runs.set(a.runId, last); calls.push([cmd, `${last}.utoc`]) }
    else calls.push([cmd, `${mod}.utoc`])
    const at = `/run/${last}`
    switch (cmd) {
      case 'xtra_own_code': return { updates: alone, scans: alone, fallback: !alone }
      case 'xtra_vfx_never_touch': return a.modPaths.map(p => ({ path: p, state: 'ordinary' }))
      case 'xtra_game_build': return { updated: 100, generation: 'g' }
      case 'xtra_vfx_run_done': if (mod === 'A') await hold; return null
      case 'xtra_vfx_stamp': if (mod === 'A') await stamping; return null
      case 'xtra_vfx_snapshot': return files.get(a.modPath) ?? 'staged'
      case 'xtra_vfx_source': return a.modPath
      case 'xtra_vfx_usmap_wait': if (unmapped.includes(a.modPath)) return { changed: true, usmap: 1, game: 2 }; waited.push(a.modPath[0]); return null
      case 'xtra_vfx_dirs': return Object.fromEntries(['modExtract', 'modJson', 'editedJson', 'finalUassets', 'stage', 'vanillaExtract', 'vanillaJson'].map(k => [k, `${at}/${k}`]).concat([['vanillaIndex', `${at}/index.json`]]))
      case 'xtra_vfx_engine_take': {
        const rel = numbered && mod === 'B' ? 'Marvel/Content/VFX/MI_A_1.uasset' : 'Marvel/Content/VFX/MI_A.uasset'
        return { taken: [{ rel, class: 'MaterialInstanceConstant', relaid: false, params: 1, paint: [], packed: true, carried: gameUnread && mod === 'B' ? { key: 'Marvel/Content/VFX/MI_A', kind: 'gameUnread' } : { key: 'Marvel/Content/VFX/MI_A', kind: 'done', changed: ['Tint'], notes: [] } }],
          kept: [], plain: [], remade: [], stops: [], rest: rest.includes(a.modPath) ? ['Marvel/Content/VFX/T_A.uasset'] : [], why: ['x'], oldBuild: null, current: true, effects: null }
      }
      case 'xtra_vfx_native_pack':
        if (packFails && mod === 'B') throw Error('cannot pack')
        assert.ok(a.apart.startsWith('true false ') && a.apart.endsWith(a.source), 'the pack is told which mod and which name its update gets')
        return direct ? `/run/${mod}/stage/packed.utoc` : `/packed/${a.source[0]}/packed.utoc`
      case 'xtra_moved_count': return { value: 0, unread: [] }
      case 'vfx_read_json_file': return new TextEncoder().encode(JSON.stringify({ have: ['marvel/content/vfx/mi_a'] })).buffer
      case 'vfx_write_json_file':
        assert.deepEqual(JSON.parse(new TextDecoder().decode(a)), { have: [] })
        return null
      case 'xtra_vfx_names': return !a.namesOnly
      case 'xtra_vfx_verify_names':
        if (a.packedRun) {
          assert.equal(runs.get(a.packedRun), mod)
          return direct === 'clean' ? 'checked pack' : null
        }
        if (numbered && mod === 'B') throw Error('wrong name')
        return null
      case 'xtra_vfx_can_pack_ahead':
        if (probeFails) throw Error('cannot check ahead')
        return probe ?? !namesOnly
      case 'xtra_vfx_check': return { staged: namesOnly, verdict: 'outdated' }
      case 'xtra_vfx_place':
        if (direct) {
          const clean = direct === 'clean'
          assert.equal(a.stagedBase, `/run/${mod}/stage/${clean ? 'packed' : 'fixed'}`)
          assert.equal(a.stagedSnapshot, clean ? 'checked pack' : 'staged')
        }
        return { fixed: a.selected, source: a.selected, original: `${a.selected}.off`, fixedSnapshot: 'f', originalSnapshot: 'o' }
      case 'vfx_extract_mod_assets': case 'xtra_vfx_pak_half': case 'xtra_vfx_stale': case 'xtra_vfx_verify': case 'xtra_vfx_read_edits': case 'xtra_vfx_carry': return []
      case 'xtra_vfx_detect': return {}
      case 'xtra_vfx_classes': return { classes: {}, marks: {} }
      default: return null
    }
  }
  const modules = new Map()
  const load = file => {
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
  const { runsAhead } = load(path.join(root, 'src/custom/vfx/pipeline.ts'))
  const list = [...files.keys()].map(modPath => ({ modPath, usmapPath: 'u', gamePaksPath: 'p', policy: 'bestEffort' }))
  return { line: runsAhead(list, 1), list, calls, ran, files }
}
const settle = async () => { for (let i = 0; i < 400; i++) await null; await new Promise(r => setTimeout(r)) }
const none = (names, why) => assert.deepEqual(names.filter(n => RECORDS.includes(n)), [], why)

{
  let release, stamped
  const stamping = new Promise(resolve => { stamped = resolve })
  const hold = new Promise(resolve => { release = resolve })
  const { line, list, ran } = app({ hold, stamping })
  let done = false
  const first = line.take(list[0]).then(r => { done = true; return r })
  await settle()
  const calls = ran('A.utoc')
  assert.ok(calls.includes('xtra_vfx_stamp') && calls.includes('xtra_vfx_run_done'))
  assert.ok(calls.indexOf('xtra_vfx_place') < calls.indexOf('xtra_vfx_run_done'))
  stamped()
  await settle()
  assert.ok(!done && !ran('A.utoc').includes('xtra_vfx_no_update'), 'the result and compatibility record wait for cleanup')
  release()
  assert.equal((await first).status, 'fixed')
  assert.equal(ran('A.utoc').filter(s => s === 'xtra_vfx_run_done').length, 1)
  await line.drop()
}

for (const direct of ['clean', 'repair']) {
  const { line, list, ran, calls } = app({ direct })
  assert.equal((await line.take(list[0])).status, 'fixed')
  await settle()
  const before = ran('B.utoc')
  assert.ok(before.includes('xtra_vfx_verify_names'), 'the packed output is checked before reuse')
  assert.equal(before.filter(c => c === 'xtra_vfx_names').length, direct === 'clean' ? 0 : 1)
  assert.ok(!calls.some(([cmd]) => cmd === 'vfx_read_json_file'), 'fully native edits leave the JSON cache alone')
  assert.ok(before.includes('xtra_vfx_check_bundle'))
  none(before, 'the checked pack still waits for its turn')
  assert.equal((await line.take(list[1])).status, 'fixed')
  await line.drop()
}

{
  const { line, list, calls } = app({ gameUnread: true })
  const report = await line.take(list[1])
  assert.equal(report.status, 'failed')
  await line.drop()
  assert.equal(calls.filter(([cmd]) => cmd === 'vfx_write_json_file').length, 1, 'an unread game file still invalidates its cached entry')
}

{
  const { line, list, ran } = app()
  const logs = []
  assert.equal((await line.take(list[0])).status, 'fixed')
  await settle()
  assert.ok(ran('B.utoc').includes('xtra_vfx_native_pack'), 'the next mod is packed before its turn')
  assert.ok(!ran('C.utoc').length, 'only as many as asked run early')
  none(ran('B.utoc'), 'nothing of it is placed or recorded before its turn')
  const b = await line.take({ ...list[1], log: m => logs.push(m) })
  assert.equal(b.status, 'fixed')
  assert.ok(logs.length, 'what it logged is told on its turn')
  assert.equal(ran('B.utoc').filter(c => c === 'xtra_vfx_native_pack').length, 1, 'the early run is the one placed')
  await line.drop()
  none(ran('C.utoc'), 'a run dropped before its turn leaves nothing')
  assert.ok(ran('C.utoc').includes('xtra_vfx_run_done'), 'and its work folder goes')
}
{
  const { line, list, ran } = app({ numbered: true })
  await line.take(list[0])
  await settle()
  assert.ok(ran('B.utoc').includes('xtra_vfx_native_pack'), 'a numbered mod with no shader finding packs while queued')
  none(ran('B.utoc'), 'the queued mod must not record a result')
  assert.equal((await line.take(list[1])).status, 'fixed')
  const b = ran('B.utoc')
  assert.equal(b.filter(c => c === 'xtra_vfx_native_pack').length, 1)
  assert.ok(b.includes('xtra_vfx_can_pack_ahead') && !b.includes('xtra_vfx_check'))
  assert.ok(b.includes('xtra_vfx_check_bundle') && b.indexOf('xtra_vfx_check_bundle') < b.indexOf('xtra_vfx_place'))
  await line.drop()
}
{
  const { line, list, ran } = app({ numbered: true, namesOnly: true, packFails: true })
  await line.take(list[0])
  await settle()
  none(ran('B.utoc'), 'a names repair must wait for its turn')
  assert.equal((await line.take(list[1])).status, 'fixed')
  assert.ok(ran('B.utoc').includes('xtra_vfx_check') && !ran('B.utoc').includes('xtra_vfx_native_pack'))
  await line.drop()
}
{
  const { line, list, ran } = app({ numbered: true, probeFails: true })
  await line.take(list[0])
  await settle()
  none(ran('B.utoc'), 'a failed early check must wait for the ordinary check')
  assert.ok(!ran('B.utoc').includes('xtra_vfx_native_pack'))
  assert.equal((await line.take(list[1])).status, 'fixed')
  assert.ok(ran('B.utoc').includes('xtra_vfx_check'))
  await line.drop()
}
{
  let finish
  const probe = new Promise(resolve => { finish = resolve })
  const { line, list, ran } = app({ numbered: true, probe })
  await line.take(list[0])
  await settle()
  assert.ok(ran('B.utoc').includes('xtra_vfx_can_pack_ahead'))
  const dropped = line.drop()
  await settle()
  assert.ok(ran('B.utoc').includes('xtra_vfx_run_done'), 'drop releases the work folder even while a lookup is pending')
  finish(true)
  await dropped
  await settle()
  none(ran('B.utoc'), 'a late answer cannot record a finding or install anything')
  assert.ok(!ran('B.utoc').includes('xtra_vfx_native_pack'))
}
for (const alone of [true, false]) {
  const { line, list, ran } = app({ numbered: true, packFails: true, alone })
  const attempts = () => ran('B.utoc').filter(c => c === 'xtra_vfx_native_pack').length
  await line.take(list[0])
  await settle()
  assert.equal(attempts(), 1)
  none(ran('B.utoc'), 'an unsuccessful early pack records nothing before its turn')
  const result = await line.take(list[1])
  assert.equal(attempts(), alone ? 2 : 1, 'retry natively only when the converter is disabled')
  assert.equal(ran('B.utoc').filter(c => c === 'vfx_extract_mod_assets').length, alone ? 0 : 1)
  if (alone) assert.equal(result.status, 'refused')
  assert.ok(!ran('B.utoc').includes('xtra_vfx_place'), 'a failed retry is never installed')
  await line.drop()
}
{
  const { line, list, ran } = app({ numbered: true })
  await line.take(list[0])
  await settle()
  await line.drop()
  none(ran('B.utoc'), 'a cancelled numbered mod leaves no Library finding or replacement')
  assert.ok(ran('B.utoc').includes('xtra_vfx_run_done'))
}
{
  const { line, list, ran, files } = app({ numbered: true })
  await line.take(list[0])
  await settle()
  files.set('B.utoc', 'B.utoc 2')
  assert.equal((await line.take(list[1])).status, 'fixed')
  assert.equal(ran('B.utoc').filter(c => c === 'xtra_vfx_native_pack').length, 2, 'a mod changed since its early run is run again')
  assert.equal(ran('B.utoc').filter(c => c === 'xtra_vfx_place').length, 1)
  await line.drop()
}
{
  const { line, list, ran } = app()
  await line.take(list[0])
  await settle()
  assert.equal((await line.take({ ...list[1], usmapPath: 'newer' })).status, 'fixed')
  assert.equal(ran('B.utoc').filter(c => c === 'xtra_vfx_place').length, 1)
  assert.equal(ran('B.utoc').filter(c => c === 'xtra_vfx_native_pack').length, 2, 'new mappings are read, not the early run')
  await line.drop()
}
{
  const { line, list, ran } = app({ rest: ['B.utoc'], alone: true })
  assert.equal((await line.take(list[0])).status, 'fixed', 'what the app can do by itself it does')
  const b = await line.take(list[1])
  assert.equal(b.status, 'refused')
  assert.match(b.error, /Use UAssetTool for what \S+ cannot do/, 'the way on is named')
  none(ran('B.utoc'), 'UAssetTool is not asked, and nothing is placed or recorded')
  await line.drop()
}
{
  const { line, list, ran } = app({ rest: ['B.utoc'] })
  await line.take(list[0])
  await settle()
  none(ran('B.utoc'), 'a mod that needs UAssetTool waits for its turn first')
  await line.take(list[1])
  assert.ok(ran('B.utoc').includes('vfx_extract_mod_assets'))
  await line.drop()
}
{
  const { line, list, ran } = app({ unmapped: ['B.utoc', 'C.utoc'] })
  await line.take(list[0])
  await settle()
  none(ran('B.utoc'), 'an outcome reached early is not recorded yet')
  assert.equal((await line.take(list[1])).status, 'mappings')
  assert.ok(ran('B.utoc').includes('xtra_vfx_outcome'), 'its turn records it')
  await line.drop()
  none(ran('C.utoc'), 'an outcome of a dropped run is never recorded')
}
console.log('PASS runs ahead: early work, nothing told or placed before its turn, reruns after a change, and drops')
