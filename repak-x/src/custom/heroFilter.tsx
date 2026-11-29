// repakxtra: the hero filter with portraits (a loadout's Add mods, the VFX Updater). Portraits are found by the hero's
// name in the live character data (get_character_data), so heroes newer than the bundled list (Daredevil, Devil
// Dinosaur) get theirs too, and a note in brackets ("Iron Fist (lin Lie)") never stops the match.
import { useEffect, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { Users } from 'lucide-react'
import CustomDropdown from '../components/CustomDropdown'
import bundled from '../data/character_data.json'
import { heroName, oldNames } from './heroAliases'
import { FALLBACK_HERO_ID, getHeroImageById, initHeroImages, useHeroImages } from '../utils/heroImages'

type Row = { id: string; name: string }
// spaces and punctuation left out too, so Nexus's "Jeff the Land Shark" finds "Jeff the Landshark"
const norm = (name: string) => heroName(name).replace(/\s*\(.*\)\s*$/, '').toLowerCase().replace(/[^a-z0-9]/g, '')
const idsOf = (rows: Row[]) => new Map(rows.filter(r => /^10\d\d$/.test(r.id)).map(r => [norm(r.name), r.id]))
let live: Map<string, string> | null = null
let pending: Promise<Map<string, string>> | null = null

/** The one hero a mod is for, from its character name ("Black Panther - Catboy" -> Black Panther), or '' for none or
 *  several. A note in brackets is not part of the name. */
export const heroOfName = (c?: string | null) => (c && !c.startsWith('Multiple') ? heroName(c.split(' - ')[0]).replace(/\s*\(.*\)$/, '').trim() : '')

const spaced = (s: string) => s.toLowerCase().replace(/&/g, ' and ').replace(/[^a-z0-9]+/g, ' ').trim()
/** The ways a title may write a hero: whole, run together ("Spiderman"), without "The", only the part before "the"
 *  ("Jeff" for Jeff the Landshark), or "Dr" for Doctor. */
const spellings = (hero: string): string[] => {
  const n = spaced(hero)
  return [...new Set([...oldNames(hero).flatMap(spellings), n, n.replace(/ /g, ''), n.replace(/^the /, ''), n.split(' the ')[0], n.replace(/^doctor /, 'dr '), ...(NICKNAMES[n] ?? [])])]
}
/** Heroes titles often name by one word (cable, 2026-10-30: "Luna" or "Snow" is a Luna Snow mod) */
const NICKNAMES: Record<string, string[]> = { 'luna snow': ['luna', 'snow'] }
/** The hero a mod's title names ("Vegeta as Iron Man" -> Iron Man), or '' for none. With two heroes and "replace" in
 *  it ("Venom replaces Hulk"), the second. */
export function heroInTitle(title: string, heroes: string[]) {
  const words = ` ${spaced(title)} `
  const found = heroes
    .map(hero => ({ hero, at: Math.min(...spellings(hero).map(s => words.indexOf(` ${s} `)).filter(i => i >= 0)) }))
    .filter(f => Number.isFinite(f.at))
    .sort((a, b) => a.at - b.at)
  return (found.length > 1 && / replac/.test(words) ? found[1] : found[0])?.hero ?? ''
}

/** A hero's portrait by name (the placeholder when there is none, or nothing with `placeholder` false); re-renders when
 *  the character data and portraits land. */
export function useHeroPortrait() {
  useHeroImages()
  const [ids, setIds] = useState(() => live ?? idsOf(bundled as Row[]))
  useEffect(() => {
    void initHeroImages() // once per window: the VFX Updater's own window has no portraits loaded otherwise
    if (live) return
    let on = true
    pending ??= invoke<Row[]>('get_character_data')
      .then(rows => (live = new Map([...idsOf(bundled as Row[]), ...idsOf(rows ?? [])])))
      .catch(() => { pending = null; return idsOf(bundled as Row[]) }) // tried again by the next one to ask
    void pending.then(m => { if (on) setIds(m) })
    return () => { on = false }
  }, [])
  return (name: string, placeholder = true) => getHeroImageById(ids.get(norm(name))) ?? (placeholder ? getHeroImageById(FALLBACK_HERO_ID) : undefined)
}

/** Every playable hero's name, A to Z (the bundled list, plus heroes the live character data adds). */
export function useHeroNames() {
  const [rows, setRows] = useState(bundled as Row[])
  useEffect(() => { invoke<Row[]>('get_character_data').then(r => { if (r?.length) setRows([...(bundled as Row[]), ...r]) }, () => undefined) }, [])
  return [...new Set(rows.filter(r => /^10\d\d$/.test(r.id) && !r.name.includes('*')).map(r => heroOfName(r.name)))].sort()
}

/** All heroes, or one: shown when the list holds two or more heroes. */
/** always: shown even with fewer than two heroes (while a list loads, so the bar does not change when it lands) */
export function HeroFilter({ heroes, value, onChange, always }: { heroes: string[]; value: string; onChange: (hero: string) => void; always?: boolean }) {
  const portrait = useHeroPortrait()
  // a picked hero stays in the list while it still filters, even once its last mod is gone, so it can be cleared
  const list = value && !heroes.includes(value) ? [...heroes, value] : heroes
  if (list.length < 2 && !value && !always) return null
  return (
    <CustomDropdown className="lp-hero" options={[{ value: '', label: 'All heroes', glyph: <Users /> }, ...list.map(h => ({ value: h, label: h, image: portrait(h) }))]}
      value={value} onChange={onChange} placeholder="All heroes" ariaLabel="Hero" />
  )
}

if (import.meta.env.DEV) {
  console.assert(heroOfName('Black Panther - Catboy') === 'Black Panther' && heroOfName('Iron Fist (lin Lie)') === 'Iron Fist', 'the hero, without the skin or a note')
  console.assert(heroOfName('Multiple Heroes (3)') === '' && heroOfName(null) === '', 'several heroes, or none: no hero')
  console.assert(norm('Iron Fist (lin Lie)') === norm('iron fist'), 'a portrait is found with or without the note')
  const cast = ['Iron Man', 'Jeff the Landshark', 'Hulk', 'Venom', 'The Punisher', 'Spider-Man', 'Doctor Strange']
  console.assert(heroInTitle('Vegeta (Dragon Ball) as Iron Man', cast) === 'Iron Man' && heroInTitle('Pochita Jeff', cast) === 'Jeff the Landshark', 'a hero in the title, a short name too')
  console.assert(heroInTitle('Venom replaces Hulk', cast) === 'Hulk' && heroInTitle('Hulk and Venom', cast) === 'Hulk', 'replace: the second')
  console.assert(heroInTitle('Big Smoke as Punisher', cast) === 'The Punisher' && heroInTitle('Spiderman Miles', cast) === 'Spider-Man' && heroInTitle('Dr. Strange cape', cast) === 'Doctor Strange', 'other spellings')
  const now = ['Bruce Banner', 'Venom', 'Iron Man', 'Jeff The Land Shark', 'Gorr The God Butcher']
  console.assert(heroInTitle('Venom replaces Hulk', now) === 'Bruce Banner' && heroInTitle('Jeff Plush', now) === 'Jeff The Land Shark' && heroInTitle('Gorr recolor', now) === 'Gorr The God Butcher' && heroInTitle('Armor recolor for Iron Man', now) === 'Iron Man', 'a renamed hero by its old name')
  console.assert(heroOfName('Hulk - Maestro') === 'Bruce Banner' && norm('Hulk') === norm('Bruce Banner'), 'an old name is the hero, and finds its portrait')
  console.assert(heroInTitle('Skip intro movies', cast) === '' && heroInTitle('Ironmanic', cast) === '', 'whole words only')
  console.assert(norm('Jeff the Land Shark') === norm('Jeff the Landshark'), "Nexus's spelling finds the game's")
}
