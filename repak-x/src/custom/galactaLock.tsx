// repakxtra: Galacta Mode's side of the window. The backend decides (xtra_lock.rs, right before each file moves). This is
// the hint: which rows show a lock, what the toggle key is, and the quiet strip that says it. The state is read with the
// app's own game check (every 5 s) and the moment Project Galacta rewrites its mod state.
// Group instead of repeating badges (Von Restorff): one strip for what to do, a small grey lock on the rows it is about.
import { useEffect, useState, useSyncExternalStore } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { LockKeyhole } from 'lucide-react'
import { LOADER_NAME } from './edition'
import { plural } from './modName'

/** open: nothing is locked. all: every mod is. loaded: only `keys` are. (xtra_lock.rs Status) */
export type LockStatus = { mode: 'open' | 'all' | 'loaded'; keys: string[]; loaders?: string[]; toggleKey: string }
const OPEN: LockStatus = { mode: 'open', keys: [], toggleKey: 'F7' }
let now = OPEN
const subs = new Set<() => void>()

/** The same key xtra_lock.rs gives a mod: its path under Paks, lowercase, without the mod extension. */
export const lockKey = (path: string) => {
  const p = path.replace(/\\/g, '/').toLowerCase()
  const at = p.lastIndexOf('/marvel/content/paks/')
  return at < 0 ? '' : p.slice(at + '/marvel/content/paks/'.length).replace(/(\.pak)?\.bak_repak$|\.pak_disabled$|\.pak$|\.utoc$|\.ucas$/, '')
}

let asked = 0
/** Reads the state again (App's game check, the watcher's event, a settings save). `running` false needs no question. */
export async function refreshLock(running = true) {
  const mine = ++asked
  const next = running ? await invoke<LockStatus | null>('xtra_lock_status').catch(() => null) : OPEN
  if (mine !== asked) return // a newer question is out
  // no answer: everything counts as locked, as the backend treats what it cannot read
  const s = next ?? { ...now, mode: 'all' as const, keys: [] }
  if (JSON.stringify(s) === JSON.stringify(now)) return
  now = s
  subs.forEach(f => f())
}

export const lockStatus = () => now
export const useLock = () => useSyncExternalStore(f => { subs.add(f); return () => { subs.delete(f) } }, lockStatus)

/** Only what the game has loaded is locked, so the app's own "close the game first" stays out of the way. */
export const lockNarrowed = () => now.mode === 'loaded'
const isLoader = (path: string, s: LockStatus) => /project(galacta|sigeon)/i.test(path.split(/[\\/]/).pop() ?? '') || Boolean(s.loaders?.includes(lockKey(path)))
export const isLoaded = (path: string, s: LockStatus = now) => s.mode === 'loaded' && (s.keys.includes(lockKey(path)) || isLoader(path, s))
export const loadedTitle = (path: string, s: LockStatus = now) => isLoader(path, s) // whatever the list says: the key never unloads it
  ? 'A mod loader stays loaded while the game runs. Close the game to change it.'
  : `The game has this mod loaded. Press ${s.toggleKey} in the game to unload it, or close the game.`

/** The grey lock on a loaded mod's row. */
export function LoadedLock({ path }: { path: string }) {
  const s = useLock()
  if (!isLoaded(path, s)) return null
  const title = loadedTitle(path, s)
  return <span className="gl-lock" title={title} role="img" aria-label={title}><LockKeyhole size={14} aria-hidden="true" /></span>
}

const GALACTA = 'Project Galacta'
/** No Project Galacta that is on says what the game has loaded (xtra_setup.rs needs_galacta). Null until it is known. */
export function useNeedsGalacta(ask: boolean, mods?: string) {
  const [needs, setNeeds] = useState<boolean | null>(null)
  useEffect(() => {
    setNeeds(null)
    if (!ask) return
    let live = true, asked = 0, landed = 0 // a slower, older answer never lands over a newer one
    const read = () => { const mine = ++asked; void invoke<boolean>('setup_needs_galacta').catch(() => false).then(v => { if (live && mine > landed) { landed = mine; setNeeds(v) } }) }
    read()
    // the loader put in, updated, or switched outside the app: in the mods folder, or right in Paks (not watched, so on the way back here)
    const un = listen('mods_dir_changed', read)
    window.addEventListener('focus', read)
    return () => { live = false; void un.then(f => f()); window.removeEventListener('focus', read) }
  }, [ask, mods])
  return needs
}
/** What Galacta Mode needs, and where to get it: the strip and the line under its switch. `before` closes what is open. */
export function NeedsGalacta({ before }: { before?: () => void }) {
  return <>Galacta Mode needs {GALACTA} 1.6.0 or newer. Until then, every mod is locked while the game runs.
    {LOADER_NAME === GALACTA && <> <button type="button" className="su-link" onClick={() => { before?.(); window.dispatchEvent(new CustomEvent('repakxtra-open-setup', { detail: 'galacta' })) }}>Open Setup</button></>}</>
}

/** The strip under the header while the game runs with Galacta Mode on. */
export function GalactaNotice({ on, running, mods }: { on: boolean; running: boolean; mods: string }) {
  const s = useLock()
  useEffect(() => {
    const un = listen('galacta_mod_state_changed', () => void refreshLock())
    return () => { void un.then(f => f()) }
  }, [])
  const shown = on && running && s.mode !== 'open'
  const needs = useNeedsGalacta(shown && s.mode === 'all', mods)
  if (!shown || (s.mode === 'all' && needs === null)) return null
  const n = s.keys.filter(k => !isLoader(k, s) && !s.loaders?.includes(k)).length // the key never unloads a loader
  const text = s.mode === 'all'
    ? needs ? <NeedsGalacta /> : 'Galacta Mode cannot tell which mods the game has loaded, so every mod is locked until it can or the game closes.'
    : n ? `The game has ${plural(n, 'mod')} loaded. Press ${s.toggleKey} in the game to unload ${n === 1 ? 'it' : 'them'}, then change ${n === 1 ? 'it' : 'them'} here. Every other mod but the loader can change now.`
    : s.keys.length ? 'The game has only the loader loaded. Every other mod can change now.'
    : `Project Galacta has unloaded its mods, so they can change now. Press ${s.toggleKey} in the game to load them again.`
  return <p className="beta-note gl-notice t-rise-in" role="status"><LockKeyhole size={16} aria-hidden="true" /><span>{text}</span></p>
}
