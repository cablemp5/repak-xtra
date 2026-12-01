// repakxtra: the ways one screen leads to another, as events App.tsx answers (useScreenLinks): a mod shown in the
// Library, a loadout's page from under a dialog, and Check conflicts at one mod's groups.
import { useEffect } from 'react'
import { modBase } from './loadoutIdentity'
import { openLoadout } from './loadoutStore'

const MODS = 'repakxtra-show-mods', OVER = 'repakxtra-close-panels', CONFLICTS = 'repakxtra-show-conflicts'
const send = (name: string, detail?: unknown) => window.dispatchEvent(new CustomEvent(name, { detail }))

/** Opens the Library on these mods: selected, scrolled to, and focused. */
export const showInLibrary = (paths: string[]) => send(MODS, paths)
/** Opens a loadout's page, and closes the dialog over it (Settings, Conflicts). */
export const showLoadout = (id: string) => { send(OVER); openLoadout(id) }
/** Opens Check conflicts scrolled to this mod's groups. */
export const showConflicts = (path: string) => send(CONFLICTS, path)

/** One spelling per mod, whatever its switch, slashes, and case. Pure. */
export const modId = (path: string) => modBase(path).replace(/\//g, '\\').toLowerCase()

/** App's answers. They must keep their identity (useStableCallback). */
export function useScreenLinks(mods: (paths: string[]) => void, conflicts: (path: string) => void, closePanels: () => void) {
  useEffect(() => {
    const onMods = (e: Event) => mods((e as CustomEvent<string[]>).detail)
    const onConflicts = (e: Event) => conflicts((e as CustomEvent<string>).detail)
    window.addEventListener(MODS, onMods)
    window.addEventListener(CONFLICTS, onConflicts)
    window.addEventListener(OVER, closePanels)
    return () => { window.removeEventListener(MODS, onMods); window.removeEventListener(CONFLICTS, onConflicts); window.removeEventListener(OVER, closePanels) }
  }, [mods, conflicts, closePanels])
}

if (import.meta.env.DEV) {
  console.assert(modId('C:/m/A_9999999_P.pak') === modId('c:\\M\\a_9999999_p.bak_repak'), 'a mod keeps its id through a switch')
}
