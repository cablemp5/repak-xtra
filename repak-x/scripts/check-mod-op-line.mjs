// repakxtra: runs the real custom/modOpLine.ts: installs and updates run one at a time in press order, a failed one never
// holds the line, and whenIdle fires only once nothing runs or waits.
import assert from 'node:assert/strict'
import { readFileSync } from 'node:fs'
import ts from 'typescript'

const source = readFileSync(new URL('../src/custom/modOpLine.ts', import.meta.url), 'utf8')
const js = ts.transpileModule(source, { compilerOptions: { target: ts.ScriptTarget.ES2022, module: ts.ModuleKind.ES2022 } }).outputText
const { takeTurn, inLine, whenIdle } = await import(`data:text/javascript;base64,${Buffer.from(js).toString('base64')}`)

const log = []
const sleep = ms => new Promise(r => setTimeout(r, ms))
const job = (name, ms, fail) => () => takeTurn(async () => { log.push(`${name} start`); await sleep(ms); log.push(`${name} end`); if (fail) throw new Error(name) }, () => log.push(`${name} turn`))

assert.equal(inLine(), 0)
const runs = [job('a', 30)(), job('b', 5, true)(), job('c', 5)(), job('d', 5)()]
assert.equal(inLine(), 4, 'all four are in line at once')
let idle = false
whenIdle(() => { idle = true })
await sleep(0)
assert.equal(idle, false, 'not idle while jobs run')
const results = await Promise.allSettled(runs)
assert.deepEqual(results.map(r => r.status), ['fulfilled', 'rejected', 'fulfilled', 'fulfilled'], 'a failed one fails alone')
assert.deepEqual(log, ['a turn', 'a start', 'a end', 'b turn', 'b start', 'b end', 'c turn', 'c start', 'c end', 'd turn', 'd start', 'd end'], 'one at a time, in press order')
idle = false
whenIdle(() => { idle = true })
await sleep(5)
assert.equal(inLine(), 0)
assert.equal(idle, true, 'idle once the line is empty')
console.log('mod-op-line: ok')
