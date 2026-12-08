// repakxtra: the Galacta Converter window (route galacta), built like the Encrypt window (EncryptWindow.tsx) from the same
// parts: search and hero filter over folding groups of ticked rows (newest first), and a footer with what the button does. Each
// ticked mod gets a second copy, "<name> (Galacta)", that Project Galacta can swap in per skin (xtra_galacta.rs). The
// copy goes beside the mod, on, and the original is turned off, not changed. The main window opens it (GalactaMods.tsx).
import { useEffect, useLayoutEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { invoke } from '@tauri-apps/api/core'
import { emit, listen } from '@tauri-apps/api/event'
import { AlertTriangle, Check, ChevronDown, ChevronRight, ImageOff, Info, RotateCcw, Search, SlidersHorizontal, SquareUser, WandSparkles, X } from 'lucide-react'
import TitleBar from '../components/TitleBar'
import Checkbox from '../components/ui/Checkbox'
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

type Mod = { path: string; owner: string; name: string; enabled: boolean; hero: string; modified: number; kind: 'mesh' | 'texture'; made: boolean; ownCard?: boolean; oneSkin?: boolean }
type Listed = Omit<Mod, 'hero'> & { hero?: string | null }
type Made = { missingPortraits: number; path: string; skins: string[]; leftOut: number; note?: string | null }
type Run = { status: 'waiting' | 'running' | 'done' | 'failed'; error?: string; made?: Made; refresh?: boolean }

const FOLDED = 'repakxtra.galacta.folded'
const norm = (p: string) => p.replace(/\//g, '\\').toLowerCase()

type Mode = 'on' | 'own' | 'off'
const MODES: Mode[] = ['on', 'own', 'off']
const MODE_NAMES: Record<Mode, string> = { on: 'Always', own: "Mod's own", off: 'Off' }
const MODE_LINES: Record<Mode, string> = {
  on: "Uses the mod's own card, or makes one from the game's card.",
  own: 'Uses a card only when the mod ships one.',
  off: 'Leaves the skin card without a portrait.',
}
const MODE_ICONS = { on: WandSparkles, own: SquareUser, off: ImageOff }
// overrides: one mod's own choice in place of the setting (in this window, Always, Mod's own, or Off)
type Portraits = { mode: Mode; overrides: Record<string, Mode>; pending: Record<string, true> }
// As saved, here and in the backend (xtra_galacta.rs PortraitPrefs): Always and Off stay the older window's true and
// false switches, and Mod's own goes in a list beside them, so an older build still reads the settings
type StoredPortraits = { mode: Mode; overrides: Record<string, boolean>; own?: string[]; pending: Record<string, true> }
function toStored(p: Portraits): StoredPortraits {
  const overrides: Record<string, boolean> = {}, own: string[] = []
  for (const [key, mode] of Object.entries(p.overrides)) {
    if (mode === 'own') own.push(key)
    else overrides[key] = mode === 'on'
  }
  return { mode: p.mode, overrides, own, pending: p.pending }
}
const PORTRAITS = 'repakxtra.galacta.portraits'
const legacyPortraitKey = (m: Mod) => norm(m.path).replace(/\.(pak_disabled|pak\.bak_repak|pak|bak_repak)$/i, '')
const portraitKey = (m: Mod) => m.owner || legacyPortraitKey(m)
const overrideOf = (m: Mod, prefs: Portraits) => prefs.overrides[portraitKey(m)] ?? prefs.overrides[legacyPortraitKey(m)]
const isPending = (m: Mod, prefs: Portraits) => prefs.pending[portraitKey(m)] || prefs.pending[legacyPortraitKey(m)]
const effective = (m: Mod, prefs: Portraits): Mode => overrideOf(m, prefs) ?? prefs.mode

/** The card a mod gets, in words: what its row's menu says. */
function cardOf(m: Mod, mode: Mode) {
  if (mode === 'off') return { label: 'No card', Icon: ImageOff, title: 'No portrait on the skin card' }
  if (m.ownCard) return { label: "Mod's card", Icon: SquareUser, title: 'The card that ships in the mod' }
  // a card is made from the game's only for a mod that changes one skin (xtra_galacta.rs build, single_skin)
  if (mode === 'on' && !m.oneSkin) return { label: 'No card', Icon: ImageOff, title: "The mod changes several skins and ships no card, so none is made from the game's" }
  if (mode === 'on') return { label: 'Generated card', Icon: WandSparkles, title: "The mod has no card, so one is made from the game's card" }
  return { label: 'No card of its own', Icon: ImageOff, title: "Set to Mod's own, and the mod ships no card" }
}
function readPortraits(raw = localStorage.getItem(PORTRAITS)): Portraits {
  try {
    const p = JSON.parse(raw ?? 'null')
    if (p && MODES.includes(p.mode) && p.overrides && typeof p.overrides === 'object') {
      const overrides: Record<string, Mode> = {}
      for (const [key, value] of Object.entries(p.overrides)) {
        if (value === true || value === false) overrides[key] = value ? 'on' : 'off'
      }
      if (Array.isArray(p.own)) for (const key of p.own) if (typeof key === 'string') overrides[key] = 'own'
      const pending: Record<string, true> = {}
      if (p.pending && typeof p.pending === 'object') {
        for (const [key, value] of Object.entries(p.pending)) {
          if (value) pending[key] = true
        }
      }
      return { mode: p.mode, overrides, pending }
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
  const reopened = readPortraits(JSON.stringify(toStored(queued)))
  const offMod = { ...mod, path: 'C:/Mods/!Skin_2_P.pak_disabled' }
  console.assert(reopened.pending[portraitKey(offMod)], 'A portrait update survives reopening, a priority change and toggling the mod')
  console.assert(confirmPortrait(offMod, reopened, 1).pending[portraitKey(mod)], 'Missing art keeps the update pending')
  console.assert(!confirmPortrait(offMod, reopened, 0).pending[portraitKey(mod)], 'A successful update clears its pending flag')
  const saved = readPortraits(JSON.stringify({ mode: 'own', overrides: { GOn: true, GOff: false, GBad: 'maybe' }, pending: {} }))
  console.assert(saved.overrides.GOn === 'on' && saved.overrides.GOff === 'off' && !('GBad' in saved.overrides), "The older window's switches read as Always or Off")
  const stored = toStored({ ...saved, overrides: { ...saved.overrides, GOwn: 'own' } })
  // the older window kept overrides as they were and read each as on or off: it must never see a string there
  console.assert(Object.values(stored.overrides).every(v => typeof v === 'boolean') && stored.overrides.GOff === false && stored.own?.[0] === 'GOwn', "Mod's own is saved beside the switches")
  const reread = readPortraits(JSON.stringify(stored))
  console.assert(reread.overrides.GOwn === 'own' && reread.overrides.GOff === 'off', 'Saved choices read back the same')
  const own = { ...mod, owner: 'GOwn', made: false, oneSkin: true }
  console.assert(cardOf({ ...own, ownCard: true }, effective(own, reread)).label === "Mod's card", "Mod's own with a card: the mod's card")
  console.assert(cardOf(own, effective(own, reread)).label === 'No card of its own', "Mod's own without one: no card of its own")
  console.assert(cardOf(own, 'on').label === 'Generated card' && cardOf({ ...own, ownCard: true }, 'off').label === 'No card', 'Always makes one, Off never shows one')
  console.assert(cardOf({ ...own, oneSkin: false }, 'on').label === 'No card' && cardOf({ ...own, oneSkin: false, ownCard: true }, 'on').label === "Mod's card", 'Several skins and no card of its own: none is made')
}

/** A row's card, in words with a chevron (the install card's quiet menu): the setting's choice, or this mod's own.
 *  The menu is fixed to the window so a folding group never clips it, and opens upward near the bottom. */
function CardMenu({ mod, prefs, disabled, onPick }: { mod: Mod; prefs: Portraits; disabled: boolean; onPick: (mode?: Mode) => void }) {
  const [anchor, setAnchor] = useState<HTMLButtonElement | null>(null)
  const menu = useRef<HTMLDivElement>(null)
  const [pos, setPos] = useState<{ top: number; left: number } | null>(null)
  const own = overrideOf(mod, prefs)
  const mode = own ?? prefs.mode
  const card = cardOf(mod, mode)
  const close = (focus = true) => { setAnchor(null); setPos(null); if (focus) anchor?.focus({ preventScroll: true }) }
  useLayoutEffect(() => {
    if (!anchor || !menu.current) return
    // a CSS zoom on the page (the browser preview's UI scale) scales the menu's own size and place, not the window's
    const a = anchor.getBoundingClientRect(), el = menu.current, z = Number(getComputedStyle(document.documentElement).zoom) || 1
    const h = el.offsetHeight * z, w = el.offsetWidth * z
    const below = a.bottom + 4, fits = below + h <= innerHeight - 8
    setPos({ top: Math.max(40, fits ? below : a.top - 4 - h) / z, left: Math.max(8, Math.min(a.left, innerWidth - 8 - w)) / z })
    el.querySelector<HTMLButtonElement>('[aria-checked="true"]')?.focus({ preventScroll: true })
  }, [anchor])
  useEffect(() => {
    if (!anchor) return
    const away = (e: Event) => { const t = e.target as Node; if (!menu.current?.contains(t) && !anchor.contains(t)) close(false) }
    const shut = () => close(false)
    const keys = (e: KeyboardEvent) => {
      // Esc returns to the row's button. Tab goes back to it too and then moves on from it, as if the menu were in the row
      if (e.key === 'Escape' || e.key === 'Tab') { e.stopPropagation(); if (e.key === 'Escape') e.preventDefault(); close(); return }
      if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return
      e.preventDefault()
      const all = [...(menu.current?.querySelectorAll<HTMLButtonElement>('.xtra-item') ?? [])]
      const at = all.indexOf(document.activeElement as HTMLButtonElement)
      all[(at + (e.key === 'ArrowDown' ? 1 : -1) + all.length) % all.length]?.focus()
    }
    window.addEventListener('pointerdown', away)
    window.addEventListener('scroll', away, true) // the row moves away from the menu
    window.addEventListener('resize', shut)
    window.addEventListener('keydown', keys, true)
    return () => { window.removeEventListener('pointerdown', away); window.removeEventListener('scroll', away, true); window.removeEventListener('resize', shut); window.removeEventListener('keydown', keys, true) }
  }, [anchor]) // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => { if (disabled && anchor) close(false) }, [disabled]) // eslint-disable-line react-hooks/exhaustive-deps
  // a pick sets this mod's own choice, even the setting's mode, so the mod keeps it when the setting changes
  const pick = (next?: Mode) => { close(); if (next !== own) onPick(next) }
  return (
    <>
      <button type="button" className="gal-card-btn" aria-haspopup="menu" aria-expanded={Boolean(anchor)} disabled={disabled}
        onClick={e => { const b = e.currentTarget; setAnchor(a => (a ? null : b)) }}
        title={`${card.title}${own ? '. Set for this mod' : ''}`} aria-label={`Skin card for ${mod.name}: ${card.label}${own ? ', set for this mod' : ''}`}>
        {own && <SlidersHorizontal size={12} className="gal-card-set" aria-hidden="true" />}
        <card.Icon size={14} aria-hidden="true" />
        <span key={card.label} className="t-text-in">{card.label}</span>
        <ChevronDown size={14} className="gal-card-chev" aria-hidden="true" />
      </button>
      {anchor && createPortal(
        <div ref={menu} className="xtra-menu gal-card-menu" role="menu" aria-label={`Skin card for ${mod.name}`}
          style={{ position: 'fixed', right: 'auto', top: pos?.top ?? -9999, left: pos?.left ?? 0 }}>
          {own && <>
            <button type="button" role="menuitem" className="xtra-item" onClick={() => pick(undefined)}>
              <RotateCcw size={14} aria-hidden="true" /><span>Use the setting ({MODE_NAMES[prefs.mode]})</span>
            </button>
            <div className="gal-card-sep" role="separator" />
          </>}
          {MODES.map(m => {
            const Icon = MODE_ICONS[m]
            return (
              <button key={m} type="button" role="menuitemradio" aria-checked={mode === m} className="xtra-item" onClick={() => pick(m)}>
                <Icon size={14} aria-hidden="true" /><span>{MODE_NAMES[m]}</span>{mode === m && <Check size={14} className="gal-card-check" aria-hidden="true" />}
              </button>
            )
          })}
        </div>, document.body)}
    </>
  )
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
    localStorage.setItem(PORTRAITS, JSON.stringify(toStored(next)))
    portraitRef.current = next
    setPortraits(next)
    if (!sync) return Promise.resolve()
    portraitSeqRef.current += 1
    return invoke('xtra_galacta_portraits_set', { prefs: toStored(next) }).then(() => setPortraitError(null))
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
      invoke<StoredPortraits | null>('xtra_galacta_portraits_get').catch(() => null),
    ])
      .then(([list, stored]) => {
        if (!live) return
        if (stored && portraitSeqRef.current === seq) {
          savePortraits(readPortraits(JSON.stringify(stored)), false)
        } else if (stored === null && hasLocal && portraitSeqRef.current === seq) {
          void invoke('xtra_galacta_portraits_set', { prefs: toStored(portraitRef.current) }).catch(() => {})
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
  const overridePortrait = (m: Mod, mode?: Mode) => {
    const overrides = { ...portraits.overrides }
    delete overrides[legacyPortraitKey(m)]
    if (mode === undefined) delete overrides[portraitKey(m)]
    else overrides[portraitKey(m)] = mode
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
          <span id="gal-portraits-label">Skin card portraits</span>
          <div className="mod-state-filter gal-portrait-seg" role="group" aria-labelledby="gal-portraits-label">
            {MODES.map(m => (
              <button key={m} type="button" aria-pressed={portraits.mode === m} disabled={busy || saving || !mods || !!loadError}
                onClick={() => { if (portraits.mode !== m) void changePortraits({ ...portraits, mode: m }) }}>{MODE_NAMES[m]}</button>
            ))}
          </div>
          <span key={portraits.mode} className="gal-portrait-line t-text-in">{MODE_LINES[portraits.mode]}</span>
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
                            <CardMenu mod={m} prefs={portraits} disabled={busy || saving} onPick={mode => overridePortrait(m, mode)} />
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
