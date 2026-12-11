// repakxtra: turns mods off all or none: a refused switch puts back the ones already switched, and the toast's Undo turns them on
import { invoke } from '@tauri-apps/api/core'
import type { useAlert } from '../components/AlertHandler'
import { flipMods, nameKey } from './loadoutStore'
import { plural } from './modName'
import { modBase } from './loadoutIdentity'
import { changeRows, flipChange } from './optimisticRows'

type Mod = { path: string; enabled?: boolean }
export type KeepDeps = { alert: ReturnType<typeof useAlert>; isBlocked: () => boolean; reload: () => Promise<unknown> }

/** A mod's path without its on/off extension: the same mod before and after a switch. */
export const stem = (p: string) => modBase(p).toLowerCase()
const name = nameKey
export const GAME_RUNNING = ['Game running', 'Close the game, then try again. Mods cannot be switched while it is running.'] as const

/** the Library's game guard (game running and bypass off), for switches outside the Library */
let blocked = () => false
export const modsBlocked = () => blocked()
export const setModsBlocked = (f: () => boolean) => { blocked = f }

/** Switches every mod in `mods`; if any is refused, switches the done ones back and returns the refusal. */
export async function flipAll(mods: Mod[]) {
  // the rows switch on click (optimisticRows.ts), and any failure puts them all back since the done ones are switched back too
  const flip = changeRows(mods, mods.map(flipChange))
  const failed = await flipMods(mods)
  if (failed.length) flip.undo()
  flip.done()
  if (!failed.length) return null
  // The switched ones have a new extension now: found again by stem in a fresh list
  const done = new Map(mods.filter(m => !failed.includes(m)).map(m => [stem(m.path), m.enabled !== false]))
  const why = failed.reason ?? `Could not switch ${failed.map(m => name(m.path)).join(', ')}. Close anything using those files, then try again.`
  if (done.size) {
    const now = await invoke<Mod[]>('get_pak_files').catch(() => null)
    // the switch back can fail too: then "nothing changed" would be false, so name what stayed switched
    const stuck = now ? (await flipMods(now.filter(m => done.has(stem(m.path)) && (m.enabled !== false) !== done.get(stem(m.path))))).map(m => name(m.path)) : [...done.keys()].map(name)
    if (stuck.length) return `${why} These stayed switched: ${stuck.join(', ')}.`
  }
  return why
}

/** false when nothing changed: the game is running or a switch was refused, and a toast says which */
export async function turnOffWithUndo(d: KeepDeps, mods: Mod[], title: string, text: string) {
  const off = mods.filter(m => m.enabled !== false)
  if (!off.length) return false
  if (d.isBlocked()) { d.alert.warning(...GAME_RUNNING); return false }
  const refused = await flipAll(off)
  await d.reload()
  if (refused) { d.alert.warning(/These stayed switched/.test(refused) ? 'Not all switched back' : 'Nothing changed', refused); return false }
  const stems = new Set(off.map(m => stem(m.path)))
  const id = d.alert.success(title, text, {
    duration: 10000,
    action: {
      label: 'Undo', onClick: async () => {
        if (d.isBlocked()) { d.alert.warning('Game running', 'Undo waits until the game is closed.'); return }
        let now: Mod[]
        try { now = await invoke<Mod[]>('get_pak_files') } catch (e) { d.alert.warning('Undo not possible yet', `The mod list could not be read: ${String(e)}`); return }
        d.alert.dismissAlert(id)
        const back = now.filter(m => stems.has(stem(m.path)) && !m.enabled)
        if (!back.length) return
        const again = await flipAll(back)
        await d.reload()
        if (again) d.alert.warning('Not undone', again)
      },
    },
  })
  return true
}

export function keepThisOne(d: KeepDeps, keep: string, others: Mod[]) {
  const off = others.filter(m => m.enabled !== false)
  return turnOffWithUndo(d, off, `Kept ${name(keep)}`, `Turned off ${off.length === 1 ? name(off[0].path) : plural(off.length, 'other mod')}.`)
}
