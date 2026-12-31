// Run with Node on Windows. Redirect all registry, mutex, and file access before starting the helper.
import { readdirSync, readFileSync as read, writeFileSync as write, existsSync as exists, mkdirSync, mkdtempSync, realpathSync, symlinkSync, unlinkSync, rmSync } from 'node:fs'
import { spawnSync, execFileSync } from 'node:child_process'
import { join, dirname } from 'node:path'
import { tmpdir } from 'node:os'
import { strict as assert } from 'node:assert'
import { randomUUID } from 'node:crypto'

if (process.platform !== 'win32') process.exit(0)
const installer = read(new URL('../windows/installer.nsi', import.meta.url), 'utf8')
assert.match(installer, /ClearErrors\s+ExecWait '"\$6" [^\r\n]+ \$1\s+IfErrors webview2_failed\s+\$\{If\} \$1 = 0/, 'WebView2 must start before its exit code counts')
// Every data file the app names is removed with its data, apart from these.
const elsewhere = ['repakxtra-moved.json', 'repakxtra-moved-to.json', // a reinstall needs the marker
  'repakxtra-usmap-list.json', 'repakxtra-usmap-times.json', // in the usmap folder, removed whole
  'repakxtra-dump-cap-test.bin', 'repakxtra-test-sources.json'] // tests only
const src = new URL('../src/', import.meta.url), cleanup = read(new URL('../windows/uninstall.ps1', import.meta.url), 'utf8')
const named = new Set(readdirSync(src, { recursive: true }).filter(f => f.endsWith('.rs'))
  .flatMap(f => [...read(new URL(f.replaceAll('\\', '/'), src), 'utf8').matchAll(/"(repakxtra-[\w.-]+\.(?:json|bin|txt))"/g)].map(m => m[1])))
assert.deepEqual([...named].filter(n => !elsewhere.includes(n) && !cleanup.includes(`'${n}'`)), [], 'uninstall.ps1 leaves these behind')
const wow = join(process.env.SystemRoot, 'SysWOW64', 'WindowsPowerShell', 'v1.0', 'powershell.exe')
const id = randomUUID()
// PowerShell expands short names in TEMP when it saves a game path.
const root = mkdtempSync(join(realpathSync.native(tmpdir()), 'uninstall-test-'))
const key = 'Software\\UninstallTest-' + id
const hive = 'HKCU\\' + key
const app = 'repakxtra'
const install = join(root, 'installed (app) & Co')
const store = join(root, 'store')
const web = join(root, 'web')
const game = join(root, 'Marvel')
const mods = join(game, 'Content', 'Paks', '~mods')
const file = join(root, 'cleanup.ps1')
const programs = 'Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\'
const classes = 'Software\\Classes\\'
const own = join(mods, '.repakxtra-builtin', 'repakxtra-skip-intro-movies_9999999_P.pak')
// every built-in the app can put in the game has to come out with it
const builtIds = [...read(new URL('../src/custom/BuiltinMods.tsx', import.meta.url), 'utf8').matchAll(/^  '([a-z-]+)': \{ name:/gm)].map(m => m[1])
const allBuilt = builtIds.flatMap(id => ['9999999', '9999998'].flatMap(rank => ['pak', 'bak_repak', 'utoc', 'ucas'].map(ext => join(mods, '.repakxtra-builtin', `repakxtra-${id}_${rank}_P.${ext}`))))
const custom = join(mods, 'my.pak')
const media = join(web, 'EBWebView', 'Default', 'IndexedDB', 'mine')
const snapshot = join(store, 'webview-storage.json')
const built = join(store, 'repakxtra-builtins.json')
const loadouts = '["café 🐢"]'
const portable = join(root, 'portable', 'renamed.exe')
const sibling = programs + 'repakxexample'

function put(path, value = 'fixture') {
  mkdirSync(dirname(path), { recursive: true })
  write(path, typeof value === 'string' ? value : JSON.stringify(value))
}
function reg(path, name, value) {
  execFileSync('reg.exe', ['add', hive + '\\' + path, ...(name ? ['/v', name] : ['/ve']), '/d', value, '/f', '/reg:64'])
}
function drop(path) {
  execFileSync('reg.exe', ['delete', (path ? hive + '\\' + path : hive), '/f', '/reg:64'])
}
function check(mode = 'Check', game = 0, data = 0, fail = false) {
  const candidate = mode === 'Handler' ? ['-Candidate', portable] : []
  const result = spawnSync(exists(wow) ? wow : 'powershell.exe', ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'RemoteSigned', '-File', file,
    '-App', app, '-Product', app, '-Install', install, '-Mode', mode, ...candidate, '-Game', game, '-Data', data],
  { encoding: 'utf8', timeout: 30000 })
  assert.equal(result.status, fail ? 1 : 0, result.stdout + result.stderr)
  return result.stdout
}

try {
  const script = read(new URL('../windows/uninstall.ps1', import.meta.url), 'utf8')
    .replace(/^\$store = .*$/m, () => "$store = Join-Path $PSScriptRoot 'store'")
    .replace(/^\$web = .*$/m, () => "$web = Join-Path $PSScriptRoot 'web'")
    .replaceAll("'Software\\", "'" + key + "\\Software\\")
    .replaceAll("OpenSubKey('Software')", "OpenSubKey('" + key + "\\Software')")
    .replaceAll('com.cablemp5.repakxtra', id).replaceAll('Marvel-Win64-Shipping', 'MockGame' + id)
  assert(!script.includes('GetFolderPath') && !script.includes("'Software\\Microsoft"))
  put(file, script)
  reg(classes + 'fixture', '', 'test')
  assert.equal(check(), 'same')
  reg(programs + app, 'UninstallString', '"' + join(install, 'uninstall.exe') + '"')
  const cache = join(store, 'repakxtra-game-assets.prev.bin')
  put(cache)
  const migration = join(store, 'repakxtra-moved.json')
  put(migration, { started: 1, pending: [] })
  put(snapshot + '.tmp')
  put(join(store, 'repakxtra-state.json'), { game_path: mods.replaceAll('\\', '/') })
  put(join(web, 'repakxtra-carried-over'))
  put(own)
  put(custom)
  put(media)
  put(portable)
  assert.equal(check('Handler'), '')
  // Windows version metadata still identifies a renamed portable from before launch tracking.
  const compiler = join(process.env.SystemRoot, 'Microsoft.NET', 'Framework', 'v4.0.30319', 'csc.exe')
  if (exists(compiler)) {
    const source = join(root, 'version.cs')
    put(source, `using System.Reflection; [assembly: AssemblyTitle("${app}")] [assembly: AssemblyProduct("${app}")] [assembly: AssemblyFileVersion("1.0.0.0")]`)
    execFileSync(compiler, ['/nologo', '/target:library', '/out:' + portable, source], { cwd: root })
    assert.equal(check('Handler'), 'match')
  }
  put(snapshot, { at: 10, data: { 'repakxtra.loadouts': loadouts } })
  put(built, Object.fromEntries(builtIds.map(id => [id, { built_for: '123', on: true }])))
  assert.equal(check(), 'last')
  reg(programs + app, 'PreviousCallback', portable)
  assert.equal(check(), 'same')
  const old = join(root, 'repakxexample.exe')
  put(old)
  reg(programs + app, 'PreviousCallback', old)
  assert.equal(check(), 'other')
  reg(programs + app, 'PreviousCallback', '')
  const move = join(store, 'zip-move.json')
  put(move, { exe: portable })
  assert.equal(check(), 'same')
  unlinkSync(move)
  reg('Software\\' + app + '\\PortableCopies', portable, portable)
  assert.equal(check(), 'same')
  drop('Software\\' + app)
  const offline = script.replaceAll('[IO.Path]::GetPathRoot($path)', () => "([IO.Path]::Combine($PSScriptRoot, 'disconnected'))")
  reg('Software\\' + app + '\\PortableCopies', join(root, 'disconnected', app + '.exe'), app)
  put(file, offline)
  assert.equal(check(), 'same')
  check('last', 0, 1, true)
  assert(exists(media))
  put(file, script)
  // A replacement disk may be reachable under the missing portable's drive letter.
  const volumes = 'Software\\' + app + '\\PortableCopies\\Volumes'
  const detached = join(root, 'disconnected', app + '.exe')
  reg(volumes, detached, 'different volume')
  assert.equal(check(), 'same')
  check('last', 0, 1, true)
  const current = execFileSync(join(process.env.SystemRoot, 'System32', 'mountvol.exe'),
    [root.slice(0, 3), '/L'], { encoding: 'utf8' }).trim()
  // A removed folder mount no longer identifies the volume that held this copy.
  reg(volumes, detached, current + '|' + dirname(detached) + '\\')
  assert.equal(check(), 'same')
  reg(volumes, detached, current)
  assert.equal(check(), 'last')
  drop('Software\\' + app)
  reg(sibling, 'UninstallString', 'other')
  assert.equal(check(), 'other')
  check('last', 1, 1, true)
  assert(exists(own) && exists(media))
  reg(classes + app + '\\shell\\open\\command', '', '"' + portable + '" "%1"')
  assert.equal(check(), 'same')
  check('other', 1, 0, true)
  drop(classes + app)
  check('other', 1, 0, true)
  drop(sibling)
  const customMods = join(root, 'My Mods')
  const customBuilt = join(customMods, '.repakxtra-builtin', 'repakxtra-skip-intro-movies_9999999_P.pak')
  put(customBuilt)
  put(join(store, 'repakxtra-state.json'), { game_path: customMods })
  assert.equal(check('last', 1), 'ok')
  assert(!exists(customBuilt) && exists(own))
  // Another install the app was switched away from is on record with its built-in.
  const first = join(root, 'First', '~mods'), linked = join(root, 'Linked', '~mods')
  const firstBuilt = join(first, '.repakxtra-builtin', 'repakxtra-skip-intro-movies_9999999_P.pak')
  const before = read(built, 'utf8')
  const record = (...paths) => put(built, { 'skip-intro-movies': { built_for: '123', on: true, excluded: [], folders: Object.fromEntries(paths.map(p => [p.toLowerCase(), {}])) }, 'attack-or-defend': { on: false } })
  put(firstBuilt)
  put(customBuilt)
  record(first)
  assert.equal(check('last', 1), 'ok')
  assert(!exists(firstBuilt) && !exists(customBuilt), 'every folder on record is cleaned, not only the current one')
  // one folder that cannot be cleaned stops neither the others nor a later try
  put(firstBuilt)
  put(join(root, 'elsewhere', 'mine.txt'))
  mkdirSync(linked, { recursive: true })
  symlinkSync(join(root, 'elsewhere'), join(linked, '.repakxtra-builtin'), 'junction')
  record(linked, first)
  put(join(store, 'repakxtra-state.json'), { game_path: linked })
  check('last', 1, 1, true)
  assert(!exists(firstBuilt), 'the others are cleaned')
  assert(exists(join(root, 'elsewhere', 'mine.txt')) && JSON.parse(read(built, 'utf8'))['skip-intro-movies'].folders[linked.toLowerCase()], 'its record stays')
  unlinkSync(join(linked, '.repakxtra-builtin'))
  put(built, before)
  put(join(store, 'repakxtra-state.json'), { game_path: mods })
  const outside = join(root, 'outside', 'mine')
  put(outside)
  symlinkSync(dirname(outside), join(store, 'previews'), 'junction')
  check('last', 0, 1, true)
  assert(exists(outside) && exists(snapshot))
  unlinkSync(join(store, 'previews'))
  const savedPath = join(store, 'managed-game-path.txt')
  const network = '\\\\server\\share\\Mods'
  put(join(store, 'repakxtra-state.json'), { game_path: network })
  assert.equal(check('last', 0, 1), 'ok')
  assert.deepEqual(read(savedPath, 'utf8').split(/\r?\n/).sort(), [network, mods].sort())
  assert(!exists(media) && exists(own))
  unlinkSync(savedPath) // never touch the network in the game test
  // A disconnected folder mount still has a reparse point on its parent drive.
  const mount = join(root, 'mount')
  symlinkSync(join(root, 'disconnected'), mount, 'junction')
  put(savedPath, join(mount, 'Mods'))
  check('last', 1, 1, true)
  assert(exists(savedPath) && exists(built))
  unlinkSync(mount)
  unlinkSync(savedPath)
  put(join(store, 'repakxtra-state.json'), '{"game_path":')
  assert.equal(check('last', 0, 1), 'ok')
  assert(!exists(savedPath))
  put(join(store, 'repakxtra-state.json'), { game_path: mods.replaceAll('\\', '/') })
  assert.equal(check('last', 0, 1), 'ok')
  assert(exists(own) && exists(built) && !exists(join(store, 'repakxtra-state.json')))
  // Simulate a disconnected drive without mounting anything or contacting a share.
  put(file, offline)
  assert.equal(check('last', 1, 1), 'unavailable')
  assert(exists(built) && exists(own) && read(savedPath, 'utf8') === mods)
  put(file, script)
  put(savedPath, [mods, 'C:\\Games\\..\\old', 'not a path'].join('\n'))
  put(customBuilt)
  put(join(store, 'repakxtra-state.json'), { game_path: customMods })
  const scanCaches = [join(store, 'mod-notices', 'a.json'), join(store, 'mod-package-names', 'a.json'), join(store, 'repakxtra-mesh-unjudged.json'), join(store, 'ko-heroes.json'), join(store, 'repakxtra-scan-pass.json'), join(store, 'sound-merges.json.damaged'), join(store, 'sound-merges.json.damaged-2'), join(store, 'repakxtra-builtins.json.damaged-2')]
  for (const f of scanCaches) put(f)
  const ownNotes = ['notes.txt', 'notes.damaged'].flatMap(n => [join(store, 'repakxtra-builtins.json.damaged-' + n), join(store, 'sound-merges.json.damaged-' + n)])
  ownNotes.forEach(f => put(f))
  assert(allBuilt.length >= 40)
  allBuilt.forEach(f => put(f))
  assert.equal(check('last', 1, 1), 'ok')
  assert.deepEqual(allBuilt.filter(f => exists(f)), [], 'uninstalling leaves no built-in in the game')
  assert(ownNotes.every(f => exists(f)), 'a file of the user with a like name stays')
  assert(scanCaches.every(f => !exists(f)) && !exists(join(store, 'mod-notices')) && !exists(join(store, 'mod-package-names')))
  assert(!exists(savedPath) && !exists(customBuilt))
  assert(exists(migration) && !exists(snapshot + '.tmp'))
  assert(!exists(cache) && !exists(own) && !exists(media) && !exists(snapshot))
  assert(exists(custom) && exists(portable) && exists(join(web, 'repakxtra-carried-over')))
  console.log(app, 'uninstall checks passed')
} finally {
  drop('')
  rmSync(root, { recursive: true, force: true })
}
