// A file that names a hero role must import heroRoles.ts (resolved by path, so another heroRoles file does not count),
// and no file but the owners may hold a role table (a `Duelist: [...]` key), so one fix there reaches every hero selector.
import assert from 'node:assert/strict'
import { readdirSync, readFileSync } from 'node:fs'
import { dirname, join, relative, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const src = fileURLToPath(new URL('../src', import.meta.url))
const SOURCE = join(src, 'custom/ko/heroRoles.ts')
const OWNERS = ['custom/ko/heroRoles.ts', 'custom/icons/rivals.tsx']
const NAMED = /(['"`])(Vanguard|Duelist|Strategist)s?\1/
const TABLE = /\b(Vanguard|Duelist|Strategist)s?['"]?\s*:/
const imports = (file, text) => [...text.matchAll(/from\s+['"]([^'"]+)['"]/g)].some(m => m[1].startsWith('.') && resolve(dirname(file), m[1]) === SOURCE.replace(/\.ts$/, ''))

const files = readdirSync(src, { recursive: true })
  .map(f => relative(src, join(src, f)).replaceAll('\\', '/'))
  .filter(f => /\.(ts|tsx)$/.test(f) && !f.startsWith('dev/') && !OWNERS.includes(f))
const stray = files.filter(f => { const file = join(src, f), t = readFileSync(file, 'utf8'); return TABLE.test(t) || (NAMED.test(t) && !imports(file, t)) })
assert.deepEqual(stray, [], 'hero roles come only from custom/ko/heroRoles.ts')

// the one hero selector that groups by role asks heroRole() for every hero, so a hero's role is only ever what heroRoles.ts says
assert.match(readFileSync(join(src, 'custom/ko/KoEditor.tsx'), 'utf8'), /import \{[^}]*heroRole[^}]*\} from '\.\/heroRoles'[\s\S]*heroRole\(h\.id\) === group/, 'the KO Editor groups heroes with heroRole()')
assert.match(readFileSync(join(src, 'custom/ko/heroRoles.ts'), 'utf8'), /Duelist: \[[^\]]*\b1057\b/, 'Deadpool (1057) is a Duelist')
console.log('hero roles: one source')
