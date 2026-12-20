// repakxtra: the game's five newest crashes, the file each loaded, and the installed mods that replace it
import { useEffect, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { FolderOpen, ListChecks } from 'lucide-react'
import { useAlert } from '../components/AlertHandler'
import { nameKey } from './loadoutStore'
import { ModName } from './modName'
import { type RecentCrash, recentCrashes, reportSource } from './setupReport'
import { OPEN_BISECT } from './crashBisect'
import CrashLog from './CrashLog'
import CrashChanges from './CrashChanges'

const when = (secs: number) => new Date(secs * 1000).toLocaleString(undefined, { year: 'numeric', month: 'numeric', day: 'numeric', hour: 'numeric', minute: '2-digit', second: '2-digit' })

export default function CrashReports() {
  const alert = useAlert()
  const [crashes, setCrashes] = useState<RecentCrash[] | null>(null)
  const [modPaths, setModPaths] = useState<string[]>([])
  useEffect(() => {
    let live = true
    const mods = reportSource.get?.().mods ?? []
    setModPaths(mods.map(m => m.path))
    recentCrashes(mods.map(m => m.path), mods.filter(m => m.enabled).map(m => m.path)).then(c => { if (live) setCrashes(c) })
    return () => { live = false }
  }, [])
  const openFolder = () => invoke<string>('get_crash_log_path')
    .then(path => invoke('open_in_explorer', { path }))
    .catch(e => alert.error('Could not open crash reports', String(e)))

  return (
    <div className="setting-section">
      <div className="crs-head">
        <h3>Crash reports</h3>
        <span className="crs-actions">
          {/* any time, not only after a crash toast: the game may have crashed while repakxtra was closed */}
          <button type="button" className="lo-text-btn" onClick={() => window.dispatchEvent(new Event(OPEN_BISECT))}><ListChecks size={14} aria-hidden="true" /> Find the crashing mod</button>
          <button type="button" className="lo-text-btn" onClick={openFolder}><FolderOpen size={14} aria-hidden="true" /> Open reports folder</button>
        </span>
      </div>
      <div className="setting-group">
        {crashes === null
          ? <p className="rd-empty">Loading…</p>
          : crashes.length === 0
            ? <p className="rd-empty">No crashes found.</p>
            : (
              <ul className="rd-list">
                {crashes.map(c => (
                  <li key={c.id ?? c.time} className="rd-row crs-row">
                    <div className="rd-text">
                      <span className="rd-meta crs-time">{when(c.time)}</span>
                      <span className="rd-name">{c.asset ? <>Report mentions <b>{c.asset}</b></> : `Crashed (${c.type})`}</span>
                      {!c.asset && <span className="rd-meta">The report didn’t name a file. Check recent changes below.</span>}
                      {c.asset && (
                        <span className="rd-meta">
                          {!c.held ? 'Could not check which mods replace that file.'
                            : !c.held.length ? (c.onAt === 'crash' ? 'None of the mods that were on replace that file.' : 'None of the mods on now replace that file.')
                            : <>{c.onAt === 'crash' ? 'Replaced this file at the crash:' : 'Replace this file now:'} {c.held.map((p, i) => <span key={p}>{i ? ', ' : ''}<ModName name={nameKey(p)} /></span>)}</>}
                        </span>
                      )}
                      {c.id && <CrashLog id={c.id} time={c.time} alert={alert} modPaths={modPaths} />}
                      {c.id && <CrashChanges id={c.id} />}
                    </div>
                  </li>
                ))}
              </ul>
            )}
      </div>
      <p className="setting-subtext crs-note">
        A file match is a clue. Turn off the matching mod and retry to test it.
      </p>
    </div>
  )
}
