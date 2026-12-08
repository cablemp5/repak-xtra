// repakxtra: joins hard-wrapped lines into one line per paragraph for the installer's license box, which wraps text to
// its own width (a line broken at 72 or 120 columns otherwise ends mid-sentence there). A blank line ends a paragraph.
// A line joins the one before when it is indented no deeper than that one (a paragraph's later lines, or a list item's),
// so a deeper line (a list item under a paragraph, a centered heading) starts its own, and so does the line after one
// ending in '>' (a URL, or a <placeholder> line of the GPL's how-to samples).
// Usage: node scripts/reflow-license.mjs <file>   rewrites the file in place (UTF-8 with a BOM, which NSIS reads as UTF-8)
//        node scripts/reflow-license.mjs --self-test   (npm run test:unit)
import { readFileSync, writeFileSync } from 'node:fs'
import { fileURLToPath, pathToFileURL } from 'node:url'

export function reflow(text) {
  const out = []
  let prevIndent = -1 // -1: no open paragraph
  for (const raw of text.replace(/^﻿/, '').split(/\r?\n/)) {
    const line = raw.trimEnd()
    if (line === '') { out.push(''); prevIndent = -1; continue }
    const indent = line.length - line.trimStart().length
    if (prevIndent >= 0 && indent <= prevIndent && !out[out.length - 1].endsWith('>')) out[out.length - 1] += ' ' + line.trimStart()
    else out.push(line)
    prevIndent = indent
  }
  return out.join('\r\n')
}

function selfTest() {
  const cases = [
    ['a b\nc d\n\ne', 'a b c d\r\n\r\ne'], // one paragraph per blank-line block
    ['  The GNU license is\nfree software.', '  The GNU license is free software.'], // the GPL's indented first lines
    ['    a) The work\n    it, and a date.', '    a) The work it, and a date.'], // a list item's later lines
    ['Intro:\n    a) item', 'Intro:\r\n    a) item'], // a deeper line starts its own
    ['x  \r\ny', 'x y'], // trailing spaces and CRLF
    ['    <name>\n    Copyright', '    <name>\r\n    Copyright'], // a <placeholder> line keeps its break
  ]
  let bad = 0
  for (const [input, want] of cases) {
    const got = reflow(input)
    if (got !== want) { bad++; console.error(`reflow: ${JSON.stringify(input)} gave ${JSON.stringify(got)}, expected ${JSON.stringify(want)}`) }
  }
  // The shipped license: the notice's first paragraph is one line, and build.ps1 reflows the text it gives setup
  const here = new URL('.', import.meta.url)
  const notice = readFileSync(new URL('../windows/repakxtra/notice.txt', here), 'utf8')
  const first = reflow(notice).split('\r\n')[0]
  if (!first.endsWith('under those terms.')) { bad++; console.error(`reflow: notice.txt's first paragraph still breaks: ${JSON.stringify(first)}`) }
  if (!readFileSync(new URL('../../build.ps1', here), 'utf8').includes('scripts\\reflow-license.mjs')) { bad++; console.error('reflow: build.ps1 no longer reflows the installer license') }
  if (bad) process.exit(1)
  console.log(`reflow-license: ${cases.length + 2} checks pass`)
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const arg = process.argv[2]
  if (arg === '--self-test') selfTest()
  else if (arg) writeFileSync(arg, '﻿' + reflow(readFileSync(arg, 'utf8')), 'utf8')
  else { console.error(`usage: node ${fileURLToPath(import.meta.url)} <file> | --self-test`); process.exit(2) }
}
