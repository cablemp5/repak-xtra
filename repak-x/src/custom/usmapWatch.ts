// repakxtra: a new game build's USMAP is often out for days, so built-ins and VFX updates wait for it; a look runs 5 s after start and on focus
import { useEffect } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { rescanVerdicts, VERDICTS_CHANGED } from './brokenMods'
import { retryWaitingLogos } from '../utils/heroImages'
import { refreshBuiltins } from './BuiltinMods'

const EVERY = 10 * 60_000

/** Mounted once in App. */
export function useUsmapWatch() {
  useEffect(() => {
    let last = 0
    let busy = false
    let waited = false
    let first = true
    const check = async () => {
      if (busy || Date.now() - last < EVERY) return
      last = Date.now()
      busy = true
      try {
        const r = await invoke<{ waiting: boolean; fetched: boolean }>('xtra_usmap_waiting')
        // a USMAP saved by this check: the mod checks so far used the older one, so they run again
        if (r.fetched) rescanVerdicts('mappings')
        if (r.fetched || !r.waiting) retryWaitingLogos(r.fetched || waited)
        if (r.waiting) { waited = true; first = false; return }
        // the first check of a run also catches a USMAP that came out while the app was closed: a built-in that left files out builds now
        if (!waited && !first && !r.fetched) return
        if (waited && !r.fetched) rescanVerdicts('mappings') // fetched elsewhere (the VFX Updater) while this one waited
        waited = false
        first = false
        await refreshBuiltins()
      } catch (e) {
        console.warn('[usmapWatch] check failed', e)
      } finally {
        busy = false
      }
    }
    const changed = listen<string>(VERDICTS_CHANGED, e => {
      if (e.payload === 'mappings') retryWaitingLogos(true)
    })
    const t = setTimeout(() => { void check() }, 5000)
    const focus = () => { void check() }
    window.addEventListener('focus', focus)
    return () => { void changed.then(off => off()); clearTimeout(t); window.removeEventListener('focus', focus) }
  }, [])
}
