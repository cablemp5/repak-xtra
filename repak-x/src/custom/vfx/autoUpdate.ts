// repakxtra: a mod just installed is updated by itself once the checks find it needs one (Settings > Installing mods)
import { useEffect, useRef } from 'react'
import { invoke } from '@tauri-apps/api/core'
import type { useAlert } from '../../components/AlertHandler'
import { addNewMod, checksBegun, dropWaiting, isWaiting, keptVerdict, needsUpdater, newMods, rowOf, scannedYet, scanOn, takeOut, undismissed, type NewMod, type Verdict } from '../brokenMods'
import { namesMore } from '../crashTimeline'
import { SCAN_DONE } from '../scanProgress'
import { RECENTLY_DELETED } from '../showInLibrary'
import { prefOn, useUiPref } from '../uiPrefs'
import type { VfxReport } from './pipeline'
import type { Batch } from './quick'
import { onRunChange, runLock, UPDATE_FREE } from './prefs'
import { vfxQuick } from '../laterScreens'
import { fileKey } from './updating'

type Mod = { path: string; utoc_path?: string | null; modified_date?: number; file_size?: number; files_stamp?: string }
let go = () => {}

/** The mods the `files` an install put in belong to, as `listed` after it. Nothing else that changed meanwhile. */
export function queueNewMods(files: string[], listed: Mod[]) {
  if (!prefOn('update-new-mods')) return
  for (const m of modsOf(files, listed)) addNewMod(m, listed, invoke<string | null>('xtra_vfx_put_in', { modPath: m.path }).catch(() => null))
  dropWaiting() // a newer list than `listed` can already show another file
  go()
}
const modsOf = (files: string[], listed: Mod[]) => {
  const put = new Set(files.map(fileKey))
  return listed.filter(m => put.has(fileKey(m.path)))
}

/** wait: not checked yet, or its game mappings are not out. skip: nothing an update would rebuild. Pure. */
export const nextFor = (path: string, scanned: boolean, v?: Verdict): 'wait' | 'skip' | 'update' =>
  !scanned || v?.usmapWait ? 'wait' : v && !v.offOnly && needsUpdater(path, v) ? 'update' : 'skip'

/** A verdict on a mod in a dropped file: the file, and the row the install window gives it (xtra_drop_verdicts). */
export type Dropped = { from: string; name: string; variant?: string | null; verdict: Verdict }
type Row = { path: string; mod_name?: string; variant?: string | null }
/** Whether one of the `picked` rows would be updated right after installing. A mod no check told of is not. Pure. */
export const updatesAfter = (rows: Row[], picked: number[], found: Dropped[]) => picked.some(i => {
  const row = rows[i]
  if (!row) return false
  const alone = rows.filter(r => r.path === row.path).length === 1 // the archive's only mod goes by the archive's name
  return found.some(d => d.from === row.path && (alone || (d.name === row.mod_name && (d.variant ?? null) === (row.variant ?? null)))
    && keptVerdict(d.verdict) && nextFor(d.verdict.path, true, d.verdict) === 'update')
})

export function useAutoUpdate(mods: Mod[], alert: ReturnType<typeof useAlert>, reload: () => unknown, gameRunning: boolean) {
  const now = useRef({ alert, reload, gameRunning })
  now.current = { alert, reload, gameRunning }
  useEffect(() => {
    let running = false, again = false
    const run = async () => {
      const updated: { report: VfxReport; path: string }[] = []
      const reload = () => now.current.reload()
      const nextOf = (n: NewMod, mod = rowOf(n)) => !prefOn('update-new-mods') ? 'skip' : mod ? nextFor(mod.path, scannedYet(mod) || n.early, undismissed(mod.path)) : 'wait' // the list does not show the new file yet
      const ended: NewMod[] = []
      let batch: Batch | undefined
      try {
        for (const n of [...newMods.values()]) {
          if (now.current.gameRunning) break
          const next = nextOf(n)
          if (next === 'wait' || !isWaiting(n)) continue
          const was = await n.putIn
          if (next === 'skip' || !was) { takeOut(n); continue } // without what was installed, nothing tells it from a copy that took its place
          // asked now: the app's own look is every few seconds, and none while its window is hidden
          const held = await invoke<boolean>('check_game_running').catch(() => false)
          const { cleanUpdate, nameOf, newBatch, updateVfxModInPlace } = await vfxQuick()
          const mod = rowOf(n)
          if (!mod || !isWaiting(n)) continue // replaced meanwhile
          batch ??= newBatch([...newMods.values()].flatMap(w => isWaiting(w) && nextOf(w) === 'update' ? rowOf(w) ?? [] : []))
          n.runs = true
          const r = held ? 'later' : await updateVfxModInPlace(mod, now.current.alert, reload, batch, was).catch(e => { // the rest still get their turn
            console.error('[autoUpdate]', e)
            now.current.alert.warning(`${nameOf(mod.path)} was not updated`, 'Something went wrong. Open the Mod Updater to try it again.')
          })
          n.runs = false
          if (r === 'later') break // a scan, another update, or the game has the files: its end starts this again
          n.ended = checksBegun()
          ended.push(n)
          if (r && cleanUpdate(r)) updated.push({ report: r, path: mod.path })
        }
      } finally {
        try { if (batch) await (await vfxQuick()).endBatch(batch, reload) }
        finally {
          if (!batch?.judged) ended.forEach(takeOut) // no check follows
          // a lock let go starts the checks by itself, and so does the end of the game
          if (!batch?.held && !now.current.gameRunning && !await runLock()) scanOn()
        }
      }
      const { alert } = now.current
      const [one] = updated
      if (!one) return
      const { nameOf, resultToast } = await vfxQuick()
      if (updated.length === 1) resultToast(one.report, nameOf(one.path), alert, one.path)
      else alert.showAlert({
        color: 'success', duration: 6000, title: `Updated ${updated.length} new mods`,
        description: `${namesMore(updated.map(u => nameOf(u.path)), updated.length, 3)}.${updated.every(u => u.report.placed?.trashed) ? ' The originals are in' : ''}`,
        link: updated.every(u => u.report.placed?.trashed) ? RECENTLY_DELETED : undefined,
      })
    }
    go = () => {
      if (running) { again = true; return }
      running = true
      void run().catch(e => console.error('[autoUpdate]', e)).finally(() => { running = false; if (again) { again = false; go() } })
    }
    const start = () => go()
    window.addEventListener(SCAN_DONE, start)
    window.addEventListener(UPDATE_FREE, start)
    window.addEventListener('focus', start) // a game that opened and closed between two looks said nothing
    // letting go of a lock nobody held is announced too, so only a real run's end counts
    let held = false
    const off = onRunChange(l => { if (l) held = true; else if (held) { held = false; go() } })
    return () => { go = () => {}; window.removeEventListener(SCAN_DONE, start); window.removeEventListener(UPDATE_FREE, start); window.removeEventListener('focus', start); off() }
  }, [])
  const on = useUiPref('update-new-mods')
  useEffect(() => { dropWaiting(!on) }, [on, mods])
  useEffect(() => { if (!gameRunning) go() }, [gameRunning, mods]) // a new mod can be checked before the list shows it
}

if (import.meta.env.DEV) {
  const p = 'C:/G/~mods/A_9999999_P.pak', b = 'C:/G/~mods/B_9999999_P.pak', v = (x: Partial<Verdict>): Verdict => ({ path: p, kind: 'vfx', reason: 'x', ...x })
  console.assert(nextFor(p, false, v({})) === 'wait' && nextFor(p, false) === 'wait', 'a new mod waits for its check')
  console.assert(nextFor(p, true, v({})) === 'update' && nextFor(p, true, v({ kind: 'risky' })) === 'update', 'Needs update and May crash are updated')
  console.assert(nextFor(p, true) === 'skip' && nextFor(p, true, v({ kind: 'unknown' })) === 'skip' && nextFor(p, true, v({ kind: 'broken' })) === 'skip', 'a mod no check flagged for an update is left alone')
  console.assert(nextFor(p, true, v({ offOnly: true })) === 'skip' && nextFor(p, true, v({ neverTouch: true })) === 'skip', 'nor one an update cannot rebuild')
  console.assert(nextFor(p, true, v({ usmapWait: 3 })) === 'wait', 'nor one whose mappings are not out')
  const zip = 'C:/D/Two.zip', row = (mod_name: string, variant?: string) => ({ path: zip, mod_name, variant }), said = (name: string, x: Partial<Verdict> = {}, variant?: string): Dropped => ({ from: zip, name, variant, verdict: v(x) })
  console.assert(updatesAfter([row('A'), row('B')], [0], [said('A')]) && !updatesAfter([row('A'), row('B')], [1], [said('A')]), 'the button: only for a mod left on')
  console.assert(updatesAfter([row('Two')], [0], [said('A')]) && !updatesAfter([row('Two')], [0], []), 'an archive of one mod goes by its own name')
  console.assert(!updatesAfter([row('A', 'Red'), row('A', 'Blue')], [1], [said('A', {}, 'Red')]), 'the same name in another folder is another mod')
  console.assert(!updatesAfter([row('A')], [0], [said('A', { usmapWait: 2 }), said('A', { kind: 'broken' }), said('A', { neverTouch: true })]), 'nor for one that waits or cannot be updated')
  console.assert(modsOf(['C:\\g\\~mods\\a_9999999_P.pak', 'C:\\g\\~mods\\a_9999999_P.utoc'], [{ path: p.replace('.pak', '.bak_repak') }, { path: b }]).map(m => m.path).join() === p.replace('.pak', '.bak_repak'), 'only the mods an install put in, on or off')
}
