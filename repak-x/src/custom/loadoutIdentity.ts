// repakxtra: which installed mod a saved loadout member means. A member key (version 2) is "<folder>|<name>": the
// mod's folder inside the mods folder (lowercase, "/" between parts, "" for the mods folder itself) and its file name
// without the on/off extension, the _9999999_P priority suffix and the "!" priority-zero mark. So one mod keeps its key
// through on/off, priority 1 -> 0 -> 1 and restarts, and same-named mods in two folders stay two mods. "|" cannot be
// in a Windows file name, so a key without it is a legacy (version 1) bare name, which never matches a mod by itself:
// resolveKeys turns it into a member key when exactly one installed mod fits. Preview cache keys stay name-based
// (nameKey, mod_previews.py mod_key). Pure, apart from the mods folder set once by App.
const SEP = '|'
const PRIORITY = /(_\d+_P)+$/i

let root = '' // the mods folder, lowercase with "/"; empty until App knows it
/** App passes its game path (the mods folder) here, so keys are relative to it. */
export const setModsRoot = (path: string) => { root = (path || '').replace(/\\/g, '/').replace(/\/+$/, '').toLowerCase(); keyCache.clear() }
/** The mods folder this module's keys are relative to ('' until App knows it). */
export const modsRoot = () => root
// the member keys (lowercase) other installs of the game have (xtra_fingerprints.rs elsewhere). Loadouts are the same for
// every install, so a member another one still has is never replaced: a move seen here adds the new key beside it
let away = new Set<string>(), awayNames = new Set<string>()
export const isAway = (key: string) => away.has(memberKey(key).toLowerCase())
/** The names (lowercase) of the mods other installs have, for what is kept by name. */
export const awayModNames = () => awayNames
export const setAway = (keys: string[]) => { away = new Set(keys); awayNames = new Set(keys.map(k => k.slice(k.lastIndexOf(SEP) + 1))) }
/** File name without on/off extension and priority suffix ("!" kept): the preview cache key, and the name a mod shows.
 *  A member key gives its name. */
export const nameKey = (path: string) => path.includes(SEP)
  ? path.slice(path.lastIndexOf(SEP) + 1)
  : modBase(path.split(/[/\\]/).pop() || path).replace(/_disabled$/i, '').replace(PRIORITY, '') // one ending, as xtra_bundle.rs stem

/** A mod file's path without its whole on or off ending (".pak.bak_repak" too): the same mod before and after a switch. */
export const modBase = (path: string) => path.replace(/\.(pak\.bak_repak|bak_repak|pak_disabled|pak)$/i, '')

/** modBase, of a mod's .utoc or .ucas too. */
export const modStem = (path: string) => path.replace(/\.(pak\.bak_repak|bak_repak|pak_disabled|pak|utoc|ucas)$/i, '')
/** Where a switch puts a mod's main file (xtra_bundle.rs flipped). */
export const flippedPath = (path: string) => `${modBase(path)}${!/\.pak$/.test(path) ? '.pak' : /\.pak$/i.test(modBase(path)) ? '.pak.bak_repak' : '.bak_repak'}`
/** Where a switch put it: a mod X.pak.pak that v1.0.2 turned off (X.pak.bak_repak) came on under that name, when nothing
 *  had it before (xtra_bundle.rs flipped). `now`: the file is there after the switch. */
export const switchedPath = (path: string, before: { path: string }[], now: (path: string) => boolean) => {
  const own = `${modBase(path)}.pak.pak`
  return /\.pak\.bak_repak$/i.test(path) && now(own) && !before.some(m => modBase(m.path).toLowerCase() === modBase(own).toLowerCase()) ? own : flippedPath(path)
}

/** The name a Library row shows for a mod, without its on or off ending and its priority, and the priority suffix it adds
 *  unless Settings hides it ("Hide the file suffix in mod names"). The search reads the same. Pure. */
export const rowName = (mod: { path: string; custom_name?: string | null }) => {
  const whole = modBase(mod.custom_name || mod.path.split(/[/\\]/).pop() || mod.path)
  const suffixes = whole.match(PRIORITY)?.[0] ?? ''
  return { name: whole.slice(0, whole.length - suffixes.length), suffix: suffixes.match(/_\d+_P$/i)?.[0] ?? '' }
}

const bare = (name: string) => name.replace(PRIORITY, '').replace(/^!+/, '')

/** The folder inside the mods folder: from the known mods folder, else from the last "~mods" in the path; a mod outside
 *  it (the game's own Paks) keeps its whole folder. A bare file name is in the mods folder. */
const folderOf = (path: string) => {
  const dir = path.replace(/\\/g, '/').replace(/\/?[^/]*$/, '').toLowerCase()
  if (!dir || dir === root) return ''
  if (root && dir.startsWith(`${root}/`)) return dir.slice(root.length + 1)
  const i = dir.lastIndexOf('/~mods')
  if (i >= 0 && (dir.length === i + 6 || dir[i + 6] === '/')) return dir.slice(i + 7)
  return dir
}

export const isMemberKey = (key: string) => key.includes(SEP)
/** A mod path's member key; a member key comes back in its one spelling. */
// Keys by path, for this mods folder: every card and list asks for every mod's key on each render (a few regexes each)
const keyCache = new Map<string, string>()
export const memberKey = (path: string) => {
  let k = keyCache.get(path)
  if (k !== undefined) return k
  if (!isMemberKey(path)) k = `${folderOf(path)}${SEP}${bare(nameKey(path))}`
  else {
    const at = path.lastIndexOf(SEP)
    k = `${path.slice(0, at).replace(/\\/g, '/').toLowerCase()}${SEP}${bare(path.slice(at + 1))}`
  }
  keyCache.set(path, k)
  return k
}
/** A stored key in its one spelling: member keys normalized, legacy names only without their priority suffix. */
export const canonKey = (key: string) => (isMemberKey(key) ? memberKey(key) : key.replace(PRIORITY, ''))
/** The name to show for a stored key. */
export const memberName = (key: string) => (isMemberKey(key) ? key.slice(key.lastIndexOf(SEP) + 1) : key.replace(PRIORITY, ''))
/** A member key's folder ("" is the mods folder itself), or undefined for a legacy name. */
export const memberFolder = (key: string) => (isMemberKey(key) ? key.slice(0, key.lastIndexOf(SEP)) : undefined)

/** A mod an older Repak X turned off (X.pak.pak_disabled) under the name builds before 52d028a7 keyed it by (X.pak,
 *  so "X"), else undefined. Its key is "X.pak" now. */
export const legacyPath = (path: string) => (/\.pak\.pak_disabled$/i.test(path) ? path.replace(/\.pak_disabled$/i, '') : undefined)

/** (old key, key now) for members saved under legacyPath's key, as moves for resolveKeys (xtra_dupes.rs legacy_moves):
 *  never from a key an installed mod has, nor one two mods had. Pure. */
export function legacyMoves(paths: string[]) {
  const installed = new Set(paths.map(memberKey)), out = new Map<string, string>()
  for (const p of paths) {
    const was = legacyPath(p), from = was && memberKey(was)
    if (from && !installed.has(from)) out.set(from, out.has(from) ? '' : memberKey(p))
  }
  return new Map([...out].filter(([, to]) => to))
}

/** Installed member keys by name, for resolving legacy names and moved mods. Pure. */
export const keysByName = (keys: Iterable<string>) => {
  const out = new Map<string, string[]>()
  for (const k of new Set(keys)) { const n = memberName(k); out.set(n, [...(out.get(n) ?? []), k]) }
  return out
}

/** Mods that moved between two scans of the mods folder: a key that went and one that came with the same name, one
 *  each. A delete, a copy or two same-named moves at once are not moves. Pure. */
export function movesBetween(before: string[], after: string[]) {
  const was = new Set(before), now = new Set(after)
  const gone = keysByName(before.filter(k => !now.has(k))), came = keysByName(after.filter(k => !was.has(k)))
  const moved = new Map<string, string>()
  for (const [n, from] of gone) { const to = came.get(n); if (from.length === 1 && to?.length === 1) moved.set(from[0], to[0]) }
  return moved
}

/** The other installed mods a member might mean: for a legacy name every installed mod of that name (two or more:
 *  the user picks), for a member no longer installed the same name in other folders (moved while the app was closed).
 *  Pure. */
export const candidatesFor = (key: string, byName: Map<string, string[]>) => {
  const name = bare(memberName(key))
  // a legacy name Repak X renamed (its spaces as "_") is never relinked by itself, but can be picked
  const hits = [...new Set([...(byName.get(name) ?? []), ...(isMemberKey(key) ? [] : byName.get(respaced(name)) ?? [])])]
  return isMemberKey(key) ? hits.filter(k => k !== memberKey(key)) : hits
}

/** Each whitespace as "_", as Repak X 2.4.0 renames mods (Rust's char::is_whitespace: with U+0085, without U+FEFF). */
export const respaced = (name: string) => name.replace(/[^\S\uFEFF]|\u0085/g, '_')

const installedIn = (key: string, byName: Map<string, string[]>) => byName.get(memberName(key))?.includes(key) ?? false
/** The one installed mod a gone member key was renamed to, its spaces as "_", in its own folder. Pure. */
const renameTarget = (k: string, byName: Map<string, string[]>, moved: Map<string, string>) => {
  if (!isMemberKey(k) || isAway(k)) return undefined
  const c = moved.get(memberKey(k)) ?? memberKey(k), to = `${memberFolder(c)}${SEP}${respaced(memberName(c))}`
  return to !== c && !installedIn(c, byName) && installedIn(to, byName) ? to : undefined
}
/** Targets two different gone members point at, across every loadout given: one file was one mod, so neither relinks.
 *  Pure. */
export function contestedTargets(loadouts: Members[], byName: Map<string, string[]>, moved = new Map<string, string>()) {
  const by = new Map<string, Set<string>>()
  for (const l of loadouts) {
    for (const k of new Set([...l.on, ...l.scope])) {
      const to = renameTarget(k, byName, moved)
      if (to) by.set(to, (by.get(to) ?? new Set()).add(canonKey(k)))
    }
  }
  return new Set([...by].filter(([, from]) => from.size > 1).map(([to]) => to))
}

type Members = { on: string[]; scope: string[] }
/** One loadout's keys brought up to date: member keys normalized and moved ones followed, legacy names with exactly one
 *  installed match turned into its member key. A member key no installed mod has follows the one mod Repak X renamed
 *  it to (its spaces as "_", same folder; xtra_respace.rs does tags and previews), and that mod's name goes in
 *  `relinked` (no `relinked`, no relink). Legacy names never do: they match across folders, and a scan that missed one
 *  could pick the wrong mod. Two members that would become one mod relink neither, in one loadout or across all of
 *  them (`contested`, from contestedTargets). `legacy: false` (a scan Rust held back) leaves legacy names as they are.
 *  Ambiguous and missing ones stay as they are (shown, never dropped, never matched). Returns the same object when
 *  nothing changes, so a second run is a no-op. Pure, apart from filling `relinked`. */
export function resolveKeys<T extends Members>(l: T, byName: Map<string, string[]>, moved = new Map<string, string>(),
  { relinked, contested, legacy = true }: { relinked?: Set<string>; contested?: Set<string>; legacy?: boolean } = {}): T {
  const current = (k: string) => moved.get(memberKey(k)) ?? memberKey(k)
  // what a key means without any relink: a member key as it is (or where it moved), a legacy name its one match
  const resolved = (k: string) => {
    if (isMemberKey(k)) return current(k)
    const hits = legacy && !awayNames.has(bare(k).toLowerCase()) ? byName.get(bare(k)) ?? [] : []
    return hits.length === 1 ? hits[0] : k
  }
  const renamedTo = (k: string) => (relinked ? renameTarget(k, byName, moved) : undefined)
  // a target the loadout already holds (Repak X skips a name that is taken) is another mod: it counts as a claim
  const all = new Set([...l.on, ...l.scope])
  const claims = new Map<string, Set<string>>()
  const claim = (to: string, by: string) => claims.set(to, (claims.get(to) ?? new Set()).add(by))
  for (const k of all) {
    claim(resolved(k), resolved(k))
    const to = renamedTo(k)
    if (to) claim(to, canonKey(k))
  }
  const fix = (k: string) => {
    const to = renamedTo(k)
    if (to && claims.get(to)?.size === 1 && !contested?.has(to)) { relinked?.add(memberName(to)); return to }
    return resolved(k)
  }
  const swap = (keys: string[]) => [...new Set(keys.flatMap(k => (isMemberKey(k) && isAway(k) ? [memberKey(k), fix(k)] : [fix(k)])))]
  const on = swap(l.on), scope = swap(l.scope)
  return on.join('\n') === l.on.join('\n') && scope.join('\n') === l.scope.join('\n') ? l : { ...l, on, scope }
}

if (import.meta.env.DEV) {
  const was = root
  setModsRoot('C:\\Game\\Paks\\~mods\\')
  const k = (p: string) => memberKey(p)
  // Skin at priority 1, then 0 (the "!" mark), then 1 again: one key throughout, also off and back on
  console.assert(new Set([k('C:/Game/Paks/~mods/Skin_9999999_P.pak'), k('C:/Game/Paks/~mods/!Skin.pak'), k('C:\\Game\\Paks\\~mods\\Skin_9999999_P.bak_repak'), k('C:/Game/Paks/~mods/Skin_99999999_P.pak_disabled')]).size === 1, 'priority 1 -> 0 -> 1 and on/off keep one key')
  console.assert(k('C:/Game/Paks/~mods/Skin_9999999_P.pak') === '|Skin', `root mod key: ${k('C:/Game/Paks/~mods/Skin_9999999_P.pak')}`)
  console.assert(k('C:/Game/Paks/~mods/A/Skin.pak') !== k('C:/Game/Paks/~mods/B/Skin.pak') && k('C:/Game/Paks/~mods/A/Sub/Skin.pak') === 'a/sub|Skin', 'same names in two folders differ')
  console.assert(k('c:/game/paks/~MODS/a/Skin.pak') === k('C:/Game/Paks/~mods/A/Skin.pak'), 'folder case and slashes do not matter')
  console.assert(k('a/sub|!Skin_9999999_P') === 'a/sub|Skin' && canonKey('!Skin_9999999_P') === '!Skin', 'member keys normalize, legacy names only lose the suffix')
  console.assert(['A.v2_P.pak', 'A.v2_P.bak_repak', 'A.v2_P.pak.bak_repak', 'A.v2_P.pak_disabled'].every(f => modBase(`C:/m/${f}`) === 'C:/m/A.v2_P') && modBase('C:/m/A.utoc') === 'C:/m/A.utoc', 'one base for every on and off name, dots kept')
  console.assert([['N.v2.pak', 'N.v2.bak_repak'], ['N.v2.bak_repak', 'N.v2.pak'], ['N.pak.bak_repak', 'N.pak'], ['N.pak_disabled', 'N.pak'], ['N.pak.pak', 'N.pak.pak.bak_repak'], ['N.pak.pak.bak_repak', 'N.pak.pak']]
    .every(([from, to]) => flippedPath(from) === to), 'a switch renames as xtra_bundle.rs flipped does')
  const put = (path: string, before: string[], now: string[]) => switchedPath(path, before.map(p => ({ path: p })), p => now.includes(p))
  console.assert(put('X.pak.bak_repak', ['X.pak', 'X.pak.bak_repak'], ['X.pak', 'X.pak.pak']) === 'X.pak.pak' && put('X.pak.bak_repak', ['X.pak', 'X.pak.bak_repak'], ['X.pak']) === 'X.pak'
    && put('X.pak.bak_repak', ['X.pak.bak_repak', 'x.pak.pak.bak_repak'], ['X.pak', 'X.pak.pak']) === 'X.pak' && put('X.bak_repak', ['X.bak_repak'], ['X.pak', 'X.pak.pak']) === 'X.pak', 'a row follows where its switch put it')
  console.assert(modStem('N.utoc.pak') === 'N.utoc' && modStem('N.utoc') === 'N' && modStem('N.pak.bak_repak') === 'N' && modStem('N.zip') === 'N.zip', 'one ending goes, never two')
  setModsRoot('D:/Mods/Custom')
  console.assert(k('D:/Mods/Custom/X/Y_9999999_P.pak') === 'x|Y' && k('E:/Other/~mods/X/Y.pak') === 'x|Y', 'custom mods folder, and ~mods while it is unknown')
  console.assert(nameKey('C:/m/~mods/!Skin_9999999_P.pak') === '!Skin' && nameKey('a|Skin') === 'Skin', 'nameKey: the preview key keeps "!"')
  setModsRoot(was)
  const by = keysByName(['a|Skin', 'b|Skin', '|Solo'])
  const L = (on: string[], scope = on) => ({ on, scope })
  const unique = resolveKeys(L(['Solo_9999999_P', '!Solo']), by)
  console.assert(unique.on.join() === '|Solo' && unique.scope.join() === '|Solo', `legacy unique migrates (and its "!" copy joins it): ${unique.on}`)
  const amb = resolveKeys(L(['Skin']), by)
  console.assert(amb.on.join() === 'Skin', 'legacy ambiguous stays unresolved, neither mod picked')
  console.assert(candidatesFor('Skin', by).join() === 'a|Skin,b|Skin' && candidatesFor('c|Skin', by).length === 2 && candidatesFor('a|Skin', by).join() === 'b|Skin', 'candidates to pick from')
  const gone = resolveKeys(L(['Gone', 'z|Lost']), by)
  console.assert(gone.on.join() === 'Gone,z|Lost', 'missing members are kept')
  const once = resolveKeys(L(['Solo', 'Skin', 'a|Skin']), by)
  console.assert(resolveKeys(once, by) === once, 'a second migration is a no-op')
  const mv = movesBetween(['a|Skin', 'b|Skin', '|Solo'], ['c|Skin', 'b|Skin', '|Solo'])
  console.assert(mv.get('a|Skin') === 'c|Skin' && mv.size === 1, 'a move is followed')
  console.assert(resolveKeys(L(['a|Skin']), by, mv).on.join() === 'c|Skin', 'moved members follow their mod')
  // Repak X renamed "My Mod" to "My_Mod": a member follows it in its own folder only, a name only when one mod fits
  const ren = keysByName(['a|My_Mod', '|Two_Up', 'b|Two_Up', '|Kept', '|Kept_'])
  const got = new Set<string>()
  console.assert(resolveKeys(L(['a|My Mod', 'b|My Mod']), ren, undefined, { relinked: got }).on.join() === 'a|My_Mod,b|My Mod' && [...got].join() === 'My_Mod', 'a renamed member follows in its folder, not into another')
  console.assert(resolveKeys(L(['Two Up']), ren).on.join() === 'Two Up' && resolveKeys(L(['My Mod']), ren).on.join() === 'My Mod', 'a legacy name never relinks (it matches across folders)')
  console.assert(resolveKeys(L(['a|My Mod']), ren).on.join() === 'a|My Mod' && candidatesFor('My Mod', ren).join() === 'a|My_Mod', 'a scan Rust held back relinks nothing, and a renamed legacy name is offered to pick')
  console.assert(resolveKeys(L(['|Kept', '|Kept ']), ren, undefined, { relinked: new Set() }).on.join() === '|Kept,|Kept_' && respaced('a\tb c') === 'a_b_c', 'an installed member stays, tabs count')
  console.assert(resolveKeys(L(['|Dup One', '|Dup\u00a0One']), keysByName(['|Dup_One']), undefined, { relinked: new Set() }).on.join() === '|Dup One,|Dup\u00a0One', 'two members that would become one mod both stay')
  const held = resolveKeys({ on: ['|Held One'], scope: ['|Held One', '|Held_One'] }, keysByName(['|Held_One']), undefined, { relinked: new Set() })
  console.assert(held.on.join() === '|Held One' && held.scope.join() === '|Held One,|Held_One', 'a gone member never takes over a mod the loadout already holds')
  const two = [L(['a|Iron Man_Classic']), L(['a|Iron_Man Classic'])], ironBy = keysByName(['a|Iron_Man_Classic'])
  const fought = contestedTargets(two, ironBy)
  console.assert(fought.has('a|Iron_Man_Classic') && two.every(l => resolveKeys(l, ironBy, undefined, { relinked: new Set(), contested: fought }) === l), 'two loadouts naming two different gone mods for one file: neither relinks')
  console.assert(resolveKeys(L(['Solo']), by, undefined, { legacy: false }).on.join() === 'Solo', 'a held scan leaves legacy names as they are')
  const heldLegacy = resolveKeys({ on: ['|Held One'], scope: ['|Held One', 'Held_One'] }, keysByName(['|Held_One']), undefined, { relinked: new Set() })
  console.assert(heldLegacy.on.join() === '|Held One' && heldLegacy.scope.join() === '|Held One,|Held_One', 'nor one a legacy name of the loadout already means')
  // a member another install still has: a move here adds its new key, no rename is guessed, and a legacy name waits
  setAway(['|my mod', 'a|skin', '|solo'])
  const two2 = resolveKeys(L(['|My Mod', 'a|Skin', 'Solo']), keysByName(['|My_Mod', 'c|Skin', '|Solo']), new Map([['a|Skin', 'c|Skin']]), { relinked: new Set() })
  console.assert(two2.on.join() === '|My Mod,a|Skin,c|Skin,Solo', `what another install has stays: ${two2.on}`)
  console.assert(resolveKeys(two2, keysByName(['|My_Mod', 'c|Skin', '|Solo']), undefined, { relinked: new Set() }) === two2, 'and again changes nothing')
  setAway([])
  console.assert(movesBetween(['a|Skin', 'b|Skin'], ['c|Skin', 'd|Skin']).size === 0 && movesBetween(['a|Skin'], []).size === 0, 'two same-named moves, or a delete, are not followed')
}
