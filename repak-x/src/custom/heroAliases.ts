// repakxtra: heroes whose shown name changed (Hulk is Bruce Banner). One map for both sides, data/hero_aliases.json
// (xtra_heroes.rs reads it too): old names keep matching in saved rules, collections, titles, and searches.
import aliases from '../data/hero_aliases.json'

const key = (name: string) => name.trim().toLowerCase()
const byOld = new Map(aliases.flatMap(a => a.old.map(o => [key(o), a.name] as const)))
// "Armor**" (a placeholder the hero list had) is no name anyone types
const oldOf = new Map(aliases.map(a => [key(a.name), a.old.filter(o => !o.includes('*'))]))

/** A hero's name today, from any name it had ("Hulk", "Hulk - Maestro"). Any other text comes back as it is. Pure. */
export const heroName = (name: string) => {
  const [hero, ...skin] = name.split(' - ')
  const now = byOld.get(key(hero))
  return now ? [now, ...skin].join(' - ') : name
}
/** The names a hero had before, or none. Pure. */
export const oldNames = (name: string): string[] => oldOf.get(key(name)) ?? []
/** Every name a hero was shown by, the newest last (a placeholder too): what a build may have saved it under. Pure. */
export const everyName = (name: string): string[] => [...(aliases.find(a => key(a.name) === key(name))?.old ?? []), name]
/** The name saved data holds for a hero: the one builds from before the rename know, so they read it too. Pure. */
export const savedName = (name: string) => oldNames(name)[0]?.replace(/\s*\([^)]*\)$/, '') ?? name
/** Whether a hero (or "Hero - Skin") matches a lowercase search, by any name it had. Pure. */
export const heroMatches = (name: string, needle: string) => {
  const now = heroName(name), [hero, ...skin] = now.split(' - ')
  return [now, name, ...oldNames(hero).map(o => [o, ...skin].join(' - '))].some(n => n.toLowerCase().includes(needle))
}

if (import.meta.env?.DEV) {
  for (const [old, now] of [['Hulk', 'Bruce Banner'], ['Punisher', 'The Punisher'], ['Jeff the Landshark', 'Jeff The Land Shark'], ['Iron Fist (lin Lie)', 'Iron Fist'], ['Gorr', 'Gorr The God Butcher']]) {
    console.assert(heroName(old) === now && heroName(old.toUpperCase()) === now && heroName(now) === now, `${old} reads as ${now}`)
    console.assert(heroName(`${old} - Default`) === `${now} - Default`, `${old}'s skins too`)
    console.assert(heroName(savedName(now)) === now, `${now} saved and read back`)
    console.assert(heroMatches(now, old.toLowerCase().slice(0, 4)) && heroMatches(`${now} - Default`, now.toLowerCase()), `a search finds ${now} by both names`)
  }
  console.assert(savedName('Bruce Banner') === 'Hulk' && savedName('Iron Fist') === 'Iron Fist' && savedName('Black Panther') === 'Black Panther', 'saved as builds from before the rename write it')
  console.assert(heroName('Hulkbuster') === 'Hulkbuster' && heroName('') === '' && !heroMatches('Black Panther', 'hulk'), 'other names stay')
  console.assert(!heroMatches('Gorr The God Butcher', 'armor') && heroName('Armor**') === 'Gorr The God Butcher', 'a placeholder is the hero, but no name to search by')
  console.assert(everyName('Iron Fist').join() === 'Iron Fist (lin Lie),Iron Fist' && everyName('Gorr The God Butcher').includes('Armor**') && everyName('Thor').join() === 'Thor', 'every name a fold may be saved under')
  console.assert(heroMatches('Jeff The Land Shark', 'landshark'), 'an old spelling finds it')
}
