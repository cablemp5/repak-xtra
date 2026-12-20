// repakxtra: five recent crashes, the evidence for each, and the next step
import { useEffect, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { FileSearch, Monitor, Layers, CircleHelp, ChevronRight, FolderOpen, ListChecks } from 'lucide-react'
import { useAlert } from '../components/AlertHandler'
import { nameKey } from './loadoutStore'
import { ModName, plural } from './modName'
import { type Crash, type RecentCrash, type ReportSource, onKey, recentCrashes, reportSource } from './setupReport'
import { openSuspects, replacedAfter } from './CrashSuspects'
import { type CrashFacts, externalCrash } from './crashTiers'
import { OPEN_BISECT } from './crashBisect'
import { whenText } from './crashTimeline'
import { copyText } from './CopySetupReport'
import { scrub } from './scrub'
import CrashLog, { summaryLine, useCrashLog } from './CrashLog'
import CrashChanges from './CrashChanges'

const NO_MODS: ReportSource['mods'] = []
type SavedCrash = RecentCrash & { facts: Crash | null }

async function readReport(c: RecentCrash): Promise<SavedCrash> {
  const facts = c.id ? await invoke<SavedCrash['facts']>('xtra_crash_by_id', { id: c.id }).catch(() => null) : null
  return { ...c, facts }
}

function reportAdvice(c: RecentCrash, facts: CrashFacts | null, mods: ReportSource['mods']) {
  const cause = externalCrash(facts)
  if (cause) return cause
  const title = c.type === 'Crash' ? 'Cause unknown' : c.type
  if (!c.asset) return { title, step: 'No game file was named. Check recent mod changes first.' }
  if (!c.held) return { title, step: 'Could not check which mods replace the reported file. Check recent changes.' }
  if (!c.held.length) return { title, step: c.onAt === 'now'
    ? 'No mods on now replace this file. Check recent changes.'
    : 'None of the installed mods on the saved list match this file now. Check recent changes.' }
  const one = c.held.length === 1
  if (c.onAt === 'now') return { title: null, step: one
    ? 'This mod matches now. Check if it was on at the crash.'
    : 'These mods match now. Check which were on at the crash.' }
  const keys = new Set(c.held.map(onKey))
  const active = mods.filter(m => m.enabled && keys.has(onKey(m.path)))
  const candidates = active.filter(m => !replacedAfter(m, c.time))
  const names = candidates.map(m => nameKey(m.path))
  const target = one ? 'the matching mod' : names.length < 3 ? names.join(' and ') : `${names.slice(0, -1).join(', ')}, and ${names[names.length - 1]}`
  const step = !active.length ? (one ? 'This match is already off.' : 'These matches are already off.') + ' Launch Rivals again.'
    : !candidates.length ? (active.length === 1 ? 'The matching file has changed' : 'The matching files have changed') + ' since the crash. ' + (facts && c.id ? 'Review mods for other matches.' : 'Launch Rivals again.')
    : `Try turning off ${target}, then relaunch Rivals.`
  return { title: null, step }
}

function duration(seconds: number) {
  const minutes = Math.floor(seconds / 60)
  return [minutes && `${minutes}m`, (!minutes || seconds % 60) && `${seconds % 60}s`].filter(Boolean).join(' ')
}

// Match the full file path, or the same error and stack. A repeated crash type alone says very little.
function repeatNote(c: SavedCrash, reports: SavedCrash[]) {
  const f = c.facts
  if (!f) return ''
  const count = reports.filter(({ facts: other }) => f.asset_path
    ? other?.asset_path === f.asset_path
    : f.message && f.stack?.length && other?.message === f.message && other.stack?.join('\n') === f.stack.join('\n')).length
  return count > 1 ? `Same ${f.asset_path ? 'file' : 'error'} in ${count} reports` : ''
}

function matchAction(count: number, path?: string | null) {
  const asset = /\/Meshes\/(?:SK|SM)_/i.test(path ?? '') ? 'model' : /\/Textures\/T_/i.test(path ?? '') ? 'texture' : 'file'
  const verb = count === 1 ? 'replaces' : `and ${plural(count - 1, 'other')} replace`
  return `${verb} the ${asset} named in the crash report`
}

function ReportRow({ c, reports, mods }: { c: SavedCrash; reports: SavedCrash[]; mods: ReportSource['mods'] }) {
  const alert = useAlert()
  const [open, setOpen] = useState(false)
  const { summary, why } = useCrashLog(c.id)
  const f = c.facts
  const { title, step } = reportAdvice(c, f, mods)
  const names = c.held?.map(nameKey) ?? []
  const match = title === null
  const [Icon, badge] = match ? [FileSearch, 'File match']
    : f?.oom || f?.faulting_class === 'GPU driver' ? [Monitor, 'System']
    : externalCrash(f) ? [Layers, 'Software'] : [CircleHelp, 'Unknown']
  const action = match ? matchAction(names.length, f?.asset_path) : ''
  const operation = match && f?.message?.match(/\bwhile (reading|loading) (?:an? |the )?(mesh|texture)\b/i)
  const line = [operation && `Rivals crashed while ${operation[1]?.toLowerCase()} a ${operation[2]?.toLowerCase() === 'mesh' ? 'model' : 'texture'}.`, summary && summaryLine(summary)].filter(Boolean).join(' ')
  const source = c.onAt === 'now' ? 'No saved mod list. These matches are enabled now.' : 'Checked installed files against the saved list of enabled mods.'
  const session = [
    f?.seconds_since_start != null && `Played ${duration(f.seconds_since_start)}`,
    summary && plural(summary.mounted.length, 'mod') + ' loaded',
    match && c.onAt === 'now' && 'No saved mod list',
    repeatNote(c, reports),
  ].filter(Boolean).join(' · ')
  const clue = [
    match && c.type !== 'Crash' && c.type,
    c.asset && 'File ' + c.asset,
    f?.faulting_module && 'Module ' + f.faulting_module,
    f?.faulting_class === 'GPU driver' && f.gpu_driver && 'Driver ' + f.gpu_driver,
  ].filter(Boolean).join(' · ')
  const fields = [
    ['Error', f?.message || c.type],
    ['Details', f?.detail],
    ['Reported file', f?.asset_path || c.asset],
    ['Matching mods', names.length ? names.join(', ') : null],
    ['Module', f?.faulting_module],
    ['Thread', f?.thread],
    ['Graphics', [f?.gpu, f?.gpu_driver, f?.rhi].filter(Boolean).join(' · ')],
    ['Game build', f?.build_version],
  ] as const
  const stack = f?.stack?.join('\n')
  const details = fields.flatMap(([key, value]) => value ? [key + ' · ' + value] : [])
  const copy = async () => {
    try {
      await copyText(scrub([whenText(c.time), title ?? `${names[0]} ${action}`, session, line, step, ...details, names.length && source, stack].filter(Boolean).join('\n')))
      alert.success('Report copied')
    } catch (e) { alert.error('Could not copy report', String(e)) }
  }
  return (
    <li className="rd-row crs-row">
      <button type="button" className="crs-summary" aria-expanded={open} onClick={() => setOpen(!open)}>
        <span className="clue-tag" data-kind={badge}><Icon size={14} aria-hidden="true" />{badge}</span>
        {match && names[0] ? <span className="rd-name crs-match">
          <ModName name={names[0]} /><span>{action}</span>
        </span> : <span className="rd-name">{title === 'Cause unknown' ? 'Game crash' : title}</span>}
        <span className="rd-meta crs-time">{whenText(c.time)}</span>
        <ChevronRight size={15} className="su-caret" aria-hidden="true" />
      </button>
      <div className="rd-text">
        {session && <span className="rd-meta crs-session">{session}</span>}
        {clue && !open && !line && <span className="rd-meta">{clue}</span>}
        {line && <span className="rd-meta">{line}</span>}
        <div className="crs-step">
          <span>{step}</span>
          {c.id && f && !externalCrash(f) && <button type="button" className="lo-text-btn" onClick={() => openSuspects({ ...f, crash_folder: c.id })}>Review mods</button>}
        </div>
        {open && <div className="crs-extra">
          <div className="crs-detail-head">
            <h4>Report details</h4>
            <button type="button" className="lo-text-btn" onClick={copy}>Copy report</button>
          </div>
          <dl className="crs-fields">
            {fields.map(([key, value]) => value && <div key={key}>
              <dt>{key}</dt>
              <dd>{value}{key === 'Matching mods' && <span className="crs-source">{source}</span>}</dd>
            </div>)}
          </dl>
          {stack && <details className="crs-stack">
            <summary>Call stack</summary>
            <pre className="cs-sub">{stack}</pre>
          </details>}
          {why && <span className="rd-meta">{why}</span>}
          {c.id && summary && <CrashLog id={c.id} time={c.time} alert={alert} modPaths={mods.map(m => m.path)} summary={summary} />}
          {c.id && <CrashChanges id={c.id} />}
        </div>}
      </div>
    </li>
  )
}

export default function CrashReports() {
  const alert = useAlert()
  const [crashes, setCrashes] = useState<SavedCrash[] | null>(null)
  const mods = reportSource.get?.().mods ?? NO_MODS
  useEffect(() => {
    let live = true
    recentCrashes(mods.map(m => m.path), mods.filter(m => m.enabled).map(m => m.path)).then(async list => {
      if (!live) return
      const reports = await Promise.all(list.map(readReport))
      if (live) setCrashes(reports)
    })
    return () => { live = false }
  }, [mods])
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
                {crashes.map(c => <ReportRow key={c.id ?? c.time} c={c} reports={crashes} mods={mods} />)}
              </ul>
            )}
      </div>
    </div>
  )
}

if (import.meta.env.DEV) {
  console.assert(matchAction(1, '/Game/Meshes/SK_A') === 'replaces the model named in the crash report' && matchAction(2).startsWith('and 1 other replace'), 'explain a match without claiming a cause')
  console.assert(duration(754) === '12m 34s' && duration(0) === '0s', 'show session length even for startup crashes')
  const f = { id: 'a', time: 1, asset_path: '/Game/A/Skin' }
  const a = { type: 'Crash', time: 1, facts: f }
  const b = { ...a, facts: { ...f, id: 'b', asset_path: '/Game/B/Skin' } }
  console.assert(!repeatNote(a, [a, b]) && repeatNote(a, [a, { ...b, facts: f }]).includes('2 reports'), 'different folders can contain files with the same name')
  const mod = { path: 'A.pak', enabled: true }
  const report = { time: 10, type: 'Crash', asset: 'File', held: [mod.path], onAt: 'crash' as const }
  const summary = (m = mod, c: RecentCrash = report) => reportAdvice(c, null, [m])
  console.assert(reportAdvice(report, { oom: true }, [mod]).title?.includes('memory'), 'memory takes priority over file matches')
  const newer = { path: 'B.pak', enabled: true, modified_date: 12 }
  const mixed = { ...report, held: [mod.path, newer.path] }
  console.assert(reportAdvice(mixed, null, [mod, newer]).step.includes('turning off A,'), 'mixed copies should name the one unchanged match')
  const third = { path: 'C.pak', enabled: true }
  const advice = reportAdvice({ ...mixed, held: [mod.path, newer.path, third.path] }, null, [mod, newer, third])
  console.assert(advice.step.includes('A and C'), 'name only the unchanged candidates')
  console.assert(reportAdvice({ ...mixed, onAt: 'now' }, null, [newer]).step.includes('now'), 'missing history takes priority over modified dates')
  console.assert(summary(mod, { ...report, held: [] }).step.includes('installed'), 'deleted files cannot be checked')
  console.assert(summary().step.includes('turning off'), 'an active file match can be tested')
  console.assert(summary({ ...mod, enabled: false }).step.includes('already off'), 'do not tell the user to turn off a disabled match')
  console.assert(reportAdvice(report, null, [{ ...mod, modified_date: 12 }]).step.includes('changed'), 'a different copy is not the same evidence')
  console.assert(!reportAdvice({ ...report, id: 'gone' }, null, [{ ...mod, modified_date: 12 }]).step.includes('Review mods'), 'missing report details cannot offer Review mods')
  console.assert(summary(mod, { ...report, held: undefined }).step.includes('Could not'), 'failed file checks are not empty matches')
  console.assert(summary(mod, { ...report, onAt: 'now' }).step.includes('now'), 'distinguish current matches from saved ones')
}
