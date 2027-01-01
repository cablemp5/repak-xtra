// repakxtra: it reopens on start while a test is saved, so a restart never leaves mods switched off
import { useEffect, useMemo, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { motion } from 'framer-motion'
import { Check, CircleCheck, CircleHelp, CircleX, Gamepad2, RotateCcw, TriangleAlert, Undo2 } from 'lucide-react'
import { useDialogFocus } from './dialogFocus'
import { type Bisect, type Outcome, OPEN_BISECT, answerBisect, estimate, estimateLikely, firstTest, gameOpen, gameRunning, likelyIn, pauseBisect, readBisect, restoreBisect, resumeBisect, returnTo, startBisect, suspects, testOff, testStem as stem } from './crashBisect'
import { Step } from './FirstRun'
import { type KeepDeps, turnOffWithUndo } from './keepOne'
import { isModLoader, nameKey } from './loadoutStore'
import { recentCrashes } from './setupReport'
import { ModName, plural } from './modName'
import { cue } from './sounds'
import { stretchModsUnwanted } from './StretchSetting'
import { APP_NAME } from './edition'

type Mod = { path: string; enabled?: boolean }
type End = Exclude<Outcome, { kind: 'run' }>
/** resumed: a saved test reopened after a restart, checked first since the game may have been played meanwhile */
type View = { step: 'intro'; reportId?: string } | { step: 'test'; run: Bisect; resumed?: boolean } | { step: 'end'; end: End; last: Bisect }
/** The selected crash report: when, the file it names, and the mods on now that replace it (tested first). */
type Hint = { time: number; asset: string; likely: string[] }
type Listed = { id?: string; time: number; crash_type?: string | null; asset_path?: string | null }
const when = (secs: number) => new Date(secs * 1000).toLocaleString(undefined, { month: 'short', day: 'numeric', hour: 'numeric', minute: '2-digit' })

/** `asked`: the event it was opened with, none when a saved test brings it back. */
export default function BisectPanel({ asked, deps, mods }: { asked: Event | null; deps: KeepDeps; mods: Mod[] }) {
  const [view, setView] = useState<View | null>(() => { const r = readBisect(); return r ? { step: 'test', run: r, resumed: true } : asked && { step: 'intro', reportId: (asked as CustomEvent<string>).detail } })
  const [busy, setBusy] = useState(false)
  // what went wrong stays in the dialog, next to the controls it is about, not in a toast behind or over it
  const [note, setNote] = useState<{ title: string; text: string } | null>(null)
  // open now: a warning from a step that ends after it closed (Turn it off's Undo) is the app's toast instead
  const shown = useRef(false)
  shown.current = Boolean(view)
  const d: KeepDeps = useMemo(() => {
    const say = (fallback: (title: string, text?: string) => number) => (title: string, text?: string) => {
      if (!shown.current) return fallback(title, text)
      cue('warning'); setNote({ title, text: text ?? '' }); return -1
    }
    return { ...deps, alert: { ...deps.alert, warning: say(deps.alert.warning), error: say(deps.alert.error) } }
  }, [deps])
  // Esc closes only where nothing is switched: mid-test Esc does nothing and never reaches Settings behind
  const { ref, onKeyDown } = useDialogFocus(Boolean(view), view && view.step !== 'test' && !busy ? () => { cue('close'); setNote(null); setView(null) } : () => {})
  // undefined while the crash is read: Start waits for it, so the first split is the one the intro shows
  const [hint, setHint] = useState<Hint | null | undefined>(null)
  const intro = view?.step === 'intro'
  const reportId = intro ? view.reportId : undefined
  useEffect(() => {
    if (!intro) return
    let live = true
    setHint(undefined)
    const onNow = suspects(mods).map(m => m.path)
    // An unavailable older report falls back to plain halves, never a different crash.
    const read = invoke<Listed[]>('xtra_recent_crashes').then(list => {
      const c = reportId ? list.find(item => item.id === reportId) : list[0]
      return c?.asset_path ? recentCrashes(onNow, onNow, [c]) : []
    })
    Promise.race([read, new Promise<never>((_, no) => setTimeout(() => no(new Error('slow')), 10000))]).then(([c]) => {
      const likely = likelyIn(onNow, onNow.filter(p => c?.held?.some(h => stem(h) === stem(p))))
      if (live) setHint(c?.asset && likely.length ? { time: c.time, asset: c.asset, likely } : null)
    }).catch(() => { if (live) setHint(null) })
    return () => { live = false }
  }, [intro, reportId])   // once per opening: the line does not change under the reader
  useEffect(() => {
    const open = (event: Event) => {
      cue('open')
      setNote(null)
      const r = readBisect()
      setView(r ? { step: 'test', run: r, resumed: true } : { step: 'intro', reportId: (event as CustomEvent<string>).detail })
    }
    if (asked) cue('open')
    window.addEventListener(OPEN_BISECT, open)
    return () => window.removeEventListener(OPEN_BISECT, open)
  }, [])
  if (!view) return null

  const on = suspects(mods)
  const loader = mods.some(m => m.enabled !== false && isModLoader(m.path))
  const work = async (fn: () => Promise<View | null>) => {
    setBusy(true)
    setNote(null)
    let v: View | null = null
    try { v = await fn() } catch (e) { d.alert.warning('Something went wrong', String(e)) } finally { setBusy(false) }
    if (v) { setView(v); return }
    // a switch that half failed keeps its test saved: show that test, where Stop and restore mods can put mods back
    const saved = readBisect()
    if (saved && JSON.stringify(saved) !== JSON.stringify(view.step === 'test' ? view.run : null)) setView({ step: 'test', run: saved, resumed: true })
  }
  const close = () => { cue('close'); setNote(null); setView(null) }
  const stop = (run: Bisect) => work(async () => {
    const missing = await restoreBisect(d, run)
    if (!missing) return null
    if (run.outcome) {
      const last = { ...run, restoring: undefined, outcome: undefined }
      return { step: 'end', end: { ...run.outcome, missing }, last }
    }
    if (missing.length) return { step: 'end', end: { kind: 'partial', missing }, last: run }
    close()
    deps.alert.success('Mods restored', `${plural(run.start.length, 'mod')} back on.`)
    return null
  })
  const title = view.step !== 'end' ? 'Find the crashing mod'
    : view.end.kind === 'partial' ? 'Some mods are missing'
    : view.end.kind === 'found' ? (view.end.culprits.length === 1 ? 'Turning this mod off stopped the crash' : 'Turning these mods off stopped the crash') : view.end.kind === 'not-mods' ? 'The crash also happens with the tested mods off' : view.end.kind === 'no-repro' ? 'The crash did not come back' : 'Could not narrow it to one mod'

  return (
    <div className="modal-overlay bs-overlay">
      <motion.div className="modal-content cs-modal bs-modal" role="dialog" aria-modal="true" aria-labelledby="bs-title"
        ref={ref} tabIndex={-1} onKeyDown={onKeyDown}
        initial={{ opacity: 0, scale: 0.97 }} animate={{ opacity: 1, scale: 1 }} transition={{ duration: 0.15 }}>
        <div className="modal-header">
          <div>
            <h2 id="bs-title">{title}</h2>
            {view.step === 'intro' && on.length > 0 && <p className="cs-lead">{plural(on.length, 'mod')} to test · Up to {estimate(firstTest(on.map(m => m.path), hint?.likely))} launches for one problem mod</p>}
            {view.step === 'test' && !view.run.restoring && <Progress run={view.run} />}
          </div>
          {/* only where Esc closes it too: mid-test, Stop and restore mods is the way out, so no mod is left off */}
          {view.step !== 'test' && <button className="modal-close" onClick={close} disabled={busy} aria-label="Close" title="Close">×</button>}
        </div>
        {note && <div className="bs-alert" role="alert"><TriangleAlert size={16} aria-hidden="true" /><p><strong>{note.title}</strong> {note.text}</p></div>}

        {view.step === 'intro' && <>
          <div className="modal-body cs-body bs-body">
            {on.length ? <ol className="fr-steps bs-steps">
              <Step n={1} done={false} title="Start with the mods off">
                <p>{APP_NAME} turns off {plural(on.length, 'mod')}. {loader && 'The mod loader stays on. '}Try the same action that caused the crash.</p>
              </Step>
              <Step n={2} done={false} title="Report what happened">
                <p>After each launch, say whether the game crashed. {APP_NAME} changes the group for the next test.</p>
                {hint && <p>The {when(hint.time)} report points to {hint.likely.length === 1
                  ? <ModName name={nameKey(hint.likely[0])} /> : plural(hint.likely.length, 'matching mod')}. If that explains it, you may finish in {estimateLikely(hint.likely.length)} launches.</p>}
              </Step>
              <Step n={3} done={false} title="Review the result">
                <p>{APP_NAME} restores your mods. You choose whether to leave a match off.</p>
              </Step>
            </ol> : <p className="bs-lead">Turn on the mods you were using when the game crashed, then try again.</p>}
          </div>
          <div className="modal-footer cs-footer">
            {/* a hint, not a section: the way back is on every step, so it only needs saying once, quietly */}
            <span className="bs-hint">Restore your mods at any time</span>
            <button type="button" className="lo-text-btn" disabled={busy} onClick={close}>Not now</button>
            <button type="button" className="btn-primary" disabled={busy || on.length === 0 || hint === undefined}
              onClick={() => work(async () => { cue('tap'); const r = await startBisect(d, mods, hint?.likely); if (r) cue('toggle'); return r && { step: 'test', run: r } })}>
              {busy ? 'Switching mods…' : hint === undefined ? 'Reading your crash report…' : 'Start testing'}
            </button>
          </div>
        </>}

        {view.step === 'test' && view.run.restoring && <>
          <div className="modal-body cs-body bs-body">
            <p className="bs-lead">{view.run.outcome ? 'Your result is saved. Finish restoring your mods to see it.' : 'The test stopped. Finish restoring your mods before starting another test.'}</p>
            <p className="cs-note">To return later, open Settings, then Crash reports and choose Find the crashing mod.</p>
          </div>
          <div className="modal-footer cs-footer">
            <button type="button" className="lo-text-btn" disabled={busy} onClick={close}>Close for now</button>
            <button type="button" className="btn-primary" disabled={busy} onClick={() => stop(view.run)}>Finish restoring mods</button>
          </div>
        </>}
        {view.step === 'test' && !view.run.restoring && <Test key={`${view.run.tests}-${view.run.phase}`} run={view.run} resumed={Boolean(view.resumed)} busy={busy} deps={d} loader={loader}
          pause={() => { pauseBisect(); close() }} clearNote={() => setNote(null)}
          answer={crashed => work(async () => {
            cue('tap')
            const o = await answerBisect(d, view.run, crashed)
            if (!o) return null
            if (o.kind === 'run') { cue('toggle'); return { step: 'test', run: o.run } }
            cue(o.kind === 'found' ? 'success' : 'warning')
            return { step: 'end', end: o, last: view.run }
          })}
          undo={() => work(async () => { cue('navigate'); const p = view.run.prev; const r = p ? await returnTo(d, view.run, p) : null; return r && { step: 'test', run: r } })}
          stop={() => stop(view.run)} />}

        {view.step === 'end' && <End view={view} busy={busy} close={close} loader={loader}
          undo={() => work(async () => { cue('navigate'); const r = await returnTo(d, null, view.last); return r && { step: 'test', run: r } })}
          turnOff={culprits => work(async () => {
            const off = mods.filter(m => m.enabled && culprits.some(c => stem(c) === stem(m.path)))
            if (await gameOpen(d)) return null
            const text = off.length === 1 ? `Turned off ${nameKey(off[0].path)}.` : `Turned off ${plural(off.length, 'mod')}.`
            if (off.length && await turnOffWithUndo(d, off, off.length === 1 ? 'Mod turned off' : 'Mods turned off', text)) setView(null)
            return null
          })} />}
      </motion.div>
    </div>
  )
}

/** answers open once the game was seen running and then closed (a crash closes it too), or when the player says so */
function Test({ run, resumed, busy, deps, loader, answer, undo, pause, clearNote, stop }: {
  run: Bisect; resumed: boolean; busy: boolean; deps: KeepDeps; loader: boolean; answer: (crashed: boolean) => void; undo: () => void; pause: () => void; clearNote: () => void; stop: () => void
}) {
  const [running, setRunning] = useState(false)
  const [unknown, setUnknown] = useState(false)
  const [played, setPlayed] = useState(false)
  // a crash at startup can end before a check sees the game, so the player may say so after 20 s
  const [launched, setLaunched] = useState(false)
  // asked to launch, not seen running yet: the game takes a while to start, and mods must not switch under it
  const [starting, setStarting] = useState(false)
  const unseen = useRef<ReturnType<typeof setTimeout>>()
  useEffect(() => () => clearTimeout(unseen.current), [])
  // each attempt watches for its own launch and exit: Not sure, test again starts a new one
  const [attempt, setAttempt] = useState(0)
  // when this launch began (Unix seconds), and whether the game wrote a crash report since: a hint beside the answers
  const since = useRef<number | null>(null)
  const [report, setReport] = useState<boolean | null>(null)
  // a reopened test finishes the switch a restart cut off before Launch opens
  const [ready, setReady] = useState(!resumed)
  // the resume had to switch files: play from before the restart was with other mods, so only a new launch counts
  const [fixed, setFixed] = useState(false)
  const [stuck, setStuck] = useState(false)
  const [resumeTry, setResumeTry] = useState(0)
  useEffect(() => {
    if (ready) return
    let live = true
    resumeBisect(deps, run).then(r => {
      if (!live) return
      if (r.refused) { setStuck(true); deps.alert.warning('Test paused.', r.refused) }
      // files had to switch: a game closed while this waited ran other mods, so only a new launch counts
      else { setStuck(false); setFixed(r.changed); setReady(true); if (r.changed) { setPlayed(false); setLaunched(false); since.current = null; setAttempt(a => a + 1) } }
    })
    return () => { live = false }
  }, [resumeTry])
  useEffect(() => {
    // a new attempt starts unanswered: a poll of the last one that ended after it was replaced cannot open the answers
    if (attempt) setPlayed(false)
    let live = true
    let seen = false
    let closed = false
    let polling = false
    const check = async () => {
      if (polling) return
      polling = true
      const r = await gameRunning().catch(() => null)
      polling = false
      if (!live) return
      setUnknown(r === null)
      if (r === null) return
      setRunning(r)
      // a new game run is a new try: its answer and crash report count, not the last one's
      if (r && !seen) { seen = true; setStarting(false); setPlayed(false); if (closed || since.current === null) since.current = Math.max(since.current ?? 0, Math.floor(Date.now() / 1000) - 2) }
      else if (!r && seen) { seen = false; closed = true; cue('ready'); setPlayed(true) }
    }
    void check()
    const t = setInterval(check, 1500)
    return () => { live = false; clearInterval(t) }
  }, [attempt])
  useEffect(() => {
    const from = since.current
    if (!played || from === null) { setReport(null); return }
    // the crash folder can land a little after the game is gone: look again every 3 s for 30 s, until one shows
    let live = true
    let tries = 0
    const look = () => invoke<Listed[]>('xtra_recent_crashes').then(list => {
      if (!live) return
      const found = list.some(c => c.time >= from)
      setReport(found)
      if (found || ++tries >= 10) clearInterval(t)
    }).catch(() => {})
    void look()
    const t = setInterval(look, 3000)
    return () => { live = false; clearInterval(t) }
  }, [played, attempt])
  const launch = async () => {
    cue('tap')
    // a new launch is a new try: the last one's answer does not count
    setPlayed(false)
    setLaunched(false)
    setStarting(true)
    since.current = Math.floor(Date.now() / 1000)   // whole seconds, as the crash report's time
    clearTimeout(unseen.current)
    try { await invoke('launch_game', { unwanted: stretchModsUnwanted() }); unseen.current = setTimeout(() => setLaunched(true), 20000) } catch (e) { setStarting(false); deps.alert.error('Game did not launch', String(e)) }
  }
  const offNow = testOff(run)
  const found = run.found ?? []
  const what = run.phase === 'baseline' ? `Test without mods${loader ? ' (loader still on)' : ''}`
    : run.phase === 'reproduce' ? 'Check if the crash returns'
    : run.phase === 'confirm' ? 'Check if the crash stops'
    : 'Test a smaller group'
  const live = running || starting || unknown
  const state = busy ? 'Switching mods…' : !ready ? 'Checking your mods…' : unknown ? 'Game status unavailable. Checking again…' : running ? 'Game running' : starting ? 'Starting the game…' : played ? 'Game closed' : null
  const waiting = busy || live || !played || !ready
  return <>
    <div className="modal-body cs-body bs-body">
      {stuck ? <>
        <p className="cs-note">Your progress is saved. Some mods may still be off. To resume later, open Settings, then Crash reports and choose Find the crashing mod.</p>
        <button type="button" className="bs-link" disabled={busy} onClick={() => { clearNote(); setStuck(false); setResumeTry(n => n + 1) }}>Check again</button>
      </> : <>
      <div className="bs-summary">
        <h3>{resumed && !played && !launched && <span className="bs-resumed">Resuming your saved test. </span>}{what}</h3>
        <p className="bs-counts">{run.start.length - offNow.length} on · {offNow.length} off · {plural(run.candidates.length, 'suspect')} left</p>
        {(run.phase === 'confirm' || run.phase === 'reproduce' || offNow.length === 1) && <span className="cs-name">{run.phase === 'reproduce' ? 'On' : 'Off'} · <ModName name={nameKey(run.phase === 'halve' ? offNow[0] : run.candidates[0])} /></span>}
      </div>
      {found.length > 0 && <p className="bs-found">{plural(found.length, 'possible match')} left off while testing the other mods.</p>}
      <ol className="fr-steps bs-steps" data-test={run.tests}>
        <Step n={1} done={running || played} title="Launch the game" action={
          !played && <button type="button" className="btn-primary bs-launch" disabled={busy || live || !ready} onClick={launch}>
            <Gamepad2 size={15} aria-hidden="true" />Launch game
          </button>}>
          {state && <p role="status">{state}</p>}
        </Step>
        <Step n={2} done={played} title="Repeat what crashed it before">
          <p>If you get past that point with no crash, close the game normally.</p>
        </Step>
        <Step n={3} done={false} title="Did it crash?" action={
          <span className="bs-answers" role="group" aria-label="Did it crash?">
            <button type="button" className="lo-text-btn bs-ans is-crash" disabled={waiting} onClick={() => answer(true)}><CircleX size={15} aria-hidden="true" />It crashed</button>
            <button type="button" className="lo-text-btn bs-ans is-fine" disabled={waiting} onClick={() => answer(false)}><CircleCheck size={15} aria-hidden="true" />No crash</button>
          </span>}>
          {!unknown && running && <p>Close the game, then answer.</p>}
          {!unknown && !running && played && report !== null && <p role="status">{report ? 'The game wrote a crash report as it closed.' : 'No crash report from this launch so far.'}</p>}
        </Step>
      </ol>
      {!unknown && launched && !played && !running && <button type="button" className="bs-link" onClick={() => { setStarting(false); setPlayed(true) }}>The game closed before {APP_NAME} saw it running</button>}
      {!unknown && resumed && ready && !fixed && !launched && !played && !running && <button type="button" className="bs-link" onClick={() => setPlayed(true)}>I already played this test before {APP_NAME} closed</button>}
      {offNow.length > 1 && run.phase !== 'confirm' && run.phase !== 'reproduce' && (
        <details className="bs-off">
          <summary>Which mods are off</summary>
          <ul className="cs-list">{offNow.map(p => <li key={p}><span className="cs-name"><ModName name={nameKey(p)} /></span></li>)}</ul>
        </details>
      )}
      </>}
    </div>
    <div className="modal-footer cs-footer">
      {stuck && <button type="button" className="lo-text-btn bs-back" disabled={busy} onClick={pause}>Close for now</button>}
      {!stuck && run.prev && <button type="button" className="lo-text-btn bs-back" disabled={busy || live || !ready} onClick={undo}><Undo2 size={14} aria-hidden="true" />Undo last answer</button>}
      {!stuck && played && <button type="button" className="lo-text-btn bs-back" disabled={busy || live || !ready} onClick={() => { cue('navigate'); setPlayed(false); setLaunched(false); setStarting(false); since.current = null; clearTimeout(unseen.current); setAttempt(a => a + 1) }}><CircleHelp size={14} aria-hidden="true" />Test again</button>}
      {/* the way back, always in the same place */}
      <button type="button" className="lo-text-btn bs-stop" disabled={busy || live || (!ready && !stuck)} onClick={stop}
        title="Ends the test and turns every mod back on or off exactly as before it started"><RotateCcw size={14} aria-hidden="true" />Stop and restore mods</button>
    </div>
  </>
}

function End({ view, busy, close, loader, undo, turnOff }: {
  view: Extract<View, { step: 'end' }>; busy: boolean; close: () => void; loader: boolean; undo: () => void; turnOff: (culprits: string[]) => void
}) {
  const e = view.end
  const one = e.kind === 'found' && e.culprits.length === 1
  const missing = e.missing ?? []
  const incomplete = missing.length > 0
  return <>
    <div className="modal-body cs-body bs-body">
      {incomplete && <div className="bs-summary">
        <h3>Restored {view.last.start.length - missing.length} of {plural(view.last.start.length, 'mod')}</h3>
        <p className="cs-note">Check the mods folder for {missing.length === 1 ? 'this file' : 'these files'}.</p>
        {missing.map(p => <span className="cs-name" key={p}><ModName name={nameKey(p)} /></span>)}
      </div>}
      {e.kind === 'found' && <>
        <ul className="bs-culprits">{e.culprits.map(c => <li key={c} className="bs-culprit"><Check size={16} aria-hidden="true" /><span className="cs-name"><ModName name={nameKey(c)} /></span></li>)}</ul>
        <p className="cs-note">The game ran with {one ? 'this mod' : 'these mods'} off. {one ? 'It may conflict with another mod.' : 'They may conflict with other mods.'}{!incomplete && ' All tested mods are back on.'}</p>
      </>}
      {e.kind === 'not-mods' && <>
        <p className="bs-lead">The crash happened without the tested mods.{!incomplete && ' They are back on.'} Verify the game files in your launcher, or update your graphics driver.</p>
        {/* never tested: every mod made for it needs it on, but an old loader crashes the game by itself */}
        {loader && <p className="cs-note">The mod loader stayed on in every test. If the game crashes without mods only since a game update, turn the loader off and launch once to rule it out.</p>}
      </>}
      {e.kind === 'no-repro' && <>
        <p className="bs-lead">The game played fine with <strong><ModName name={nameKey(e.culprit)} /></strong> off, and with it back on too. The crash may not happen every time.</p>
        <p className="cs-note">{!incomplete && 'Every mod is back as it was. '}Test again and repeat the same thing each launch.</p>
      </>}
      {e.kind === 'unsure' && <>
        <p className="bs-lead">The game kept crashing with <strong><ModName name={nameKey(e.culprit)} /></strong> off, and every other mod tested fine. The crash may not happen every time, or it needs several mods at once.</p>
        <p className="cs-note">{!incomplete && 'Every mod is back as it was. '}Test again and repeat the same thing each launch, or turn off the mods you added most recently.</p>
      </>}
    </div>
    <div className="modal-footer cs-footer">
      {!incomplete && <button type="button" className="lo-text-btn bs-back" disabled={busy} onClick={undo}><Undo2 size={14} aria-hidden="true" />Undo last answer</button>}
      {e.kind === 'found' && e.culprits.every(p => !missing.includes(p))
        ? <>
            <button type="button" className="lo-text-btn" disabled={busy} onClick={close}>{one ? 'Keep it on' : 'Keep them on'}</button>
            <button type="button" className="btn-primary" disabled={busy} onClick={() => turnOff(e.culprits)}>{one ? 'Turn it off' : `Turn off ${e.culprits.length} mods`}</button>
          </>
        : <button type="button" className="btn-primary" disabled={busy} onClick={close}>Done</button>}
    </div>
  </>
}

/** the total can shrink as halves come out uneven, and grows once a second crashing mod turns up */
function Progress({ run }: { run: Bisect }) {
  const total = Math.max(estimate(run), run.tests + 1)
  return (
    <div className="bs-progress">
      <span>Test <span key={run.tests} className="t-num-pop">{run.tests + 1}</span>{run.found?.length ? ', looking for the next crashing mod' : ` of up to ${total}`}</span>
      <span className="bs-bar" aria-hidden="true">{Array.from({ length: total }, (_, i) => <i key={i} className={i < run.tests ? 'is-done' : i === run.tests ? 'is-now' : ''} />)}</span>
    </div>
  )
}

