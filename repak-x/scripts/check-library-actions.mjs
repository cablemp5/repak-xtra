import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import vm from 'node:vm'
import ts from 'typescript'

// Run the components' handlers against disposable state, including listeners that run before React.
function declarations(file, names) {
  const ast = ts.createSourceFile(file, readFileSync(new URL('../src/' + file, import.meta.url), 'utf8'), ts.ScriptTarget.Latest, true)
  const code = []
  function visit(node) {
    if ((ts.isVariableStatement(node) && node.declarationList.declarations.some(d => names.includes(d.name.getText(ast)))) ||
        (ts.isFunctionDeclaration(node) && names.includes(node.name?.text))) {
      code.push(node.getText(ast))
    } else ts.forEachChild(node, visit)
  }
  visit(ast)
  assert.equal(code.length, names.length, file)
  return ts.transpileModule(code.join('\n'), { compilerOptions: { target: ts.ScriptTarget.ES2022 } }).outputText
}

export default async function checkLibrary(server) {
  {
    const code = declarations('custom/vfx/VfxUpdaterWindow.tsx', ['usmapCheck'])
    let restarted = 0
    const context = {
      selection: { current: 0 }, usmapRef: { current: 'old.usmap' },
      invoke: async () => ({ updated: false, upToDate: true, skipped: false, localPath: 'cached-current.usmap' }),
      setChecking() {}, setUsmapInfo() {}, setUsmap() {}, setReload() {}, addLog() {},
      mappingsChanged: async () => { restarted++ },
    }
    vm.runInNewContext(code + '\nglobalThis.fetchMappings = usmapCheck', context)
    await context.fetchMappings(true)
    assert.equal(restarted, 1, 'an already-downloaded mapping that is selected still restarts layout checks')
  }
  {
    const code = declarations('custom/brokenMods.ts', ['VERDICTS_CHANGED', 'mappingsChanged', 'VERDICTS_RESCAN', 'rescanAfterMappings'])
    const calls = []
    const context = { emit: async (...args) => { calls.push(args) } }
    vm.runInNewContext(code.replace(/^export /gm, '') + '\nglobalThis.publishMappings = mappingsChanged', context)
    await context.publishMappings()
    assert.equal(JSON.stringify(calls), JSON.stringify([
      ['xtra-verdicts-changed', 'mappings'], ['xtra-verdicts-rescan', 'mappings'],
    ]), 'selecting mappings starts the waiting layout checks again')
  }
  {
    const code = declarations('components/AlertHandler.tsx', ['showAlert'])
    const ctx = {
      useCallback: f => f, quietToast: () => false, topModal: () => null, logProblem: () => null,
      toastsNow: { current: [] }, clocksRef: { current: new Map() }, setToasts() {}, alertSound() {},
    }
    vm.runInNewContext(code + '\nglobalThis.show = showAlert', ctx)
    const toast = { color: 'danger', title: 'Tags not restored', description: 'held', duration: 0 }
    assert.equal(ctx.show({ ...toast, id: 1 }), ctx.show({ ...toast, id: 2 }), 'ordinary warnings still merge')
    const retried = []
    for (const id of [3, 4]) ctx.show({ ...toast, id, deduplicate: false, action: { onClick: () => retried.push(id) } })
    for (const t of ctx.toastsNow.current) t.action?.onClick()
    assert.deepEqual(retried, [3, 4], 'equal messages can hold separate retries')
  }
  {
    const code = declarations('custom/uiPrefs.tsx', ['deleteAllTags'])
    const tags = ['one', 'two'], deleted = [{ tag: 'one', keys: ['hidden'] }, { tag: 'two', keys: ['visible'] }]
    const calls = [], dismissed = []
    let action, reads = 0
    const show = (_, text, options) => {
      action = options.action
      if (action.label === 'Try again') {
        assert.equal(options.duration, 0)
        assert.equal(options.deduplicate, false)
        assert.ok(text.startsWith('Error: held'), 'the failure comes before a long tag list')
        assert.ok(text.includes(tags.join(', ')), 'retry identifies which tags it restores')
      }
      return action.label
    }
    const ctx = {
      async invoke(cmd, args) {
        calls.push(cmd)
        if (cmd === 'delete_tags_from_all_mods') { assert.equal(args.tags, tags); return deleted }
        assert.equal(cmd, 'restore_deleted_tags')
        assert.equal(args.deleted, deleted)
        if (calls.length === 2) throw Error('held')
      },
    }
    vm.runInNewContext(code + '\nglobalThis.remove = deleteAllTags', ctx)
    await ctx.remove(tags, [], async () => { reads++ }, { info: show, error: show, dismissAlert: id => dismissed.push(id) })
    assert.equal(calls.length, 1)
    await action.onClick()
    assert.equal(action.label, 'Try again')
    await action.onClick()
    assert.deepEqual(dismissed, ['Undo', 'Try again'])
    assert.equal(reads, 2)
  }
  {
    const code = declarations('custom/SoundTrim.tsx', ['edgeKey'])
    let plays = 0
    const ctx = { held: true, failed: false, onPlay: () => plays++ }
    vm.runInNewContext(code + '\nglobalThis.key = edgeKey', ctx)
    const space = { key: ' ', preventDefault() {}, stopPropagation() {} }
    ctx.key(space, 'start')
    assert.equal(plays, 0)
    ctx.held = false
    ctx.key(space, 'start')
    assert.equal(plays, 1)
  }
  {
    const code = declarations('custom/SoundsScreen.tsx', ['storeSound', 'withSound', 'put', 'restore']).replaceAll('export ', '')
    const { restoreSounds } = await server.ssrLoadModule('/src/custom/SoundsScreen.tsx')
    for (const broken of [true, false]) {
      let name = 'a.wav', undo
      const slot = { id: 'a' }, noop = () => {}
      const ctx = {
        Blob, restoreSounds, setSt: noop, settled: { current: false }, newest: { current: {} }, committed: { current: {} }, lastClearAll: { current: 0 },
        clearingRef: {}, playingNow: {}, replay: { current: 'a' }, inOrder: f => f(), setReading: noop, setSaves: noop, refresh: noop, setBatches: noop,
        isBuiltIn: () => false, cue: noop, alert: { warning: noop, info: noop }, fileName: s => s,
        offerUndo(items) { if (!undo) undo = items },
        async invoke(cmd, data, options) {
          if (cmd === 'sounds_state') return { names: { a: name }, edits: {} }
          if (cmd === 'sounds_saved') return [name, null]
          if (cmd === 'sounds_source') return new ArrayBuffer(1)
          if (cmd === 'sounds_set') name = options.headers.name
        },
      }
      vm.runInNewContext(code + '\nglobalThis.putSound = put; globalThis.undo = restore', ctx)
      const load = async () => ({ wav: new Uint8Array(1) })
      assert.ok(await ctx.putSound(slot, 'b.wav', load, 1))
      assert.equal(ctx.replay.current, null, 'replacing the sound cancels a pending replay')
      assert.equal(await ctx.putSound(slot, 'b.wav', broken ? async () => { throw Error('broken') } : load, 2), !broken)
      await ctx.undo(undo, 1)
      assert.equal(name, broken ? 'a.wav' : 'b.wav', 'only a successful replacement cancels Undo')
    }
  }
  {
    const code = declarations('custom/SoundsScreen.tsx', ['readSounds'])
    let action, dismissed, result
    const ctx = {
      asked: { current: 0 }, settled: {}, lastRead: {}, setSt(v) { result = v },
      alert: { warning(_, __, options) { action = options.action; return 42 }, dismissAlert(id) { dismissed = id } },
      async invoke(_, { recover }) {
        if (!recover) throw 'The saved trims and volumes in edits.json are damaged.'
        return 'recovered'
      },
    }
    vm.runInNewContext(code + '\nglobalThis.read = readSounds', ctx)
    await ctx.read(false)
    assert.equal(action.label, 'Recover edits')
    assert.equal(result, undefined)
    action.onClick()
    await ctx.lastRead.current
    assert.equal(dismissed, 42)
    assert.equal(result, 'recovered')
  }
  {
    const code = declarations('custom/SoundsScreen.tsx', ['saveEdit'])
    for (const hide of [true, false]) {
      let plays = 0
      const ctx = {
        reading: {}, unsetting: {}, clearingRef: {}, revision: { current: 0 }, edited: { current: 0 }, asked: { current: 0 },
        lastEdit: {}, playingNow: { current: { key: 'a:yours' } }, playToken: { current: 0 }, replay: { current: null },
        setSt() {}, stop() { ctx.playToken.current++; ctx.playingNow.current = null; ctx.replay.current = null },
        invoke: async () => {}, inOrder: f => f(), play: () => plays++, refresh: async () => { if (hide) ctx.stop() },
      }
      vm.runInNewContext(code + '\nglobalThis.save = saveEdit', ctx)
      await Promise.all([ctx.save({ id: 'a' }, null), ctx.save({ id: 'a' }, null)])
      assert.equal(plays, hide ? 0 : 1, 'leaving the editor during refresh cancels a replay')
    }
  }
  {
    const code = declarations('App.tsx', ['tagRead', 'pendingTags', 'beginTag', 'loadTags'])
    let filter = 'pending', tags = []
    const ctx = {
      invoke: async () => ['saved'], useRef: current => ({ current }),
      setAllTags: next => { tags = typeof next === 'function' ? next(tags) : next },
      setFilterTag: change => { filter = change(filter) },
    }
    vm.runInNewContext(code + '\nglobalThis.edit = beginTag; globalThis.read = loadTags', ctx)
    const first = ctx.edit('pending'), second = ctx.edit('pending')
    first()
    await ctx.read()
    assert.equal(filter, 'pending')
    assert.deepEqual([...tags], ['pending', 'saved'])
    second()
    await ctx.read()
    assert.equal(filter, '', 'only the last failed save can clear the pending filter')
  }
  {
    const builtins = await server.ssrLoadModule('/src/custom/BuiltinMods.tsx')
    const { stretchKey, widerKey } = await server.ssrLoadModule('/src/custom/StretchSetting.tsx')
    const tauri = globalThis.__TAURI_INTERNALS__, { invoke } = tauri
    const intro = { id: 'skip-intro-movies', on: true, current: false, ready: false }, hud = { id: 'stretched-hud', on: false, current: false, ready: false }
    const ends = {}
    tauri.invoke = async name => name === 'xtra_builtins_list' ? [intro, hud]
      : name === 'check_game_running' ? false
      : new Promise(resolve => { ends[name] = () => resolve([intro, hud]) })
    const settle = () => new Promise(resolve => setTimeout(resolve, 0))
    const refresh = builtins.refreshBuiltins()
    await settle()
    const change = builtins.toggleBuiltin('stretched-hud', true)
    ends.xtra_builtins_refresh()
    await refresh
    assert.equal(builtins.stretchBusy(), true, 'a refresh that ends leaves a HUD build started meanwhile, so Launch still waits for it')
    const first = ends.xtra_builtins_set, again = builtins.toggleBuiltin('stretched-hud', true)
    first()
    await change
    assert.equal(builtins.stretchBusy(), true, 'the last of several switches frees it, not the first to end')
    ends.xtra_builtins_set()
    await again
    assert.equal(builtins.stretchBusy(), false)

    // the same switch while the refresh still asks whether Rivals runs
    let answer
    const held = tauri.invoke = async name => name === 'xtra_builtins_list' ? [intro, hud]
      : name === 'check_game_running' ? new Promise(resolve => { answer = () => resolve(false) })
      : new Promise(resolve => { ends[name] = () => resolve([intro, hud]) })
    const asking = builtins.refreshBuiltins()
    await settle()
    const during = builtins.toggleBuiltin('stretched-hud', true)
    answer()
    await settle()
    assert.equal(builtins.stretchBusy(), true, 'a refresh that starts its builds leaves a HUD build started just before')
    ends.xtra_builtins_refresh()
    ends.xtra_builtins_set()
    await Promise.all([asking, during])

    Object.assign(intro, { current: true, ready: true })
    const sets = []
    tauri.invoke = async (name, args) => {
      if (name === 'check_game_running') return false
      if (name === 'xtra_builtins_set') { sets.push(args); hud.on = args.on }
      return [intro, { ...hud }]
    }
    hud.on = true
    await builtins.loadBuiltins()
    await builtins.settledForLaunch(() => {})
    assert.deepEqual(sets, [{ id: 'stretched-hud', on: false }], 'Off picked while Rivals ran takes the bigger HUD out before the next launch')

    // Launch right after the header began to take the HUD out
    hud.on = true
    await builtins.loadBuiltins()
    tauri.invoke = held
    let launched = false
    const header = builtins.settleStretch(), launch = builtins.settledForLaunch(() => {}).then(() => { launched = true })
    assert.equal(builtins.stretchBusy(), true, 'Launch counts as waiting from its click on')
    answer()
    await settle()
    assert.equal(launched, false, 'Launch waits while the HUD is taken out, whoever began it')
    hud.on = false
    ends.xtra_builtins_set()
    await Promise.all([header, launch])

    // a game update nothing rebuilt it for yet
    localStorage.setItem(stretchKey(), '4x3')
    sets.length = 0
    tauri.invoke = async (name, args) => { if (name === 'xtra_builtins_set') { sets.push(args); Object.assign(hud, { on: true, current: true }) } return [intro, { ...hud }] }
    Object.assign(hud, { on: true, current: false, ready: false })
    await builtins.loadBuiltins()
    await builtins.settledForLaunch(() => {})
    await builtins.settledForLaunch(() => {})
    assert.deepEqual(sets, [{ id: 'stretched-hud', on: true }], 'Launch rebuilds an out of date HUD first, once')
    hud.current = false
    await builtins.settledForLaunch(() => {})
    assert.equal(sets.length, 2, 'Launch notices a game update that landed since the list was read')
    Object.assign(hud, { current: false, error: 'No space left' })
    await builtins.settledForLaunch(() => {})
    assert.equal(sets.length, 3, 'an error from an earlier game version does not stop the rebuild')
    Object.assign(hud, { current: false, gaveUp: true })
    await builtins.settledForLaunch(() => {})
    assert.equal(sets.length, 3, 'a build that failed for this version does not hold up every launch')

    // wider people, picked beside a HUD that is ready
    const view = { id: 'stretched-view', on: false, current: false, ready: false }
    Object.assign(hud, { on: true, current: true, ready: true, gaveUp: false, error: undefined })
    let fails = false
    tauri.invoke = async (name, args) => {
      if (name === 'xtra_builtins_set') { sets.push(args); Object.assign(view, { on: args.on, current: args.on && !fails, gaveUp: args.on && fails }) }
      return name === 'check_game_running' ? false : [intro, { ...hud }, { ...view }]
    }
    const launchSets = async () => { sets.length = 0; await builtins.loadBuiltins(); await builtins.settledForLaunch(() => {}); return [...sets] }
    assert.deepEqual(await launchSets(), [], 'left alone, Launch never touches wider people')
    localStorage.setItem(widerKey(), '1')
    assert.deepEqual(await launchSets(), [{ id: 'stretched-view', on: true }], 'once picked, Launch makes them')
    view.current = false
    assert.deepEqual(await launchSets(), [{ id: 'stretched-view', on: true }], 'and again after a game update')
    fails = true; view.current = false
    await launchSets()
    assert.deepEqual(await launchSets(), [], 'a failed build does not hold up the next launch')
    localStorage.removeItem(widerKey())
    assert.deepEqual(await launchSets(), [{ id: 'stretched-view', on: false }], 'unpicked, their files come out before the next launch')
    localStorage.setItem(widerKey(), '1'); Object.assign(view, { on: true, current: true, gaveUp: false }); Object.assign(hud, { on: false, current: false })
    localStorage.removeItem(stretchKey())
    assert.deepEqual(await launchSets(), [{ id: 'stretched-view', on: false }], 'so do they with stretch off')
    assert.equal(builtins.waitingFor(['stretched-view']), 'Building Wider people')
    localStorage.removeItem(widerKey())

    // Launch and the built-ins that have no screen setting
    const calls = [], gates = []
    const back = (name, now) => { calls.push(name); return name === 'xtra_builtins_refresh' ? new Promise(resolve => { gates.push(() => { Object.assign(intro, now); resolve([{ ...intro }, hud]) }) }) : name === 'check_game_running' ? false : [{ ...intro }, hud] }
    const count = name => calls.filter(c => c === name).length
    Object.assign(hud, { on: false, current: false })
    Object.assign(intro, { on: true, current: false })
    tauri.invoke = async name => back(name, { current: true })
    let waits = 0, went = false
    const play = builtins.settledForLaunch(() => { waits++ }).then(() => { went = true })
    await settle(); await settle()
    assert.equal(went, false, 'Launch waits for every built-in that is on')
    assert.equal(waits, 1, 'and says so once')
    gates.shift()()
    await play
    waits = 0
    await builtins.settledForLaunch(() => { waits++ })
    assert.equal(waits, 0, 'ready built-ins show no wait')
    intro.on = false
    await builtins.loadBuiltins()
    calls.length = 0
    await builtins.settledForLaunch(() => { waits++ })
    assert.deepEqual([waits, calls], [0, []], 'with none on, Launch asks nothing')

    Object.assign(intro, { on: true, current: false })
    await builtins.loadBuiltins()
    const skipped = builtins.settledForLaunch(() => {})
    await settle(); await settle()
    builtins.launchAnyway()
    await skipped
    const start = readFileSync(new URL('../src/main_tauri.rs', import.meta.url), 'utf8').split('async fn launch_game')[1]
    const looks = start.indexOf('xtra_builtins::ready_for_launch')
    assert(looks > 0 && looks < start.indexOf('before_launch'), 'every launch looks at the built-in files itself before it changes anything')
    for (const file of ['App.tsx', 'custom/BisectPanel.tsx']) {
      const calls = readFileSync(new URL('../src/' + file, import.meta.url), 'utf8').match(/invoke\('launch_game'.*/g)
      assert(calls?.length === 1 && calls[0].includes('unwanted: stretchModsUnwanted()'), file + ' tells Launch which stretched resolution mods to leave out')
    }
    const { stretchModsUnwanted } = await server.ssrLoadModule('/src/custom/StretchSetting.tsx')
    assert.deepEqual(stretchModsUnwanted(), ['stretched-hud', 'stretched-view'], 'both with stretch off')
    localStorage.setItem(stretchKey(), '4x3')
    assert.deepEqual(stretchModsUnwanted(), ['stretched-view'], 'only the one not picked')
    localStorage.removeItem(stretchKey())
    // the game updates again while that build still runs
    calls.length = 0
    const asked = Promise.all([builtins.refreshBuiltins(), builtins.refreshBuiltins()])
    gates.shift()()
    await asked
    assert.equal(count('xtra_builtins_list'), 1, 'checks asked for during a build become one more look after it')
    Object.assign(intro, { current: false, gaveUp: true })
    await builtins.loadBuiltins()
    await builtins.settledForLaunch(() => { waits++ })
    assert.equal(waits, 0, 'one that failed for this version does not hold up every launch')
    tauri.invoke = invoke
  }
  const hotkeys = await server.ssrLoadModule('/src/custom/hotkeys.ts')
  const dialogs = await server.ssrLoadModule('/src/custom/dialogFocus.ts')
  const rows = await server.ssrLoadModule('/src/custom/optimisticRows.ts')
  const { everyName } = await server.ssrLoadModule('/src/custom/heroAliases.ts')
  const { toTagArray } = await server.ssrLoadModule('/src/utils/tags.ts')
  const code = [
    declarations('App.tsx', ['handleKeyDown', 'warnBuiltinDelete', 'executeDeleteTag']),
    declarations('custom/LoadoutsScreen.tsx', ['onKey', 'FOLDED_KEY', 'readFolded', 'fold', 'foldIdsOf', 'NO_HERO', 'NO_HERO_ID']),
    declarations('custom/ConfirmRow.tsx', ['keys']),
    declarations('custom/uiPrefs.tsx', ['esc']),
    declarations('custom/WindowOpacity.tsx', ['down']),
  ].join('\n')
  const effects = []
  const cancel = { focus() { doc.activeElement = this }, closest: s => s === '.confirm-pop' }
  const yes = { ...cancel }
  const card = { querySelectorAll: () => [cancel, yes] }
  let open = false, hover, heading = false
  const doc = {
    documentElement: { dataset: { view: 'library' } },
    activeElement: { closest: () => heading },
    querySelectorAll: () => [],
    querySelector: s => {
      if (s === '.confirm-pop:popover-open') return open ? card : null
      if (s === '.lo-card:hover') return { dataset: { loadout: 'card' } }
      if (s === '.mod-card:hover') return hover
      return null
    },
  }
  const state = {
    ...hotkeys, ...dialogs, ...rows, everyName, document: doc, HTMLElement: class {}, panels: {}, gameLocked: false,
    selectedMod: { path: 'viewed' }, selectedMods: new Set(), cue() {}, isBuiltin: p => p === 'builtin',
    handleDeleteMod: p => effects.push(p), handleBulkDelete: () => effects.push('bulk'), handleToggleMod: () => effects.push('toggle'),
    setSelectedMod: () => effects.push('clear'), alert: { warning: msg => effects.push(msg), error() {} },
    hovered: { current: { id: 'card', remove: () => effects.push('remove card') } }, openRef: { current: null },
    busy: false, close: () => effects.push('cancel'), inText: () => false, opacityKey: () => effects.push('opacity'), ctl: {},
    groupBy: 'hero', groupKey: s => s, localStorage: { setItem: (_, value) => { state.saved = value } },
    savedItem: () => state.saved, setFolded: update => { state.folded = update(state.folded) },
    setAllTags() {}, loadTags() {}, console: { error() {} }, setFilterTag: f => { state.filterTag = typeof f === 'function' ? f(state.filterTag) : f },
  }
  const actions = vm.runInNewContext(code + '\n;({handleKeyDown, executeDeleteTag, onKey, down, keys, esc, fold, foldIdsOf, readFolded, NO_HERO})', state)
  const original = globalThis.document
  try {
    globalThis.document = doc
    const press = (key, ctrlKey = false, shiftKey = false) => {
      const e = { key, ctrlKey, shiftKey, target: doc.activeElement, currentTarget: card, nativeEvent: {},
        preventDefault() { this.defaultPrevented = true }, stopPropagation() { this.stopped = true } }
      actions.down(e)
      if (doc.documentElement.dataset.view === 'home') actions.onKey(e)
      if (open) actions.esc(e)
      if (!e.stopped && open && [cancel, yes].includes(e.target)) actions.keys(e)
      if (!e.stopped) actions.handleKeyDown(e)
      return effects.splice(0)
    }
    for (const checked of [['A'], ['A', 'B']]) {
      state.selectedMods = new Set(checked)
      open = true
      cancel.focus()
      assert.deepEqual(press('Delete'), [])
      assert.deepEqual(press('e', true), [])
      assert.deepEqual(press('ArrowUp', true, true), [])
      assert.deepEqual(press('Enter'), [])
      assert.deepEqual(press('Tab'), [])
      assert.equal(doc.activeElement, yes)
      press('Tab', false, true)
      assert.equal(doc.activeElement, cancel)
      assert.deepEqual(press('Escape'), ['cancel'])
      doc.activeElement = { closest: () => heading }
      assert.deepEqual(press('Delete'), [])
      assert.deepEqual(press('e', true), [])
      doc.documentElement.dataset.view = 'home'
      assert.deepEqual(press('Delete'), [])
      open = false
      assert.deepEqual(press('Delete'), ['remove card'])
      doc.documentElement.dataset.view = 'library'
    }
    for (const viewed of [null, { path: 'viewed' }]) for (const checked of [[], ['A'], ['A', 'B']]) {
      state.selectedMod = viewed
      state.selectedMods = new Set(checked)
      hover = { dataset: { modPath: 'row', builtin: '' } }
      assert.deepEqual(press('Delete'), ['Built-in mods are not deleted'])
      assert.deepEqual([...state.selectedMods], checked)
      for (const modPath of ['A', 'other']) {
        hover = { dataset: { modPath } }
        assert.deepEqual(press('Delete'), [modPath])
      }
      hover = null
      const target = checked.length ? checked[0] : viewed?.path
      assert.deepEqual(press('Delete'), checked.length > 1 || !target ? [] : [target])
    }
    state.selectedMods = new Set(['builtin'])
    assert.deepEqual(press('Delete'), ['Built-in mods are not deleted'])
    state.selectedMods = new Set()
    heading = true
    assert.deepEqual(press('Delete'), [])
    assert.deepEqual(press('e', true), ['toggle'])
  } finally { globalThis.document = original }

  for (const name of ['No Hero', 'No hero']) {
    state.saved = JSON.stringify(['hero:' + name, 'group:kept'])
    state.folded = actions.readFolded()
    const ids = actions.foldIdsOf(actions.NO_HERO)
    assert.ok(ids.some(id => state.folded.has(id)))
    actions.fold(['group:other'])
    state.folded = actions.readFolded()
    assert.ok(state.folded.has('hero:none'))
    actions.fold(['group:other'])
    actions.fold(ids)
    assert.deepEqual([...actions.readFolded()], ['group:kept'])
    actions.fold(ids)
    assert.ok(actions.readFolded().has('hero:none'))
  }

  const display = declarations('components/ModsList.tsx', ['tags', 'MAX_VISIBLE_TAGS', 'visibleTags'])
  const visible = () => [...vm.runInNewContext(display + '\n;visibleTags', { mod: state.mods[0], toTagArray })]
  rows.setRowHooks({ rows: update => { state.mods = update(state.mods) } })
  try {
    for (const reject of [false, true]) for (const switchFilter of [false, true]) {
      state.mods = [{ path: 'A', custom_tags: ['Alpha', 'Zulu'] }]
      state.filterTag = 'Alpha'
      let finish
      state.invoke = () => new Promise((resolve, fail) => { finish = reject ? () => fail('refused') : resolve })
      const deleting = actions.executeDeleteTag('Alpha')
      assert.equal(state.filterTag, 'Alpha')
      if (switchFilter) state.filterTag = 'Zulu'
      const add = rows.changeRows(state.mods, [{ path: 'A', set: { custom_tags: ['Bravo', 'Zulu'] } }])
      assert.deepEqual(visible(), ['Bravo', 'Zulu'])
      add.done()
      finish()
      await deleting
      assert.deepEqual(visible(), reject ? ['Alpha', 'Bravo', 'Zulu'] : ['Bravo', 'Zulu'])
      assert.equal(state.filterTag, switchFilter ? 'Zulu' : reject ? 'Alpha' : '')
      rows.withPending(state.mods)
    }
  } finally { rows.setRowHooks(null) }
  {
    const { gatherReport, reportSource } = await server.ssrLoadModule('/src/custom/setupReport.ts')
    const tauri = globalThis.__TAURI_INTERNALS__
    const { invoke } = tauri
    const { get } = reportSource
    const gamePath = 'C:/Test/Rivals/Content/Paks/~mods'
    const path = `${gamePath}/Waiting_9999999_P.pak`
    reportSource.get = () => ({ gamePath, mods: [{ path, enabled: true }], modDetails: {}, launcherType: 'Steam' })
    tauri.invoke = async (command, args) => {
      if (command === 'xtra_game_build') return { cl: 4300021, updated: 1 }
      if (command === 'preview_kit_status') return { version: null }
      if (command === 'xtra_broken_mods') {
        assert.deepEqual(args.modPaths, [path])
        return [{ path, kind: 'vfx', reason: 'Waiting for game build 4300021 mappings.', usmapWait: 1 }]
      }
      return null
    }
    try {
      const report = await gatherReport()
      assert.match(report, /Mods that are on: 0 need a VFX update, 1 waiting for mappings, 0 may crash, 0 could not be verified, 0 broken/)
      assert.match(report, /Waiting_9999999_P\.pak[^\n]*Waiting for mappings/)
      assert.doesNotMatch(report, /1 mod needs a VFX update|Needs update|May crash/)
    } finally {
      tauri.invoke = invoke
      reportSource.get = get
    }
  }
  {
    const { dismissAsk } = await server.ssrLoadModule('/src/custom/UpdateNoticeAction.tsx')
    console.assert(dismissAsk('vfx', 1).startsWith('Hide the Waiting for mappings notice'), 'dismissal names the mapping wait')
    const titleCode = declarations('custom/ModStateFilter.tsx', ['BROKEN_TITLE'])
    const title = vm.runInNewContext(titleCode + '\nBROKEN_TITLE')
    console.assert(title.includes('Waiting for mappings') && title.includes('Safety unknown') && /, and /.test(title), 'the Problems tooltip lists all included statuses')
    const why = readFileSync(new URL('../src/custom/WhyNotWorking.tsx', import.meta.url), 'utf8').split('export function WhyNotWorking')[1]
    console.assert(/const (?:v|verdict) = useVerdict\(path \?\? ''\)/.test(why) && !/\bverdictOf\(path\)/.test(why), 'an open troubleshooting dialog subscribes to verdict changes')
  }
  {
    const { runChanges } = await server.ssrLoadModule('/src/custom/Loadouts.tsx')
    const { devSeed } = await server.ssrLoadModule('/src/custom/brokenMods.ts')
    const { modKey } = await server.ssrLoadModule('/src/custom/loadoutStore.ts')
    const { takeHandoff } = await server.ssrLoadModule('/src/custom/vfx/handoff.ts')
    const waiting = { path: 'C:/G/~mods/Waiting_9999999_P.bak_repak', enabled: false }
    const outdated = { path: 'C:/G/~mods/Outdated_9999999_P.bak_repak', enabled: false }
    const mods = [waiting, outdated]
    const keys = mods.map(m => modKey(m.path))
    const loadout = { id: 'mappings', name: 'Mappings', label: 'Other', on: keys, scope: keys }
    const restore = devSeed([
      { path: waiting.path, kind: 'vfx', reason: 'Waiting for mappings.', usmapWait: 1 },
      { path: outdated.path, kind: 'vfx', reason: 'Made for the old game files.' },
    ], {})
    const warnings = [], infos = []
    const tauri = globalThis.__TAURI_INTERNALS__
    const { invoke } = tauri
    const previousStorageEvent = globalThis.StorageEvent
    globalThis.StorageEvent ??= class extends Event {}
    tauri.invoke = async command => command === 'xtra_toggle_mods' ? [] : null
    try {
      await runChanges({ mods, isBlocked: () => false, modDetails: {},
        alert: { warning: (...args) => warnings.push(args), info: (...args) => infos.push(args), success() {}, dismissAlert() {} },
        reload: async () => {},
      }, loadout, mods, 'on')
      const warning = warnings.find(([title]) => title === 'Made for the old game files')
      console.assert(Boolean(warning?.[1].includes('Outdated') && !warning[1].includes('Waiting')), 'loadout update warnings leave out mapping waits')
      warning?.[2].action.onClick()
      const handed = takeHandoff()
      console.assert(handed?.paths.join() === outdated.path, 'the loadout updater action only hands off actionable mods')
      console.assert(infos.some(([title, detail]) => title === 'Waiting for mappings' && detail.includes('Waiting')), 'the loadout reports mapping waits separately')
    } finally {
      tauri.invoke = invoke
      globalThis.StorageEvent = previousStorageEvent
      restore()
    }
  }
  console.log('Library keyboard, folded groups, visible tags, filter changes, and mapping waits passed')
}
