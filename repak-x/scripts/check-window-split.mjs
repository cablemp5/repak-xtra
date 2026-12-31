// The other windows load none of the main window's code, and its styles still come before theme.css.
import assert from 'node:assert/strict'
import { existsSync, readFileSync, statSync } from 'node:fs'
import { dirname, relative, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import ts from 'typescript'

const src = resolve(dirname(fileURLToPath(import.meta.url)), '../src')
const name = f => relative(src, f).replaceAll('\\', '/')
/** What a file loads with it: no type-only and no import() ones. */
const loads = f => {
  if (!/\.tsx?$/.test(f)) return []
  const code = ts.transpileModule(readFileSync(f, 'utf8'), { fileName: f, compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ESNext, jsx: ts.JsxEmit.ReactJSX } }).outputText
  return ts.createSourceFile('a.js', code, ts.ScriptTarget.Latest).statements.flatMap(s => {
    const to = (ts.isImportDeclaration(s) || ts.isExportDeclaration(s)) && s.moduleSpecifier?.text
    if (!to || !to.startsWith('.')) return []
    const path = resolve(dirname(f), to.split('?')[0])
    return ['', '.ts', '.tsx', '/index.ts', '/index.tsx'].map(x => path + x).filter(p => existsSync(p) && statSync(p).isFile()).slice(0, 1)
  })
}
/** Every file reached, in the order they run. */
const run = (start, seen = new Set(), order = []) => {
  if (seen.has(start)) return order
  seen.add(start)
  for (const f of loads(start)) run(f, seen, order)
  order.push(name(start))
  return order
}
const entry = run(resolve(src, 'main.tsx')), main = run(resolve(src, 'mainWindow.tsx'))
for (const own of ['App.tsx', 'mainWindow.tsx', 'custom/previews.tsx', 'custom/startedOk.tsx', 'custom/laterScreens.tsx']) {
  assert.ok(main.includes(own), own + ' is the main window\'s')
  assert.ok(!entry.includes(own), 'every window loads ' + own + ' now: import it from mainWindow.tsx')
}
assert.ok(!entry.includes('custom/vfx/pipeline.ts') && !main.includes('custom/vfx/pipeline.ts'), 'Keep the repair pipeline out of Library startup')
for (const shared of ['custom/CrashScreen.tsx', 'custom/uiPrefs.tsx', 'custom/keyboardClickables.ts', 'custom/dialogFocus.ts', 'custom/fpsMeter.ts']) assert.ok(entry.includes(shared), 'every window needs ' + shared)
const theme = entry.indexOf('custom/theme.css')
for (const css of main.filter(f => f.endsWith('.css'))) {
  const at = entry.indexOf(css)
  assert.ok(at >= 0 && at < theme, css + ' would load after theme.css and win over it: add it to custom/windowStyles.ts')
}
const starters = ['main.tsx', ...main].filter((f, i, all) => all.indexOf(f) === i && /\.tsx?$/.test(f) && /\bstartPreviews\(\)/.test(readFileSync(resolve(src, f), 'utf8')))
assert.deepEqual(starters, ['mainWindow.tsx'], 'only the main window starts the previews')
assert.doesNotMatch(readFileSync(resolve(src, 'custom/previews.tsx'), 'utf8'), /^(listen|invoke|syncPreviewList|onPreviewChoice|refreshPreviewsAvailable)\b/m, 'loading previews.tsx starts nothing')
console.log(`Window split: the main window's ${main.length - main.filter(f => entry.includes(f)).length} own files stay out of the others, styles in order`)
