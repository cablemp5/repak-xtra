// Exercise the queue's actual declarations in isolated windows, without rendering or touching user storage.
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import vm from 'node:vm'
import ts from 'typescript'

const source = readFileSync(new URL('../src/custom/previews.tsx', import.meta.url), 'utf8')
const ast = ts.createSourceFile('previews.tsx', source, ts.ScriptTarget.Latest, true, ts.ScriptKind.TSX)
const thumb = ts.transpileModule(source.slice(source.indexOf('function loadThumb('), source.indexOf('/** The cached URL')), {
  compilerOptions: { target: ts.ScriptTarget.ES2022 },
}).outputText
const card = vm.createContext({ thumbs: new Map(), thumbLoads: new Map(), had: new Set(), revs: new Map([['mod', 1]]),
  videoUrls: new Set(), dances: new Map([['poster', 'mod']]), loadUrl: async () => 'poster' })
assert.equal(await vm.runInContext(thumb + "\nloadThumb('mod', 1)", card), 'poster')
assert.equal(card.thumbs.get('mod')?.url, 'poster', 'A remounted dance must have a poster immediately')
assert.equal(card.thumbLoads.size, 0)

// A long Three.js effect must play on the grid before its card video finishes encoding.
for (const outcome of ['ready', 'failed', 'replaced']) {
  const key = 'glow', full = 'animated.webp'
  let finish
  const clip = new Promise(resolve => { finish = resolve })
  const header = new Uint8Array(21)
  header.set(new TextEncoder().encode('VP8X'), 12)
  header[20] = 2
  const grid = vm.createContext({
    thumbs: new Map(), thumbLoads: new Map(), had: new Set(), revs: new Map([[key, 1]]),
    urls: new Map([[key, { rev: 1, url: full }]]), loadUrl: async () => full,
    videoUrls: new Set(), dances: new Map(), coverStills: new Map(), clipStills: new Map(),
    loopClips: new Set(), boosted: new Set(), TextDecoder, BOOST: '', THUMB_W: 400,
    fetch: async () => ({ blob: async () => new Blob([header]) }), headOf: async () => header,
    isKoPreview: () => false, previewEngine: () => 'three', fingerprint: async () => 'id',
    clipWidth: () => 256, keptCopy: (_, w, b, make) => make(), smallClipAway: () => clip,
    smallCopyAway: async () => 'poster', URL: { createObjectURL: data => data },
    notify() {}, decode: async () => {},
  })
  const result = await vm.runInContext(thumb + "\nloadThumb('glow', 1)", grid)
  assert.equal(result, full, 'Grid must show the animated source while encoding')
  assert.equal(grid.coverStills.get(full), 'poster', 'Keep a still for scrolling')
  if (outcome === 'replaced') grid.revs.set(key, 2)
  finish(outcome === 'failed' ? null : 'clip')
  await new Promise(resolve => setImmediate(resolve))
  assert.equal(grid.thumbs.get(key)?.url, outcome === 'ready' ? 'clip' : full)
  if (outcome === 'ready') assert.equal(grid.clipStills.get('clip'), 'poster')
}

// A kept effect clip shows first, found by file and revision: the whole animation (one was 300 MB) is never read or mounted.
{
  const key = 'glow', full = 'animated.webp'
  const header = new Uint8Array(21)
  header.set(new TextEncoder().encode('VP8X'), 12)
  header[20] = 2
  const names = []
  const shown = []
  const grid = vm.createContext({
    thumbs: new Map(), thumbLoads: new Map(), had: new Set(), revs: new Map([[key, 1]]),
    urls: new Map([[key, { rev: 1, url: full }]]), loadUrl: async () => full,
    catalog: { files: { [key]: ['three\\glow.webp', 7] } },
    videoUrls: new Set(), dances: new Map(), coverStills: new Map(), clipStills: new Map(),
    loopClips: new Set(), boosted: new Set(), TextDecoder, BOOST: '', THUMB_W: 400,
    fetch: async () => { throw new Error('read the whole animation') }, headOf: async () => header,
    isKoPreview: () => false, previewEngine: () => 'three', fingerprint: async () => { throw new Error('hashed') },
    clipWidth: () => 256, keptCopy: async (name, w, b, make, still) => { names.push(name); return still ? 'poster' : 'clip' },
    smallClipAway: () => null, smallCopyAway: async () => null, URL: { createObjectURL: data => data },
    notify() { shown.push(grid.thumbs.get(key)?.url) }, decode: async () => {},
  })
  assert.equal(await vm.runInContext(thumb + "\nloadThumb('glow', 1)", grid), 'clip')
  assert.deepEqual(names.sort(), ['effects60-three%5Cglow.webp-7', 'three%5Cglow.webp-7'])
  assert.ok(!shown.includes(full), 'The full animation must not mount while a kept clip is read')
  assert.equal(grid.clipStills.get('clip'), 'poster')
}

{
  const catalogCode = ts.transpileModule(source.slice(source.indexOf('let catalog:'), source.indexOf('void started.then(() => {')).replaceAll('export ', ''), {
    compilerOptions: { target: ts.ScriptTarget.ES2022 },
  }).outputText
  const replies = []
  const saved = vm.createContext({
    invoke: (command, { blender }) => {
      assert.equal(command, 'list_preview_files')
      return new Promise(resolve => replies.push({ blender, resolve }))
    },
    blenderPreviews: () => saved.blender, blender: true, revs: new Map(), lastRev: 0,
    notify() {}, dropCached() {}, setPreviewSounds() {}, listed: false, nextRedraw() {}, filesVersion: 0,
  })
  vm.runInContext(catalogCode, saved)
  const refresh = (moved = false) => vm.runInContext(`syncPreviewList(${moved})`, saved)
  const first = refresh()
  saved.blender = false
  const second = refresh(true)
  assert.deepEqual(replies.map(r => r.blender), [true])
  replies[0].resolve({ files: { gone: ['blender/gone.png', 1, null, 'blender'] } })
  await first
  assert.ok(!saved.revs.has('gone'), 'a read from before a rename, delete, or renderer switch is not shown')
  await new Promise(resolve => setImmediate(resolve))
  assert.deepEqual(replies.map(r => r.blender), [true, false])
  replies[1].resolve({ files: { skin: ['three/skin.png', 1, null, 'three'], other: ['blender/other.png', 1, null, 'blender'] } })
  await second
  {
    // 50 previews landing during one read share the read after it, and each waits for that one
    const asked = replies.length, files = { skin: ['three/skin.png', 1, null, 'three'], other: ['blender/other.png', 1, null, 'blender'] }
    const busy = refresh()
    let done = 0
    const burst = Array.from({ length: 50 }, () => refresh().then(() => { done++ }))
    replies.at(-1).resolve({ files: { ...files, early: ['three/early.png', 1, null, 'three'] } })
    await busy
    assert.ok(saved.revs.has('early'), 'the first still shows without waiting for the second read')
    await new Promise(resolve => setImmediate(resolve))
    assert.deepEqual([replies.length - asked, done], [2, 0])
    replies.at(-1).resolve({ files })
    await Promise.all(burst)
    assert.equal(done, 50)
  }
  assert.equal(vm.runInContext("previewEngine('skin')", saved), 'three')
  assert.equal(vm.runInContext("previewEngine('other')", saved), 'blender')
  const oldRev = saved.revs.get('skin')
  saved.blender = true
  const switched = refresh(true)
  replies.at(-1).resolve({ files: { skin: ['blender/skin.png', 1, null, 'blender'] } })
  await switched
  assert.ok(saved.revs.get('skin') > oldRev, 'equal timestamps across engines must still invalidate thumbnails')
  assert.ok(!saved.revs.has('other'))
  const version = saved.filesVersion
  const again = refresh()
  replies.at(-1).resolve({ files: { skin: ['blender/skin.png', 1, null, 'blender'] } })
  await again
  assert.equal(saved.filesVersion, version, 'a read that found nothing new renders no card')
  assert.equal(vm.runInContext("previewEngine('skin')", saved), 'blender')
  for (const slot of ['dance', 'dance2']) {
    const revision = saved.revs.get('skin@2')
    const pending = refresh()
    assert.equal(saved.revs.get('skin@2'), revision)
    replies.at(-1).resolve({ files: { 'skin@2': ['three/skin@2.webp', 1, 'three:' + slot + ':skin@2', 'three'] } })
    await pending
    assert.notEqual(saved.revs.get('skin@2'), revision, 'a changed active track slot invalidates the poster')
  }
}

const names = new Set(`queue active generatingWithBlender batchDone run runPaths version listeners notify subscribe current leftArmed leftSaved leftPending LEFT_KEY
readLeft unfinished saveLeft armLeft running generatePreviews refuse start startNext finish stopVersion stop usePreviewFailureToast
resuming retryAt tries RETRY_MS TRIES retryLater launched asking earlyDone gaveUp batchStart settle
runsEnded viewerRev filesVersion places placeOf stateOf leftSeen REDRAW_AFTER_MS REDRAW_RETRY_MS redrawWanted redrawTried redrawArmed redrawAt redrawTimer redrawIfOlderLook nextRedraw redrawRefused`.split(/\s+/))
const declarations = ast.statements.filter(n => names.has(n.name?.text) || n.declarationList?.declarations.some(d => names.has(d.name.text)))
assert.equal(declarations.length, names.size, 'Every queue declaration must be exercised')
const code = ts.transpileModule(declarations.map(n => n.getText(ast).replace(/^export /, '')).join('\n'), {
  compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.None },
}).outputText.replaceAll("import('./viewer3d/draw')", 'renderer()')
// A late update on a neighboring card must not cancel this card's sound while it decodes.
const sound = readFileSync(new URL('../src/custom/emoteSound.ts', import.meta.url), 'utf8')
const audio = ts.transpileModule(sound.slice(sound.indexOf('let playing:'), sound.indexOf('if (import.meta.env.DEV)')).replaceAll('export ', ''), {
  compilerOptions: { target: ts.ScriptTarget.ES2022 },
}).outputText
const startsAt = []
const context = vm.createContext({
  ctx: {
    resume: async () => {}, createBufferSource: () => ({ connect: () => ({ connect() {} }), start() { startsAt.push(this.loopStart) } }),
    createGain: () => ({ gain: { setValueAtTime() {}, linearRampToValueAtTime() {} } }),
  },
  document: { hasFocus: () => true }, isSoundOn: () => true, FADE: .01, fitted: b => b, soundBuffer: async () => ({}),
})
vm.runInContext(audio, context)
const loading = context.playEmoteSound({}, 13, 2, 'hovered')
context.stopEmoteSound('neighbor')
await loading
assert.deepEqual(startsAt, [2], 'intro plays once, then only the dance loops')
const KEY = 'repakxtra.previewQueue'
const storage = new Map()
const job = n => ({ paths: [`C:/zz/${n}.pak`], name: n, force: true })
const clock = { now: 0 }
function session(available = true, early = false) {
  const calls = [], toasts = [], cleanups = [], sounds = []
  const context = vm.createContext({
    prepared: 0, renderer: async () => ({ preparePosterRenderer() { context.prepared++ }, disposePosterRenderer() {} }),
    window: { setTimeout: () => 1 }, performance: { now: () => clock.now }, olderLook: new Set(), none: new Set(), noneKey: k => k, isKoPreview: () => false, took: true, answers: [], onAsk: null,
    blenderPreviews: () => storage.get('repakxtra.show.blender-previews') === '1',
    revs: new Map(), lastRev: 1, dropCached() {}, previewFiles: {}, reread: new Map(),
    console, Date, setTimeout: () => 0, pending: new Set(), outcome: new Map(), failureListeners: new Set(), warnListeners: new Set(), koKeys: new Set(),
    available, FAILED: 'failed', SET_FAILED: 'set failed', APP_NAME: 'test', KO_KEYS: 'ko',
    localStorage: { getItem: k => storage.get(k) ?? null, setItem: (k, v) => storage.set(k, v), removeItem: k => storage.delete(k) },
    jobId: j => j.set ?? j.paths.join(), nameKey: p => p.split('/').at(-1), keysOf: j => j.paths,
    prepareKo: async () => false, invoke: async (command, args) => { calls.push({ command, args }); if (early && command === 'generate_mod_previews') vm.runInContext('if (asking) earlyDone = true', context)
      if (command === 'generate_mod_previews' && context.onAsk) { const f = context.onAsk; context.onAsk = null; await f() } // a click while the start is asked
      return command !== 'generate_mod_previews' || (context.answers.length ? context.answers.shift() : context.took) },
    play: cue => sounds.push(cue), learn() {}, showPreviewCover() {}, verdictOf() {}, syncPreviewList() { context.refreshes++ }, refreshes: 0,
    useEffect: fn => cleanups.push(fn()), plural: (n, word) => `${n} ${word}`, previewSetKey: n => `loadout-${n}`,
    alert: { info: (...args) => { toasts.push(args); return 1 }, dismissAlert() {}, error() {}, warning() {} },
  })
  vm.runInContext(code, context)
  const run = text => vm.runInContext(text, context)
  return { calls, toasts, sounds, context, run, mount: () => run('usePreviewFailureToast(alert)'), flush: async () => { await Promise.resolve(); await Promise.resolve() } }
}
const saved = () => JSON.parse(storage.get(KEY) ?? 'null')
{
  const waiting = job('waiting')
  const outdated = job('outdated')
  const failed = []
  const previews = session()
  previews.context.verdictOf = path => ({ kind: 'vfx', usmapWait: path === waiting.paths[0] ? 1 : 0 })
  previews.context.failureListeners.add(result => failed.push(result))
  await previews.run(`generatePreviews(${JSON.stringify({ paths: [...waiting.paths, ...outdated.paths], name: 'Both', force: true })})`)
  previews.run('finish(false)')
  assert.deepEqual(Array.from(failed[0]?.stale ?? []), outdated.paths, 'a failed preview only recommends updates that can run')
  storage.clear()
}
let s = session()
s.mount()
await s.run(`generatePreviews(${JSON.stringify(job('a'))})`)
await s.run(`generatePreviews(${JSON.stringify(job('b'))})`)
assert.deepEqual(saved().jobs.map(j => j.name), ['a', 'b'])
s.run('pending.clear(); run.made = 1; finish(true)')
await s.flush()
assert.equal(saved().done, 1)
assert.deepEqual(saved().jobs.map(j => j.name), ['b'])
// A fresh window receives startup notifications before and after mounting, while the kit is unavailable.
s = session(false)
s.run('notify()')
s.mount()
s.run('notify()')
s.mount()
assert.equal(saved().done, 1)
assert.equal(s.calls.length, 0)
s.run('available = true; notify()')
await s.flush()
assert.equal(s.calls.filter(c => c.command === 'generate_mod_previews').length, 1)
assert.equal(s.toasts.length, 1)
assert.equal(saved().done, 1)
assert.equal(s.calls.find(c => c.command === 'generate_mod_previews').args.force, true)
assert.equal(s.calls.find(c => c.command === 'generate_mod_previews').args.blender, false)
assert.equal(s.calls[0].command, 'cancel_mod_previews', 'a generator the closed session left running is told to stop first')
s.run('stop()')
assert.equal(saved(), null)
s.run("revs.set([...runPaths.keys()][0] + '@2', 0)")
const refreshes = s.run('refreshes')
s.run('finish(false)')
assert.ok(s.run('refreshes') > refreshes, 'Stopped after save must reread the active track slot')
assert.equal(s.run("[...revs.values()][0]"), 0, 'do not reload the stale catalog before the reply')
assert.equal(saved(), null)
storage.set('repakxtra.show.blender-previews', '1')
// Startup failure keeps the entire batch for the next launch.
storage.set(KEY, JSON.stringify({ jobs: [job('a'), job('b')], done: 7 }))
s = session()
s.mount()
await s.flush()
assert.equal(s.calls.find(c => c.command === 'generate_mod_previews').args.blender, true)
storage.delete('repakxtra.show.blender-previews')
s.run("refuse(current, 'generator unavailable')")
assert.deepEqual(saved().jobs.map(j => j.name), ['a', 'b'])
assert.equal(saved().done, 7)
await s.run(`generatePreviews(${JSON.stringify(job('b'))})`)
await s.flush()
assert.deepEqual(saved().jobs.map(j => j.name), ['a', 'b'])
s = session()
s.mount()
await s.flush()
s.run('pending.clear(); run.made = 1; finish(true)')
await s.flush()
assert.equal(saved().done, 8)
s.run('pending.clear(); run.made = 1; finish(true)')
assert.equal(saved(), null)
storage.set(KEY, JSON.stringify({ jobs: [job('a'), job('b')], done: 7 }))
s = session()
s.mount()
await s.flush()
s.run("refuse(current, 'generator still running')")
// While the closed session's generator still holds the lock, a refusal waits and tries again: no immediate restart, no
// failure, one toast. Once the wait is over, the next start goes through
const starts = () => s.calls.filter(c => c.command === 'generate_mod_previews').length
const before = starts()
s.run('notify()')
await s.flush()
assert.equal(starts(), before, 'no new start before the retry time')
assert.equal(s.run('run.summary'), '', 'no failure line while it waits')
s.run('retryAt = 0; notify()')
await s.flush()
assert.equal(starts(), before + 1, 'the retry starts the batch again')
assert.equal(s.toasts.length, 1, 'one toast for the whole pickup')
s.run('pending.clear(); run.made = 1; finish(true)')
await s.flush()
assert.equal(s.run('resuming'), false, 'a pickup that ran is over')
s.run('pending.clear(); run.made = 1; finish(true)')
storage.delete(KEY)
// A run that ends before the backend's yes reaches us (nothing to render): its done is kept and taken, the run is not stuck
s = session(true, true)
s.mount()
await s.run(`generatePreviews(${JSON.stringify(job('fast'))})`)
await s.flush()
assert.equal(s.run('running()'), false, 'a done that came before the reply ends the run')
// After the last try a picked-up batch stays saved and nothing more is tried this session
storage.set(KEY, JSON.stringify({ jobs: [job('a')], done: 1 }))
s = session()
s.mount()
await s.flush()
s.run("tries = TRIES - 1; resuming = true; refuse(current, 'still running')")
const after = s.calls.filter(c => c.command === 'generate_mod_previews').length
s.run('retryAt = 0; notify()')
await s.flush()
assert.equal(s.calls.filter(c => c.command === 'generate_mod_previews').length, after, 'no try after the last')
assert.deepEqual(saved().jobs.map(j => j.name), ['a'], 'kept for the next start')
storage.delete(KEY)
for (const bad of ['{', '{"jobs":[{}],"done":0}', '{"jobs":[],"done":-1}', '{"jobs":[{"paths":[2],"name":"x"}],"done":0}']) {
  storage.set(KEY, bad)
  s = session()
  s.mount()
  assert.equal(saved(), null)
  assert.equal(s.calls.length, 0)
}
s = session()
s.mount()
await s.run(`generatePreviews(${JSON.stringify({ ...job('quiet'), quiet: true })})`)
assert.equal(saved(), null)

// A preview drawn in an older look redraws in the background: never in the first minute, unseen, giving way to a click, once a session
{
  const s = session()
  s.mount()
  const kit = () => s.calls.filter(c => c.command === 'generate_mod_previews')
  const ask = n => s.run(`redrawIfOlderLook(['C:/zz/${n}.pak'], ${JSON.stringify(job(n))})`)
  s.context.olderLook.add('C:/zz/old.pak')
  clock.now = 1000
  ask('old')
  await s.flush()
  assert.equal(kit().length, 0, 'nothing redraws at launch')
  clock.now = 61_000
  s.run('nextRedraw()')
  await s.flush()
  assert.deepEqual([kit().length, kit()[0].args.background, kit()[0].args.force], [1, true, false])
  assert.equal(s.run('running()'), false, 'a redraw is not a run the user sees')
  await s.run(`generatePreviews(${JSON.stringify(job('mine'))})`)
  assert.ok(s.calls.some(c => c.command === 'cancel_mod_previews'), 'a Generate ends the redraw')
  assert.equal(kit().length, 1)
  s.run('finish(false)')
  await s.flush()
  assert.deepEqual([kit().length, kit()[1].args.jobs[0][1], kit()[1].args.background], [2, 'mine.pak', false], 'the Generate goes first')
  assert.equal(s.run('running()'), true)
  s.run('pending.clear(); run.made = 1; finish(true)')
  s.run('nextRedraw()')
  await s.flush()
  assert.equal(kit().length, 3, 'the redraw that gave way runs after it')
  const sounds = s.sounds.length
  s.run('finish(false)')
  assert.equal(s.sounds.length, sounds, 'a failed redraw is silent')
  assert.equal(s.run('run.summary'), '1 made', 'the last run the user asked for keeps its line')
  assert.equal(s.context.outcome.size, 0, 'and its mod shows no failure')
  ask('old')
  s.run('nextRedraw()')
  await s.flush()
  assert.equal(kit().length, 3, 'a failed redraw is not tried again this session')
  s.context.olderLook.add('C:/zz/busy.pak')
  s.context.olderLook.add('C:/zz/next.pak')
  s.context.took = false
  await new Promise(resolve => setImmediate(resolve))
  const prepared = s.context.prepared
  ask('busy')
  ask('next')
  await new Promise(resolve => setImmediate(resolve))
  assert.deepEqual([prepared, s.context.prepared], [3, 3], 'a run the backend refused, as beside the game, never builds the renderer')
  assert.deepEqual([kit().length, s.run('active'), s.context.outcome.size], [4, false, 0], 'a busy reader refuses quietly')
  s.context.took = true
  s.run('nextRedraw()')
  await s.flush()
  assert.equal(kit().length, 4, 'and the redraw waits a while')
  s.run('redrawAt = 0; nextRedraw()')
  await s.flush()
  assert.deepEqual([kit().length, kit()[4].args.jobs[0][1]], [5, 'next.pak'], 'one that keeps being refused never holds up the others')
  s.run('pending.clear(); finish(true); nextRedraw()')
  await s.flush()
  assert.deepEqual([kit().length, kit()[5].args.jobs[0][1]], [6, 'busy.pak'], 'and goes again after them')
  assert.equal(saved(), null, 'redraws never enter the saved queue')
}
// A Generate clicked while a redraw's start is still being asked never waits on it
{
  const s = session()
  s.mount()
  const kit = () => s.calls.filter(c => c.command === 'generate_mod_previews')
  const cancels = () => s.calls.filter(c => c.command === 'cancel_mod_previews').length
  const tick = () => new Promise(resolve => setImmediate(resolve))
  clock.now = 61_000
  const redraw = async (n, answer, click) => {
    s.context.olderLook.add(`C:/zz/${n}.pak`)
    s.context.answers = [answer]
    s.context.onAsk = () => s.run(`generatePreviews(${JSON.stringify(job(click))})`)
    s.run(`redrawAt = 0; redrawIfOlderLook(['C:/zz/${n}.pak'], ${JSON.stringify(job(n))})`)
    for (let i = 0; i < 5; i++) await tick()
  }
  await redraw('refused', false, 'first')
  assert.deepEqual([kit().length, kit()[1]?.args.jobs[0][1], kit()[1]?.args.background], [2, 'first.pak', false], 'a refused redraw starts the click')
  s.run('pending.clear(); run.made = 1; finish(true)')
  await tick()
  const before = cancels()
  await redraw('taken', true, 'second')
  assert.equal(cancels(), before + 2, 'a redraw taken after the click is told to stop again')
  s.run('finish(false)')
  await tick()
  assert.deepEqual([kit().at(-1).args.jobs[0][1], kit().at(-1).args.background], ['second.pak', false], 'then the click runs')
}
storage.delete(KEY)
// Generate all asks for its whole batch at once: one save for it, one per finished job, none for a step, and only cards that changed render
{
  const s = session()
  s.mount()
  let saves = 0, entries = 0, full = false
  s.context.localStorage.setItem = (k, v) => {
    if (full) throw new Error('storage full')
    storage.set(k, v)
    if (k === KEY) { saves++; entries += JSON.parse(v).jobs.length }
  }
  const all = Array.from({ length: 400 }, (_, i) => ({ ...job('s' + i), set: 'loadout-' + i }))
  s.context.all = all
  await s.run('generatePreviews(...all)')
  await s.flush()
  assert.deepEqual([saves, entries], [1, 400], 'one save for the batch')
  assert.deepEqual(saved().jobs.map(j => j.set), all.map(j => j.set), 'in the order asked for')
  const cards = () => all.map(j => s.run(`stateOf('${j.set}')`))
  assert.deepEqual(cards().slice(0, 3), ['running', 1, 2])
  const before = cards(), files = s.run('filesVersion')
  const rev = () => s.run("viewerRev(['loadout-0', 's0', 's1'])")
  let was = rev()
  const moved = () => { const now = rev(), changed = now !== was; was = now; return changed }
  for (let i = 0; i < 20; i++) s.run(`run.step = 'step${i}'; notify()`)
  assert.deepEqual([saves, s.run('filesVersion')], [1, files], 'a step saves nothing and renders no card')
  assert.deepEqual(cards(), before)
  assert.ok(!moved(), 'a step never asks about 3D again')
  s.run("revs.set('other', 9)")
  assert.ok(!moved(), "nor does another loadout's preview")
  s.run("revs.set('s1', 10)")
  assert.ok(moved(), 'a member made does')
  s.run("none.add('s0')")
  assert.ok(moved(), 'so does one with nothing to show')
  await s.run('generatePreviews(all[7], all[9])')
  assert.equal(s.run('queue.length'), 399, 'one that waits already is not queued twice')
  full = true
  s.run('pending.clear(); run.made = 1; finish(true)')
  await s.flush()
  assert.equal(saves, 1)
  assert.ok(moved(), 'and a run that ended')
  full = false
  s.run('notify()')
  assert.deepEqual([saves, saved().done, saved().jobs.length], [2, 1, 399], 'a save that failed is tried again on the next event')
  s.run('stop()')
  assert.equal(saved(), null)
}
// A batch asked for during a quiet install preview goes first, in its own order
{
  const s = session()
  s.mount()
  await s.run(`generatePreviews(${JSON.stringify({ ...job('quiet'), quiet: true })})`)
  s.context.all = ['x', 'y', 'z'].map(job)
  await s.run('generatePreviews(...all)')
  assert.equal(s.calls.filter(c => c.command === 'cancel_mod_previews').length, 1)
  assert.deepEqual([...s.run('queue.map(j => j.name)')], ['x', 'y', 'z'])
  s.run('stop()')
}
console.log('Preview queue: restart, a generator left running, startup race, unavailable kit, remount, counts, stop, failure, completion, invalid data, quiet jobs, and redraws passed')
