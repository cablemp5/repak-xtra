// repakxtra: a KO-only mod's Library preview, rendered here instead of by the kit; only mods changing nothing but one KO widget qualify
import { invoke } from '@tauri-apps/api/core'
import { readWidget } from './model'
import { makeScene } from './render'
import { recordClip } from './record'
import { encoderSupported } from './encodeClip'
import { readAsset } from './export'
import { type Hero, loadHero, readFiles, usmapPath } from './load'

const SIZE = { w: 640, h: 904 } // the kit's preview size (640 by 905), even for the encoder

let heroes: Promise<Hero[]> | null = null
// The clip format each saved preview was made with: an older one is recorded again even when the mod did not change
const VERSIONS = 'repakxtra.koPreviewVersion', CLIP = 4 // 2: encoded offline at 60 fps (record.ts), 3: draws another hero's sheets the widget uses, 4: colors in the range players decode
const versions = (): Record<string, number> => { try { return JSON.parse(localStorage.getItem(VERSIONS) || '{}') } catch { return {} } }

/** reads what a KO mod's clip needs, so the next mod can read while this one records: false when the kit should render it,
 * 'kept' when the saved one is newer and not forced, else the recording (throws on a failed KO render) */
export async function prepareKo(modPath: string, key: string, onKo: () => void, force: boolean): Promise<false | 'kept' | (() => Promise<'made'>)> {
  if (!await invoke<boolean>('xtra_ko_is_mod', { modPath })) return false
  if (!force && versions()[key] === CLIP && await invoke<boolean>('xtra_ko_preview_fresh', { modPath, key })) return 'kept'
  void encoderSupported(SIZE)
  const usmap = await usmapPath()
  // the hero list is read beside the mod, not after it
  const list = heroes ??= invoke<Hero[]>('xtra_ko_heroes', { usmapPath: usmap }).catch(e => { heroes = null; throw e })
  list.catch(() => undefined) // awaited below, unless the mod's read fails first
  // its hero from the file list alone: the game's prompt loads while the mod is read (loadHero shares that read below)
  void invoke<string | null>('xtra_ko_mod_hero', { modPath }).then(async id => {
    const h = (await list).find(x => x.id === id)
    if (h) await loadHero(h, usmap, () => undefined)
  }).catch(() => undefined)
  const m = await invoke<{ hero: string; widgetJson: string; materials: [string, string][]; textures: [string, string][]; game: string[] } | null>('xtra_ko_mod', { usmapPath: usmap, modPath })
  if (!m) throw new Error('This KO prompt mod could not be read.')
  const hero = (await list).find(h => h.id === m.hero)
  if (!hero) return false
  onKo()
  const game = await loadHero(hero, usmap, () => undefined)
  // the mod's widget (its colors and timing) with its own textures and materials over the game's
  const materials = new Map(game.scene.materials), images = new Map(game.scene.images)
  // the game's own packages the hero's read already holds are the same files
  const held = new Set(m.game)
  await readFiles({ materials: m.materials.filter(([p]) => !held.has(p) || !materials.has(p)), textures: m.textures.filter(([p]) => !held.has(p) || !images.has(p)) }, materials, images)
  const scene = makeScene(readWidget(await readAsset(m.widgetJson)), materials, images)
  return async () => {
    const clip = await recordClip(scene, SIZE, 4, new Map())
    if (!clip) throw new Error('This WebView cannot record video.')
    await invoke('xtra_ko_save_preview', new Uint8Array(await clip.arrayBuffer()), { headers: { key: encodeURIComponent(key) } })
    try { localStorage.setItem(VERSIONS, JSON.stringify({ ...versions(), [key]: CLIP })) } catch { /* recorded again next time */ }
    return 'made'
  }
}
