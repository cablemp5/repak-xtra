// repakxtra: joins hard-wrapped lines into one line per paragraph for the installer's license box, which wraps text to
// its own width (a line broken at 72 or 120 columns otherwise ends mid-sentence there). A blank line ends a paragraph.
// A line joins the one before when it is indented no deeper than that one (a paragraph's later lines, or a list item's),
// so a deeper line (a list item under a paragraph, a centered heading) starts its own, and so does the line after one
// ending in '>' (a URL, or a <placeholder> line of the GPL's how-to samples). A paragraph whose first line starts with
// '<' is a sample (the GPL's terminal notice) and keeps every line as it is.
// Usage: node scripts/reflow-license.mjs <file>   rewrites the file in place (UTF-8 with a BOM, which NSIS reads as UTF-8)
//        node scripts/reflow-license.mjs --self-test   (npm run test:unit)
import { readFileSync, realpathSync, writeFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const BOM = '\uFEFF'

export function reflow(text) {
  const out = []
  let prevIndent = -1 // -1: no open paragraph
  let sample = false // this paragraph keeps its lines
  for (const raw of text.replace(new RegExp(`^${BOM}`), '').split(/\r?\n/)) {
    const line = raw.trimEnd()
    if (line === '') { out.push(''); prevIndent = -1; continue }
    const indent = line.length - line.trimStart().length
    if (prevIndent < 0) sample = line.trimStart().startsWith('<')
    if (prevIndent >= 0 && !sample && indent <= prevIndent && !out[out.length - 1].endsWith('>')) out[out.length - 1] += ' ' + line.trimStart()
    else out.push(line)
    prevIndent = indent
  }
  return out.join('\r\n')
}

// Whether `arg` (process.argv[1]) names this script. Paths, not URLs, and on Windows without regard to case: a shell
/// whose folder is spelled c:\users\... must still run it, or build.ps1 would ship the license unreflowed.
export function isMain(arg, url = import.meta.url, platform = process.platform) {
  if (!arg) return false
  const norm = p => {
    let r = resolve(p)
    try { r = realpathSync.native(r) } catch { /* a path that is not there compares as given */ }
    return platform === 'win32' ? r.toLowerCase() : r
  }
  return norm(arg) === norm(fileURLToPath(url))
}

function selfTest() {
  const cases = [
    ['a b\nc d\n\ne', 'a b c d\r\n\r\ne'], // one paragraph per blank-line block
    ['  The GNU license is\nfree software.', '  The GNU license is free software.'], // the GPL's indented first lines
    ['    a) The work\n    it, and a date.', '    a) The work it, and a date.'], // a list item's later lines
    ['Intro:\n    a) item', 'Intro:\r\n    a) item'], // a deeper line starts its own
    ['x  \r\ny', 'x y'], // trailing spaces and CRLF
    ['    <name>\n    Copyright', '    <name>\r\n    Copyright'], // a <placeholder> line keeps its break
    [`${BOM}a\nb`, 'a b'], // the BOM build.ps1 writes
    // the GPL's terminal notice (LICENSE, after "make it output a short notice"): each line is its own output line
    ["    <program>  Copyright (C) <year>  <name of author>\n    This program comes with ABSOLUTELY NO WARRANTY; for details type `show w'.\n    This is free software, and you are welcome to redistribute it\n    under certain conditions; type `show c' for details.\n\nThe hypothetical commands\nshould show",
      "    <program>  Copyright (C) <year>  <name of author>\r\n    This program comes with ABSOLUTELY NO WARRANTY; for details type `show w'.\r\n    This is free software, and you are welcome to redistribute it\r\n    under certain conditions; type `show c' for details.\r\n\r\nThe hypothetical commands should show"],
  ]
  let bad = 0
  for (const [input, want] of cases) {
    const got = reflow(input)
    if (got !== want) { bad++; console.error(`reflow: ${JSON.stringify(input)} gave ${JSON.stringify(got)}, expected ${JSON.stringify(want)}`) }
  }
  // The shipped license: the notice's first paragraph is one line, the GPL's terminal notice keeps its lines, the words
  // stay exactly the same, and build.ps1 reflows the text it gives setup
  const here = new URL('.', import.meta.url)
  const notice = readFileSync(new URL('../windows/repakxtra/notice.txt', here), 'utf8')
  const first = reflow(notice).split('\r\n')[0]
  if (!first.endsWith('under those terms.')) { bad++; console.error(`reflow: notice.txt's first paragraph still breaks: ${JSON.stringify(first)}`) }
  const gpl = readFileSync(new URL('../../LICENSE', here), 'utf8')
  const shipped = reflow(notice + gpl)
  if (!shipped.includes("for details type `show w'.\r\n    This is free software, and you are welcome to redistribute it\r\n    under certain conditions")) { bad++; console.error("reflow: the GPL's terminal notice lost its line breaks") }
  const words = t => t.replace(new RegExp(`^${BOM}`), '').split(/\s+/).filter(Boolean).join(' ')
  if (words(shipped) !== words(notice + gpl)) { bad++; console.error("reflow: the license's words changed") }
  if (!readFileSync(new URL('../../build.ps1', here), 'utf8').includes('scripts\\reflow-license.mjs')) { bad++; console.error('reflow: build.ps1 no longer reflows the installer license') }
  // run as a script from a folder spelled in other case (Windows paths ignore case), and never for another file
  const self = fileURLToPath(import.meta.url)
  const checks = [
    [isMain(self.toUpperCase(), import.meta.url, 'win32'), true, 'this script, upper case, on Windows'],
    [isMain(self, import.meta.url, process.platform), true, 'this script'],
    [isMain(resolve(self, '..', 'run-asserts.mjs'), import.meta.url, 'win32'), false, 'another script'],
    [isMain(undefined), false, 'no script'],
  ]
  for (const [got, want, what] of checks) if (got !== want) { bad++; console.error(`reflow: isMain for ${what} gave ${got}`) }
  if (bad) process.exit(1)
  console.log(`reflow-license: ${cases.length + 4 + checks.length} checks pass`)
}

if (isMain(process.argv[1])) {
  const arg = process.argv[2]
  if (arg === '--self-test') selfTest()
  else if (arg) writeFileSync(arg, BOM + reflow(readFileSync(arg, 'utf8')), 'utf8')
  else { console.error(`usage: node ${fileURLToPath(import.meta.url)} <file> | --self-test`); process.exit(2) }
}
