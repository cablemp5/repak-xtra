// Exercise the actual loadout switch and warning path with in-memory settings and mocked native calls.
import assert from 'node:assert/strict'
import { createServer } from 'vite'
process.env.NODE_ENV = 'production'
const memoryStorage = (store = new Map()) => ({
  getItem: k => (store.has(k) ? store.get(k) : null), setItem: (k, v) => store.set(k, String(v)), removeItem: k => store.delete(k),
  clear: () => store.clear(), key: i => [...store.keys()][i] ?? null, get length() { return store.size },
})
globalThis.localStorage = memoryStorage()
globalThis.sessionStorage = memoryStorage()
globalThis.window ??= globalThis
// document and other DOM objects: a stand-in that accepts any property read, call or `new` (top levels only wire things up)
const any = new Proxy(function () {}, {
  get: (_, k) => (k === Symbol.toPrimitive ? () => '' : k === 'then' || k === Symbol.iterator ? undefined : any),
  apply: () => any, construct: () => any, set: () => true,
})
for (const k of ['document', 'Image', 'Audio', 'AudioContext', 'MutationObserver', 'ResizeObserver', 'IntersectionObserver', 'indexedDB', 'requestAnimationFrame', 'cancelAnimationFrame']) globalThis[k] ??= any
// @tauri-apps/api reads this when a module asks for its window at load time
globalThis.__TAURI_INTERNALS__ ??= {
  metadata: { currentWindow: { label: 'main' }, currentWebview: { label: 'main', windowLabel: 'main' } },
  invoke: async () => null, transformCallback: () => 0, convertFileSrc: p => p,
}
globalThis.matchMedia ??= () => ({ matches: false, addEventListener() {}, removeEventListener() {}, addListener() {}, removeListener() {} })
globalThis.addEventListener ??= () => {}
globalThis.removeEventListener ??= () => {}
globalThis.dispatchEvent ??= () => true


const root = new URL('..', import.meta.url).pathname.replace(/^\/(\w:)/, '$1')
const server = await createServer({ root, cacheDir: 'node_modules/.vite-checks/check-loadout-warnings', mode: 'production', logLevel: 'error', server: { middlewareMode: true, hmr: false }, appType: 'custom', optimizeDeps: { noDiscovery: true, include: [] } })
try {
  const { runChanges } = await server.ssrLoadModule('/src/custom/Loadouts.tsx')
  const { writeLoadouts, modKey } = await server.ssrLoadModule('/src/custom/loadoutStore.ts')

  // two installs of the game: switching to the other one and back leaves every loadout as it was
  {
    const { readLoadouts, syncLoadoutKeys } = await server.ssrLoadModule('/src/custom/loadoutStore.ts')
    const { setModsRoot } = await server.ssrLoadModule('/src/custom/loadoutIdentity.ts')
    const A = 'C:/Steam/~mods', B = 'D:/Epic/~mods'
    const list = (root, rels) => rels.map(r => ({ path: `${root}/${r}`, enabled: true }))
    const inA = ['Only_9999999_P.pak', 'Sub/Skin_9999999_P.pak', 'My Mod_9999999_P.pak'], inB = ['Skin_9999999_P.pak', 'My_Mod_9999999_P.pak']
    const keysOf = { [A]: ['|only', 'sub|skin', '|my mod'], [B]: ['|skin', '|my_mod'] }
    const on = ['|Only', 'sub|Skin', '|My Mod']
    writeLoadouts([{ id: 'x', name: 'X', label: 'Other', on, scope: on }])
    const visit = (root, rels, away) => { setModsRoot(root); syncLoadoutKeys(list(root, rels), away); return readLoadouts()[0].on.join() }
    assert.equal(visit(A, inA, []), on.join(), 'A, its members installed')
    assert.equal(visit(B, inB, keysOf[A]), on.join(), 'B: a same-named mod in another folder is no move, a respaced name no rename')
    assert.equal(visit(B, inB, keysOf[A]), on.join(), 'B again')
    setModsRoot(B)
    syncLoadoutKeys(list(A, inA), keysOf[A]) // A's list, answered after the switch
    assert.equal(visit(B, inB, null), on.join(), 'what A holds could not be read: nothing follows')
    assert.equal(visit(A, inA, keysOf[B]), on.join(), 'back in A')
    assert.equal(visit(A, ['Only_9999999_P.pak', 'Moved/Skin_9999999_P.pak', 'My Mod_9999999_P.pak'], keysOf[B]), '|Only,moved|Skin,|My Mod', 'a real move in A still follows')
    // a mod both have, moved here: the loadout gets its new key and keeps the one the other install has
    assert.equal(visit(A, ['In/Only_9999999_P.pak', 'Moved/Skin_9999999_P.pak', 'My Mod_9999999_P.pak'], ['|only']), '|Only,in|Only,moved|Skin,|My Mod')
    assert.equal(visit(B, ['Only_9999999_P.pak'], ['in|only', 'moved|skin', '|my mod']), '|Only,in|Only,moved|Skin,|My Mod', 'and B still finds its own')
    // renamed outside the app, said again by every list for a week: added once, and gone again once the user removes it
    const listed = [{ path: `${A}/Hat_9999999_P.pak`, enabled: true, relinked_from: `${A}/Cap_9999999_P.pak` }]
    localStorage.clear()
    writeLoadouts([{ id: 'x', name: 'X', label: 'Other', on: ['|Cap'], scope: ['|Cap'] }])
    visit(A, ['Cap_9999999_P.pak'], ['|cap'])
    syncLoadoutKeys(listed, ['|cap'])
    assert.equal(readLoadouts()[0].on.join(), '|Cap,|Hat')
    writeLoadouts([{ id: 'x', name: 'X', label: 'Other', on: ['|Cap'], scope: ['|Cap'] }])
    syncLoadoutKeys(listed, ['|cap'])
    assert.equal(readLoadouts()[0].on.join(), '|Cap', 'not put back')
    // nor after a visit to the install that still has it
    visit(B, ['Cap_9999999_P.pak'], ['|hat'])
    setModsRoot(A)
    syncLoadoutKeys(listed, ['|cap'])
    assert.equal(readLoadouts()[0].on.join(), '|Cap', 'not put back after the other install was used')
    // renamed while the app was closed: the first list after a start adds it too, once
    localStorage.clear()
    writeLoadouts([{ id: 'x', name: 'X', label: 'Other', on: ['|Cap'], scope: ['|Cap'] }])
    setModsRoot(B); syncLoadoutKeys(list(B, ['Other.pak']), []); setModsRoot(A)
    syncLoadoutKeys(listed, ['|cap'])
    assert.equal(readLoadouts()[0].on.join(), '|Cap,|Hat')
    // renamed, back, and again: a real second rename is added again, also when every step was while the app was closed
    for (const closed of [false, true]) {
      localStorage.clear()
      writeLoadouts([{ id: 'x', name: 'X', label: 'Other', on: ['|Cap'], scope: ['|Cap'] }])
      const start = () => { if (closed) { setModsRoot(B); syncLoadoutKeys(list(B, ['Other.pak']), []); setModsRoot(A) } }
      const cap = [{ path: `${A}/Cap_9999999_P.pak`, enabled: true, relinked_from: `${A}/Hat_9999999_P.pak` }]
      setModsRoot(A); start(); syncLoadoutKeys(list(A, ['Cap_9999999_P.pak']), ['|cap'])
      start(); syncLoadoutKeys(listed, ['|cap'])
      start(); syncLoadoutKeys(cap, ['|cap'])
      writeLoadouts([{ id: 'x', name: 'X', label: 'Other', on: ['|Cap'], scope: ['|Cap'] }])
      start(); syncLoadoutKeys(listed, ['|cap'])
      assert.equal(readLoadouts()[0].on.join(), '|Cap,|Hat', `the second rename, closed: ${closed}`)
    }
    // an in-app rename or Keep both of a mod both have: the new key beside the old one, also in Recently deleted
    const { renameModKey } = await server.ssrLoadModule('/src/custom/loadoutStore.ts')
    renameModKey('|Cap', '|Bowler', true)
    assert.equal(readLoadouts()[0].on.join(), '|Cap,|Hat,|Bowler')
    renameModKey('|Hat', '|Fez', true)
    assert.equal(readLoadouts()[0].on.join(), '|Cap,|Fez,|Bowler', 'one only this install has is replaced')
    const { renameSource } = await server.ssrLoadModule('/src/custom/nexusSource.tsx')
    const K = 'repakxtra.nexusSources', src = { modId: 1, fileId: 2 }
    localStorage.setItem(K, JSON.stringify({ cap: src, hat: src }))
    renameSource('Cap', 'Bowler'); renameSource('Hat', 'Fez')
    assert.deepEqual(Object.keys(JSON.parse(localStorage.getItem(K))).sort(), ['bowler', 'cap', 'fez'], 'a Nexus source stays for the mod the other install has')
    localStorage.clear()
    setModsRoot('')
    console.log('PASS loadouts: two installs')
  }
  const a = { path: 'C:/Game/~mods/CatboyPantherMesh.pak', enabled: true }
  const b = { path: 'C:/Game/~mods/ElectricBluePantherBPMESH.bak_repak', enabled: false }
  const defaultPath = 'Marvel/Content/Marvel/Characters/1026/1026001/Meshes/SK_1026_1026001.uasset'
  const multiPath = 'Marvel/Content/Marvel/Characters/1026/1026100/Meshes/SK_1026_1026100.uasset'
  const otherPath = 'Marvel/Content/Marvel/Characters/1026/1026300/Meshes/SK_1026_1026300.uasset'
  const first = { id: 'first', name: 'Catboy', label: 'Other', on: [modKey(a.path)], scope: [modKey(a.path)] }
  const second = { id: 'second', name: 'Electric', label: 'Other', on: [modKey(b.path)], scope: [modKey(b.path)] }
  for (const scenario of ['same', 'different', 'missing', 'failed', 'refused']) {
    localStorage.clear()
    writeLoadouts([first, second])
    const source = {
      [a.path]: { character_name: 'Black Panther', category: 'Mesh', files: [defaultPath] },
      [b.path]: { character_name: "Black Panther - Bast's Chosen", category: 'Material', files: scenario === 'different' ? [otherPath] : [multiPath, defaultPath] },
    }
    const details = scenario === 'missing' ? {} : { ...source }
    const calls = [], warnings = []
    __TAURI_INTERNALS__.invoke = async (command, args) => {
      calls.push(command)
      if (command === 'get_mod_details') return source[args.modPath]
      // refused: the game has one of them loaded (xtra_toggle.rs), the whole switch stops before a file moves
      if (command === 'xtra_toggle_mods' && scenario === 'refused') throw '[loaded] The game has X loaded: press F7 in the game to unload its mods, or close the game. Nothing was changed.'
      if (command === 'xtra_toggle_mods') return scenario === 'failed' ? args.modPaths.map(path => ({ path, error: 'file locked' })) : []
      return null
    }
    const alert = { warning: (...args) => { warnings.push(args); return 'warning' }, info: () => '', success: () => '', dismissAlert() {} }
    await runChanges({ mods: [a, b], scopeMods: [], scopeLabel: '', blocked: false, isBlocked: () => false, modDetails: details, alert,
      reload: async () => { for (const path of Object.keys(details)) delete details[path] },
    }, second, [b], 'on')
    const conflicts = warnings.filter(([title]) => title === 'Catboy is also on')
    assert.equal(conflicts.length, scenario === 'same' || scenario === 'missing' ? 1 : 0, scenario)
    if (scenario === 'refused') {
      assert.deepEqual(warnings, [['Electric not switched', 'The game has X loaded: press F7 in the game to unload its mods, or close the game. Nothing was changed.']])
      assert.equal(calls.filter(c => c === 'xtra_toggle_mods').length, 1)
      assert.ok(!calls.includes('toggle_mod') && !calls.includes('xtra_activity_record'), 'nothing is recorded as switched')
    }
    if (scenario === 'missing') assert.equal(calls.filter(c => c === 'get_mod_details').length, 2)
    console.log('PASS loadout warning: ' + scenario)
  }
} finally { await server.close() }
