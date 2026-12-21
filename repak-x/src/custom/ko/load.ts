// repakxtra: a hero's KO prompt read from the installed game (xtra_ko.rs), shared by the editor and the Library's KO previews
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { type Material, readMaterial, readWidget } from './model'
import { type Images, type Scene, KO_FONT, makeScene } from './render'
import { readAsset } from './export'
import { APP_NAME } from '../edition'

export type Hero = { id: string; name: string; widget: string }
export type Loaded = { hero: Hero; scene: Scene; widgetJson: string }

export async function usmapPath(): Promise<string> {
  const s = await invoke<{ usmapPath?: string | null }>('vfx_get_settings').catch(() => ({ usmapPath: null }))
  if (s.usmapPath && await invoke<boolean>('vfx_usmap_exists', { path: s.usmapPath })) return s.usmapPath
  const r = await invoke<{ localPath?: string | null }>('vfx_check_usmap_update', { force: false }).catch(() => ({ localPath: null }))
  if (r.localPath) return r.localPath
  throw new Error(`No game mappings yet. Connect to the internet once so ${APP_NAME} can fetch them, then try again.`)
}

/** The widget names come from the containers. Resolving the converter's mappings need not hold them up. */
export function editorInputs() {
  return { mappings: usmapPath(), heroes: invoke<Hero[]>('xtra_ko_heroes', { usmapPath: null }) }
}

/** A mod's small directory tells us which stock scene to start while its colors are being read. */
export async function readOpening(path: string, inputs: ReturnType<typeof editorInputs>, current: () => boolean) {
  const { heroes, mappings } = inputs
  const hint = invoke<string | null>('xtra_ko_mod_hero', { modPath: path })
  void Promise.all([hint, heroes, mappings]).then(([id, list, u]) => {
    const hero = list.find(h => h.id === id)
    if (hero && current()) return loadHero(hero, u, () => {})
  }).catch(() => undefined) // the mod's own result below decides which prompt it changes

  const mod = mappings.then(async usmapPath => {
    if (!current()) return null
    const m = await invoke<{ hero: string; widgetJson: string; ownParts: boolean } | null>('xtra_ko_mod', { usmapPath, modPath: path, colorsOnly: true })
    if (!m) throw new Error('It is not a KO prompt mod (one KO prompt, maybe with its textures, and nothing else).')
    return { ...m, roles: readWidget(await readAsset(m.widgetJson)).roles }
  })
  const [m, list] = await Promise.all([mod, heroes])
  if (!m || !current()) return null
  const hero = list.find(h => h.id === m.hero)
  if (!hero) throw new Error(`Your game has no KO prompt for hero ${m.hero}.`)
  return { heroId: hero.id, roles: m.roles, ownParts: m.ownParts }
}

const cache = new Map<string, Promise<Loaded>>() // heroes opened this session, by hero and USMAP, shared while they load
export const heroCached = (hero: Hero, usmap: string) => cache.has(`${hero.id}|${usmap}`)
/** Drops a hero's cached load (the game updated under it): the next loadHero reads the game again. */
export const forgetHero = (id: string) => { for (const k of cache.keys()) if (k.startsWith(`${id}|`)) cache.delete(k) }

/** Where a load is: the backend's three slow steps (xtra_ko.rs ko-progress), then the textures read here, counted. */
export type Progress = { step: 1 | 2 | 3 | 4; at: number; done?: number; total?: number }

/** Reads material JSONs and texture PNGs (package path, file) into the maps, over what they hold. */
export async function readFiles(r: { materials: [string, string][]; textures: [string, string][] }, materials: Map<string, Material>, images: Images, tick = () => {}) {
  const m = r.materials.map(async ([path, file]) => { materials.set(path, readMaterial(await readAsset(file))); tick() })
  const t = r.textures.map(async ([path, file]) => {
    const bytes = await invoke<ArrayBuffer>('xtra_ko_file', { path: file }).catch(() => null)
    const image = bytes && await createImageBitmap(new Blob([bytes], { type: 'image/png' })).catch(() => null)
    if (image) images.set(path, image)
    tick()
  })
  await Promise.all([...m, ...t])
}

/** A hero's prompt, read once per session. A second caller while it loads waits on the same read (no progress for it). */
export function loadHero(hero: Hero, usmap: string, onProgress: (p: Progress) => void): Promise<Loaded> {
  const key = `${hero.id}|${usmap}`
  let p = cache.get(key)
  if (!p) {
    p = read(hero, usmap, onProgress)
    cache.set(key, p)
    p.catch(() => { if (cache.get(key) === p) cache.delete(key) }) // a failed read is tried again next time
  }
  return p
}

async function read(hero: Hero, usmap: string, onProgress: (p: Progress) => void): Promise<Loaded> {
  const font = document.fonts.load(`50px "${KO_FONT}"`).catch(() => undefined) // layout needs the font, file reads do not
  const stop = await listen<number>('ko-progress', e => onProgress({ step: e.payload as 1 | 2 | 3, at: Date.now() }))
  const r = await invoke<{ widgetJson: string; materials: [string, string][]; textures: [string, string][] }>('xtra_ko_load', { usmapPath: usmap, widget: hero.widget })
    .finally(stop)
  let done = 0
  const total = r.textures.length + r.materials.length + 1
  const tick = () => onProgress({ step: 4, at: Date.now(), done: ++done, total })
  onProgress({ step: 4, at: Date.now(), done, total })
  const materials = new Map<string, Material>(), images: Images = new Map()
  const widget = readAsset(r.widgetJson).then(a => { tick(); return readWidget(a) })
  const [w] = await Promise.all([widget, readFiles(r, materials, images, tick), font])
  return { hero, scene: makeScene(w, materials, images), widgetJson: r.widgetJson }
}
