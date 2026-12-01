// repakxtra: two sound mods that use the same sound bank cannot both play, the game loads one copy of a bank
// (xtra_soundmerge.rs). Whenever a mod comes on (its switch, the selection bar, a loadout, an install), this checks it
// against the mods that are on and says so in a toast, with Merge sounds one click away. Never for what was already on
// when the app opened or the game folder changed, and not while Find the crashing mod switches mods.
import { useEffect, useRef } from 'react'
import { invoke } from '@tauri-apps/api/core'
import type { useAlert } from '../components/AlertHandler'
import { readBisect } from './crashBisect'
import { modBase, nameKey } from './loadoutIdentity'
import { list, openMergeSounds } from './MergeSounds'

type Mod = { path: string; enabled?: boolean; modified_date?: number; file_size?: number }
type Clash = { mods: string[]; merge: string[] }

const norm = (path: string) => path.replace(/\//g, '\\').replace(/\\+$/, '').toLowerCase()
/** What says it is the same mod as before: its file without the on or off ending, or its size and date (a rename, a new
 *  priority, and a move to another folder keep those). */
const marks = (m: Mod) => [modBase(norm(m.path)), `${m.file_size}|${m.modified_date}`]
/** The mods in `on` that no mod of `before` was. Pure. */
export const turnedOn = (before: Set<string>, on: Mod[]) => on.filter(m => !marks(m).some(k => before.has(k)))

const short = (name: string) => name.length > 24 ? `${name.slice(0, 23).trimEnd()}…` : name
/** The toast's words for mods that share a bank, under the 120 characters a warning shows whole (toastLog.ts). Pure. */
export const clashText = ({ mods, merge }: Clash) => {
  const names = mods.map(p => short(nameKey(p)))
  return `${list(names.length > 2 ? [...names.slice(0, 2), `${names.length - 2} more`] : names)} use the same sound bank. `
    + (merge.length ? `Merge them to hear ${merge.length > 2 ? 'them all' : 'both'}.` : 'Turn off all but one.')
}

/** `folder`: the mods folder on screen, '' until it is known. */
export function useSoundBankToast(mods: Mod[], folder: string, alert: ReturnType<typeof useAlert>) {
  const known = useRef<{ folder: string; on: Set<string> } | null>(null)
  const fresh = useRef(new Set<string>()) // on since the last check, by modBase
  const shown = useRef<{ id: number; mods: string[] }[]>([])
  const current = useRef(new Set<string>()) // what is on now, for an answer that comes after the list changed again
  useEffect(() => {
    const root = norm(folder)
    const here = root ? mods.filter(m => norm(m.path).startsWith(`${root}\\`)) : []
    const on = here.filter(m => m.enabled)
    const now = current.current = new Set(on.map(m => modBase(norm(m.path))))
    // a toast about a mod that is off by now has nothing left to say
    shown.current = shown.current.filter(s => { const still = s.mods.every(k => now.has(k)); if (!still) alert.dismissAlert(s.id); return still })
    if (readBisect()) return // its test switches mods back and forth: what it puts back was on before
    const was = known.current
    // shortcut: an empty list is no start to compare with (it is empty while a folder loads), so the first mods installed
    // into an empty folder are not checked against each other
    known.current = here.length ? { folder: root, on: new Set(on.flatMap(marks)) } : null
    if (!was || was.folder !== root) { fresh.current.clear(); return }
    for (const m of turnedOn(was.on, on)) fresh.current.add(modBase(norm(m.path)))
    if (!fresh.current.size) return
    const t = setTimeout(() => { // a loadout switch or an install turns several on: one check
      const asked = on.filter(m => fresh.current.has(modBase(norm(m.path)))).map(m => m.path)
      fresh.current.clear()
      if (asked.length) invoke<Clash[]>('sound_bank_clashes', { fresh: asked, on: on.map(m => m.path) }).then(found => {
        for (const c of found) {
          const keys = c.mods.map(p => modBase(norm(p)))
          if (!keys.every(k => current.current.has(k))) continue
          const id = alert.warning('Only one of these plays', clashText(c), {
            duration: 15000,
            ...(c.merge.length ? { action: { label: 'Merge', onClick: () => { alert.dismissAlert(id); openMergeSounds({ paths: c.merge }) } } } : {}),
          })
          shown.current.push({ id, mods: keys })
        }
      }).catch(e => console.warn('[sounds] shared banks not checked:', e))
    }, 600)
    return () => clearTimeout(t)
  }, [mods, folder]) // eslint-disable-line react-hooks/exhaustive-deps
}

if (import.meta.env.DEV) {
  const m = (path: string, file_size = 1, modified_date = path.length) => ({ path, file_size, modified_date, enabled: true })
  const before = new Set([m('C:/~mods/A_9999999_P.pak', 5, 5)].flatMap(marks))
  const fresh = (...on: Mod[]) => turnedOn(before, on).map(x => x.path).join()
  console.assert(fresh(m('c:\\~mods\\a_9999999_P.pak', 9, 9)) === '', 'sound banks: an updated file is the mod that was on')
  console.assert(fresh(m('C:/~mods/New name_99999999_P.pak', 5, 5)) === '', 'sound banks: so is a renamed one')
  console.assert(fresh(m('C:/~mods/A_9999999_P.pak', 5, 5), m('C:/~mods/B.pak')) === 'C:/~mods/B.pak', 'sound banks: only what came on')
  const text = (n: number, merge = n) => clashText({ mods: [...'abcdefgh'].slice(0, n).map(c => `x/${c.repeat(40)}_9999999_P.pak`), merge: Array(merge).fill('') })
  console.assert(text(2).endsWith('Merge them to hear both.') && text(3).includes(', and 1 more use') && text(2, 0).endsWith('all but one.')
    && [text(2), text(8), text(2, 0), text(8, 0)].every(t => t.length <= 120), 'sound banks: what the toast says, whole')
}
