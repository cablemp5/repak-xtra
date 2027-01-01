// repakxtra: a KO-only mod's Library preview, rendered here instead of by the kit; only mods changing nothing but one KO widget qualify
import { invoke } from '@tauri-apps/api/core'
import { readWidget } from './model'
import { type Scene, makeScene } from './render'
import { recordClip } from './record'
import { encoderSupported } from './encodeClip'
import { readAsset } from './export'
import { readOwn } from './nativeRead'
import { gpuDevice } from '../viewer3d/gpuWarm'
import { type Hero, loadHero, readFiles, usmapPath } from './load'

const SIZE = { w: 640, h: 904 } // the kit's preview size (640 by 905), even for the encoder

let heroes: Promise<Hero[]> | null = null
// The clip format each saved preview was made with: an older one is recorded again even when the mod did not change
const VERSIONS = 'repakxtra.koPreviewVersion', CLIP = 4 // 2: encoded offline at 60 fps (record.ts), 3: draws another hero's sheets the widget uses, 4: colors in the range players decode
// and, after a |, the mod's files it was made from: mods of one name in two folders share the clip's name
const versions = (): Record<string, number | string> => { try { return JSON.parse(localStorage.getItem(VERSIONS) || '{}') } catch { return {} } }

type Clip = { source: string | null; saved: boolean; newer: boolean }
const madeFrom = (source: string | null) => source === null ? CLIP : `${CLIP}|${source}`
/** Whether the saved clip is of this mod as it is now. One saved before its files were kept with it goes by their times. */
const keeps = (was: number | string | undefined, now: Clip) => (now.source !== null && now.saved && was === madeFrom(now.source)) || (was === CLIP && now.newer)

/** reads what a KO mod's clip needs, so the next mod can read while this one records: false when the kit should render it,
 * 'kept' when the saved one is newer and not forced, else the recording (throws on a failed KO render) */
export async function prepareKo(modPath: string, key: string, onKo: () => void, force: boolean): Promise<false | 'kept' | (() => Promise<'made'>)> {
  if (!await invoke<boolean>('xtra_ko_is_mod', { modPath })) return false
  const now = await invoke<Clip>('xtra_ko_preview_fresh', { modPath, key }) // before the mod is read: one replaced meanwhile is recorded again
  if (!force && keeps(versions()[key], now)) return 'kept'
  void encoderSupported(SIZE)
  void gpuDevice()
  const own = await readOwn(modPath)
  if (own) {
    onKo()
    const record = recorder(own, key, now.source)
    return () => record().finally(() => own.images.forEach(i => { if (i instanceof ImageBitmap) i.close() })) // this scene is no one else's
  }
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
  return recorder(scene, key, now.source)
}

function recorder(scene: Scene, key: string, source: string | null) {
  return async () => {
    const clip = await recordClip(scene, SIZE, 4, new Map())
    if (!clip) throw new Error('This WebView cannot record video.')
    await invoke('xtra_ko_save_preview', new Uint8Array(await clip.arrayBuffer()), { headers: { key: encodeURIComponent(key) } })
    try { localStorage.setItem(VERSIONS, JSON.stringify({ ...versions(), [key]: madeFrom(source) })) } catch { /* recorded again next time */ }
    return 'made' as const
  }
}

if (import.meta.env.DEV) {
  const a = { source: '1:2', saved: true, newer: true }, b = { ...a, source: '1:3' }
  console.assert(keeps(madeFrom(a.source), a) && !keeps(madeFrom(a.source), b), 'KO preview: another mod of the same name never keeps the first one\'s clip')
  console.assert(!keeps(madeFrom(a.source), { ...a, saved: false }) && !keeps(3, a) && !keeps(undefined, a), 'KO preview: a clip that is gone or of an older format is recorded again')
  console.assert(keeps(CLIP, a) && !keeps(CLIP, { ...a, newer: false }) && !keeps(CLIP, { source: null, saved: true, newer: false }), 'KO preview: a clip saved before goes by its time')
}
