// repakxtra: the Galacta Converter window (route galacta), built like the Encrypt window (EncryptWindow.tsx) from the same
// parts: search and hero filter over folding groups of ticked rows (newest first), and a footer with what the button does. Each
// ticked mod gets a second copy, "<name> (Galacta)", that Project Galacta can swap in per skin (xtra_galacta.rs). The
// copy goes beside the mod, on, and the original is turned off, not changed. The main window opens it (GalactaMods.tsx).
import { useEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { emit, listen } from '@tauri-apps/api/event'
import { AlertTriangle, ChevronRight, Info, Search, X } from 'lucide-react'
import CustomDropdown from '../components/CustomDropdown'
import TitleBar from '../components/TitleBar'
import Checkbox from '../components/ui/Checkbox'
import Switch from '../components/ui/Switch'
import { useGlobalTooltips } from '../hooks/useGlobalTooltips'
import { HeroFilter, heroOfName } from './heroFilter'
import { heroMatches } from './heroAliases'
import ModRowsSkeleton from './ModRowsSkeleton'
import { usmapPath } from './ko/load'
import { canonKey } from './loadoutIdentity'
import { modKey, useLoadouts } from './loadoutStore'
import { plural } from './modName'
import { Num } from './motion'
import { openLoadoutInMain } from './vfx/handoff'
import { InLoadouts } from './LoadoutTag'
import { GalactaLogo } from './GalactaMods'
import GalactaWelcome, { welcomeOnOpen } from './GalactaWelcome'
import './vfx/vfx.css'
import './support.css'

type Mod = { path: string; owner: string; name: string; enabled: boolean; hero: string; modified: number; kind: 'mesh' | 'texture'; made: boolean }
type Listed = Omit<Mod, 'hero'> & { hero?: string | null }
type Made = { missingPortraits: number; path: string; skins: string[]; leftOut: number; note?: string | null }
type Run = { status: 'waiting' | 'running' | 'done' | 'failed'; error?: string; made?: Made; refresh?: boolean }

const FOLDED = 'repakxtra.galacta.folded'
const norm = (p: string) => p.replace(/\//g, '\\').toLowerCase()

type Mode = 'on' | 'own' | 'off'
type Portraits = { mode: Mode; overrides: Record<string, boolean>; pending: Record<string, true> }
const PORTRAITS = 'repakxtra.galacta.portraits'
const legacyPortraitKey = (m: Mod) => norm(m.path).replace(/\.(pak_disabled|pak\.bak_repak|pak|bak_repak)$/i, '')
const portraitKey = (m: Mod) => m.owner || legacyPortraitKey(m)
const overrideOf = (m: Mod, prefs: Portraits) => prefs.overrides[portraitKey(m)] ?? prefs.overrides[legacyPortraitKey(m)]
const isPending = (m: Mod, prefs: Portraits) => prefs.pending[portraitKey(m)] || prefs.pending[legacyPortraitKey(m)]
function effective(m: Mod, prefs: Portraits): Mode {
  const override = overrideOf(m, prefs)
  if (override === undefined) return prefs.mode
  return override ? 'on' : 'off'
}
function readPortraits(raw = localStorage.getItem(PORTRAITS)): Portraits {
  try {
    const p = JSON.parse(raw ?? 'null')
    if (p && ['on', 'own', 'off'].includes(p.mode) && p.overrides && typeof p.overrides === 'object') {
      const pending: Record<string, true> = {}
      if (p.pending && typeof p.pending === 'object') {
        for (const [key, value] of Object.entries(p.pending)) {
          if (value) pending[key] = true
        }
      }
      return { mode: p.mode, overrides: p.overrides, pending }
    }
  } catch { /* use defaults */ }
  return { mode: 'on', overrides: {}, pending: {} }
}

function queuePortraitChanges(mods: Mod[], previous: Portraits, next: Portraits): Portraits {
  const pending = { ...previous.pending }
  for (const mod of mods) {
    if (mod.made && effective(mod, previous) !== effective(mod, next)) pending[portraitKey(mod)] = true
  }
  return { ...next, pending }
}

function confirmPortrait(mod: Mod, prefs: Portraits, missing: number): Portraits {
  const pending = { ...prefs.pending }
  delete pending[legacyPortraitKey(mod)]
  if (missing) pending[portraitKey(mod)] = true
  else delete pending[portraitKey(mod)]
  return { ...prefs, pending }
}

if (import.meta.env.DEV) {
  const mod: Mod = { path: 'C:/Mods/Skin.pak', owner: 'GExample', name: 'Skin', enabled: true, hero: '', modified: 0, kind: 'mesh', made: true }
  const defaults = readPortraits(null)
  const queued = queuePortraitChanges([mod], defaults, { ...defaults, mode: 'off' })
  const reopened = readPortraits(JSON.stringify(queued))
  const offMod = { ...mod, path: 'C:/Mods/!Skin_2_P.pak_disabled' }
  console.assert(reopened.pending[portraitKey(offMod)], 'A portrait update survives reopening, a priority change and toggling the mod')
  console.assert(confirmPortrait(offMod, reopened, 1).pending[portraitKey(mod)], 'Missing art keeps the update pending')
  console.assert(!confirmPortrait(offMod, reopened, 0).pending[portraitKey(mod)], 'A successful update clears its pending flag')
}

/** A group of mods that folds to its heading, with Select all and Clear: the Encrypt window's. */
function Group({ title, count, open, onFold, all, none, busy, onPick, done, children }: {
  title: string; count: number; open: boolean; onFold: () => void; all: boolean; none: boolean; busy: boolean; onPick: (on: boolean) => void; done?: boolean; children: React.ReactNode
}) {
  // done: the Converted group, magenta like the Galacta badge (vfx.css .vf-grp.is-galacta)
  return (
    <section className={`vf-grp${done ? ' is-galacta' : ''}${open ? '' : ' is-folded'}`}>
      <div className="vf-grp-head">
        <h2 className="vf-grp-title">
          <button type="button" className="vf-grp-fold" aria-expanded={open} onClick={onFold}>
            <ChevronRight size={15} className="vf-grp-caret" aria-hidden="true" />
            <span className="vf-grp-name">{title}</span>
            <span className="vf-grp-count">{count}</span>
          </button>
        </h2>
        <span className="vf-selects">
          <button type="button" className="vf-select" disabled={busy || all} onClick={() => onPick(true)}>Select all</button>
          <button type="button" className="vf-select" disabled={busy || none} onClick={() => onPick(false)}>Clear</button>
        </span>
      </div>
      <div className="t-acc-panel" data-open={open}><div className="t-acc-panel-inner" {...(open ? {} : { inert: true }) as object}>{children}</div></div>
    </section>
  )
}

function GalactaPanel() {
  const [portraits, setPortraits] = useState(() => readPortraits())
  const portraitRef = useRef(portraits)
  const portraitSeqRef = useRef(0)
  const [portraitError, setPortraitError] = useState<string | null>(null)
  const [saving, setSaving] = useState(false)
  const savingRef = useRef(false)
  // resolves once the backend has the setting (conversions read it there), rejects when it could not be saved
  const savePortraits = (next: Portraits, sync = true): Promise<void> => {
    localStorage.setItem(PORTRAITS, JSON.stringify(next))
    portraitRef.current = next
    setPortraits(next)
    if (!sync) return Promise.resolve()
    portraitSeqRef.current += 1
    return invoke('xtra_galacta_portraits_set', { prefs: next }).then(() => setPortraitError(null))
  }
  const [mods, setMods] = useState<Mod[] | null>(null)
  const [loadError, setLoadError] = useState<string | null>(null)
  const [reload, setReload] = useState(0)
  const [picked, setPicked] = useState<Set<string>>(new Set())
  const [runs, setRuns] = useState<Record<string, Run>>({})
  const [busy, setBusy] = useState(false)
  const [batch, setBatch] = useState<string[]>([])
  const [cancelling, setCancelling] = useState(false)
  const [q, setQ] = useState('')
  const [hero, setHero] = useState('')
  const [foldedIds, setFoldedIds] = useState<string[]>(() => { try { return JSON.parse(localStorage.getItem(FOLDED) ?? '[]') } catch { return [] } })
  const [welcome, setWelcome] = useState(welcomeOnOpen)
  const stopRef = useRef(false)
  const busyRef = useRef(false)
  busyRef.current = busy
  const loadouts = useLoadouts()

  // the game's file index loads while the list is read, so the first conversion does not wait about 5 s for it (the
  // Mod Updater's window does the same, xtra_vfx.rs)
  useEffect(() => { void invoke('xtra_tool_warm').catch(() => {}) }, [])

  // a mod toggled, installed or removed anywhere: read the list again (a run reads it after)
  useEffect(() => {
    const un = listen('mods_dir_changed', () => { if (!busyRef.current) setReload(n => n + 1) })
    return () => { void un.then(off => off()) }
  }, [])

  useEffect(() => {
    if (busy) return
    let live = true
    setLoadError(null)
    const seq = portraitSeqRef.current
    const hasLocal = localStorage.getItem(PORTRAITS) !== null
    Promise.all([
      invoke<Listed[]>('xtra_galacta_list'),
      invoke<Portraits | null>('xtra_galacta_portraits_get').catch(() => null),
    ])
      .then(([list, stored]) => {
        if (!live) return
        if (stored && portraitSeqRef.current === seq) {
          savePortraits(readPortraits(JSON.stringify(stored)), false)
        } else if (stored === null && hasLocal && portraitSeqRef.current === seq) {
          void invoke('xtra_galacta_portraits_set', { prefs: portraitRef.current }).catch(() => {})
        }
        const fresh = list.map(m => ({ ...m, hero: heroOfName(m.hero ?? '') }))
        setMods(fresh)
        const now = new Set(fresh.map(m => norm(m.path)))
        setPicked(p => new Set([...p].filter(k => now.has(k))))
      })
      .catch(e => { if (live) { setLoadError(String(e)); setMods(m => m ?? []) } })
    return () => { live = false }
  }, [busy, reload])

  const all = mods ?? []
  const needle = q.trim().toLowerCase()
  const order = (a: Mod, b: Mod) => b.modified - a.modified || a.name.localeCompare(b.name) // newest first
  const heroes = [...new Set(all.map(m => m.hero).filter(Boolean))].sort()
  const shown = all.filter(m => (!needle || m.name.toLowerCase().includes(needle) || heroMatches(m.hero, needle)) && (!hero || m.hero === hero)).sort(order)
  // converted mods (their Galacta version is beside them) get their own group, like the Mod Updater's Updated. Rows move
  // there when the list is read again after a run, never in the middle of one
  const groups = [
    { id: 'mesh', title: 'Mesh mods', mods: shown.filter(m => m.kind === 'mesh' && !m.made) },
    { id: 'texture', title: 'Texture mods', mods: shown.filter(m => m.kind === 'texture' && !m.made) },
    { id: 'converted', title: 'Converted', mods: shown.filter(m => m.made) },
  ]
  const fold = (id: string) => setFoldedIds(f => { const n = f.includes(id) ? f.filter(x => x !== id) : [...f, id]; localStorage.setItem(FOLDED, JSON.stringify(n)); return n })
  const pick = (keys: string[], on: boolean) => setPicked(p => { const n = new Set(p); keys.forEach(k => (on ? n.add(k) : n.delete(k))); return n })
  const inLoadouts = (m: Mod) => { const k = canonKey(modKey(m.path)); return loadouts.filter(l => l.on.some(x => canonKey(x) === k)).map(l => ({ id: l.id, name: l.name })) }
  const byKey = new Map(all.map(m => [norm(m.path), m]))
  const todo = [...picked].filter(k => byKey.has(k))
  const pending = all.filter(m => m.made && isPending(m, portraits)).map(m => norm(m.path))
  const hiddenTicked = todo.filter(k => !shown.some(m => norm(m.path) === k)).length

  // one mod at a time, so each row shows its own state and Cancel stops after the one in flight
  const run = async (keys = todo, prefs = portraits, refresh = false, retry = false) => {
    keys = keys.filter(key => byKey.has(key))
    if (busyRef.current || !keys.length) return
    busyRef.current = true
    stopRef.current = false
    setBatch(keys)
    setBusy(true)
    setRuns(r => ({ ...r, ...Object.fromEntries(keys.map(k => [k, { status: 'waiting' } as Run])) }))
    let changed = false
    let usmap: string | null = null
    for (const k of keys) {
      if (stopRef.current) {
        setRuns(r => {
          const next = { ...r }
          for (const key of keys.filter(key => next[key]?.status === 'waiting')) {
            if (refresh || (retry && runs[key]?.refresh)) {
              next[key] = { status: 'failed', error: 'Portrait update stopped. Try again to apply the setting.', refresh: true }
            } else delete next[key]
          }
          return next
        })
        break
      }
      setRuns(r => ({ ...r, [k]: { status: 'running' } }))
      try {
        usmap ??= await usmapPath()
        const m = byKey.get(k)!
        const requested = effective(m, prefs)
        const preserveActivation = m.made
        const latestBefore = readPortraits()
        if (effective(m, latestBefore) === requested) {
          void savePortraits(confirmPortrait(m, latestBefore, 1)).catch(() => {})
        }
        const made = await invoke<Made>('xtra_galacta_make', {
          path: m.path, name: m.name, usmapPath: usmap, on: !preserveActivation, portraits: requested,
        })
        changed = true
        const latest = readPortraits()
        if (effective(m, latest) === effective(m, prefs)) {
          void savePortraits(confirmPortrait(m, latest, made.missingPortraits)).catch(() => {})
        }
        setRuns(r => ({ ...r, [k]: { status: 'done', made } }))
        setPicked(p => { const n = new Set(p); n.delete(k); return n })
      } catch (e) { setRuns(r => ({ ...r, [k]: { status: 'failed', error: String(e), refresh: refresh || (retry && runs[k]?.refresh) } })) }
    }
    if (changed) await emit('mods_dir_changed').catch(() => {})
    setCancelling(false)
    busyRef.current = false
    setBusy(false)
  }
  const changePortraits = async (next: Portraits) => {
    // one change at a time: a second one while this save is out would find the window busy and never rebuild its rows
    if (savingRef.current) return
    savingRef.current = true
    setSaving(true)
    try { await changeAndRebuild(next) } finally { savingRef.current = false; setSaving(false) }
  }
  const changeAndRebuild = async (next: Portraits) => {
    const before = portraitRef.current
    const updated = queuePortraitChanges(all, before, next)
    const affected = all.filter(m => m.made && effective(m, updated) !== effective(m, before))
    try {
      await savePortraits(updated)
    } catch (e) {
      // nothing is rebuilt for a setting that did not stick: it would come back as the old one at the next look
      void savePortraits(before, false)
      setPortraitError(String(e))
      return
    }
    void run(affected.map(m => norm(m.path)), updated, true)
  }
  const overridePortrait = (m: Mod, enabled?: boolean) => {
    const overrides = { ...portraits.overrides }
    delete overrides[legacyPortraitKey(m)]
    if (enabled === undefined) delete overrides[portraitKey(m)]
    else overrides[portraitKey(m)] = enabled
    void changePortraits({ ...portraits, overrides })
  }
  const stop = () => { stopRef.current = true; setCancelling(true) }

  const runsNow = Object.entries(runs)
  const runningAt = batch.findIndex(k => runs[k]?.status === 'running')
  const running = runningAt >= 0 ? byKey.get(batch[runningAt]) : undefined
  const done = batch.filter(k => runs[k]?.status === 'done').length
  const failed = runsNow.filter(([k, r]) => r.status === 'failed' && byKey.has(k)).map(([k]) => k)
  const state = cancelling ? 'Stopping. The mod in progress finishes first.'
    : busy ? `Converting ${runningAt + 1} of ${batch.length}${running ? `: ${running.name}` : '…'}`
    : ''

  return (
    <div className="vf-panel gal-panel">
      {welcome && <GalactaWelcome onClose={() => setWelcome(false)} />}
      <div className="vf-body">
        <div className="lp-filters vf-filters">
          <label className="lp-search vf-search">
            <Search size={15} aria-hidden="true" />
            <input value={q} placeholder="Search mods" aria-label="Search mods" onChange={e => setQ(e.target.value)} onKeyDown={e => { if (e.key === 'Escape') setQ('') }} />
            {q && <button type="button" className="lo-icon vf-search-clear" onClick={() => setQ('')} aria-label="Clear the search" title="Clear the search"><X size={14} /></button>}
          </label>
          <HeroFilter heroes={heroes} value={hero} onChange={setHero} always />
          <button type="button" className="su-link gal-about" onClick={() => setWelcome(true)} title="What Project Galacta is and what converting does"><Info size={14} aria-hidden="true" />About</button>
        </div>
        <div className="gal-portrait-setting">
          <span>Skin card portraits</span>
          <CustomDropdown options={[
            { value: 'on', label: 'On' },
            { value: 'own', label: "Only the mod's own" },
            { value: 'off', label: 'Off' },
          ]} ariaLabel="Skin card portraits" disabled={busy || saving || !mods || !!loadError}
            value={portraits.mode} onChange={value => void changePortraits({ ...portraits, mode: value as Mode })} />
        </div>
        {portraitError && (
          <p className="vf-warn" role="alert">
            <AlertTriangle size={14} aria-hidden="true" />
            <span>The portrait setting could not be saved, so nothing was rebuilt. {portraitError.replace(/[.!]?\s*$/, '.')}</span>
          </p>
        )}
        {loadError && (
          <p className="vf-warn" role="alert">
            <AlertTriangle size={14} aria-hidden="true" />
            <span>The mods folder could not be read. {loadError.replace(/[.!]?\s*$/, '.')}{' '}
              <button type="button" className="su-link" disabled={busy} onClick={() => setReload(n => n + 1)}>Try again</button></span>
          </p>
        )}
        {mods === null
          ? <ModRowsSkeleton />
          : shown.length === 0
            // the folder could not be read: the warning above says so, no empty box under it (as in the Mod Updater)
            ? (loadError ? null : <p className="lp-empty">{needle || hero ? `No mods match${needle ? ` “${q.trim()}”` : ''}${hero ? ` for ${hero}` : ''}.` : 'No mesh or texture mods in the mods folder.'}</p>)
            : <div className="vf-groups">{groups.map(g => {
                const keys = g.mods.map(m => norm(m.path))
                return g.mods.length > 0 && (
                  <Group key={g.id} title={g.title} count={g.mods.length} busy={busy} done={g.id === 'converted'}
                    all={keys.every(k => picked.has(k))} none={!keys.some(k => picked.has(k))}
                    open={Boolean(needle || hero) || !foldedIds.includes(g.id)} onFold={() => fold(g.id)} onPick={on => pick(keys, on)}>
                    <ul className="mod-rows vf-rows">
                      {g.mods.map(m => {
                        const key = norm(m.path), r = runs[key], lo = inLoadouts(m)
                        return (
                          <li key={key} className={`mod-row vf-row${r ? ` is-${r.status}` : ''}${picked.has(key) ? ' is-picked' : ''}`}>
                            <Checkbox size="sm" className="vf-pick" checked={picked.has(key)} isDisabled={busy} disabled={busy} onChange={(v: boolean) => pick([key], v)}>
                              <span className={`vf-row-name${r?.status === 'running' ? ' t-shimmer' : ''}`} title={m.path}>{m.name}</span>
                              {m.enabled && <span className="on-dot" role="img" aria-label="On now" title="This mod is on now" />}
                            </Checkbox>
                            <Switch size="sm" isDisabled={busy || saving}
                              aria-label={`Skin card portrait for ${m.name}`} checked={effective(m, portraits) !== 'off'}
                              onChange={enabled => overridePortrait(m, enabled)}>Portrait</Switch>
                            {effective(m, portraits) === 'own' && <button type="button" className="vf-select" disabled={busy || saving}
                              onClick={() => overridePortrait(m, true)} aria-label={`Generate a portrait for ${m.name}`}>Generate portrait</button>}
                            {overrideOf(m, portraits) !== undefined && <button type="button" className="vf-select" disabled={busy || saving}
                              onClick={() => overridePortrait(m)} aria-label={`Use the portrait setting for ${m.name}`}>Use setting</button>}
                            {lo.length > 0 && (
                              <InLoadouts className="vf-loadouts" held={lo} open={id => void openLoadoutInMain(id)} />
                            )}
                            {r?.status === 'running' && <span className="vf-pill is-running enc-pill">Converting</span>}
                            {r?.status === 'waiting' && <span className="vf-status">Queued</span>}
                            {(r?.status === 'done' || (!r && m.made)) && <span className="vf-pill is-galacta enc-pill" title={`A Galacta copy of ${m.name} is beside it in the Library`}>Converted</span>}
                            {r?.made?.note && <p className="setting-warn vf-row-panel gal-note"><AlertTriangle size={14} aria-hidden="true" /><span>{r.made.note}</span></p>}
                            {r?.made && r.made.leftOut > 0 && <p className="vf-note vf-row-panel enc-error">{plural(r.made.leftOut, 'file')} left in the original mod.</p>}
                            {r?.status === 'failed' && <>
                              <span className="vf-pill is-failed enc-pill"><AlertTriangle size={12} className="vf-pill-icon" aria-hidden="true" />Failed</span>
                              <p className="vf-note vf-row-panel enc-error">{r.error}</p>
                            </>}
                          </li>
                        )
                      })}
                    </ul>
                  </Group>
                )
              })}</div>}
      </div>

      <footer className="vf-foot">
        <p className="vf-state">
          {!busy && pending.length > 0 && <>
            {plural(pending.length, 'portrait update')} pending.{' '}
            <button type="button" className="su-link" disabled={saving} onClick={() => void run(pending, portraits, true)}>Apply portrait updates</button>{' '}
          </>}
          {state || (runsNow.length && !busy
            ? <>{done ? `${plural(done, 'mod')} converted. Pick an enabled copy in Galacta’s skin list with P on that skin.` : ''}{failed.length > 0 && <>{done ? ' ' : ''}{plural(failed.length, 'mod')} failed.{' '}
                <button type="button" className="su-link" disabled={saving} onClick={() => void run(failed, portraits, false, true)}>Try again</button></>}</>
            : <>
                {hiddenTicked > 0 && <span className="vf-hidden-line"><b className="vf-hidden-n">{hiddenTicked} ticked {hiddenTicked === 1 ? 'mod is' : 'mods are'} hidden by the filter.</b>{' '}
                  <button type="button" className="su-link" onClick={() => { setQ(''); setHero('') }}>Show {hiddenTicked === 1 ? 'it' : 'them'}</button></span>}
                {'A new Galacta copy turns on in place of the original. Rebuilding a copy keeps its current activation.'}
              </>)}
        </p>
        <span className="xtra-sr-only" aria-live="polite">{busy || cancelling ? state : ''}</span>
        <div className="vf-foot-actions">
          {busy && <button type="button" className="lo-text-btn" disabled={cancelling} onClick={stop} title="Stops after the mod in progress"><span className="stop-glyph" aria-hidden="true" />{cancelling ? 'Stopping' : 'Stop'}</button>}
          {/* while it runs: the Mod Encryptor and Mod Updater buttons' look, its icon and Converting */}
          <button type="button" className="btn-primary" disabled={busy || saving || !todo.length} onClick={() => void run()}>
            <GalactaLogo size={14} />{busy ? 'Converting' : todo.length ? <>Convert <Num id="gal-todo" value={todo.length} /> {todo.length === 1 ? 'mod' : 'mods'}</> : 'Convert'}
          </button>
        </div>
      </footer>
    </div>
  )
}

export default function GalactaWindow() {
  useGlobalTooltips()
  // nothing starts focused when the window opens (no ring or tooltip on the first button), Tab still starts at the top
  useEffect(() => { (document.activeElement as HTMLElement | null)?.blur() }, [])
  return (
    <div className="vfx-window-container vf-window">
      <TitleBar title="Galacta Converter" hideMaximize={true} />
      <GalactaPanel />
    </div>
  )
}
