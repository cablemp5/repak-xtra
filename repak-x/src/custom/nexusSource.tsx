// repakxtra: a mod's Nexus source, read from the archive name at install and kept by mod name, so it survives on/off and renames
import { useEffect, useSyncExternalStore } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { ExternalLink } from 'lucide-react'
import { nameKey } from './loadoutStore'
import { awayModNames, legacyPath } from './loadoutIdentity'
import { installedKey } from './installLoadout'
import { savedItem } from './storageCarryOver'
import nexusLogo from './logos/nexus.png'
import { openNexusPage, pageUrl } from './nexus'

export type NexusSource = { id: number; version: string; uploaded: number }
type Found = NexusSource & { paks?: string[] }
type Store = Record<string, NexusSource>

const STORAGE = 'repakxtra.nexusSources'
const listeners = new Set<() => void>()
const subscribe = (l: () => void) => { listeners.add(l); return () => { listeners.delete(l) } }
// the mod name without a leading ! or priority suffix, lowercase, with spaces and underscores counted as one
const norm = (key: string) => key.replace(/^!+/, '').replace(/(_\d+_P)+$/i, '').toLowerCase().replace(/[\s_]+/g, '_')
// saved keys with a leading ! read as today's keys
let parsed = { raw: '', store: {} as Store } // every Library row reads it: parsed once per change
const read = (): Store => {
  const raw = savedItem(STORAGE) || '{}'
  if (raw !== parsed.raw) {
    try { parsed = { raw, store: Object.fromEntries(Object.entries(JSON.parse(raw)).map(([k, v]) => [norm(k), v])) as Store } } catch { parsed = { raw, store: {} } }
  }
  return { ...parsed.store } // a copy: callers change it before writing
}
const write = (s: Store) => { localStorage.setItem(STORAGE, JSON.stringify(s)); listeners.forEach(l => l()) }

/** The Types filter's name for mods installed from Nexus (FilterPanel.tsx, matched in App.tsx): not a real mod type */
export const NEXUS_TYPE = 'Nexus'

export { pageUrl }
export const sourceOf = (path: string): NexusSource | undefined => read()[norm(nameKey(path))]
/** The saved sources as stored (a string, so it compares by value): changes whenever a source is recorded. */
export const useNexusSources = () => useSyncExternalStore(subscribe, () => savedItem(STORAGE))

/** after an install, each mod from a Nexus-named archive gets its source, kept under the panel's name and each pak's own name */
export async function recordSources(installed: { path?: string; customName?: string; mod_name?: string }[]) {
  const fromArchive = installed.filter(m => m.path && /\.(zip|rar|7z)$/i.test(m.path))
  if (!fromArchive.length) return
  const found = await invoke<(Found | null)[]>('xtra_nexus_sources', { paths: fromArchive.map(m => m.path) }).catch(() => [])
  const store = read()
  let changed = false
  fromArchive.forEach((m, i) => {
    const f = found[i]
    if (!f) return
    const { paks = [], ...s } = f
    for (const key of [installedKey(m), ...paks.map(p => installedKey({ mod_name: p }))]) store[norm(key)] = s
    changed = true
  })
  if (changed) write(store)
}

/** the source for exactly these installed mods, so an archive's other paks keep theirs; a non-Nexus archive records nothing */
export async function recordSourceAs(archive: string, keys: string[]) {
  const [f] = await invoke<(Found | null)[]>('xtra_nexus_sources', { paths: [archive] }).catch(() => [])
  if (!f || !keys.length) return
  const { paks: _, ...s } = f // eslint-disable-line @typescript-eslint/no-unused-vars
  const store = read()
  for (const k of keys) store[norm(k)] = s
  write(store)
}

const SCANNED = 'repakxtra.nexusScanned'
let scanning = false

/** once per start or update: each mod whose pak is in a Nexus download still in Downloads gets that source, newest upload wins */
export function useNexusScan(mods: { path: string }[]) {
  useEffect(() => {
    if (!mods.length || scanning || savedItem(SCANNED)) return
    scanning = true
    invoke<Found[]>('xtra_nexus_downloads').then(found => {
      localStorage.setItem(SCANNED, '1')
      const installed = new Set(mods.map(m => norm(nameKey(m.path))))
      const store = read(), had = new Set(Object.keys(store))
      let changed = false
      for (const { paks = [], ...s } of [...found].sort((a, b) => a.uploaded - b.uploaded)) { // newest last, so it wins
        for (const p of paks) {
          const key = norm(installedKey({ mod_name: p }))
          if (installed.has(key) && !had.has(key)) { store[key] = s; changed = true }
        }
      }
      if (changed) write(store)
    }).catch(() => undefined).finally(() => { scanning = false })
  }, [mods.length > 0]) // eslint-disable-line react-hooks/exhaustive-deps
}

/** a renamed mod keeps its source; with several new keys each gets it, and the old key goes unless it is one of them */
export function renameSource(oldKey: string, ...newKeys: string[]) {
  const store = read(), from = norm(oldKey), to = newKeys.map(norm)
  if (!store[from] || to.every(k => k === from)) return
  for (const k of to) store[k] = store[from]
  // another install of the game has a mod with the old name: it keeps its source
  if (!to.includes(from) && ![...awayModNames()].some(n => norm(n) === from)) delete store[from]
  write(store)
}

/** sources follow mods Rust found renamed outside the app, when no mod has the old name and the new one has no source */
export function followRelinks(mods: { path: string; relinked_from?: string; relink_held?: boolean }[], away: string[] | null = []) {
  if (!away || mods.some(m => m.relink_held)) return // a scan that may have missed a mod with the old name
  const count = new Map<string, number>()
  for (const m of mods) { const n = norm(nameKey(m.path)); count.set(n, (count.get(n) ?? 0) + 1) }
  for (const m of mods) {
    const was = m.relinked_from || legacyPath(m.path), from = was && norm(nameKey(was)), to = norm(nameKey(m.path)) // or an older build's key
    if (from && !count.has(from) && count.get(to) === 1 && !read()[to]) renameSource(from, to)
  }
}

/** Re-renders when any source is recorded or renamed; returns a value that changes with them. */
export const useNexusVersion = () => useSyncExternalStore(subscribe, () => savedItem(STORAGE) || '')

const useSource = (path: string) => {
  useNexusVersion()
  return sourceOf(path)
}

const day = (s: number) => new Date(s * 1000).toLocaleDateString(undefined, { year: 'numeric', month: 'short', day: 'numeric' })

/** ModDetailsPanel's source line: "Nexus Mods, uploaded Sep 13, 2026 · Open page". */
if (import.meta.env.DEV) {
  console.assert(norm('casual rogue_9999999_P') === norm('casual_rogue') && norm('!Casual  Rogue') === 'casual_rogue', 'a space and an underscore match, priority dropped')
}

export function NexusSourceLine({ path }: { path: string }) {
  const s = useSource(path)
  if (!s) return null
  return (
    <div className="detail-item nx-source">
      <span className="detail-label">Source:</span>
      <span className="detail-value" title={`File version ${s.version}, uploaded ${new Date(s.uploaded * 1000).toUTCString()}`}>
        Nexus Mods, uploaded {day(s.uploaded)}
        <button type="button" className="su-link nx-open" onClick={() => openNexusPage(s.id)}><ExternalLink size={12} /> Open page</button>
      </span>
    </div>
  )
}

/** The Library row's Nexus tag (Settings > On each mod hides it): a click opens the mod's Nexus page. */
export function NexusTag({ path }: { path: string }) {
  const s = useSource(path)
  if (!s) return null
  return (
    <button type="button" className="mod-type-badge nexus-badge" title={`Installed from Nexus Mods, uploaded ${day(s.uploaded)}. Click to open its page`}
      onClick={e => { e.stopPropagation(); openNexusPage(s.id) }}
      onAuxClick={e => { if (e.button === 1) { e.preventDefault(); e.stopPropagation(); openNexusPage(s.id) } }}><img className="tag-logo" src={nexusLogo} alt="" />Nexus</button>
  )
}

if (import.meta.env.DEV) {
  console.assert(norm(nameKey('C:/m/~mods/Pucci_Skin_9999999_P.bak_repak')) === norm(installedKey({ mod_name: 'Pucci_Skin_9999999_P' })), 'installed and listed keys match')
  console.assert(norm(nameKey('C:/m/~mods/!Pucci_Skin_9999999_P.pak')) === norm(nameKey('C:/m/~mods/Pucci_Skin_99999999_P.pak')), 'priority zero keeps its source')
}
