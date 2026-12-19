// Run with Node on Windows. Redirect all registry, mutex, and file access before starting the helper.
import { readFileSync as read, writeFileSync as write, existsSync as exists, mkdirSync, mkdtempSync, symlinkSync, unlinkSync, rmSync } from 'node:fs'
import { spawnSync, execFileSync } from 'node:child_process'
import { join, dirname } from 'node:path'
import { tmpdir } from 'node:os'
import { strict as assert } from 'node:assert'
import { randomUUID } from 'node:crypto'

const id = randomUUID()
const root = mkdtempSync(join(tmpdir(), 'uninstall-test-'))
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
const custom = join(mods, 'my.pak')
const media = join(web, 'EBWebView', 'Default', 'IndexedDB', 'mine')
const snapshot = join(store, 'webview-storage.json')
const built = join(store, 'repakxtra-builtins.json')
const loadouts = '["café 🐢"]'
const portable = join(root, 'portable', app + '.exe')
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
  const result = spawnSync('powershell.exe', ['-NoProfile', '-NonInteractive', '-ExecutionPolicy', 'RemoteSigned', '-File', file,
    '-App', app, '-Product', app, '-Install', install, '-Mode', mode, '-Game', game, '-Data', data],
  { encoding: 'utf8', timeout: 30000 })
  assert.equal(result.status, fail ? 1 : 0, result.stdout + result.stderr)
  return result.stdout
}

try {
  const script = read(new URL('../windows/uninstall.ps1', import.meta.url), 'utf8')
    .replace(/^\$store = .*$/m, () => "$store = Join-Path $PSScriptRoot 'store'")
    .replace(/^\$web = .*$/m, () => "$web = Join-Path $PSScriptRoot 'web'")
    .replaceAll("'Software\\", "'" + key + "\\Software\\")
    .replaceAll('com.cablemp5.repakxtra', id).replaceAll('Marvel-Win64-Shipping', 'MockGame' + id)
  assert(!script.includes('GetFolderPath') && !script.includes("'Software\\Microsoft"))
  put(file, script)
  reg(programs + app, 'UninstallString', '"' + join(install, 'uninstall.exe') + '"')
  reg(classes + 'fixture', '', 'test')
  put(join(store, 'repakxtra-state.json'), { game_path: mods })
  put(own)
  put(custom)
  put(media)
  put(portable)
  put(snapshot, { at: 10, data: { 'repakxtra.loadouts': loadouts } })
  put(built, { 'skip-intro-movies': { built_for: '123', on: true } })
  assert.equal(check(), 'last')
  reg(programs + app, 'PreviousCallback', portable)
  assert.equal(check(), 'same')
  reg(programs + app, 'PreviousCallback', '')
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
  const outside = join(root, 'outside', 'mine')
  put(outside)
  symlinkSync(dirname(outside), join(store, 'previews'), 'junction')
  check('last', 0, 1, true)
  assert(exists(outside) && exists(snapshot))
  unlinkSync(join(store, 'previews'))
  assert.equal(check('last', 1, 1), 'ok')
  assert(!exists(own) && !exists(media) && !exists(snapshot))
  assert(exists(custom) && exists(portable))
  console.log(app, 'uninstall checks passed')
} finally {
  drop('')
  rmSync(root, { recursive: true, force: true })
}
