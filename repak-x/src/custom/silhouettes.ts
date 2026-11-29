// repakxtra: the default shape of each hero (covers/silhouettes/<hero id>.webp), drawn where a picture is still coming:
// the install card's cover tile, and a loadout card while its preview renders.
import bundledHeroes from '../data/character_data.json'
import { modKey } from './loadoutStore'
import { canonKey } from './loadoutIdentity'
import { heroName } from './heroAliases'

const SILHOUETTES = import.meta.glob<string>('./covers/silhouettes/*.webp', { eager: true, query: '?url', import: 'default' })
/** A hero's name as shown: the classifier says "Iron Fist (lin Lie)" (the game's own name in brackets) where the hero list says "Iron Fist" */
export const heroLabel = (name: string) => name.replace(/\s*\([^)]*\)\s*$/, '').trim()
// Names compare without a bracketed part or case
const norm = (name: string) => heroLabel(heroName(name)).toLowerCase()
const idOf = new Map((bundledHeroes as { name: string; id: string }[]).map(h => [norm(h.name), h.id]))

/** The silhouette for a hero id ("1055"), or undefined: for heroes newer than the bundled hero list (Daredevil). */
const silhouetteById = (id?: string | null) => (id ? SILHOUETTES[`./covers/silhouettes/${id}.webp`] : undefined)

/** The silhouette for a hero by name ("Black Panther", "Iron Fist (lin Lie)"), or undefined. A list of heroes newer than
 *  the bundled one (the app's character data) finds the ones it lacks. */
export const silhouetteOf = (hero?: string | null, heroes?: { name: string; id: string }[]) =>
  hero ? silhouetteById(idOf.get(norm(hero)) ?? heroes?.find(h => norm(h.name) === norm(hero))?.id) : undefined

/** A loadout's hero: the most common one among its mods ("Hero - Skin" counts as the hero), or undefined. The mod list's
 *  own character name stands in until the details load (a mod installed a moment ago has none yet). */
export function loadoutHero(on: string[], mods: { path: string; character_name?: string | null }[], details?: Record<string, { character_name?: string | null } | undefined>) {
  const want = new Set(on.map(canonKey))
  const counts = new Map<string, number>()
  for (const m of mods) {
    const name = want.has(modKey(m.path)) ? (details?.[m.path]?.character_name || m.character_name)?.split(' - ')[0] : undefined
    if (name && !name.startsWith('Multiple')) counts.set(heroName(name), (counts.get(heroName(name)) ?? 0) + 1)
  }
  return [...counts].sort((a, b) => b[1] - a[1])[0]?.[0]
}
