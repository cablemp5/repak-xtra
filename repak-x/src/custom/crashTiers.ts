// repakxtra: how close a mod is to a crash (xtra_crash.rs xtra_crash_tiers): it holds the crashed asset, changes the same
// hero's same skin, or the same hero. The Crash suspects dialog adds two of its own for a crash that names no file: the
// scan flagged the mod (Needs update, May crash), or it changed since the launch before the crash. The pure rules the
// Crash suspects dialog and the setup report share.

export type Tier = 'asset' | 'flagged' | 'changed' | 'skin' | 'hero'
/** `hero`: the hero the crash points at, as the backend resolved it (the asset's folders first, then the crash's id) */
export type Tiered = { path: string; tier: Tier; other_skin?: boolean; hero?: string }

const RANK: Record<Tier, number> = { asset: 0, flagged: 1, changed: 2, skin: 3, hero: 4 }
const TIERS = Object.keys(RANK) as Tier[]
/** Closest first: asset, flagged, changed, skin, then hero, keeping the given order within a tier. */
export const ordered = <T extends { tier: Tier }>(rows: T[]): T[] => [...rows].sort((a, b) => RANK[a.tier] - RANK[b.tier])

/** The heading over a group of suspects (one per tier, closest first). `hero` is the hero's name when known,
 *  `otherSkin` when the crash names a skin. Pure. */
export function reasonFor(tier: Tier, hero?: string, otherSkin = false): string {
  if (tier === 'asset') return 'Has the crashed file'
  if (tier === 'flagged') return 'Flagged by the scan'
  if (tier === 'changed') return 'Changed before this crash'
  if (tier === 'skin') return hero ? `Same ${hero} skin` : 'Same skin'
  return `${hero ?? 'Same hero'}${otherSkin ? ', other skins' : ''}`
}

/** Suspects in groups of one heading each, in the order given (closest first). Pure. */
export function grouped<T extends { reason: string }>(rows: T[]): { title: string; rows: T[] }[] {
  const out: { title: string; rows: T[] }[] = []
  for (const r of rows) {
    const g = out.find(x => x.title === r.reason)
    if (g) g.rows.push(r); else out.push({ title: r.reason, rows: [r] })
  }
  return out
}

/** Rows checked when the dialog opens: the closest tier that matched. A mod holding the crashed asset is the proven
 *  cause, so then only those (a default skin's folder is shared by many emote and swap mods: on a real crash the skin
 *  tier held 9 of 23 mods that were on). Else the flagged rows, the changed ones, the skin rows, then the hero rows. */
export function prechecked<T extends { tier: Tier }>(rows: T[]): T[] {
  for (const tier of TIERS) {
    const these = rows.filter(r => r.tier === tier)
    if (these.length) return these
  }
  return []
}

/** Each mod once, at its closest tier, closest first. Pure. */
export function best<T extends { tier: Tier; mod: { path: string } }>(rows: T[]): T[] {
  const seen = new Set<string>()
  return ordered(rows).filter(r => !seen.has(r.mod.path) && Boolean(seen.add(r.mod.path)))
}

/** The newest crash's report facts the dialog reads (xtra_crash.rs NewestCrash). */
export type CrashFacts = { oom?: boolean; faulting_module?: string | null; faulting_class?: string | null; stack?: string[]; third_party?: string[] }
/** Where the crash happened when that is not the game's own code: the graphics driver, Windows, another program loaded
 *  into the game, or out of memory. `notMods`: the graphics driver, another program, or out of memory (only a mod holding
 *  the crashed file stays pre-checked). Windows is not one: its frames (memcpy, a raised error) are often the game's own
 *  call going wrong. Null when it was the game's code or not known. Pure. */
export function crashPlace(c: CrashFacts | null | undefined): { text: string; notMods: boolean } | null {
  const at = crashPlaceText(c)
  return at && { text: at.text, notMods: at.top }
}
function crashPlaceText(c: CrashFacts | null | undefined): { text: string; top: boolean } | null {
  if (!c) return null
  const top = (text: string) => ({ text, top: true })
  if (c.oom) return top('The game ran out of memory. Mods are less likely the cause, unless they add very large textures or models.')
  const mod = c.faulting_module ?? 'a module'
  if (c.faulting_class === 'GPU driver') return top(`The crash was in the graphics driver (${mod}). Mods are less likely the cause. Updating the driver often fixes this.`)
  if (c.faulting_class === 'Windows') return { text: `The crash was inside Windows (${mod}), where the game called it. A mod can still be behind it.`, top: false }
  // a program loaded into the game (an overlay, a recorder, a mod loader): its own list leaves out what the app installs
  // the stack names a module by its stem, the list by its file name
  const stem = (n: string) => n.toLowerCase().replace(/\.(dll|asi|exe)$/, '')
  const other = (c.third_party ?? []).map(stem)
  if (c.faulting_class === 'third-party' && other.includes(stem(mod))) return top(`The crash was in ${mod}, which is not part of the game (an overlay, a recorder, or another program). Mods are less likely the cause.`)
  const inStack = (c.stack ?? []).map(f => f.split(' + ')[0]).find(m => other.includes(stem(m)))
  return inStack ? { text: `${inStack}, which is not part of the game, was running in the crash. Closing that program is a quick test.`, top: false } : null
}

/** More changed mods than this, such as a loadout switch, are listed but not pre-checked: a batch is no one suspect. */
const MAX_CHANGED_PICKS = 3
/** The rows checked when Crash suspects opens: the closest tier (prechecked), but not a big batch of changes, not hero
 *  matches when the hero came only from the game's log (`heroNamed` false: the crash report did not name it), and after
 *  a crash outside the game's code (`notMods`) only a mod that holds the crashed file. Pure. */
export function picks<T extends { tier: Tier }>(rows: T[], heroNamed: boolean, notMods = false): T[] {
  if (notMods) return rows.filter(r => r.tier === 'asset')
  const top = prechecked(rows)
  const tier = top[0]?.tier
  return (tier === 'changed' && top.length > MAX_CHANGED_PICKS) || (tier === 'hero' && !heroNamed) ? [] : top
}

/** The setup report's lines for the newest crash. `tiers` undefined: the check failed. */
export function tierLines(tiers: Tiered[] | undefined, name: (path: string) => string): string[] {
  if (!tiers) return ['mods holding that asset: could not check']
  const of = (t: Tier) => tiers.filter(x => x.tier === t).map(x => name(x.path))
  const asset = of('asset')
  return [
    asset.length ? `mods holding that asset: ${asset.join(', ')}` : 'no mod that is on holds that asset',
    ...(of('skin').length ? [`mods for that skin: ${of('skin').join(', ')}`] : []),
    ...(of('hero').length ? [`mods for that hero: ${of('hero').join(', ')}`] : []),
  ]
}

if (import.meta.env.DEV) {
  console.assert(reasonFor('asset', 'Black Panther') === 'Has the crashed file', 'asset heading')
  console.assert(reasonFor('skin', 'Black Panther') === 'Same Black Panther skin', 'skin heading')
  console.assert(reasonFor('hero', 'Black Panther', true) === 'Black Panther, other skins', 'hero heading')
  console.assert(reasonFor('hero', 'Black Panther') === 'Black Panther', 'hero heading when the crash names no skin')
  console.assert(reasonFor('hero', undefined, true) === 'Same hero, other skins', 'hero heading without a name')
  const g = grouped([{ reason: 'A', n: 1 }, { reason: 'A', n: 2 }, { reason: 'B', n: 3 }])
  console.assert(g.map(x => `${x.title}:${x.rows.map(r => r.n).join('')}`).join() === 'A:12,B:3', 'groups keep the order', g)
  const mixed: Tiered[] = [{ path: 'h1', tier: 'hero' }, { path: 's', tier: 'skin' }, { path: 'a', tier: 'asset' }, { path: 'h2', tier: 'hero' }]
  console.assert(ordered(mixed).map(r => r.path).join() === 'a,s,h1,h2', 'asset, then skin, then hero, same order within a tier', ordered(mixed))
  const rows: Tiered[] = [{ path: 'a', tier: 'asset' }, { path: 's', tier: 'skin' }, { path: 'h', tier: 'hero' }]
  console.assert(prechecked(rows).map(r => r.path).join() === 'a', 'an asset row: only asset rows are checked')
  console.assert(prechecked(rows.filter(r => r.tier !== 'asset')).map(r => r.path).join() === 's', 'no asset row: the skin rows')
  console.assert(prechecked(rows.filter(r => r.tier === 'hero')).map(r => r.path).join() === 'h', 'hero rows alone: checked')
  console.assert(prechecked([]).length === 0, 'nothing to check')
  console.assert(prechecked([{ tier: 'hero', n: 1 }, { tier: 'changed', n: 2 }, { tier: 'flagged', n: 3 }]).map(r => r.n).join() === '3', 'flagged rows before changed and hero rows')
  const m = (path: string, tier: Tier) => ({ mod: { path }, tier })
  const c = (n: number, tier: Tier) => Array.from({ length: n }, (_, i) => m(`${tier}${i}`, tier))
  console.assert(picks(c(3, 'changed'), true).length === 3 && picks(c(4, 'changed'), true).length === 0, 'a few changed mods are checked, a batch is not')
  console.assert(picks(c(2, 'hero'), false).length === 0 && picks(c(2, 'hero'), true).length === 2, "the log's hero alone checks nothing")
  console.assert(picks([...c(1, 'asset'), ...c(2, 'flagged')], true, true).map(r => r.tier).join() === 'asset' && picks(c(2, 'flagged'), true, true).length === 0, 'outside the game only the crashed file holder')
  console.assert(!crashPlace({ faulting_class: 'Windows', faulting_module: 'VCRUNTIME140' })!.notMods, 'a Windows frame keeps the pre-checks')
  console.assert(best([m('a', 'hero'), m('b', 'changed'), m('a', 'flagged')]).map(r => `${r.mod.path}:${r.tier}`).join() === 'a:flagged,b:changed', 'each mod once, at its closest tier')
  const inStack = crashPlace({ faulting_class: 'game', stack: ['Marvel-Win64-Shipping + 1 (game)', 'gameoverlayrenderer64 + 2 (third-party)'], third_party: ['GameOverlayRenderer64.dll'] })
  console.assert(crashPlace({ faulting_class: 'GPU driver', faulting_module: 'nvwgf2umx.dll' })!.text.includes('graphics driver (nvwgf2umx.dll)'), 'a driver crash says so')
  console.assert(inStack!.text.startsWith('gameoverlayrenderer64, which') && !inStack!.notMods, 'another program further down the stack is named, and the mods stay pre-checked')
  console.assert(crashPlace({ faulting_class: 'third-party', faulting_module: 'x.dll', third_party: [] }) === null, 'a module the app installs is not called another program')
  console.assert(crashPlace({ faulting_class: 'game' }) === null && crashPlace(null) === null, "the game's own code: no line")
  console.assert(crashPlace({ oom: true, faulting_class: 'game' })!.text.startsWith('The game ran out of memory') && crashPlace({ oom: true })!.notMods, 'out of memory first')
  console.assert(tierLines(rows, p => p.toUpperCase()).join('|') === 'mods holding that asset: A|mods for that skin: S|mods for that hero: H', 'all three report lines', tierLines(rows, p => p))
  console.assert(tierLines([{ path: 'h', tier: 'hero' }], p => p).join('|') === 'no mod that is on holds that asset|mods for that hero: h', 'no asset, no skin line')
  console.assert(tierLines(undefined, p => p)[0] === 'mods holding that asset: could not check', 'a failed check says so')
}
