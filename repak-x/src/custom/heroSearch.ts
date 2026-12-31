// repakxtra: the Library search finds a mod by its hero too, from the details its row already has
import { detectHeroes } from '../utils/heroes'
import { heroName, oldNames } from './heroAliases'
import { directMatch } from './smartSearch'

type Details = { character_name?: string; mod_type?: string; files?: string[] }

/** Every name a mod's heroes go by, each with the skin when it is known ("Black Panther - Catboy", "Hulk - Maestro"). Pure. */
export const heroTexts = (d?: Details): string[] => {
  const heroes = !d ? [] : d.mod_type?.startsWith('Multiple Heroes') ? detectHeroes(d.files ?? []) : d.character_name ? [d.character_name] : []
  return heroes.flatMap(h => {
    const now = heroName(h), [hero = now, ...skin] = now.split(' - ')
    return [now, ...oldNames(hero).map(o => [o, ...skin].join(' - '))]
  })
}

/** What a search reads for one mod, made once per mod. `phrases` are read alone, `joined` with the mod's name before each hero. */
export type SearchTexts = { phrases: string[]; joined: string[] }
export const searchTexts = (name: string, heroes: string[]): SearchTexts => ({ phrases: [name, ...heroes], joined: heroes.length ? heroes.map(h => `${name} ${h}`) : [name] })

/** Whether a search finds the mod by its name, a hero, or words of both. Two heroes never make one match, nor does Exact match join a name and a hero. Pure. */
export const matchesTexts = (t: SearchTexts, query: string, exact: boolean) => (exact ? t.phrases : t.joined).some(x => directMatch(x, query, exact))

if (import.meta.env.DEV) {
  const finds = (name: string, d: Details | undefined, q: string, exact = false) => matchesTexts(searchTexts(name, heroTexts(d)), q, exact)
  const of = (character_name: string): Details => ({ character_name, mod_type: `${character_name} - Mesh` })
  for (const [hero = '', ...typed] of [['Black Panther - Catboy', 'panther', 'PANTHER', 'black pan', 'blackpanther', 'catboy'], ['Luna Snow', 'luna', 'Snow'], ['Star-Lord', 'star lord', 'starlord', 'star-lord'],
    ['Jeff The Land Shark', 'jeff', 'landshark'], ['Cloak & Dagger', 'cloak', 'dagger', 'cloak dagger'], ['Bruce Banner - Maestro', 'hulk', 'banner', 'hulk maestro'], ['Hulk', 'banner']])
    for (const q of typed) console.assert(finds('Neon Recolor', of(hero), q), `"${q}" finds a mod of ${hero}`)
  console.assert(!finds('Neon Recolor', of('Luna Snow'), 'panther') && !finds('Neon Recolor', undefined, 'luna'), 'another hero, or details not read yet, is no match')
  console.assert(finds('Purple VFX', of('Black Panther'), 'purple panther') && !finds('Purple VFX', of('Black Panther'), 'green panther'), 'words of the name and the hero together')
  console.assert(finds('Purple VFX', of('Black Panther'), 'black panther', true) && finds('Purple VFX', of('Black Panther'), 'purple vfx', true) && !finds('Purple VFX', of('Black Panther'), 'vfx black', true), 'Exact match reads the name and the hero apart')
  const pair: Details = { mod_type: 'Multiple Heroes (2) - Audio', files: ['Marvel/Characters/1026/a.uasset', 'Marvel/Characters/1031/b.uasset'] }
  console.assert(finds('Lobby', pair, 'panther') && finds('Lobby', pair, 'luna') && !finds('Lobby', pair, 'luna panther'), 'a mod with several heroes is found by each')
  console.assert(!finds('Lobby', pair, 'multiple'), 'the count of heroes is no hero')
}
