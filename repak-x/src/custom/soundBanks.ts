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
const base = (m: Mod) => modBase(norm(m.path))
/** A mod's file without its on or off ending and its priority (as xtra_soundmerge.rs unranked). Pure. */
export const unranked = (path: string) => modBase(norm(path)).replace(/(_1?9{7,})*_p$/, '')
const stamp = (m: Mod) => `${m.file_size}|${m.modified_date}`
type Seen = { bases: Set<string>; stamps: Map<string, string[]> }
/** The mods that were on, to tell later which mods came on. */
const seen = (on: Mod[]): Seen => {
  const stamps = new Map<string, string[]>()
  for (const m of on) stamps.set(stamp(m), [...(stamps.get(stamp(m)) ?? []), base(m)])
  return { bases: new Set(on.map(base)), stamps }
}
/** The mods in `on` that no mod of `before` was: not the same file without its on or off ending, and not a mod that was
 *  on and is gone from the folder (`listed`, on or off) under its old name with the same size and date (a rename, a new
 *  priority, a move). Pure. */
export const turnedOn = (before: Seen, on: Mod[], listed: Mod[] = on) => {
  const now = new Set(listed.map(base))
  return on.filter(m => !before.bases.has(base(m)) && !(before.stamps.get(stamp(m)) ?? []).some(b => !now.has(b)))
}

const short = (name: string) => name.length > 24 ? `${name.slice(0, 23).trimEnd()}…` : name
/** The toast's words for mods that share a bank, under the 120 characters a warning shows whole (toastLog.ts). Pure. */
export const clashText = ({ mods, merge }: Clash) => {
  const names = mods.map(p => short(nameKey(p)))
  return `${list(names.length > 2 ? [...names.slice(0, 2), `${names.length - 2} more`] : names)} use the same sound bank. `
    + (!merge.length ? 'Turn off all but one.' : merge.length === mods.length ? `Merge them to hear ${merge.length > 2 ? 'them all' : 'both'}.`
      : `Merge ${merge.length} of them to hear ${merge.length > 2 ? 'those' : 'both'}.`)
}

/** `folder`: the mods folder on screen, '' until it is known. */
export function useSoundBankToast(mods: Mod[], folder: string, alert: ReturnType<typeof useAlert>) {
  const known = useRef<{ folder: string; on: Seen } | null>(null)
  const fresh = useRef(new Set<string>()) // on since the last check, by modBase
  const shown = useRef<{ id: number; mods: string[] }[]>([])
  const current = useRef(new Set<string>()) // what is on now, for an answer that comes after the list changed again
  const folderNow = useRef(folder)
  folderNow.current = folder
  /** Merge, asked again with what is on in the folder now (not the list on screen, which follows the folder a moment
   *  later): a mod turned on since the toast can make the merge play over it. */
  const merge = async (c: Clash) => {
    const failed = () => alert.warning('Merge not opened', 'The sound banks could not be checked. Try again in a moment.')
    const listed = await invoke<Mod[]>('get_pak_files').catch(() => null)
    if (!listed) { failed(); return }
    const on = listed.filter(m => m.enabled && norm(m.path).startsWith(`${norm(folderNow.current)}\\`)).map(m => m.path)
    // the toast's mods where they are now: a new priority renames the file
    const wanted = new Set(c.merge.map(unranked))
    const mine = on.filter(p => wanted.has(unranked(p)))
    if (mine.length < 2) { alert.info('Merge not opened', 'One of these mods is off or gone now, so there is nothing to merge.'); return }
    const now = await invoke<Clash[]>('sound_bank_clashes', { fresh: mine, on, strict: true }).catch(() => null)
    if (!now) { failed(); return }
    const still = now.find(n => n.merge.length > 1 && n.merge.every(p => mine.includes(p)))
    if (still) openMergeSounds({ paths: still.merge })
    else alert.info('Merge not offered now', 'The mods that are on changed since then, and a merge would play over one of them. Turn off all but one.')
  }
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
    known.current = here.length ? { folder: root, on: seen(on) } : null
    if (!was || was.folder !== root) { fresh.current.clear(); return }
    for (const m of turnedOn(was.on, on, here)) fresh.current.add(modBase(norm(m.path)))
    if (!fresh.current.size) return
    const t = setTimeout(() => { // a loadout switch or an install turns several on: one check
      const asked = on.filter(m => fresh.current.has(modBase(norm(m.path)))).map(m => m.path)
      fresh.current.clear()
      if (asked.length) invoke<Clash[]>('sound_bank_clashes', { fresh: asked, on: on.map(m => m.path) }).then(found => {
        if (readBisect()) return // started while this was asked
        for (const c of found) {
          const keys = c.mods.map(p => modBase(norm(p)))
          if (!keys.every(k => current.current.has(k))) continue
          const id = alert.warning('Only one of these plays', clashText(c), {
            duration: 15000,
            ...(c.merge.length ? { action: { label: 'Merge', onClick: () => { alert.dismissAlert(id); void merge(c) } } } : {}),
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
  const before = seen([m('C:/~mods/A_9999999_P.pak', 5, 5)])
  const fresh = (...on: Mod[]) => turnedOn(before, on).map(x => x.path).join()
  console.assert(fresh(m('c:\\~mods\\a_9999999_P.pak', 9, 9)) === '', 'sound banks: an updated file is the mod that was on')
  console.assert(fresh(m('C:/~mods/New name_99999999_P.pak', 5, 5)) === '', 'sound banks: so is a renamed one')
  console.assert(fresh(m('C:/~mods/A_9999999_P.pak', 5, 5), m('C:/~mods/B.pak')) === 'C:/~mods/B.pak', 'sound banks: only what came on')
  console.assert(fresh(m('C:/~mods/A_9999999_P.pak', 5, 5), m('C:/~mods/Twin_9999999_P.pak', 5, 5)) === 'C:/~mods/Twin_9999999_P.pak', 'sound banks: same size and date beside it is another mod')
  console.assert(turnedOn(before, [m('C:/~mods/Twin_9999999_P.pak', 5, 5)], [m('C:/~mods/Twin_9999999_P.pak', 5, 5), { ...m('C:/~mods/A_9999999_P.bak_repak', 5, 5), enabled: false }]).length === 1, 'sound banks: and so it is when the first one was only switched off')
  const text = (n: number, merge = n) => clashText({ mods: [...'abcdefgh'].slice(0, n).map(c => `x/${c.repeat(40)}_9999999_P.pak`), merge: Array(merge).fill('') })
  console.assert(unranked('C:/m/Voice_9999999_P.pak') === unranked('c:/M/Voice_99999999_P.bak_repak') && unranked('C:/m/Voice_20261201_9999999_P.pak') !== unranked('C:/m/Voice_20261130_9999999_P.pak')
    && unranked('C:/m/Merged_19999999_9999999_P.pak') === unranked('C:/m/Merged.pak') && unranked('C:/m/Voice_P.pak') === unranked('C:/m/Voice_9999999_P.pak'), 'sound banks: a priority is not part of the mod')
  console.assert(clashText({ mods: ['x/A.pak', 'x/B.pak', 'x/C.pak'], merge: ['x/A.pak', 'x/C.pak'] }).endsWith('Merge 2 of them to hear both.'), 'sound banks: the ones a merge takes')
  console.assert(text(2).endsWith('Merge them to hear both.') && text(3).includes(', and 1 more use') && text(2, 0).endsWith('all but one.')
    && [text(2), text(8), text(2, 0), text(8, 0), text(3, 2), text(8, 7)].every(t => t.length <= 120), 'sound banks: what the toast says, whole')
}
