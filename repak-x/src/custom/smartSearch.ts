// repakxtra: one search for the Library and Loadouts: every typed word must be in the name; close matches only when nothing matches
import { rowName } from './loadoutIdentity'

/** Lowercase, no accents, punctuation as spaces, one space between words. Pure. */
export const normText = (s: string) => s.normalize('NFKD').replace(/\p{M}/gu, '').toLowerCase().replace(/[^\p{L}\p{N}]+/gu, ' ').trim()

/** A mod keeps the same spelling and word boundaries across keystrokes. Build the extra parts only for a typo search. */
type Spelling = { text: string; words?: string[]; parts?: string[] }
let known = new Map<string, Spelling>()
const KNOWN = 20_000 // names and queries, then it starts over
const norm = (s: string) => {
  let t = known.get(s)
  if (t === undefined) {
    if (known.size >= KNOWN) known = new Map()
    known.set(s, (t = { text: normText(s) }))
  }
  return t
}
const wordsOf = (s: Spelling) => s.words ??= s.text.split(' ')
const matchesWord = (name: Spelling, t: string) => name.text.includes(t) || joinedFrom(wordsOf(name), t)

/** Exact match's own spelling: case and spaces only, the phrase's punctuation counts. Pure. */
const exactText = (s: string) => s.toLowerCase().replace(/[\s_]+/g, ' ').trim() // each _ in a file name is a space

/** whether name matches query: every word in any order, or with `exact` the phrase in order; a blank query matches everything */
export function directMatch(name: string, query: string, exact = false): boolean {
  if (!query.trim()) return true
  if (exact) { const e = exactText(query); return e ? exactText(name).includes(e) : name.toLowerCase().includes(query.trim().toLowerCase()) } // only _ typed: matched as typed
  const q = norm(query)
  if (!q.text) return name.toLowerCase().includes(query.trim().toLowerCase())
  const h = norm(name)
  return wordsOf(q).every(t => matchesWord(h, t))
}

/** whether `t` reads as `words` written together from one word's start ("blackpanther"), never from mid-word ("thor" in "midnight horror") */
const joinedFrom = (words: string[], t: string) => words.some((w, i) => (t.startsWith(w) || w.startsWith(t)) && words.slice(i).join('').startsWith(t))

/** at most one edit apart (a letter changed, added, dropped, or two neighbors swapped), linear since the fallback checks every word of every name */
function withinOne(a: string, b: string): boolean {
  if (a === b) return true
  if (Math.abs(a.length - b.length) > 1) return false
  let i = 0
  while (i < a.length && i < b.length && a[i] === b[i]) i++
  if (a.length === b.length) return a.slice(i + 1) === b.slice(i + 1) || (a[i] === b[i + 1] && a[i + 1] === b[i] && a.slice(i + 2) === b.slice(i + 2))
  return a.length > b.length ? a.slice(i + 1) === b.slice(i) : a.slice(i) === b.slice(i + 1)
}

/** The words of `name`, then the CamelCase parts of those written together ("VFXPanther" is vfx and panther too). Pure. */
const wordsAndParts = (name: string, h: Spelling) => {
  const parts = normText(name.normalize('NFKD').replace(/\p{M}/gu, '').replace(/([\p{Ll}\p{N}])(\p{Lu})/gu, '$1 $2').replace(/(\p{Lu})(\p{Lu}\p{Ll})/gu, '$1 $2'))
  return [...new Set([...wordsOf(h), ...parts.split(' ')])]
}

/** The shortest word that may be one letter off. */
const MIN_FUZZY = 5
const queryWords = (query: string) => {
  const q = normText(query)
  // Letters, not code units (Korean decomposes). Never guess a number alone, such as a priority suffix.
  return q ? q.split(' ').map(t => ({ t, guess: [...t.normalize('NFC')].length >= MIN_FUZZY && /\p{L}/u.test(t) })) : []
}

/** 1 when one query word needed a one-letter fix to match `name`, null when it is not a close match */
export function closeMatch(name: string, query: string): number | null {
  return closeNorm(name, queryWords(query))
}

/** closeMatch for a query normalized once (closeMatches runs it for every name). */
function closeNorm(name: string, q: ReturnType<typeof queryWords>): number | null {
  if (!q.length) return null
  const h = norm(name)
  let fixes = 0
  for (const { t, guess } of q) {
    if (matchesWord(h, t)) continue
    if (!guess || !(h.parts ??= wordsAndParts(name, h)).some(w => withinOne(t, w))) return null
    if (++fixes > 1) return null // one guess at most: the other words must match as typed
  }
  return fixes || null
}

/** items matched by their first name (a loadout's own) come before those matched by a later one (a mod inside it) */
export function closeMatches<T>(items: T[], names: (item: T) => string[], query: string, limit = 20): T[] {
  const q = queryWords(query)
  if (!q.length) return []
  const scored = items.map(item => { const all = names(item); return { item, name: all[0] ?? '', at: all.findIndex(n => closeNorm(n, q) !== null) } })
  return scored.filter(s => s.at >= 0).sort((a, b) => Math.min(a.at, 1) - Math.min(b.at, 1) || a.name.localeCompare(b.name)).slice(0, limit).map(s => s.item)
}

if (import.meta.env.DEV) {
  known.set('kept only here', { text: 'answer' })
  console.assert(directMatch('kept only here', 'answer') && !directMatch('kept only here', 'kept'), 'a name is read once, not at each search')
  known.clear()
  console.assert(closeMatch('BlackPantherTrail', 'panthr') === 1 && closeMatch('blackpanthertrail', 'panthr') === null && closeMatch('BlackPantherTrail', 'panthr') === 1, 'names with the same normalized text keep their own CamelCase parts')
  console.assert(closeMatch('Spider-Man Blue', 'spidr man bleu') === null && closeMatches(['Spider-Man Blue'], n => [n], 'spidr man blue').length === 1, 'a repeated search still allows only one correction')
  const bp = 'Black Panther \u2014 Purple VFX', spidey = 'Purple Spider-Man'
  console.assert(directMatch(bp, 'purple panther') && !directMatch(spidey, 'purple panther'), 'every word, any order')
  console.assert(directMatch(bp, 'blackpanther purple'), 'words typed together find the name written apart')
  console.assert(!directMatch('Midnight Horror', 'thor'), 'never a run across the middle of two words')
  console.assert(!directMatch(bp, 'purpel panther') && closeMatch(bp, 'purpel panther') === 1, 'a swapped pair is one fix, only as a close match')
  console.assert(closeMatch(spidey, 'purpel panther') === null, 'every other word must still match')
  console.assert(closeMatch('Hulk VFX', 'vxf') === null && closeMatch('Thor', 'thro') === null, 'short words never guess')
  console.assert(closeMatch('Cool_9999999_P', '9999998') === null, 'a number alone never guesses')
  console.assert(directMatch(bp, 'purple  vfx', true) && !directMatch('VFX Purple', 'purple vfx', true), 'exact: the phrase in order, extra spaces ignored')
  console.assert(directMatch('Café Mods', 'cafe') && directMatch('Spider-Man', 'spider man'), 'accents and punctuation ignored')
  console.assert(!directMatch('Spider Man', 'spider-man', true) && directMatch('Spider-Man', 'SPIDER-man', true), 'exact: only case and spaces are ignored')
  console.assert(directMatch('Black_Panther_Purple_VFX_9999999_P', 'purple vfx', true), "exact: each _ in a file name is a space")
  console.assert(directMatch('A - B', '-') && !directMatch('AB', '-'), 'a query of punctuation alone matches as typed')
  console.assert(!directMatch('Hulk Hat', '_', true) && directMatch('A_B', '_', true), 'exact: an _ alone matches as typed')
  console.assert(['panthr', 'pantehr', 'panthr trail'].every(q => !directMatch('CatboyPantherTrail', q) && closeMatch('CatboyPantherTrail', q) === 1) && closeMatch('VFXPantherSkin_v2', 'pantherr') === 1
    && closeMatch('catboypanthertrail', 'panthr') === null, 'a name written together is close by its CamelCase parts')
  console.assert(!directMatch('Midnight Horror', 'thor') && closeMatch('MidnightHorror', 'nighh') === null && closeMatch('Midnight Horror', 'thorr') === null, 'but never across two of them, nor part of one')
  {
    const off = [{ path: 'C:/m/Cool Skin_9999999_P.bak_repak' }, { path: 'C:/m/Cool Skin_9999999_P.pak.bak_repak' }, { path: 'C:/m/Cool Skin_9999999_P_9999999_P.pak' }]
    console.assert(off.every(m => rowName(m).name === 'Cool Skin' && rowName(m).suffix === '_9999999_P'), 'a row shows neither its ending nor its priority')
    console.assert(off.every(m => ['repack', 'bak', 'repak', 'pak', '9999999'].every(q => !directMatch(rowName(m).name, q) && closeMatch(rowName(m).name, q) === null)), 'so neither is searched, also when off')
    console.assert(rowName({ path: 'x', custom_name: 'Some Thing' }).name === 'Some Thing' && rowName({ path: 'C:/m/!Skin.v2.pak' }).name === '!Skin.v2', 'a built-in by its name, dots and the ! kept')
  }
  console.assert(directMatch(bp, '   ') && closeMatch(bp, ' ') === null, 'a blank query matches everything and guesses nothing')
  console.assert(closeMatches([spidey, bp, 'Purple Pnather Mod'], n => [n], 'purpel panther').join() === bp, 'only close matches, ranked')
  console.assert(withinOne('purpel', 'purple') && withinOne('purple', 'purples') && withinOne('purpe', 'purple') && withinOne('purxle', 'purple') && !withinOne('pruple', 'purpel') && !withinOne('abc', 'abcde'), 'one edit: a swap, an extra, a missing, or a changed letter')
}
