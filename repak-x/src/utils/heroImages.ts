/**
 * Hero portrait store.
 *
 * Portraits are no longer bundled with the app — they live in the
 * rivals-resources repo and are cached in %APPDATA%/repakxtra/hero. This module
 * loads that cache once, keeps it in memory as `id -> file URL`, and lets
 * components read it synchronously the way the old `import.meta.glob` map did.
 *
 * Because the cache arrives asynchronously, components that render portraits
 * should call `useHeroImages()` so they re-render when the set lands.
 */
import { convertFileSrc, invoke } from '@tauri-apps/api/core'
import characterDataStatic from '../data/character_data.json'
import { useSyncExternalStore } from 'react'
import { uiLog } from './uiLog'
import { heroName as currentHero } from '../custom/heroAliases' // repakxtra

export type CharacterDataEntry = {
  name: string
  id: string
}

export type HeroSyncResult = {
  cached: number
  added: string[]
  updated: string[]
  checked: boolean
  message: string
}

/** Portrait shown for unknown / multiple-hero mods. */
export const FALLBACK_HERO_ID = '9999'

let images: Record<string, string> = {}
let version = 0
let initPromise: Promise<void> | null = null

const listeners = new Set<() => void>()

function subscribe(listener: () => void): () => void {
  listeners.add(listener)
  return () => listeners.delete(listener)
}

function notify() {
  version += 1
  listeners.forEach(listener => listener())
}

/**
 * Point every cached portrait at its file. Safe to call repeatedly.
 *
 * repakxtra: the window loads them as files through the asset protocol (scoped to the portrait folder in
 * tauri.conf.json), so no bytes cross the command bridge: two calls in all instead of one per portrait. A new
 * generation (after a sync) gets a new address, so a replaced portrait never comes from cache.
 */
async function loadCache(): Promise<number> {
  try {
    const [ids, dir] = await Promise.all([invoke<string[]>('get_hero_image_ids'), invoke<string>('get_hero_cache_dir')])
    if (!ids || ids.length === 0) return 0

    const t = Date.now()
    images = { ...gameLogos, ...Object.fromEntries(ids.map(id => [id, `${convertFileSrc(dir + '\\' + id + '.png')}?t=${t}`])) }
    loaded = true
    askedGame.clear() // a face that failed is asked again once per reload, never per render
    notify()

    return Object.keys(images).length
  } catch (e) {
    uiLog.error('Heroes', `Could not read the cached hero icons: ${e}`)
    return 0
  }
}

/**
 * Load cached portraits, then reconcile the cache with the repo.
 *
 * The cache is shown first so a warm start paints immediately and never waits
 * on the network; the sync only repaints when it actually pulled something.
 */
export async function initHeroImages(): Promise<void> {
  if (!initPromise) {
    initPromise = (async () => {
      const cachedCount = await loadCache()
      if (!loaded) { loaded = true; notify() }

      try {
        const result = await invoke<HeroSyncResult>('sync_hero_images', { force: false })
        if (result.added.length > 0 || result.updated.length > 0 || cachedCount === 0) {
          await loadCache()
        }
      } catch (e) {
        // Offline or GitHub unreachable - the cached set stays usable, and the
        // backend has already logged why.
        console.warn('[Hero] Portrait sync failed:', e)
      }
    })()
  }
  return initPromise
}

/**
 * Force a fresh check against the repo, ignoring the stored ETag.
 * Returns the sync result so callers can report what changed.
 */
export async function refreshHeroImages(): Promise<HeroSyncResult | null> {
  try {
    const result = await invoke<HeroSyncResult>('sync_hero_images', { force: true })
    await loadCache()
    return result
  } catch (e) {
    uiLog.error('Heroes', `Hero icon refresh failed: ${e}`)
    return null
  }
}

// repakxtra: heroes newer than the community set (Dracula and others) show their logo from the installed game
const gameLogos: Record<string, string> = {}
const askedGame = new Set<string>()
// A new mapping can fix decode errors too. A routine readiness check only retries missing mappings.
const waitingLogos = new Map<string, boolean>()
let mappingVersion = 0
// only real heroes: an unknown id from a mod's metadata must not start a game extraction
const knownHeroes = new Set(characterDataStatic.map(c => c.id))
let loaded = false
export const hasGamePortraitFallback = (id: string) => id !== FALLBACK_HERO_ID && knownHeroes.has(id)
export function retryWaitingLogos(changed = false) {
  if (changed) mappingVersion++
  let retry = false
  for (const [id, missing] of waitingLogos) {
    if (!changed && !missing) continue
    waitingLogos.delete(id)
    askedGame.delete(id)
    retry = true
  }
  if (retry) notify()
}
function logoFromGame(id: string) {
  if (!loaded || askedGame.has(id) || !hasGamePortraitFallback(id)) return
  const version = mappingVersion
  waitingLogos.delete(id)
  askedGame.add(id)
  void invoke<{ logo: string }>('xtra_ko_hero_portrait', { hero: id })
    .then(p => invoke<ArrayBuffer>('xtra_ko_file', { path: p.logo }))
    .then(bytes => {
      if (images[id]) return
      gameLogos[id] = URL.createObjectURL(new Blob([bytes], { type: 'image/png' }))
      images = { ...images, [id]: gameLogos[id] }
      notify()
    })
    .catch(e => {
      if (version !== mappingVersion) {
        askedGame.delete(id)
        notify()
      } else waitingLogos.set(id, String(e).includes('No game mappings are available'))
      console.warn('[Hero] No game logo for', id, e)
    })
}

/** Blob URL for a character id's portrait, or undefined when it is not cached. */
export function getHeroImageById(id?: string | null): string | undefined {
  if (!id) return undefined
  if (!images[id]) logoFromGame(id) // repakxtra
  return images[id]
}

/**
 * Resolve a portrait from a hero name, preferring a direct character id.
 *
 * `fallbackId` is used when nothing matches — pass `FALLBACK_HERO_ID` at call
 * sites that want the placeholder, omit it to render no image at all.
 */
export function resolveHeroImage(
  heroName?: string | null,
  characterData: CharacterDataEntry[] = [],
  characterId?: string | null,
  fallbackId?: string,
): string | undefined {
  const fallback = fallbackId ? getHeroImageById(fallbackId) : undefined

  // Direct ID lookup (preferred)
  const byId = getHeroImageById(characterId)
  if (byId) return byId

  // Fallback for missing, Unknown, or Multiple Heroes
  if (!heroName) return fallback
  const lowered = heroName.toLowerCase()
  if (lowered.includes('unknown') || lowered.includes('multiple')) return fallback

  // Fallback: find by base hero name in character data
  const baseName = currentHero(heroName.includes(' - ') ? heroName.split(' - ')[0] : heroName) // repakxtra: an old name is the hero too
  const char = (characterData || []).find(c => currentHero(c.name) === baseName)
  const byName = getHeroImageById(char?.id)
  if (byName) return byName

  return fallback
}

/**
 * Subscribe to the portrait store. The returned number is only a change token —
 * components render through `resolveHeroImage` / `getHeroImageById`, and this
 * hook exists so they re-render once the cache finishes loading (including
 * inside `memo`-wrapped list items).
 */
export function useHeroImages(): number {
  return useSyncExternalStore(subscribe, () => version, () => version)
}
