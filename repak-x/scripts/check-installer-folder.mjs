// Run with Node on Windows. Compiles installer.nsi's folder check alone and runs it silently against real folders.
import { readFileSync, writeFileSync, mkdirSync, mkdtempSync, rmSync, existsSync, realpathSync } from 'node:fs'
import { spawnSync } from 'node:child_process'
import { join } from 'node:path'
import { tmpdir } from 'node:os'
import { strict as assert } from 'node:assert'

if (process.platform !== 'win32') process.exit(0)
const makensis = [process.env.MAKENSIS, join(process.env.LOCALAPPDATA ?? '', 'tauri/NSIS/makensis.exe'), join(process.env.LOCALAPPDATA ?? '', 'tauri/NSIS/Bin/makensis.exe'), 'C:/Program Files (x86)/NSIS/makensis.exe'].find(p => p && existsSync(p))
if (!makensis && process.env.CI) throw new Error('check-installer-folder: no makensis on this runner')
if (!makensis) { console.log('check-installer-folder: skipped, no makensis (tauri build downloads it)'); process.exit(0) }
const nsi = readFileSync(new URL('../windows/installer.nsi', import.meta.url), 'utf8')
const macro = nsi.match(/^!macro RepakxtraCheckAppClosed[\s\S]*?^!macroend/m)?.[0]
assert.ok(macro, 'installer.nsi has the RepakxtraCheckAppClosed macro')
const root = mkdtempSync(join(realpathSync.native(tmpdir()), 'installer-folder-'))
try {
  const exe = join(root, 'check.exe')
  writeFileSync(join(root, 'check.nsi'), `!include LogicLib.nsh
!define MAINBINARYNAME repakxtra
!define PRODUCTNAME repakxtra
Name check
OutFile "${exe}"
RequestExecutionLevel user
SilentInstall silent
${macro}
Section
  !insertmacro RepakxtraCheckAppClosed
SectionEnd
`)
  const built = spawnSync(makensis, ['/V1', join(root, 'check.nsi')], { encoding: 'utf8' })
  assert.equal(built.status, 0, built.stdout + built.stderr)
  const run = (name, files) => {
    const dir = join(root, name)
    mkdirSync(dir)
    for (const f of files) writeFileSync(join(dir, f), '')
    return { dir, code: spawnSync(exe, ['/S', `/D=${dir}`]).status }
  }
  // the 1.1.0 updater writes this before a first install, and Windows gives it the short name REPAKX~1.EXE
  const first = run('first', ['.repakxtra-installing-standard-repakxtra.exe'])
  const short = spawnSync('cmd', ['/c', 'dir', '/x', first.dir], { encoding: 'utf8' }).stdout
  if (!/REPAKX~\d\.EXE/i.test(short)) console.log('check-installer-folder: this drive makes no 8.3 names, so the placeholder case proves less')
  assert.equal(first.code, 0, "the updater's placeholder is not another app")
  assert.equal(run('other-first', ['.repakxtra-installing-other-repakxother.exe']).code, 0, "another edition's placeholder is not another app")
  assert.equal(run('empty', []).code, 0, 'an empty folder installs')
  assert.equal(run('same', ['repakxtra.exe']).code, 0, "this edition's own exe is an update")
  assert.equal(run('other', ['repakxtra.exe', 'repakxother.exe']).code, 2, 'another edition in the folder stops setup')
  assert.equal(run('upper', ['REPAKXOTHER.EXE']).code, 2, 'names compare without case')
  console.log('check-installer-folder: ok')
} finally { rmSync(root, { recursive: true, force: true }) }
