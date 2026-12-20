import characters from '../data/character_data.json'
import { canonKey, memberKey } from './loadoutIdentity'
import { heroName } from './heroAliases'
const shownNames = new Map(characters.map(c => [c.skinid, `${c.name} - ${c.skin_name}`]))
const skinNames = new Map([...shownNames].map(([id, name]) => [id, name.toLowerCase()]))
const skinIds = new Map<string, string | null>()
for (const [id, name] of skinNames) skinIds.set(name, skinIds.has(name) && skinIds.get(name) !== id ? null : id)
/** "Black Panther - Default", as the game names it (a name-only skin gets each word capitalized) */
export const skinLabel = (id: string) => shownNames.get(id) ?? id.replace(/^name:/, '').replace(/(^|[\s-])(\p{L})/gu, (_, sep: string, ch: string) => sep + ch.toUpperCase())

export type SkinDetails = { character_name?: string | null; skin_name?: string | null; files?: string[]; files_partial?: boolean; category?: string | null; additional_categories?: string[]; mod_type?: string }

/** A known skin label is a fallback for details without an asset listing, never a guess that a bare hero means Default. */
export function skinLook(d: SkinDetails) {
  const [hero, ...parts] = heroName(d.character_name ?? '').split(' - ')
  const skin = d.skin_name?.trim() || parts.join(' - ').trim()
  return hero && skin && !hero.startsWith('Multiple') ? `${hero.trim()} - ${skin}`.toLowerCase() : null
}

/** Compare every exact skin directory, including material/VFX mods and multi-skin bundles. Filenames never identify a skin. */
export function skinLooks(d: SkinDetails) {
  const skins = new Set<string>()
  let motionOnly = false // files in a skin's folder, but only its animations or sounds: they never change its look
  for (const file of d.files ?? []) {
    const match = file.replaceAll('\\', '/').match(/(?:^|\/)(?:characters|hero_st|hero)\/(\d{4})\/(\d{7})\/(?:([^/]+)\/)?/i)
    if (!match || !match[2].startsWith(match[1])) continue
    if (match[3] && /^(animations?|anims?|cues)$/i.test(match[3])) { motionOnly = true; continue }
    skins.add(match[2])
  }
  const label = skinLook(d)
  if (!skins.size && !motionOnly && label) {
    const id = skinIds.get(label)
    if (id) skins.add(id)
    else if (id === undefined) skins.add(`name:${label}`)
  }
  return skins
}

export function outfitHint(details: (SkinDetails | undefined)[]) {
  const looks = new Set<string>()
  for (const d of details) {
    if (!d || d.files_partial) return
    for (const id of skinLooks(d)) looks.add(id)
  }
  if (looks.size !== 1) return
  const [id] = looks
  const outfit = id && shownNames.get(id)
  if (!outfit) return
  const [hero, ...skin] = outfit.split(' - ')
  return `In Marvel Rivals, equip the ${skin.join(' - ')} outfit for ${hero}.`
}

export function looksOf(mods: { path: string; enabled?: boolean }[], details: Record<string, SkinDetails | undefined>, loadout: { on: string[] }) {
  const on = new Set(loadout.on.map(canonKey))
  const skins = new Set<string>()
  for (const mod of mods) {
    const d = details[mod.path]
    if (mod.enabled && on.has(memberKey(mod.path)) && d) for (const skin of skinLooks(d)) skins.add(skin)
  }
  return skins
}

if (import.meta.env.DEV) {
  const mesh = { character_name: 'Black Panther', files: ['Marvel/Content/Marvel/Characters/1026/1026300/Meshes/SK_panther.uasset'], category: 'Mesh' }
  const material = { character_name: 'Black Panther', files: ['../../../Marvel/Content/Marvel/characters/1026/1026300/Materials/MI_suit.uasset'], category: 'Material' }
  const other = { files: ['Marvel\\Characters\\1026\\1026001\\Textures\\T_suit.uasset'] }
  console.assert(outfitHint([other]) === 'In Marvel Rivals, equip the Default outfit for Black Panther.', 'known outfit on a single skin')
  console.assert(!outfitHint([mesh, other]) && !outfitHint([{ character_name: 'Black Panther' }]) && !outfitHint([{ ...other, files_partial: true }]), 'no outfit guess for a bundle, hero alone, or partial scan')
  const overlap = (a: SkinDetails, b: SkinDetails) => [...skinLooks(a)].some(s => skinLooks(b).has(s))
  console.assert(overlap(mesh, material), 'same skin conflicts even with bare hero labels and material category')
  console.assert(!overlap(mesh, other), 'different skins of the same hero do not conflict')
  console.assert(overlap(other, { character_name: 'Black Panther - Default' }), 'explicit Default metadata agrees with real asset paths')
  console.assert(!skinLooks({ character_name: 'Black Panther', files: ['Marvel/Characters/1026/Shared/T_1026300.uasset'] }).size, 'shared paths and filenames never invent a skin')
  console.assert(skinLooks({ files: [...mesh.files, ...other.files] }).size === 2, 'a bundle keeps all targeted skins')
  console.assert(skinLook({ character_name: 'Black Panther' }) === null, 'bare hero names are not Default')
  const dance = { character_name: 'Black Panther - Default', files: ['Marvel/Content/Marvel/Characters/1026/1026001/Animations/Emote/A_dance.uasset'] }
  console.assert(!overlap(dance, other), 'an animation mod never clashes with a look mod of the same skin')
  console.assert(skinLabel('name:black panther - default') === 'Black Panther - Default', 'name-only skins read capitalized')
  const a = { path: 'C:/Game/~mods/A.bak_repak', enabled: true }, b = { path: 'C:/Game/~mods/B.pak', enabled: true }
  const details = { [a.path]: mesh, [b.path]: material }
  const first = { on: [memberKey(a.path)] }, second = { on: [memberKey(b.path)] }
  console.assert([...looksOf([a, b], details, first)].some(s => looksOf([a, b], details, second).has(s)), 'real loadout membership and renamed disabled paths retain the same-skin warning')
  console.assert(!looksOf([{ ...a, enabled: false }, b], details, first).size, 'failed or disabled mods do not claim an active conflict')
}
