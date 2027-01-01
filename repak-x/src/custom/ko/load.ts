// repakxtra: a hero's KO prompt read from the installed game (xtra_ko.rs), shared by the editor and the Library's KO previews
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { type Material, readMaterial, readWidget } from './model'
import { type Images, type Scene, KO_FONT, makeScene } from './render'
import { readAsset } from './export'
import { APP_NAME } from '../edition'
import { rest } from '../idlePause'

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

/** One start per mods folder, shared by everyone who asks. A failed one is let go, so the next to ask reads again. */
export function sharedInputs() {
  let kept: { folder: string; inputs: ReturnType<typeof editorInputs> } | null = null
  return (folder: string) => {
    if (kept?.folder === folder) return kept.inputs
    const made = kept = { folder, inputs: editorInputs() }
    Promise.all([made.inputs.mappings, made.inputs.heroes]).catch(() => { if (kept === made) kept = null })
    return made.inputs
  }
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

const MOST = 384 * 1024 * 1024 // decoded pictures kept for heroes opened before: about three heroes
type Entry = { task: Promise<Loaded>; loaded?: Loaded; bytes: number }
const cache = new Map<string, Entry>() // by hero and USMAP, shared while they load, the last opened at the end
// let go, but never closed: the editor or a recording may still draw it, and a hero opened again reuses it
const released = new Map<string, WeakRef<Loaded>>()
const release = (key: string, e: Entry) => { if (e.loaded) { cache.delete(key); released.set(key, new WeakRef(e.loaded)) } }
function trim() {
  let bytes = [...cache.values()].reduce((n, e) => n + e.bytes, 0), left = cache.size
  for (const [key, e] of cache) {
    if (bytes <= MOST || !--left) return // the last opened stays, however large
    bytes -= e.bytes
    release(key, e)
  }
}
rest.subscribe(() => { if (rest.resting()) cache.forEach((e, key) => release(key, e)) }) // the game has the memory
export const heroCached = (hero: Hero, usmap: string) => { const key = `${hero.id}|${usmap}`; return cache.has(key) || Boolean(released.get(key)?.deref()) }
/** Drops a hero's cached load (the game updated under it): the next loadHero reads the game again. */
export const forgetHero = (id: string) => { for (const m of [cache, released]) for (const k of m.keys()) if (k.startsWith(`${id}|`)) m.delete(k) }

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

/** A hero's prompt, kept while there is room. A second caller while it loads waits on the same read (no progress for it). */
export function loadHero(hero: Hero, usmap: string, onProgress: (p: Progress) => void): Promise<Loaded> {
  const key = `${hero.id}|${usmap}`
  let e = cache.get(key)
  if (e) cache.delete(key)
  else {
    const still = released.get(key)?.deref()
    released.delete(key)
    const mine: Entry = e = { task: still ? Promise.resolve(still) : read(hero, usmap, onProgress), bytes: 0 }
    mine.task.then(l => {
      mine.loaded = l
      l.scene.images.forEach(i => { mine.bytes += i.width * i.height * 4 })
      trim()
    }, () => { if (cache.get(key) === mine) cache.delete(key) }) // a failed read is tried again next time
  }
  cache.set(key, e)
  trim()
  return e.task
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
