// repakxtra: Setup's snapshot card makes a full copy of ~mods, the bypass files, and the loadouts and settings (backupApp.ts) before a Steam verify, reinstall or update
import { useEffect, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { open as pickFile, save as pickSave } from '@tauri-apps/plugin-dialog'
import ConfirmRow from './ConfirmRow'
import { pageForBackup, restoreApp } from './backupApp'
import { Archive, History, Import, RotateCw } from 'lucide-react'
import { InstallTrack, useFinished } from './installTrack'
import { SetupRow, setupBtn } from './SetupRow'
import type { useAlert } from '../components/AlertHandler'

type Alert = ReturnType<typeof useAlert>
export type Snapshot = { id: string; created: number; files: number; bytes: number }

export const size = (b: number) => b >= 1e9 ? `${(b / 1e9).toFixed(1)} GB` : b >= 1e6 ? `${Math.round(b / 1e6)} MB` : b > 0 ? `${Math.max(1, Math.round(b / 1e3))} KB` : '0 bytes'
const when = (s: number) => new Date(s * 1000).toLocaleString(undefined, { month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' })
const plural = (n: number, w: string) => `${n} ${w}${n === 1 ? '' : 's'}`

export function SnapshotCard({ alert, gamePath }: { alert: Alert; gamePath: string }) {
  const [list, setList] = useState<Snapshot[] | null>(null)
  const [estimate, setEstimate] = useState<[number, number] | null>(null)
  const [busy, setBusy] = useState<string | null>(null)
  const [asking, setAsking] = useState<string | null>(null) // the snapshot whose Delete asks first, in its own row
  const [failed, setFailed] = useState<string | null>(null)
  const { finished, finish } = useFinished()
  const refresh = (listed = false) => {
    // a failed read says so, it never reads as None yet
    if (!listed) invoke<Snapshot[]>('snapshot_list').then(l => { setList(l); setFailed(null) }).catch(e => setFailed(String(e)))
    invoke<[number, number]>('snapshot_estimate').then(setEstimate).catch(() => {})
  }
  useEffect(() => refresh(), [])
  // `f` returns true when it read the list itself: counting it reads every backup's folder
  const run = async (what: string, f: () => Promise<boolean | void>) => {
    let listed = false
    setBusy(what)
    try { listed = await f() === true } catch (e) { alert.warning('Backups', String(e)) } finally { setBusy(null); refresh(listed) }
  }
  // making one keeps the newest 3 in all: imports can leave more, so it can drop several (newest first in the list)
  const drops = list && list.length >= 3 ? list.slice(2) : []
  const dropText = !drops.length ? '' : drops.length === 1 ? `the oldest one, from ${when(drops[0].created)}`
    : `the ${drops.length} oldest, from ${when(drops[drops.length - 1].created)} to ${when(drops[0].created)}`
  const make = () => run('make', async () => {
    const s = await invoke<Snapshot>('snapshot_create', { page: pageForBackup() })
    // repakxtra: "Removed" only for the old ones really gone (the backend's prune can fail on a file in use)
    const after = await invoke<Snapshot[]>('snapshot_list').catch(() => null)
    if (after) setList(after)
    finish('make')
    const kept = after ? drops.filter(d => after.some(x => x.id === d.id)).length : 0
    const pruned = !drops.length ? '' : !after ? ' Could not check that the older ones were removed.' : kept ? ` Could not remove ${plural(kept, 'older backup')}. Delete ${kept === 1 ? 'it' : 'them'} below.` : ` Removed ${dropText}.`
    alert[kept || (drops.length && !after) ? 'warning' : 'success']('Backup saved', `${plural(s.files, 'file')}, ${size(s.bytes)}, with your loadouts and settings.${pruned} You can verify game files in Steam now.`)
    return Boolean(after)
  })
  // a .zip of a snapshot or of mod files becomes the newest snapshot (snapshot_import keeps only mod files)
  const importZip = async () => {
    const f = await pickFile({ title: 'A backup or mod files zip', filters: [{ name: 'Zip', extensions: ['zip'] }] }).catch(() => null)
    if (typeof f !== 'string') return
    await run('import', async () => {
      const s = await invoke<Snapshot>('snapshot_import', { path: f })
      alert.success('Backup imported', `${plural(s.files, 'mod file')}, ${size(s.bytes)}. Restore puts them back when they go missing.`)
    })
  }
  // its mod files as a .zip to keep elsewhere or move to another PC (Import reads it back)
  const exportZip = async (s: Snapshot) => {
    const day = new Date(s.created * 1000).toISOString().slice(0, 10)
    const to = await pickSave({ title: 'Export backup', defaultPath: `repakxtra-backup-${day}.zip`, filters: [{ name: 'Zip', extensions: ['zip'] }] }).catch(() => null)
    if (!to) return
    await run(`export:${s.id}`, async () => {
      const n = await invoke<number>('snapshot_export', { id: s.id, path: to })
      alert.success('Backup exported', `${plural(n, 'mod file')} saved. Import reads it back.`)
    })
  }
  const restore = (id: string) => run(`restore:${id}`, async () => {
    const r = await invoke<{ mods: number; setup: number }>('snapshot_restore', { id, gamePath })
    if (r.mods + r.setup) window.dispatchEvent(new Event('bypass-changed')) // Setup's rows and status line read it again
    const app = await restoreApp(id, gamePath)
    const back = [r.mods && plural(r.mods, 'mod file'), r.setup && plural(r.setup, 'bypass file'), ...app.back].filter(Boolean)
    const what = back.length ? `Put back: ${back.join(', ')}.` : app.failed.length ? '' : 'Nothing was missing.'
    alert[app.failed.length ? 'warning' : 'success'](app.failed.length ? 'Backup partly restored' : 'Backup restored', [what, ...app.failed, ...app.notes].filter(Boolean).join(' '), { keep: true })
  })
  const remove = (id: string) => run(`delete:${id}`, async () => { setAsking(null); await invoke('snapshot_delete', { id }) })
  const locked = Boolean(busy || asking)

  return (
    <section className="su-card is-row su-snapshots">
      <SetupRow name="Backups" warn={Boolean(failed)} note={failed}
        line={failed ? 'Could not read your backups.' : drops.length ? `You have ${list!.length} backups, and 3 are kept. A new one replaces ${dropText}.`
          : 'Saves your mods, bypass files, loadouts, and repakxtra settings. Restore puts back what goes missing.'}
        right={failed ? <button type="button" className={setupBtn()} disabled={locked} onClick={() => refresh()}><RotateCw size={14} aria-hidden="true" />Try again</button> : <>
          <button type="button" className={setupBtn()} disabled={locked || !list} onClick={importZip} title="Reads a .zip of a backup or of mod files">
            <Import size={14} aria-hidden="true" />{busy === 'import' ? 'Importing…' : 'Import'}</button>
          {/* only once the list is read: the line about the oldest one has to be right before a new one can drop it */}
          <button type="button" className={setupBtn()} disabled={locked || !list} onClick={make}><Archive size={14} aria-hidden="true" />{busy === 'make' ? 'Copying…' : 'Make a backup'}</button>
        </>}
        more={<div className="su-row-text">
          <p>Make one before you verify game files in Steam, reinstall, or move the game. Later changes stay, except that a setting at its default goes back to the one in the backup. Restore never changes the launcher, the safety settings, or which warnings show.</p>
          <p>Loadout pictures and videos are not saved, so keep a copy of any you added. To make the previews again, click Generate all previews in Loadouts.</p>
          <p>{estimate ? `${plural(estimate[0], 'file')}, about ${size(estimate[1])} each. ` : ''}The newest 3 are kept.</p>
        </div>} />
      {finished === 'make' && !failed && <InstallTrack text="" share={null} done={`${list?.length ?? 1} saved, made just now`} />}
      {list && list.length > 0 && <ul className="su-parts">
        {list.map(s => (
          <li key={s.id} className="su-part">
            <History size={16} className="su-risk-icon" aria-hidden="true" />
            <div className="su-part-text">
              <b>{when(s.created)}</b>
              <span>{plural(s.files, 'file')} · {size(s.bytes)}</span>
            </div>
            <span className="su-part-links">
              <button type="button" className="su-link" disabled={locked} onClick={() => restore(s.id)}
                title="Puts back files and loadouts that are gone, and settings that are at their defaults. Never overwrites a file or a loadout, and never changes the launcher, a safety setting, or a warning">{busy === `restore:${s.id}` ? 'Restoring…' : 'Restore'}</button>
              <button type="button" className="su-link" disabled={locked} onClick={() => void exportZip(s)}
                title="Saves its mod files as a .zip, to keep elsewhere or import on another PC. Loadouts and settings stay out">{busy === `export:${s.id}` ? 'Exporting…' : 'Export'}</button>
              <button type="button" className="su-link" disabled={locked} onClick={() => setAsking(s.id)}>{busy === `delete:${s.id}` ? 'Deleting…' : 'Delete'}</button>
            </span>
            {/* asks in its own row, naming it, like Setup's other removes (Law of Proximity) */}
            {asking === s.id && <ConfirmRow text={`Delete the ${when(s.created)} backup (${size(s.bytes)})? Your mods stay.`}
              yes="Delete" onYes={() => remove(s.id)} onNo={() => setAsking(null)} />}
          </li>
        ))}
      </ul>}
    </section>
  )
}

/** At start: when much of the newest snapshot is gone (a verify, reinstall, or update), offer to open Setup and restore. */
let lossChecked = false // once per app start, even when React mounts Setup's button twice
export function checkSnapshotLoss(alert: Alert, openSetup: () => void) {
  if (lossChecked) return
  lossChecked = true
  invoke<[Snapshot, number, number] | null>('snapshot_missing').then(r => {
    if (!r) return
    const [s, mods, setup] = r
    // shortcut: half the snapshot gone stands in for "not a few deliberate deletes", tune it if people report noise
    if (mods * 2 < s.files && setup === 0) return
    const what = [mods && plural(mods, 'mod file'), setup && plural(setup, 'bypass file')].filter(Boolean).join(' and ')
    const id = alert.warning('Files missing since your backup', `${what} from your backup of ${when(s.created)} are gone. A game update or a Steam verify can do this. If you removed them yourself, make a new backup to stop this notice.`, {
      duration: 15000,
      action: { label: 'Restore…', onClick: () => { alert.dismissAlert(id); openSetup() } },
    })
  }).catch(() => {})
}
