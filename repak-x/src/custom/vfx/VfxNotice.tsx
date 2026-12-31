// repakxtra: the banner for mods a game update broke. Update runs from here: it shows the run, then how it ended
import { useEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { emitTo, listen } from '@tauri-apps/api/event'
import { AlertTriangle, Check, CircleArrowUp } from 'lucide-react'
import { needsUpdater, useBrokenVersion, verdictOf } from '../brokenMods'
import { modKey, useView } from '../loadoutStore'
import { showLoadout } from '../showInLibrary'
import { useUiPref } from '../uiPrefs'
import { useScanRun } from '../scanProgress'
import { raiseWindow } from '../raiseWindow'
import { FIXED_EVENT, OPEN_LOADOUT_EVENT, PROGRESS_EVENT, STOP_EVENT, openUpdater, sendToVfx, type Fixed, type Progress } from './handoff'
import { onRunChange, readSafety, runLock } from './prefs'
import { cue } from '../sounds'
import { needHead, needLine, progressText } from './updaterText'
import './vfx.css'

type Mod = { path: string; utoc_path?: string | null; modified_date?: number; file_size?: number }
// the game build and mod versions already shown; a dismissal saved with no mod list resurfaces once
const DISMISSED = 'repakxtra.vfxNotice'

// the last field once told a waiting mod apart: kept, so a dismissal saved before still holds
const noticeModKey = (m: Mod) => JSON.stringify([modKey(m.path), m.modified_date ?? 0, m.file_size ?? 0, false])
/** Removing or fixing a dismissed mod stays quiet. New mods, file versions, or mods that no longer wait show the notice. */
export function noticeDismissed(saved: string | null, updated: number, keys: string[]): boolean {
  if (!saved) return false
  try {
    const value: unknown = JSON.parse(saved)
    return Array.isArray(value) && value[0] === updated && keys.every(k => value.includes(k))
  } catch { return false }
}

/** Whether the updater can update a mod now: one whose new game files are not out yet joins later, until then there is nothing to press. */
const updatable = (path: string) => needsUpdater(path, verdictOf(path)) && !verdictOf(path)?.usmapWait

/** The count on the Mod Updater tab while any mod needs a VFX update (hidden with the problem badges). */
export function VfxDot({ mods }: { mods: Mod[] }) {
  useBrokenVersion()
  const shown = useUiPref('broken')
  const n = mods.filter(m => updatable(m.path)).length
  return shown && n ? <span className="mod-state-count hdr-count is-amber" aria-label={`${n} VFX ${n === 1 ? 'mod needs' : 'mods need'} an update`}>{n}</span> : null
}

export default function VfxNotice({ mods, reload }: { mods: Mod[]; reload: () => void }) {
  const shown = useUiPref('broken') // Settings can hide problem badges, this goes with them
  // a run of the checks can still clear or change a quick check's May crash (a new install's date rule): the strip waits for its end
  const checking = useScanRun().running
  const [updated, setUpdated] = useState(0)
  const [dismissed, setDismissed] = useState(() => localStorage.getItem(DISMISSED))
  // counts the same mods as Needs an update, and a fixed original leaves the count at once, not at the next check
  const [running, setRunning] = useState(false)
  const [done, setDone] = useState<Set<string>>(new Set())
  const stale = mods.filter(m => updatable(m.path) && !done.has(modKey(m.path)))
  const version = useBrokenVersion()
  const clearDone = useRef(false) // the run ended: the next check's answers replace the ones counted down
  useEffect(() => { if (clearDone.current) { clearDone.current = false; setDone(new Set()) } }, [version])
  useEffect(() => {
    void runLock().then(l => setRunning(Boolean(l)))
    return onRunChange(l => { setRunning(Boolean(l)); if (!l) clearDone.current = true })
  }, [])
  const wasShown = useRef(false) // once shown it stays through the checks an update's reloads start
  const reloadRef = useRef(reload)
  reloadRef.current = reload

  useEffect(() => {
    if (stale.length) invoke<{ updated: number }>('xtra_game_build').then(b => setUpdated(b.updated)).catch(() => {})
  }, [stale.length])

  // each update leaves the count at once
  useEffect(() => {
    const un = listen<Fixed>(FIXED_EVENT, e => {
      if (e.payload?.from) { const k = modKey(e.payload.from); setDone(d => new Set(d).add(k)) }
      if (!e.payload?.deferReload) reloadRef.current()
    })
    return () => { un.then(f => f()) }
  }, [])

  const [run, setRun] = useState<Progress | null>(null)
  useEffect(() => {
    const un = listen<Progress>(PROGRESS_EVENT, e => setRun(e.payload.phase === 'idle' ? null : e.payload))
    return () => { un.then(f => f()) }
  }, [])
  const view = useView()
  useEffect(() => {
    if (run?.phase === 'done') {
      // oxlint-disable-next-line no-restricted-globals -- a real delay: the finished banner is read, then leaves by itself
      const t = setTimeout(() => setRun(null), 3500)
      return () => clearTimeout(t)
    }
    if (view === 'updater' && run && ['done', 'failed', 'blocked'].includes(run.phase)) setRun(null) // its page says it
  }, [run, view])

  // the Galacta Converter's "In <loadout>" tag: that loadout's page, here, in front
  useEffect(() => {
    const un = listen<string>(OPEN_LOADOUT_EVENT, async e => {
      showLoadout(e.payload)
      const { getCurrentWindow } = await import('@tauri-apps/api/window')
      await raiseWindow(getCurrentWindow()).catch(() => {})
    })
    return () => { un.then(f => f()) }
  }, [])

  const n = stale.length
  const keys = stale.map(noticeModKey)
  const seen = JSON.stringify([updated, ...keys])
  const hidden = !shown || !n || !updated || noticeDismissed(dismissed, updated, keys)
  if (hidden) wasShown.current = false
  if (!run && (hidden || (checking && !running && !wasShown.current))) return null
  if (!hidden) wasShown.current = true
  const { tone, head, sub } = run ? progressText(run)
    : { tone: 'need', head: needHead(n), sub: needLine(n, updated, readSafety() !== 'on' && stale.some(m => verdictOf(m.path)?.kind === 'risky')) }
  const Icon = tone === 'run' ? CircleArrowUp : tone === 'ok' ? Check : AlertTriangle
  const show = () => { setRun(null); openUpdater() }
  const update = () => {
    cue('select')
    setRun({ phase: 'starting', total: n })
    sendToVfx(stale.map(m => m.path), true, true)
  }
  const waits = run?.phase === 'game' || (run?.phase === 'starting' && run.why) // held up by something else, so it can be called off
  // one element for every state: the text changes in place, so its shimmer never starts over
  return (
    <div className={`vfx-notice is-${tone}`} role="status">
      <Icon size={20} className="vfx-notice-icon" aria-hidden="true" />
      <p><strong className="vfx-notice-head"><span className={tone === 'run' ? 't-shimmer' : undefined}>{head}</span></strong><span className="vfx-notice-sub">{sub}</span></p>
      {!run && <>
        <button type="button" className="lo-text-btn" onClick={() => { localStorage.setItem(DISMISSED, seen); setDismissed(seen) }}
          title="Hide this until another mod needs an update or the game changes">Not now</button>
        <button type="button" className="btn-primary" onClick={update}>Update</button>
      </>}
      {waits && <button type="button" className="lo-text-btn" onClick={() => { setRun(null); void emitTo('main', STOP_EVENT) }}>Not now</button>}
      {run?.phase === 'failed' && <button type="button" className="lo-text-btn" onClick={() => setRun(null)}>OK</button>}
      {run?.phase === 'failed' && !run.failed && n > 0 && <button type="button" className="btn-primary" onClick={update}>Try again</button>}
      {run?.phase === 'failed' && run.failed ? <button type="button" className="btn-primary" onClick={show}>See which</button> : null}
      {run?.phase === 'blocked' && <button type="button" className="btn-primary" onClick={show}>See what to do</button>}
    </div>
  )
}

if (import.meta.env.DEV) {
  const a = { path: 'C:/Game/~mods/A_9999999_P.pak', modified_date: 10, file_size: 20 }
  const key = noticeModKey(a)
  const saved = JSON.stringify([100, key, 'another-mod'])
  console.assert(noticeDismissed(saved, 100, [key]), 'fixing or removing another dismissed mod stays quiet')
  console.assert(!noticeDismissed(saved, 100, [key, 'new-mod']), 'newly flagged mods show a banner on the same build')
  console.assert(!noticeDismissed(saved, 200, [key]), 'a new game build shows the banner again')
  console.assert(!noticeDismissed('100', 100, [key]) && !noticeDismissed('100:waiting', 100, [key]), 'old dismissals do not hide newly installed mods')
  console.assert(!noticeDismissed(JSON.stringify([100, key.replace('false', 'true')]), 100, [key]), 'a mod dismissed while it waited shows the banner once it can be updated')
  console.assert(!noticeDismissed(saved, 100, [noticeModKey({ ...a, modified_date: 11 })]), 'a newly installed version at the same path shows the banner')
  console.assert(noticeDismissed(saved, 100, [noticeModKey({ ...a, path: a.path.replace('.pak', '.bak_repak') })]), 'toggling a mod does not reset dismissal')
  console.assert(!noticeDismissed('{bad', 100, [key]), 'invalid saved data cannot hide a warning')
}
