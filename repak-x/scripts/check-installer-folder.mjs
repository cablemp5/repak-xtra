// Run with Node on Windows. Compiles installer.nsi's folder check alone and runs it silently against real folders.
import { readFileSync, writeFileSync, mkdirSync, mkdtempSync, rmSync, existsSync, realpathSync, copyFileSync } from 'node:fs'
import { spawn, spawnSync } from 'node:child_process'
import { join } from 'node:path'
import { tmpdir } from 'node:os'
import { fileURLToPath } from 'node:url'
import { strict as assert } from 'node:assert'

if (process.platform !== 'win32') process.exit(0)
const makensis = [process.env.MAKENSIS, join(process.env.LOCALAPPDATA ?? '', 'tauri/NSIS/makensis.exe'), join(process.env.LOCALAPPDATA ?? '', 'tauri/NSIS/Bin/makensis.exe'), 'C:/Program Files (x86)/NSIS/makensis.exe'].find(p => p && existsSync(p))
if (!makensis && process.env.CI) throw new Error('check-installer-folder: no makensis on this runner')
if (!makensis) { console.log('check-installer-folder: skipped, no makensis (tauri build downloads it)'); process.exit(0) }
const nsi = readFileSync(new URL('../windows/installer.nsi', import.meta.url), 'utf8')
const macro = nsi.match(/^!macro RepakxtraCheckAppClosed[\s\S]*?^!macroend/m)?.[0]
assert.ok(macro, 'installer.nsi has the RepakxtraCheckAppClosed macro')
const free = fileURLToPath(new URL('../windows/free-folder.ps1', import.meta.url))
const root = mkdtempSync(join(realpathSync.native(tmpdir()), 'installer-folder-'))
const sleep = ms => new Promise(r => setTimeout(r, ms))
const alive = pid => spawnSync('tasklist', ['/FI', `PID eq ${pid}`, '/NH'], { encoding: 'utf8' }).stdout.includes(` ${pid} `)
const kids = []
try {
  const exe = join(root, 'check.exe')
  writeFileSync(join(root, 'check.nsi'), `Unicode true
!include LogicLib.nsh
!define MAINBINARYNAME repakxtra
!define PRODUCTNAME repakxtra
!define FreeFolderSource "${free}"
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
  const folder = (name, files) => {
    const dir = join(root, name)
    mkdirSync(dir)
    for (const f of files) writeFileSync(join(dir, f), '')
    return dir
  }
  const setup = dir => spawnSync(exe, ['/S', `/D=${dir}`]).status

  // the 1.1.0 updater writes this before a first install, and Windows gives it the short name REPAKX~1.EXE
  const first = folder('first', ['.repakxtra-installing-standard-repakxtra.exe'])
  const short = spawnSync('cmd', ['/c', 'dir', '/x', first], { encoding: 'utf8' }).stdout
  if (!/REPAKX~\d\.EXE/i.test(short)) console.log('check-installer-folder: this drive makes no 8.3 names, so the placeholder case proves less')
  assert.equal(setup(first), 0, "the updater's placeholder is not another app")
  assert.equal(setup(folder('other-first', ['.repakxtra-installing-other-repakxother.exe'])), 0, "another edition's placeholder is not another app")
  assert.equal(setup(folder('empty', [])), 0, 'an empty folder installs')
  assert.equal(setup(folder('same', ['repakxtra.exe'])), 0, "this edition's own exe is an update")
  assert.equal(setup(folder('other', ['repakxtra.exe', 'repakxother.exe'])), 2, 'another edition in the folder stops setup')
  assert.equal(setup(folder('upper', ['REPAKXOTHER.EXE'])), 2, 'names compare without case')

  // a helper the app left running from its folder is stopped, one with the same name elsewhere is left alone
  const helperDir = folder('helper', ['repakxtra.exe', 'uninstall.exe'])
  mkdirSync(join(helperDir, 'data'))
  mkdirSync(join(helperDir, 'other', 'venv'), { recursive: true })
  const inside = join(helperDir, 'data', 'python.exe'), outside = join(root, 'python.exe'), venv = join(helperDir, 'other', 'venv', 'python.exe')
  for (const p of [inside, outside, venv]) copyFileSync(process.execPath, p)
  const wait = ['-e', 'setTimeout(() => {}, 120000)']
  const ours = spawn(inside, wait, { stdio: 'ignore' }), theirs = spawn(outside, wait, { stdio: 'ignore' }), project = spawn(venv, wait, { stdio: 'ignore' })
  kids.push(ours, theirs, project)
  await sleep(1000)
  assert.equal(setup(helperDir), 0, 'setup goes on once the helper is stopped')
  assert.ok(!alive(ours.pid), "the app's own helper was stopped")
  assert.ok(alive(theirs.pid), 'a program outside the install folder keeps running')
  assert.ok(alive(project.pid), 'a python in a subfolder the app never ships to keeps running')

  // a file another program keeps locked stops setup with 2, and Logs\setup.log names it. A folder setup never installed
  // to, and a linked folder inside an install, are never checked
  const heldDir = folder('held', ['repakxtra.exe', 'uninstall.exe', 'UAssetTool.dll'])
  const picked = folder('picked', ['repakxtra.exe', 'notes.txt'])
  const elsewhere = folder('elsewhere', ['doc.txt'])
  const linked = folder('linked', ['repakxtra.exe', 'uninstall.exe'])
  mkdirSync(join(linked, 'data'))
  assert.equal(spawnSync('cmd', ['/c', 'mklink', '/J', join(linked, 'data', 'link'), elsewhere]).status, 0, 'the junction was made')
  assert.ok(existsSync(join(linked, 'data', 'link', 'doc.txt')), 'the junction reaches the locked file')
  const locked = [join(heldDir, 'UAssetTool.dll'), join(picked, 'notes.txt'), join(elsewhere, 'doc.txt')]
  const lock = spawn('powershell', ['-NoProfile', '-Command', `${locked.map((p, i) => `$f${i} = [IO.File]::Open('${p}', 'Open', 'Read', 'None')`).join('; ')}; Start-Sleep 120`], { stdio: 'ignore' })
  kids.push(lock)
  await sleep(2500)
  assert.equal(setup(picked), 0, 'a folder setup never installed to is not checked')
  assert.equal(setup(linked), 0, 'a linked folder is not walked into')
  assert.equal(setup(heldDir), 2, 'a file that stays in use stops setup')
  assert.match(readFileSync(join(heldDir, 'Logs', 'setup.log'), 'utf8'), /UAssetTool\.dll is in use/, 'the log names the file')
  console.log('check-installer-folder: ok')
} finally {
  for (const k of kids) k.kill()
  await sleep(500)
  rmSync(root, { recursive: true, force: true, maxRetries: 10, retryDelay: 300 })
}
