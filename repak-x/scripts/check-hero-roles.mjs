// A file that names a hero role must import heroRoles.ts (resolved by path, so another heroRoles file does not count),
// and no file but the owners may hold a role table (a `Duelist: [...]` key) or a bare list of hero ids, so one fix there reaches every hero selector.
//   node scripts/check-hero-roles.mjs              (the real source)
//   node scripts/check-hero-roles.mjs --self-test  (npm run test:unit: the rules against small made-up files)
import assert from 'node:assert/strict'
import { readdirSync, readFileSync, realpathSync } from 'node:fs'
import { dirname, join, relative, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'

const src = fileURLToPath(new URL('../src', import.meta.url))
const OWNERS = ['custom/ko/heroRoles.ts', 'custom/icons/rivals.tsx']
const SOURCE = 'custom/ko/heroRoles'
const ROLE = '(?:Vanguard|Duelist|Strategist)'
const NAMED = new RegExp(`(['"\`])${ROLE}s?\\1`)
// an object key (after `{` or `,`), so `case 'Duelist':` and a comment's `Vanguard:` are not tables
const TABLE = new RegExp(`[{,]\\s*['"]?${ROLE}s?['"]?\\s*:`, 'i')
// a role's own list under a name (`const DUELISTS = [`, `duelistIds = new Set(`) or two or more different hero ids in a row (1011 to 1099, the heroes)
const NAMED_LIST = new RegExp(`\\b(?:const|let|var)\\s+\\w*${ROLE.toLowerCase()}\\w*\\s*(?::[^=\\n]+)?=\\s*(?:\\[|new\\s+(?:Set|Map)\\b)`, 'i')
const ID = `['"]?10[1-9]\\d['"]?`
const ID_LIST = new RegExp(`\\[\\s*${ID}(?:\\s*,\\s*${ID})+\\s*,?\\s*\\]`, 'g')
// a size like [1024, 1024] is one number twice, not two heroes
const idList = code => [...code.matchAll(ID_LIST)].some(m => new Set(m[0].match(/\d+/g)).size > 1)

// a comment may say anything, so only strings and code are looked at (a string survives, a comment becomes a space)
const STRINGS_AND_COMMENTS = /('(?:\\.|[^'\\\n])*'|"(?:\\.|[^"\\\n])*"|`(?:\\.|[^`\\])*`)|\/\/[^\n]*|\/\*[\s\S]*?\*\//g
export const stripComments = text => text.replace(STRINGS_AND_COMMENTS, (_, str) => str ?? ' ')

// does this file import heroRoles.ts? A specifier counts with or without an extension, and through the `@/` alias
export function imports(file, text, root = src) {
  const code = stripComments(text)
  const specs = [...code.matchAll(/(?:\bfrom\s*|\bimport\s*\(\s*|\bimport\s+)['"]([^'"]+)['"]/g)].map(m => m[1])
  const target = resolve(root, SOURCE)
  return specs.some(s => {
    const base = s.startsWith('@/') ? resolve(root, s.slice(2)) : s.startsWith('.') ? resolve(dirname(file), s) : null
    return base !== null && base.replace(/\.(?:[cm]?[jt]sx?)$/, '') === target
  })
}

// the files (path under src, text) that hold hero roles of their own
export function strays(entries, root = src) {
  return entries.filter(({ path, text }) => {
    if (OWNERS.includes(path)) return false
    const code = stripComments(text)
    return TABLE.test(code) || NAMED_LIST.test(code) || idList(code) || (NAMED.test(code) && !imports(join(root, path), text, root))
  }).map(e => e.path)
}

function selfTest() {
  const root = resolve('/fake/src')
  let bad = 0
  const expect = (got, want, what) => { if (got !== want) { bad++; console.error(`hero roles: ${what}: gave ${got}, expected ${want}`) } }
  const flagged = (text, path = 'custom/Other.tsx') => strays([{ path, text }], root).length === 1
  const IMPORT = "import { heroRole } from './ko/heroRoles'\n"

  // 1. only a role table is refused, not a switch case or a comment
  expect(flagged("const ROLES = { Duelist: [1014] }"), true, 'a role table is refused')
  expect(flagged("const ROLES = { duelist: [1014] }"), true, 'a lower case key is refused')
  expect(flagged("const ROLES = {\n  Vanguard: [1011],\n  'Duelist': [1014],\n}"), true, 'a quoted key on its own line is refused')
  expect(flagged(`${IMPORT}switch (r) { case 'Duelist': return 1\n  case 'Vanguard': return 2 }`), false, 'case labels pass')
  expect(flagged(`${IMPORT}// Vanguard: tanks\n/* Duelist: damage,\n   Strategist: heals */\nconst a = 1`), false, 'comments pass')
  expect(flagged(`${IMPORT}const x = 'Duelist: damage'`), false, 'a role word inside a string value passes')
  expect(flagged(`${IMPORT}const a = c ? 'Duelist' : 'Vanguard'`), false, 'a ternary passes')
  expect(flagged("const a = 1 // { Duelist: [1] }\nconst b = '//' + { Duelist: [1] }"), true, 'a `//` inside a string does not hide the code after it')

  // 2. the import resolves with an extension, through the alias, and as an export or dynamic import
  const NAMES = "const r = 'Duelist'\n"
  expect(flagged(`import { heroRole } from './ko/heroRoles'\n${NAMES}`), false, 'import without extension')
  expect(flagged(`import { heroRole } from './ko/heroRoles.ts'\n${NAMES}`), false, 'import with .ts')
  expect(flagged(`import { heroRole } from "./ko/heroRoles.js"\n${NAMES}`), false, 'import with .js')
  expect(flagged(`import { heroRole } from '@/custom/ko/heroRoles'\n${NAMES}`), false, 'import through the @/ alias')
  expect(flagged(`const m = await import('./ko/heroRoles')\n${NAMES}`), false, 'dynamic import')
  expect(flagged(`import { heroRole } from '../ko/heroRoles.ts'\n${NAMES}`, 'custom/vfx/V.tsx'), false, 'a parent folder path with .ts')
  expect(flagged(`import { heroRole } from './heroRoles.ts'\n${NAMES}`), true, 'another heroRoles file does not count')
  expect(flagged(`import { heroRole } from './ko/heroRolesOld.ts'\n${NAMES}`), true, 'a longer file name does not count')
  expect(flagged(`// import { heroRole } from './ko/heroRoles'\n${NAMES}`), true, 'a commented import does not count')
  expect(flagged(NAMES), true, 'a role name with no import is refused')
  expect(flagged(`import { heroRole } from './heroRoles.ts'\n${NAMES}`, 'custom/ko/KoEditor.tsx'), false, 'the editor beside the table, with .ts')

  // 3. a bare list of hero ids, or a list named for a role, in a file that does import the table
  expect(flagged(`${IMPORT}const DUELISTS = [1]`), true, 'a list named for a role is refused')
  expect(flagged(`${IMPORT}const strategistIds: number[] = [1]`), true, 'a typed list named for a role is refused')
  expect(flagged(`${IMPORT}const vanguards = new Set(['1011'])`), true, 'a set named for a role is refused')
  expect(flagged(`${IMPORT}const picks = ['1014', '1057', '1016']`), true, 'a list of hero ids is refused')
  expect(flagged(`${IMPORT}const picks = [\n  1014,\n  1057,\n]`), true, 'a list of hero ids over several lines is refused')
  expect(flagged(`${IMPORT}const a = [1014]`), false, 'one hero id passes (a default pick, not a role)')
  expect(flagged(`${IMPORT}const a = [{ id: '1026' }, { id: '1011' }]`), false, 'objects holding ids pass')
  expect(flagged(`${IMPORT}const size = [1024, 1024]`), false, 'one number twice (a size) passes')
  expect(flagged(`${IMPORT}const a = [1014, 5000, 99]`), false, 'numbers that are not hero ids pass')
  expect(flagged(`${IMPORT}const duelist = heroRole(id) === 'Duelist'`), false, 'a lookup named for a role passes')
  expect(flagged(`${IMPORT}// const DUELISTS = [1014, 1057]`), false, 'a commented list passes')

  // owners are never refused
  expect(flagged("const ROLES = { Duelist: [1014, 1057] }", 'custom/ko/heroRoles.ts'), false, 'the table owner passes')

  if (bad) process.exit(1)
  console.log('hero roles self-test: pass')
}

function realCheck() {
  const files = readdirSync(src, { recursive: true })
    .map(f => relative(src, join(src, f)).replaceAll('\\', '/'))
    .filter(f => /\.(ts|tsx)$/.test(f) && !f.startsWith('dev/'))
    .map(path => ({ path, text: readFileSync(join(src, path), 'utf8') }))
  assert.deepEqual(strays(files), [], 'hero roles come only from custom/ko/heroRoles.ts')

  // a hero selector that groups by role asks heroRole() for every hero, so a hero's role is only ever what heroRoles.ts says
  assert.match(readFileSync(join(src, 'custom/ko/KoEditor.tsx'), 'utf8'), /import \{[^}]*heroRole[^}]*\} from '\.\/heroRoles'[\s\S]*heroRole\(h\.id\) === group/, 'the KO Editor groups heroes with heroRole()')
  assert.match(readFileSync(join(src, 'custom/ko/heroRoles.ts'), 'utf8'), /Duelist: \[[^\]]*\b1057\b/, 'Deadpool (1057) is a Duelist')
  console.log('hero roles: one source')
}

// run as a script, also through a junction or symlink (node reports the real path for the module, argv keeps the typed one)
const real = p => { try { return realpathSync.native(p).toLowerCase() } catch { return resolve(p).toLowerCase() } }
if (process.argv[1] && real(process.argv[1]) === real(fileURLToPath(import.meta.url))) {
  if (process.argv[2] === '--self-test') selfTest()
  else realCheck()
}
