// Exercise editor reads with delayed replies, independent of the game installation.
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import vm from 'node:vm'
import ts from 'typescript'

const src = readFileSync(new URL('../src/custom/ko/load.ts', import.meta.url), 'utf8')
const { outputText } = ts.transpileModule(src, { compilerOptions: { module: ts.ModuleKind.CommonJS, target: ts.ScriptTarget.ES2022 } })
const calls = [], api = {}
let gameStarts, listReply = () => list.promise
const image = { width: 8000, height: 8000, close: () => assert.fail('a picture something may still draw was closed') } // two heroes are over the limit
const pending = () => { let resolve; const promise = new Promise(r => { resolve = r }); return { promise, resolve } }
const settings = pending(), list = pending(), old = pending(), prompt = pending(), font = pending(), texture = pending(), material = pending()
const heroes = [{ id: '1', widget: 'one' }, { id: '2', widget: 'two' }]
const tick = () => new Promise(r => setImmediate(r))
const modules = {
  '@tauri-apps/api/core': { invoke(command, args) {
    calls.push([command, args])
    switch (command) {
      case 'vfx_get_settings': return settings.promise
      case 'vfx_usmap_exists': return Promise.resolve(true)
      case 'xtra_ko_heroes': return listReply()
      case 'xtra_ko_mod_hero': return Promise.resolve(args.modPath)
      case 'xtra_ko_mod': return args.modPath === '1' ? old.promise : Promise.resolve({ hero: '2', widgetJson: 'mod' })
      case 'xtra_ko_load': return prompt.promise
      case 'xtra_ko_file': return texture.promise
      default: throw Error(command)
    }
  } },
  '@tauri-apps/api/event': { listen: async () => () => {} },
  './export': { readAsset(path) { calls.push(['asset', path]); return path === 'material' ? material.promise : Promise.resolve(path) } },
  './model': { readWidget: path => ({ roles: [path] }), readMaterial: x => x },
  './render': { KO_FONT: 'font', makeScene: (w, materials, images) => ({ w, materials, images }) },
  '../edition': {},
  '../idlePause': { rest: { subscribe: f => { gameStarts = f }, resting: () => true } },
}
vm.runInNewContext(outputText, { exports: api, require: k => modules[k], document: { fonts: { load: () => font.promise } }, Blob, createImageBitmap: async () => image })
const inputs = api.editorInputs()
let latest = '1'
const open = id => api.readOpening(id, inputs, () => latest === id)
const stale = open('1')
assert.deepEqual(calls.map(([cmd]) => cmd), ['vfx_get_settings', 'xtra_ko_heroes', 'xtra_ko_mod_hero'])
settings.resolve({ usmapPath: 'map' })
await tick()
assert.ok(calls.some(([cmd]) => cmd === 'xtra_ko_mod'), 'a slow list cannot block the mod')
latest = '2'
const current = open('2')
list.resolve(heroes)
assert.equal((await current).heroId, '2')
old.resolve({ hero: '1', widgetJson: 'old' })
assert.equal(await stale, null, 'late colors must not apply to the new selection')
const a = api.loadHero(heroes[1], 'map', () => {})
assert.equal(a, api.loadHero(heroes[1], 'map', () => {}))
await tick()
assert.deepEqual(calls.filter(([cmd]) => cmd === 'xtra_ko_load').map(([, args]) => args.widget), ['two'])
prompt.resolve({ widgetJson: 'widget', materials: [['m', 'material']], textures: [['t', 'png']] })
await tick()
assert.ok(calls.some(([cmd]) => cmd === 'xtra_ko_file'), 'a slow material or font cannot block textures')
assert.ok(calls.some(([, f]) => f === 'material'))
texture.resolve(new Uint8Array([1]))
material.resolve('color')
font.resolve()
const { scene } = await a
assert.equal(scene.w.roles[0], 'widget')
assert.equal(scene.materials.get('m'), 'color')
assert.equal(scene.images.get('t'), image)
const reads = () => calls.filter(([cmd]) => cmd === 'xtra_ko_load').length
const other = await api.loadHero(heroes[0], 'map', () => {})
assert.equal(reads(), 2)
assert.notEqual(api.loadHero(heroes[1], 'map', () => {}), a, 'over the limit, the hero opened before is let go')
assert.equal((await api.loadHero(heroes[1], 'map', () => {})).scene, scene, 'a scene still open is used again')
assert.equal(reads(), 2)
gameStarts()
assert.ok(api.heroCached(heroes[1], 'map'), 'the open hero is still found while the game runs')
assert.equal((await api.loadHero(heroes[0], 'map', () => {})).scene, other.scene)
assert.equal(reads(), 2)
gameStarts()
api.forgetHero('2')
assert.ok(!api.heroCached(heroes[1], 'map'))
assert.notEqual((await api.loadHero(heroes[1], 'map', () => {})).scene, scene, 'a forgotten hero is read again')
assert.equal(reads(), 3)

const lists = () => calls.filter(([cmd]) => cmd === 'xtra_ko_heroes').length
const start = api.sharedInputs(), before = lists()
listReply = () => Promise.reject('no folder')
const failed = start('')
assert.equal(start(''), failed, 'two askers at once share one read')
assert.equal(lists(), before + 1)
await assert.rejects(failed.heroes, e => e === 'no folder')
await tick()
const still = start('')
assert.notEqual(still, failed, 'a failed start is read again in the same folder')
const slow = pending()
listReply = () => slow.promise
const older = start('old')
listReply = () => Promise.resolve(heroes)
const newer = start('new')
assert.equal(await newer.heroes, heroes, 'the heroes load once the folder is set')
await tick()
assert.equal(start('new'), newer, 'a start that worked is kept, also after an earlier one failed')
slow.resolve([])
await older.heroes
await tick()
assert.equal(start('new'), newer, 'a late answer from the old folder never replaces the new one')
assert.equal(lists(), before + 4)

// the page itself: its start runs again for another folder and for a page opened after a failure
const page = readFileSync(new URL('../src/custom/ko/KoEditor.tsx', import.meta.url), 'utf8')
assert.match(page, /\}, \[folder, tries\]\)/, 'the page starts again when the mods folder changes')
assert.match(page, /readFrom\.current !== folder\) \{[^}]*setTaken\(null\); setAskReplace\(null\); source\.current = \{\}/, 'no Replace question outlives the folder it was asked in')
assert.match(page, /if \(shown && listError\) setTries/, 'the page starts again when opened after a failure')
console.log('KO editor retry after a failed start, overlap, latest selection, shared reads, scene inputs and the memory limit passed')
