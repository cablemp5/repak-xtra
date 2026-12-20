import { modsRoot } from './loadoutIdentity'
// repakxtra: Home: loadouts as cards, grouped, where a card's switch turns only its own mods on or off
import { type CSSProperties, memo, useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { useStableCallback } from '../hooks/useStableCallback'
import { ChevronDown, CircleAlert, ChevronRight, ChevronUp, FolderPlus, ListChecks, Pencil, Plus, Search, Shapes, Trash2, WandSparkles, X } from 'lucide-react'
import Switch from '../components/ui/Switch'
import { type LoadoutProps, deleteWithUndo, runChanges } from './Loadouts'
import { useMenuKeys } from './menuKeys'
import LoadoutPage from './LoadoutPage'
import { PreviewNotice } from './PreviewEngine'
import { firstLaunch } from './FirstRun'
import NewStrip from './NewStrip'
import SmartLoadouts from './SmartLoadouts' // repakxtra
import BuiltinMods from './BuiltinMods'
import { loadoutNames, matchesLoadout } from './homeSearch'
import { closeMatches } from './smartSearch'
import { memberName } from './loadoutIdentity'
import { everyName, heroName } from './heroAliases'
import { useHeroPortrait } from './heroFilter'
import { isTyping } from './hotkeys'
import { modalOpen } from './dialogFocus'
import { CardMedia } from './loadoutBits'
import { CardZoomControl, useCardZoom, useWheelZoom } from './cardZoom'
import { type Spot, playFlip, snapshotCards, useCardDrag } from './cardDrag'
import { prepareMedia, putMedia } from './loadoutMedia'
import { plural } from './modName'
import { type OnOff, OnOffFilter, readOnOff } from './ModStateFilter'
import { PreviewsUnavailable, dismissPreviewSummary, generateAllLoadouts, loadoutHasPreview, loadoutsTake, stopPreviews, usePreviewFailureToast, usePreviewsAvailable, usePreviewBatch, usePreviewStage, usePreviewSummary, usePreviewVersion, warmPreviews } from './previews'
import {
  type Loadout, type Mod, OTHER, OTHER_LABEL, addGroup, captureKey, changesToTurnOff, changesToTurnOn, deleteGroup, displayName, duplicateLoadout, groupKey,
  inGroup, isActive, modKey, moveGroup, moveLoadout, movedBeside, nextLoadoutName, openLoadout, patchLoadout, placeLoadout, placed, readLoadouts, renameGroup,
  setView, snapshotLoadout, sweepMediaOnce, useGroups, useLoadouts, useOpenLoadout, useView, writeLoadouts, modsByKey,
} from './loadoutStore'
import { cue } from './sounds'
import { savedItem } from './storageCarryOver'
import { useUpstreamWatch } from './upstream'
import { useUiPref } from './uiPrefs'
import { useNearCards } from './nearCards'
import { fitGrid } from './fit'

type GroupBy = 'group' | 'hero'
const GROUP_BY_KEY = 'repakxtra.loadoutGroupBy'
type CardStyle = 'below' | 'over'
const ONLY_ON_KEY = 'repakxtra.loadoutsOnlyOn' // All, On (loadouts with any of their mods on), or Off
const FOLDED_KEY = 'repakxtra.foldedGroups' // collections and hero groups shown as just their heading ("group:<key>", "hero:<name>")
const NO_HERO_ID = 'hero:none'
const readFolded = () => {
  try {
    const ids = new Set<string>(JSON.parse(savedItem(FOLDED_KEY) || '[]'))
    for (const old of ['hero:No Hero', 'hero:No hero']) if (ids.delete(old)) ids.add(NO_HERO_ID)
    return ids
  } catch { return new Set<string>() }
}

/** The chevron before a group's name: folds its cards away, or shows them again. */
function FoldButton({ name, folded, onFold }: { name: string; folded: boolean; onFold: () => void }) {
  return (
    <button type="button" className="lo-icon lo-group-fold" aria-expanded={!folded} onClick={onFold}
      aria-label={folded ? `Show ${name}` : `Collapse ${name}`} title={folded ? 'Show its loadouts' : 'Collapse'}>
      {folded ? <ChevronRight size={15} /> : <ChevronDown size={15} />}
    </button>
  )
}
const NO_HERO = 'No hero'

/** The hero most of the given mods belong to, or undefined when none has a detected hero. */
function topHero(keys: string[], byKey: Map<string, Mod>, details: LoadoutProps['modDetails']) {
  const counts = new Map<string, number>()
  for (const key of keys) {
    const mod = byKey.get(displayName(key))
    let hero = mod && details?.[mod.path]?.character_name
    if (!hero) continue
    if (hero.startsWith('Multiple Heroes')) hero = 'Multiple heroes'
    hero = heroName(hero.split(' - ')[0]) // the backend names skin-specific mods "Hero - Skin"; group by the hero
    counts.set(hero, (counts.get(hero) ?? 0) + 1)
  }
  return [...counts].sort((a, b) => b[1] - a[1])[0]?.[0]
}

/** A loadout's hero from its on mods; VFX and texture-only mods often have none, so its scope decides then. */
const heroOf = (l: Loadout, byKey: Map<string, Mod>, details: LoadoutProps['modDetails']) =>
  topHero(l.on, byKey, details) ?? topHero(l.scope, byKey, details) ?? NO_HERO

/** Hero sections, A to Z with "No hero" last. */
function byHero(list: Loadout[], heroOfL: (l: Loadout) => string) {
  const map = new Map<string, Loadout[]>()
  for (const l of list) map.set(heroOfL(l), [...(map.get(heroOfL(l)) ?? []), l])
  return [...map].sort(([a], [b]) => Number(a === NO_HERO) - Number(b === NO_HERO) || a.localeCompare(b))
}

/** a collection's header: rename by pencil or double-click; Move and Delete show on hover; Other has none of these */
function GroupHead({ p, name, count, at, total, editing, setEditing, folded, onFold }: {
  p: LoadoutProps; name: string; count: number; at: number; total: number; editing: boolean; setEditing: (g: string | null) => void
  folded: boolean; onFold: () => void
}) {
  const [draft, setDraft] = useState(name)
  const real = groupKey(name) !== groupKey(OTHER)
  const done = (save: boolean) => { if (save) renameGroup(name, draft); setEditing(null) }
  const remove = () => {
    const undo = deleteGroup(name)
    const id = p.alert.info(`Deleted collection ${name}`, count ? `Its ${plural(count, 'loadout')} moved to ${OTHER_LABEL}.` : 'It was empty.', {
      duration: 10000, action: { label: 'Undo', onClick: () => { p.alert.dismissAlert(id); undo() } },
    })
  }
  return (
    <div className="lo-group-head" data-flip={`head:${groupKey(name)}`}>{/* a div: only the name below is the heading, not its buttons */}
      <FoldButton name={real ? name : OTHER_LABEL} folded={folded} onFold={onFold} />
      {editing && real
        ? <input className="lo-rename lo-group-rename" autoFocus value={draft} aria-label="Collection name"
            onFocus={e => e.target.select()} onChange={e => setDraft(e.target.value)} onBlur={() => done(true)}
            onKeyDown={e => { e.stopPropagation(); if (e.key === 'Enter') done(true); if (e.key === 'Escape') { setDraft(name); done(false) } }} />
        : <span className="lo-group-name" role="heading" aria-level={3}
            // a click folds it at once like the arrow, the pencil beside it renames
            onClick={onFold}
            title={real ? `${name} (click to ${folded ? 'show' : 'collapse'})` : `Loadouts in no collection (click to ${folded ? 'show' : 'collapse'})`}>{real ? name : OTHER_LABEL}</span>}
      {real && !editing && (
        <button type="button" className="lo-icon lo-group-pen" aria-label={`Rename ${name}`} title="Rename collection" onClick={() => { setDraft(name); setEditing(name) }}><Pencil size={13} /></button>
      )}
      <span className="lo-group-count">{count}</span>
      {real && !editing && (
        <span className="lo-group-tools">
          <button type="button" className="lo-icon" aria-label={`Move ${name} up`} title="Move up" disabled={at === 0} onClick={() => moveGroup(name, -1)}><ChevronUp size={14} /></button>
          <button type="button" className="lo-icon" aria-label={`Move ${name} down`} title="Move down" disabled={at === total - 1} onClick={() => moveGroup(name, 1)}><ChevronDown size={14} /></button>
          <button type="button" className="lo-icon" aria-label={`Delete collection ${name}`} title={`Delete collection (its loadouts move to ${OTHER_LABEL})`} onClick={remove}><Trash2 size={13} /></button>
        </span>
      )}
    </div>
  )
}

/** the Library tab keeps search, filters and scroll, and Show all is the deliberate reset; Home lands on the cards */
export function ViewTabs() {
  const view = useView()
  const ko = useUiPref('ko-tab')
  const sounds = useUiPref('sounds-tab')
  useEffect(() => { if (view === 'nexus' || (!ko && view === 'ko') || (!sounds && view === 'sounds')) setView('library') }, [ko, sounds, view]) // a view another edition saved
  return (
    <div className="view-tabs" role="tablist" aria-label="View" data-tour="view-tabs">
      <button type="button" role="tab" aria-selected={view === 'home'} onClick={() => { openLoadout(null); setView('home') }} title="Loadouts and new mods" data-hotkey="L">Loadouts</button>
      <button type="button" role="tab" aria-selected={view === 'library'} onClick={() => setView('library')}
        title="Every mod, with filters and folders" data-hotkey="L">Library</button>
      {ko && <button type="button" role="tab" aria-selected={view === 'ko'} onClick={() => setView('ko')} title="Recolor a hero's KO prompt">KO Editor</button>}
      {sounds && <button type="button" role="tab" aria-selected={view === 'sounds'} onClick={() => setView('sounds')} title="Replace hit, kill, announcer, and other game sounds">Sound Editor</button>}
    </div>
  )
}

type Hovered = { id: string; remove: () => void }
type CardProps = {
  p: LoadoutProps; l: Loadout; groupBy: GroupBy; canGenerate: boolean; busy: boolean; anyBusy: boolean; renaming: boolean; draft: string
  placeholder: boolean; hovered: React.MutableRefObject<Hovered | null>; over: boolean
  onPick: (e: React.PointerEvent<HTMLElement>, id: string) => void; onToggle: (l: Loadout, on: boolean) => void
  onStartRename: (l: Loadout) => void; onDraft: (name: string) => void; onCommit: (l: Loadout) => void; onCancelRename: () => void
}

/** A card's right-click menu, in the Library menu's look and keys */
function CardMenu({ at, l, close, onRename, onDelete }: { at: { x: number; y: number }; l: Loadout; close: () => void; onRename: () => void; onDelete: () => void }) {
  const menu = useRef<HTMLDivElement>(null)
  const [pos, setPos] = useState(at)
  useLayoutEffect(() => {
    const r = menu.current!.getBoundingClientRect()
    setPos({ x: Math.max(10, Math.min(at.x, innerWidth - r.width - 10)), y: Math.max(10, at.y + r.height > innerHeight - 10 ? at.y - r.height : at.y) })
  }, [at])
  useEffect(() => {
    const away = (e: Event) => { if (!menu.current?.contains(e.target as Node)) close() }
    const esc = (e: KeyboardEvent) => { if (e.key === 'Escape') { e.stopPropagation(); close() } }
    window.addEventListener('pointerdown', away)
    window.addEventListener('scroll', away, true)
    window.addEventListener('resize', close)
    window.addEventListener('keydown', esc, true)
    return () => { window.removeEventListener('pointerdown', away); window.removeEventListener('scroll', away, true); window.removeEventListener('resize', close); window.removeEventListener('keydown', esc, true) }
  }, [close])
  const onKeyDown = useMenuKeys(menu, close)
  const pick = (act: () => void) => () => { close(); act() }
  // a portal's events still bubble to the card, which would drag or open it
  const stop = (e: React.SyntheticEvent) => e.stopPropagation()
  return createPortal(
    <div ref={menu} className="context-menu" aria-label={l.name} style={{ top: pos.y, left: pos.x }} onKeyDown={onKeyDown}
      onClick={stop} onPointerDown={stop} onContextMenu={e => { e.preventDefault(); stop(e) }}>
      <div className="context-menu-item" onClick={pick(onRename)}>Rename</div>
      <div className="context-menu-item" onClick={pick(() => openLoadout(duplicateLoadout(l).id, true))}>Duplicate</div>
      <div className="context-menu-separator" />
      <div className="context-menu-item danger" onClick={pick(onDelete)}>
        <span>Delete</span><Trash2 size={14} className="context-menu-trash" aria-hidden="true" />
      </div>
    </div>, document.body)
}

/** One loadout card on Home. Memoized: it re-renders only when its loadout, the mods or its own state change. */
const LoadoutCard = memo(function LoadoutCard({ p, l, groupBy, canGenerate, busy, anyBusy, renaming, draft, placeholder, hovered, over,
  onPick, onToggle, onStartRename, onDraft, onCommit, onCancelRename }: CardProps) {
  const byKey = modsByKey(p.mods)
  const active = isActive(l, p.mods)
  const keys = new Set(l.on.map(displayName))
  const present = [...keys].filter(k => byKey.has(k)).length
  const onNow = [...keys].filter(k => byKey.get(k)?.enabled).length
  const partial = !active && onNow > 0 // partly on: a click turns it off, the way a half-checked box clears
  const label = present === 0 ? 'No installed mods' : active || partial ? `Turn ${l.name} off` : `Turn ${l.name} on`
  const renamedAtDown = useRef(false)
  const missing = l.on.length - present
  const state = missing > 0 && p.mods.length > 0 ? 'is-missing' : active ? 'is-on' : partial ? 'is-some' : ''
  const count = l.on.length === 0 ? 'No mods yet' : present > 0 ? `${onNow} of ${plural(present, 'mod')} on` : ''
  const [menuAt, setMenuAt] = useState<{ x: number; y: number } | null>(null)
  const closeMenu = useCallback(() => setMenuAt(null), [])
  const card = useRef<HTMLElement>(null)
  const remove = () => {
    // focus moves to the card beside it, so Delete can be pressed again
    const beside = (card.current?.nextElementSibling ?? card.current?.previousElementSibling)?.querySelector<HTMLElement>('button')
    if (deleteWithUndo(p, l)) beside?.focus({ preventScroll: true })
  }
  return (
    <article ref={card} data-loadout={l.id} className={`lo-card ${state}${over ? ' is-over' : ''}${placeholder ? ' is-placeholder' : ''}`}
      onPointerDown={!renaming ? e => onPick(e, l.id) : undefined}
      onPointerDownCapture={() => { renamedAtDown.current = renaming }}
      onContextMenu={e => { e.preventDefault(); if (!renaming) setMenuAt({ x: e.clientX, y: e.clientY }) }}
      onKeyDown={e => {
        if (isTyping(e.target) || modalOpen()) return
        if (e.key === 'F2') { e.preventDefault(); onStartRename(l) }
        if (e.key === 'Delete' && !e.repeat) { e.preventDefault(); remove() }
      }}
      onMouseEnter={() => { hovered.current = { id: l.id, remove } }} onMouseLeave={() => { if (hovered.current?.id === l.id) hovered.current = null }}>
      <CardMedia p={p} l={l} onClick={() => { if (!renamedAtDown.current) openLoadout(l.id); renamedAtDown.current = false }} title={`Open ${l.name}`}
        emptyText={canGenerate ? 'No preview yet. Open it to generate one or type text, or hover and paste an image.' : 'No picture yet. Hover and paste an image, or open it to add one or type text.'} />
      {/* the whole card opens the loadout; the picture's button is the keyboard way in, this is the same click on the words */}
      <div className="lo-card-body"
        onClick={e => {
          // a press that ends a rename (the field blurs and saves) is not a click to open
          if (renamedAtDown.current || renaming || (e.target as Element).closest('button, input, label')) return
          cue('tap', { emphasis: 'subtle' }) // the picture's button plays this on its own
          openLoadout(l.id)
        }}>
        {state === 'is-missing' && <span className="lo-missing"><CircleAlert size={12} aria-hidden="true" />{missing} not installed</span>}
        <div className="lo-card-title">
          {renaming ? (
            <input className="lo-rename" autoFocus value={draft} aria-label="Loadout name"
              onFocus={e => e.target.select()} onChange={e => onDraft(e.target.value)} onBlur={() => onCommit(l)}
              onKeyDown={e => { e.stopPropagation(); if (e.key === 'Enter') onCommit(l); if (e.key === 'Escape') onCancelRename() }} />
          ) : (
            <span className="lo-card-name">
              <h3 title={l.name}>{l.name}</h3>
            </span>
          )}
          <Switch size="sm" color="primary" checked={active} isDisabled={present === 0} disabled={anyBusy || present === 0}
            title={label} aria-label={label} onChange={(checked: boolean) => onToggle(l, checked && !partial)} />
        </div>
        {(busy || !p.mods.length || groupBy === 'hero' || count) && <p className="lo-card-meta">
          {busy ? 'Switching mods…' : p.mods.length === 0 ? 'Loading mods…' : <>
            {groupBy === 'hero' && <><span>{l.label}{count && <span className="lo-sep">·</span>}</span><wbr /></>}
            {count && <span>{count}</span>}
          </>}
        </p>}
      </div>
      {menuAt && <CardMenu at={menuAt} l={l} close={closeMenu} onRename={() => onStartRename(l)} onDelete={remove} />}
    </article>
  )
})

/** mounted on first visit and then kept hidden: remounting made each switch rebuild every card and its picture */
export default function LoadoutsScreen(p: LoadoutProps) {
  const home = useView() === 'home'
  const [seen, setSeen] = useState(home)
  if (home && !seen) setSeen(true)
  // here, not in Home: a launch into the Library must still resume the saved queue, redraw older looks, and toast failures
  usePreviewFailureToast(p.alert)
  if (!seen) return null
  return <div style={{ display: home ? 'contents' : 'none' }}><LoadoutsHome {...p} /></div>
}

function LoadoutsHome(p: LoadoutProps) {
  const newStrip = useUiPref('new-strip') // Settings > Library > Show New this week, off by default
  const builtins = useUiPref('builtins') // Settings > Library > Hide built-in mods, shown by default
  const view = useView()
  const loadouts = useLoadouts()
  // Search: kept while a loadout's page is open, so Back returns to the same results
  const [query, setQuery] = useState('')
  const q = query.trim()
  // On: at least one installed mod on; Off: none on. Saved as '1' by older builds means On
  const [show, setShowState] = useState<OnOff>(() => { const v = savedItem(ONLY_ON_KEY); return v === '1' ? 'enabled' : readOnOff(v) })
  const setShow = (v: OnOff) => { localStorage.setItem(ONLY_ON_KEY, v); setShowState(v) }
  const enabledKeys = useMemo(() => new Set(p.mods.filter(m => m.enabled).map(m => modKey(m.path))), [p.mods])
  const isOn = (l: Loadout) => l.on.some(k => enabledKeys.has(displayName(k)))
  const onCount = useMemo(() => loadouts.filter(isOn).length, [loadouts, enabledKeys]) // eslint-disable-line react-hooks/exhaustive-deps
  const filtered = Boolean(q) || show !== 'all' // a narrowed view: groups without a match hide, and cards are not dragged
  // search matches the phrase as typed, and a loadout's mods too when Settings allows, by the names the Library shows
  const exact = useUiPref('search-exact'), inside = useUiPref('search-in-loadouts')
  const customNames = useMemo(() => new Map(p.mods.map(m => [modKey(m.path), (m as { custom_name?: string | null }).custom_name || ''])), [p.mods])
  const modNames = (l: Loadout) => (inside ? l.on.map(k => customNames.get(displayName(k)) || memberName(k)) : [])
  const passesShow = (l: Loadout) => show === 'all' || isOn(l) === (show === 'enabled')
  const typed = useMemo(() => loadouts.filter(l => !q || matchesLoadout(l, q, { exact, modNames: modNames(l), inside })),
    [loadouts, q, exact, inside, p.mods]) // eslint-disable-line react-hooks/exhaustive-deps
  const direct = useMemo(() => typed.filter(passesShow), [typed, show, enabledKeys]) // eslint-disable-line react-hooks/exhaustive-deps
  // close matches only when nothing matches as typed in any tab, and never with Exact match on
  const close = useMemo(() => (!q || exact || typed.length ? [] : closeMatches(loadouts.filter(passesShow), l => loadoutNames(l, modNames(l), inside), q)),
    [q, exact, typed.length, loadouts, show, enabledKeys, inside, p.mods]) // eslint-disable-line react-hooks/exhaustive-deps
  const matching = close.length ? close : direct
  const [said, setSaid] = useState('') // the result count for screen readers, once typing pauses
  useEffect(() => {
    const t = setTimeout(() => setSaid(!q ? '' : close.length ? `No exact matches, ${close.length} close ${close.length === 1 ? 'match' : 'matches'}` : matching.length ? `${plural(matching.length, 'loadout')} found` : 'No loadouts found'), 700)
    return () => clearTimeout(t)
  }, [q, matching.length, close.length])
  const scrollBefore = useRef(0) // where the cards were before a search, for when it is cleared
  const searchRef = useRef<HTMLInputElement>(null)
  const [busy, setBusy] = useState<string | null>(null)
  const openId = useOpenLoadout()
  const setOpenId = openLoadout
  const [renaming, setRenaming] = useState<string | null>(null)
  const [draft, setDraft] = useState('')
  const savedGroups = useGroups()
  const batch = usePreviewBatch()
  const stage = usePreviewStage(Boolean(batch)) // the generator's step now, in the running Generate button's menu
  const runJobs = useRef(0) // how many loadouts the run that just ended rendered, for its toast
  const lastRun = usePreviewSummary()
  const [editingGroup, setEditingGroup] = useState<string | null>(null)
  const [groupBy, setGroupByState] = useState<GroupBy>(() => (savedItem(GROUP_BY_KEY) === 'hero' ? 'hero' : 'group'))
  const setGroupBy = (g: GroupBy) => { localStorage.setItem(GROUP_BY_KEY, g); setGroupByState(g) }
  const cardStyle: CardStyle = useUiPref('clean-loadouts') ? 'over' : 'below' // Settings > Previews
  const portrait = useHeroPortrait()
  const [folded, setFolded] = useState(readFolded)
  /** Folds or opens a group saved under any of `ids` (a renamed hero has several), folded under the first. */
  const fold = (ids: string[]) => setFolded(prev => {
    const next = new Set(prev)
    if (ids.some(id => next.has(id))) ids.forEach(id => next.delete(id))
    else next.add(ids[0])
    localStorage.setItem(FOLDED_KEY, JSON.stringify([...next]))
    return next
  })
  const fileRef = useRef<HTMLInputElement>(null)
  const [genMenu, setGenMenu] = useState(false)
  const [smart, setSmart] = useState(false)
  // a loadout opened from elsewhere (an In loadout tag, a toast) shows its page, not the Smart page over it
  useEffect(() => { if (openId) setSmart(false) }, [openId])
  useEffect(() => { // the first-launch flow's "Automatically make loadouts from my mods" (FirstRun.tsx)
    const show = () => { sessionStorage.removeItem('repakxtra.smartPending'); openLoadout(null); setSmart(true) }
    if (sessionStorage.getItem('repakxtra.smartPending')) show() // asked before this screen mounted
    window.addEventListener('repakxtra-smart-loadouts', show)
    return () => window.removeEventListener('repakxtra-smart-loadouts', show)
  }, [])
  const canGenerate = usePreviewsAvailable()
  const genRef = useRef<HTMLDivElement>(null)
  const [newMenu, setNewMenu] = useState(false) // repakxtra: + New's menu (New loadout, Smart loadouts, New collection)
  const newWrap = useRef<HTMLDivElement>(null)
  const cardZoom = useCardZoom()
  const [cardsEl, setCardsEl] = useState<HTMLDivElement | null>(null)
  useWheelZoom(cardsEl)
  // while a card is dragged, spot is where it would land, and the cards slide live to show that order
  const [spot, setSpot] = useState<Spot | null>(null)
  const flipFrom = useRef<Map<string, DOMRect> | null>(null)
  const drag = useCardDrag({
    zoom: cardZoom, scroller: cardsEl,
    ownGroupOnly: groupBy === 'hero', // a card's hero comes from its mods: reordered within it, never moved to another
    onMove: (_id, s) => { flipFrom.current = snapshotCards(cardsEl); setSpot(s) },
    onDrop: (id, s) => {
      flipFrom.current = snapshotCards(cardsEl)
      setSpot(null)
      if (!s) return
      if (groupBy === 'hero') moveLoadout(id, besideOf(id, s))
      else placeLoadout(id, s.group, besideOf(id, s))
    },
  })
  useLayoutEffect(() => {
    if (!flipFrom.current) return
    playFlip(cardsEl, flipFrom.current, cardZoom)
    flipFrom.current = null
  })
  usePreviewVersion()
  useUpstreamWatch(p.alert) // Repak X open beside it
  const mediaTarget = useRef<string | null>(null)
  const hovered = useRef<Hovered | null>(null)
  const openRef = useRef(openId)
  openRef.current = openId
  const orderRef = useRef<string[]>([]) // the cards' order as shown, for Left and Right on a page
  const open = loadouts.find(l => l.id === openId)
  // leaving a loadout page returns focus to its card, but only then, never on first paint or a view switch
  const newRef = useRef<HTMLButtonElement>(null)
  const closedId = useRef<string | null>(null)
  const shownPage = useRef(open?.id ?? null)
  const closePage = () => { cue('navigate', { direction: 'back' }); closedId.current = openRef.current; setOpenId(null) }
  useEffect(() => {
    const was = shownPage.current
    shownPage.current = open?.id ?? null
    if (view !== 'home' || !was || open) return
    const id = closedId.current
    closedId.current = null
    const edit = id && document.querySelector<HTMLElement>(`[data-loadout="${CSS.escape(id)}"] .lo-card-image`)
    ;(edit || newRef.current)?.focus()
  })

  /** stores the loadout's own picture or in-game capture on its card; false, with the reason shown, when it cannot be saved */
  const setMedia = async (id: string, file: Blob, as: 'image' | 'capture' = 'image') => {
    try {
      const { blob, type } = await prepareMedia(file)
      await putMedia(as === 'capture' ? captureKey(id) : id, blob)
      patchLoadout(id, as === 'capture' ? { captureRev: Date.now(), cover: 'capture' } : { mediaType: type, mediaRev: Date.now(), mediaBeat: undefined, image: undefined, cover: 'image' })
      return true
    } catch (e) {
      p.alert.warning('Media not saved', e instanceof Error ? e.message : String(e))
      return false
    }
  }

  useEffect(sweepMediaOnce, []) // stored media of loadouts deleted in an earlier session

  // handlers keep one identity and read props through a ref, so a card re-renders only when its own data changes
  const live = useRef(p)
  live.current = p
  const cardP = useMemo<LoadoutProps>(() => ({ ...live.current, reload: () => live.current.reload(), isBlocked: () => live.current.isBlocked(),
    onModContextMenu: (e, m, rename) => live.current.onModContextMenu?.(e, m, rename) }), [p.mods, p.modDetails, p.alert, p.blocked, p.scopeMods, p.scopeLabel])
  const pickCard = useStableCallback((e: React.PointerEvent<HTMLElement>, id: string) => { if (!filtered) drag.onPointerDown(e, id) }) // no reordering a filtered view
  const toggleCard = useStableCallback((l: Loadout, on: boolean) => toggle(l, on))
  const startRename = useStableCallback((l: Loadout) => { cue('tap', { emphasis: 'subtle' }); setDraft(l.name); setRenaming(l.id) })
  const commitCard = useStableCallback((l: Loadout) => commitRename(l))
  const cancelRename = useStableCallback(() => setRenaming(null))

  useEffect(() => {
    if (view !== 'home') return
    // Stay mounted through mouseup/auxclick so WebView's native back never follows the page close.
    const mouseBack = (e: MouseEvent) => {
      if (e.button !== 3) return
      e.preventDefault()
      e.stopPropagation()
      if (e.type === 'mousedown' && openRef.current && !modalOpen()) closePage()
    }
    const events = ['mousedown', 'mouseup', 'auxclick'] as const
    for (const type of events) window.addEventListener(type, mouseBack, true)
    return () => { for (const type of events) window.removeEventListener(type, mouseBack, true) }
  }, [view])

  useEffect(() => {
    if (view !== 'home') return
    // Esc on a loadout page goes back to the cards (a text field, an open menu or a dialog takes its own Esc first)
    const onKey = (e: KeyboardEvent) => {
      // the hovered ref can outlive its card or sit under its open menu, so the card must still be under the mouse
      if (e.key === 'Delete' && !e.repeat && !openRef.current && hovered.current && !isTyping(e.target) && !modalOpen()
        && document.querySelector<HTMLElement>('.lo-card:hover')?.dataset.loadout === hovered.current.id
        && !document.querySelector('[role="menu"], .context-menu, .custom-dropdown-menu, .ct-pop')) {
        e.stopPropagation(); e.preventDefault(); hovered.current.remove(); return
      }
      if (e.key === 'Escape' && openRef.current && !isTyping(e.target) && !modalOpen() && !document.querySelector('[role="menu"], .custom-dropdown-menu, .ct-pop')) { e.stopPropagation(); closePage() }
      // Left and Right open the loadout beside it on the cards (their order, groups, folds, and search as shown), not past either end
      if ((e.key === 'ArrowLeft' || e.key === 'ArrowRight') && openRef.current && !e.ctrlKey && !e.altKey && !e.metaKey && !isTyping(e.target) && !modalOpen()
        && !(e.target as Element | null)?.closest?.('[role="slider"]') && !document.querySelector('[role="menu"], .custom-dropdown-menu, .ct-pop')) {
        const order = orderRef.current, at = order.indexOf(openRef.current)
        const to = at < 0 ? undefined : order[at + (e.key === 'ArrowLeft' ? -1 : 1)] // a page the cards do not show has no neighbor
        if (!to) return
        e.stopPropagation(); e.preventDefault()
        cue('navigate', { direction: e.key === 'ArrowLeft' ? 'back' : 'forward', emphasis: 'subtle' })
        const focused = Boolean((document.activeElement as Element | null)?.closest('.lp'))
        setOpenId(to)
        // the new page starts at its top, and focus that was on the last page goes to the new one's Back
        requestAnimationFrame(() => {
          const page = document.querySelector<HTMLElement>('.lp')
          if (page?.parentElement) page.parentElement.scrollTop = 0
          if (focused) page?.querySelector<HTMLElement>('.lp-back')?.focus({ preventScroll: true })
        })
      }
    }
    // Ctrl+V with an image, GIF or video sets the open loadout's media, or the hovered card's
    const onPaste = (e: ClipboardEvent) => {
      if (isTyping(e.target) || modalOpen()) return // a dialog is open: the cards behind it keep their media
      const file = [...(e.clipboardData?.files ?? [])].find(f => /^(image|video)\//.test(f.type))
      if (!file) return
      e.preventDefault()
      const id = openRef.current ?? hovered.current?.id
      if (id) setMedia(id, file)
      else p.alert.info('Hover a card first', 'Point at the loadout card, then paste.')
    }
    window.addEventListener('keydown', onKey, true)
    window.addEventListener('paste', onPaste)
    return () => { window.removeEventListener('keydown', onKey, true); window.removeEventListener('paste', onPaste) }
  }, [view])

  // repakxtra: the New menu opens on its first item; arrows move in it, and an outside click, Tab or Esc closes it, Esc returning focus
  useEffect(() => {
    if (!newMenu) return
    newWrap.current?.querySelector<HTMLButtonElement>('[role="menuitem"]:not(:disabled)')?.focus()
    const close = (e: MouseEvent) => { if (!newWrap.current?.contains(e.target as Node)) setNewMenu(false) }
    const keys = (e: KeyboardEvent) => {
      if (e.key === 'Escape') { e.stopPropagation(); setNewMenu(false); newRef.current?.focus(); return }
      // focus back on + New first, so Tab moves on from it (the closed menu's item would leave focus nowhere)
      if (e.key === 'Tab') { if (newWrap.current?.contains(document.activeElement)) newRef.current?.focus(); setNewMenu(false); return }
      if ((e.key !== 'ArrowDown' && e.key !== 'ArrowUp') || !newWrap.current?.contains(document.activeElement)) return
      e.preventDefault()
      const all = [...(newWrap.current?.querySelectorAll<HTMLButtonElement>('[role="menuitem"]:not(:disabled)') ?? [])]
      const i = all.indexOf(document.activeElement as HTMLButtonElement)
      all[(i + (e.key === 'ArrowDown' ? 1 : -1) + all.length) % all.length]?.focus()
    }
    document.addEventListener('mousedown', close)
    window.addEventListener('keydown', keys, true)
    return () => { document.removeEventListener('mousedown', close); window.removeEventListener('keydown', keys, true) }
  }, [newMenu])
  // Generate all previews' choice menu closes on an outside click or Esc (above the early return: hooks run every render)
  useEffect(() => {
    if (!genMenu) return
    const close = (e: MouseEvent) => { if (!genRef.current?.contains(e.target as Node)) setGenMenu(false) }
    const esc = (e: KeyboardEvent) => { if (e.key === 'Escape') { e.stopPropagation(); setGenMenu(false) } }
    document.addEventListener('mousedown', close)
    window.addEventListener('keydown', esc, true)
    return () => { document.removeEventListener('mousedown', close); window.removeEventListener('keydown', esc, true) }
  }, [genMenu])
  // a preview run lives in the Generate all previews button, and its menu closes when a run starts or ends
  useEffect(() => { if (view !== 'home') { setNewMenu(false); setGenMenu(false) } }, [view])
  useEffect(() => setGenMenu(false), [Boolean(batch)]) // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => { if (batch) runJobs.current = Math.max(runJobs.current, batch.jobs) }, [batch?.jobs]) // eslint-disable-line react-hooks/exhaustive-deps
  // When the whole run has ended: its result as a toast (once), unless a failure toast already said it
  useEffect(() => {
    if (batch || !lastRun) return
    const jobs = runJobs.current
    runJobs.current = 0
    dismissPreviewSummary()
    if (/failed/.test(lastRun)) return
    if (/made/.test(lastRun)) p.alert.success('Previews done', jobs > 1 ? `${plural(jobs, 'loadout')} rendered.` : `${lastRun}.`)
    else p.alert.info(lastRun === 'Stopped' ? 'Previews stopped' : 'Previews', `${lastRun}.`)
  }, [batch, lastRun]) // eslint-disable-line react-hooks/exhaustive-deps

  const toggle = async (l: Loadout, on: boolean) => {
    setBusy(l.id)
    await runChanges(p, l, on ? changesToTurnOn(l, p.mods) : changesToTurnOff(l, p.mods), on ? 'on' : 'off')
    setBusy(null)
  }

  const pickMedia = (id: string) => {
    mediaTarget.current = id
    fileRef.current?.click()
  }

  /** A new empty loadout opens straight on its page with its name selected: making one starts with naming it */
  const createEmpty = () => {
    const list = readLoadouts()
    const l: Loadout = { id: crypto.randomUUID(), name: nextLoadoutName(list.map(x => x.name)), label: 'Other', scope: [], on: [] }
    writeLoadouts([...list, l])
    openLoadout(l.id, true)
  }
  /** First-run shortcut: everything that is on right now becomes one loadout */
  const createFromOn = () => {
    const l = snapshotLoadout({ id: crypto.randomUUID(), name: 'What is on now' }, p.mods.filter(m => m.enabled), 'Other')
    writeLoadouts([...readLoadouts(), l])
    openLoadout(l.id, true)
  }

  /** Generate all: with no previews yet it just starts; otherwise it asks whether to redo the ones already made. */
  const withPreview = loadouts.filter(loadoutHasPreview).length
  const generate = async (which: 'missing' | 'all') => {
    setGenMenu(false)
    const { count, error } = await generateAllLoadouts(loadouts, p.mods, which)
    if (error) p.alert.warning('Previews not started', error)
    else if (!count) p.alert.info('Nothing to generate', 'Every loadout with installed mods already has a preview.')
    else p.alert.success('Previews queued', `${plural(count, 'loadout')}, one after another.`)
  }

  const commitRename = (l: Loadout) => {
    const trimmed = draft.trim()
    if (trimmed && trimmed !== l.name) patchLoadout(l.id, { name: trimmed })
    setRenaming(null)
  }

  const byKey = modsByKey(p.mods)
  const dragFrom = drag.dragId ? loadouts.find(l => l.id === drag.dragId)?.label : undefined
  // collection mode lists every saved collection, empty ones too as drop targets, then Other while its last card is dragged
  const keepOther = Boolean(drag.dragId) && !savedGroups.some(g => groupKey(g) === groupKey(dragFrom ?? ''))
  const grouped = (list: Loadout[]): [string, Loadout[]][] => {
    const ungrouped = list.filter(l => !savedGroups.some(g => inGroup(l, g)))
    return [...savedGroups.map(g => [g, list.filter(l => inGroup(l, g))] as [string, Loadout[]]),
            ...(ungrouped.length || keepOther ? [[OTHER, ungrouped] as [string, Loadout[]]] : [])]
  }
  // A spot's place in its collection as the loadout it goes before (or after the last one), in the saved order
  const heroGroups = (list: Loadout[]) => byHero(list, l => heroOf(l, byKey, p.modDetails))
  function besideOf(id: string, s: { group: string; index: number }) {
    const members = ((groupBy === 'hero' ? heroGroups(loadouts) : grouped(loadouts)).find(([g]) => groupKey(g) === groupKey(s.group))?.[1] ?? []).filter(l => l.id !== id)
    return s.index < members.length ? { id: members[s.index].id, after: false } : members.length ? { id: members[members.length - 1].id, after: true } : undefined
  }
  // While a card is dragged, the order it would make if dropped now (a search shows only its matches, and no drag)
  const shown = filtered ? matching : !(drag.dragId && spot && 'group' in spot) ? loadouts
    : groupBy === 'hero' ? movedBeside(loadouts, drag.dragId, besideOf(drag.dragId, spot))
    : placed(loadouts, drag.dragId, spot.group, besideOf(drag.dragId, spot))
  const groups: [string, Loadout[]][] = (groupBy === 'hero' ? heroGroups(shown) : grouped(shown)).filter(([, list]) => !filtered || list.length > 0)
  const foldIdsOf = (group: string) => {
    if (groupBy === 'group') return [`group:${groupKey(group)}`]
    return group === NO_HERO ? [NO_HERO_ID] : everyName(group).map(n => `hero:${n}`)
  }
  const isShut = (group: string) => foldIdsOf(group).some(id => folded.has(id)) && drag.dragId === null && !q // a drag or a search opens every group (the saved folding stays)
  orderRef.current = groups.flatMap(([group, list]) => (isShut(group) ? [] : list.map(l => l.id)))
  // repakxtra: many cards mount only near the viewport, and the focused card always stays mounted so focus is not dropped
  const focused = (document.activeElement as HTMLElement | null)?.closest<HTMLElement>('.lo-card[data-loadout]')?.dataset.loadout ?? null
  const near = useNearCards(cardsEl, groups.flatMap(([, list]) => list.map(l => l.id)), [renaming, drag.dragId, focused, closedId.current], `${[...folded].join()}|${cardZoom}|${cardStyle}|${q}|${drag.dragId}`)
  const search = (v: string) => {
    if (!q && v.trim()) scrollBefore.current = cardsEl?.scrollTop ?? 0
    else if (q && !v.trim()) requestAnimationFrame(() => cardsEl?.scrollTo({ top: scrollBefore.current }))
    setQuery(v)
  }
  const clearSearch = () => { search(''); searchRef.current?.focus() } // its button goes away: focus stays in the search
  const newGroup = () => { setGroupBy('group'); setEditingGroup(addGroup()) }

  const hidden = (
    <>
      <input ref={fileRef} type="file" accept="image/*,video/*" hidden
        onChange={e => { const f = e.target.files?.[0]; if (f && mediaTarget.current) setMedia(mediaTarget.current, f); e.target.value = '' }} />
    </>
  )

  // repakxtra: Smart loadouts is a page of its own; a hidden view keeps no open page or menu, so its keys do not take over the Library
  if (view !== 'home' && (open || smart)) return null
  if (smart) return <div className="lo-screen sl-screen" aria-label="Smart loadouts"><SmartLoadouts p={p} onBack={() => { setSmart(false); requestAnimationFrame(() => newRef.current?.focus()) }} /></div>

  if (open) {
    return (
      <div className="lo-screen" aria-label={`Loadout ${open.name}`}>
        {hidden}
        <div className="lo-body">
          {/* keyed: Left and Right open another loadout as a fresh page, nothing of the last one carried over */}
          <LoadoutPage key={open.id} p={p} l={open} busy={busy === open.id} onToggle={on => toggle(open, on)} onBack={closePage}
            onPickMedia={() => pickMedia(open.id)} onSetCapture={image => setMedia(open.id, image, 'capture')} />
        </div>
      </div>
    )
  }

  return (
    <div className="lo-screen lo-home" aria-label="Loadouts" data-small={cardZoom < 0.8 || undefined} style={{ '--lo-card-zoom': cardZoom } as CSSProperties}>
      {hidden}
      {/* repakxtra: three parts that never collide: the title row and the view controls on top, the actions on their own
          row under the title (one line of nine buttons wrapped unevenly at most window widths) */}
      <h2 className="xtra-sr-only">Loadouts</h2>{/* the page's heading for screen readers, outside the head's grid */}
      <header className="lo-screen-head is-untitled" ref={fitGrid}>{/* fit.ts: the actions take their own row when the one row would not fit */}
        <div className="lo-head-main">
          <div className="lo-title-row">
            {/* no title: the Loadouts tab names the page, and the head shows with no loadouts too so every page matches */}
            <label className="lp-search lo-search">
                <Search size={14} aria-hidden="true" />
                <input ref={searchRef} value={query} placeholder="Search loadouts" aria-label={inside ? 'Search loadouts by name or by a mod in them' : 'Search loadouts by name'} onChange={e => search(e.target.value)}
                  onKeyDown={e => { e.stopPropagation(); if (e.key === 'Escape') search('') }} />
                {query && <button type="button" className="lo-icon" aria-label="Clear search" title="Clear search" onClick={clearSearch}><X size={13} /></button>}
              </label>
            {/* beside the search: both narrow which cards show */}
            <OnOffFilter className="lo-groupby lo-show" label="Show loadouts" value={show} onChange={setShow} on={onCount} total={loadouts.length}
              titles={['Every loadout', 'Only loadouts with mods on, fully or partly', 'Only loadouts with none of their mods on']} />
            <span className="xtra-sr-only" role="status">{said}</span>
          </div>
        </div>
        <div className="lo-head-view">
          <CardZoomControl />
          <div className="mod-state-filter lo-groupby" role="group" aria-label="Sort loadouts by">
            <button type="button" aria-pressed={groupBy === 'group'} onClick={() => setGroupBy('group')} title="Your collections">Collection</button>
            <button type="button" aria-pressed={groupBy === 'hero'} onClick={() => setGroupBy('hero')}>Hero</button>
          </div>
        </div>
        <div className="lo-head-tools">
          {/* repakxtra: one + New for the three ways to make something, so the head fits one line (Hick's law: the rare ones
              are a click away, not always on screen) */}
          <div className="lo-new" ref={newWrap}>
            <button type="button" ref={newRef} className="lo-text-btn is-primary" data-tour="new-loadout" aria-haspopup="menu" aria-expanded={newMenu}
              onClick={() => setNewMenu(v => !v)} title="Make a loadout, group your mods into loadouts, or add a collection">
              <Plus size={14} /> New <ChevronDown size={13} className="lo-new-chev" aria-hidden="true" />
            </button>
            {newMenu && (
              <div className="xtra-menu lo-gen-menu lo-new-menu" role="menu" aria-label="New">
                <button type="button" role="menuitem" className="xtra-item" disabled={p.mods.length === 0} onClick={() => { setNewMenu(false); setSmart(true) }}
                  title="Make loadouts from the mods that are in none: mods that share a look become one loadout, a lone mod gets its own">
                  <span><Shapes size={14} /> Smart loadouts</span><small>from your mods</small>
                </button>
                <button type="button" role="menuitem" className="xtra-item" onClick={() => { setNewMenu(false); createEmpty() }}>
                  <span><Plus size={14} /> New loadout</span><small>empty</small>
                </button>
                <button type="button" role="menuitem" className="xtra-item" data-tour="new-collection" onClick={() => { setNewMenu(false); newGroup() }}
                  title="A new collection: a named shelf for loadouts that belong together (drag cards onto it)">
                  <span><FolderPlus size={14} /> New collection</span><small>empty</small>
                </button>
              </div>
            )}
          </div>
          {!canGenerate && <PreviewsUnavailable className="lo-text-btn" />}
          {canGenerate && <div className="lo-gen" ref={genRef}>
            {/* While a run goes: how far it is (shimmering), and its menu has the step it is on and Stop */}
            <button type="button" className="lo-text-btn" disabled={loadouts.length === 0 && !batch} aria-haspopup={batch || withPreview > 0 ? 'menu' : undefined}
              aria-expanded={batch || withPreview > 0 ? genMenu : undefined}
              title={batch ? `Generating previews for ${batch.name}` : 'Render a preview for every loadout, one after another (each card shows its progress)'}
              onPointerEnter={warmPreviews} onFocus={warmPreviews}
              onClick={() => (batch || withPreview > 0 ? setGenMenu(v => !v) : generate('all'))}>
              {batch
                ? <span className="lo-gen-label t-shimmer-all"><WandSparkles size={14} />{batch.jobs > 1 ? `Generating preview ${batch.job} of ${batch.jobs}` : 'Generating preview'}</span>
                : <><WandSparkles size={14} /><span className="lo-gen-text">Generate all previews</span></>}
            </button>
            {genMenu && batch && (
              <div className="xtra-menu lo-gen-menu" role="menu">
                <div className="lo-gen-status" role="status"><b>{batch.name}</b><span>{stage || 'Starting…'}</span>{batch.timeLeft && <span>{batch.timeLeft}</span>}</div>
                <button type="button" role="menuitem" className="xtra-item run-stop-btn" disabled={batch.stopping} onClick={() => { setGenMenu(false); stopPreviews() }}
                  title={batch.left ? 'Stop now and clear the queue' : 'Stop now'}>
                  <span className="lo-gen-stop"><span className="stop-glyph" aria-hidden="true" />{batch.stopping ? 'Stopping…' : batch.left ? 'Stop all' : 'Stop'}</span>
                </button>
              </div>
            )}
            {genMenu && !batch && (
              <div className="xtra-menu lo-gen-menu" role="menu">
                <button type="button" role="menuitem" className="xtra-item" disabled={withPreview === loadouts.length} onClick={() => generate('missing')}>
                  <span>Only the ones without a preview</span><small>{loadouts.length - withPreview}{withPreview < loadouts.length && ` · ${loadoutsTake(loadouts, p.mods, 'missing')}`}</small>
                </button>
                <button type="button" role="menuitem" className="xtra-item" onClick={() => generate('all')}>
                  <span>Regenerate every loadout</span><small>{loadouts.length} · {loadoutsTake(loadouts, p.mods, 'all')}</small>
                </button>
              </div>
            )}
          </div>}
        </div>
      </header>
      <div className="lo-body" ref={setCardsEl}>
        {!firstLaunch() && <PreviewNotice />}
        {loadouts.length === 0 && (
          <div className="lo-first-run">
            <h3>No loadouts yet</h3>
            <p>{!modsRoot() ? 'Set up Marvel Rivals before adding your first mod.' : p.mods.length ? 'A loadout lets you switch a group of mods on or off together.' : 'Drop a mod file here, then choose Install and save loadout.'}</p>
            <div className="lo-first-actions">
              {!modsRoot() ? <button type="button" className="lo-text-btn is-primary" onClick={() => window.dispatchEvent(new Event('repakxtra-first-run'))}>Set up mods</button>
                : !p.mods.length && <button type="button" className="lo-text-btn" onClick={() => window.dispatchEvent(new Event('repakxtra-guides'))}>Show me how</button>}
              {/* repakxtra: with mods and no loadouts, Smart loadouts makes them all at once: the first thing to offer */}
              {p.mods.length > 0 && (
                <button type="button" className="lo-text-btn is-primary" onClick={() => setSmart(true)}>
                  <Shapes size={14} /> Group my mods into loadouts
                </button>
              )}
              {/* only when some mods are on: "the 0 mods that are on now" offered a button that could do nothing */}
              {p.mods.some(m => m.enabled) && (
                <button type="button" className="lo-text-btn" onClick={createFromOn}>
                  <ListChecks size={14} /> Make one from the {plural(p.mods.filter(m => m.enabled).length, 'mod')} that {p.mods.filter(m => m.enabled).length === 1 ? 'is' : 'are'} on now
                </button>
              )}
              <button type="button" className={`lo-text-btn${p.mods.length || !modsRoot() ? '' : ' is-primary'}`} onClick={createEmpty}><Plus size={14} /> Start an empty one</button>
            </div>
          </div>
        )}

        {/* nothing matches the search or On only: a quiet centered note, not the first-run box */}
        {filtered && loadouts.length > 0 && groups.length === 0 && (
          <div className="lo-no-match" role="status">
            <p>{q ? `No ${show === 'enabled' ? 'loadouts that are on' : show === 'disabled' ? 'loadouts that are off' : 'loadouts'} match “${q}”` : show === 'enabled' ? 'No loadouts are on' : 'Every loadout is on'}</p>
            <div className="lo-first-actions">
              {q && <button type="button" className="lo-text-btn" onClick={clearSearch}>Clear search</button>}
              {show !== 'all' && <button type="button" className="lo-text-btn" onClick={() => setShow('all')}>Show all loadouts</button>}
            </div>
          </div>
        )}

        {close.length > 0 && <p className="lib-close-label lo-close-label">Close matches for “{q}”</p>}
        {groups.map(([group, list]) => {
          const foldIds = foldIdsOf(group)
          const isFolded = isShut(group)
          return (
          // A collection lights up while a card from another one would land in it
          <section className={`lo-group ${groupBy === 'group' && drag.dragId && spot && 'group' in spot && groupKey(spot.group) === groupKey(group) && groupKey(dragFrom ?? '') !== groupKey(group) ? 'is-drop' : ''}${isFolded ? ' is-folded' : ''}`}
            key={groupKey(group)} data-group={group}>
            {groupBy === 'group'
              ? <GroupHead p={p} name={group} count={list.length} at={savedGroups.findIndex(g => groupKey(g) === groupKey(group))} total={savedGroups.length} folded={isFolded} onFold={() => fold(foldIds)}
                  editing={editingGroup !== null && groupKey(editingGroup) === groupKey(group)} setEditing={setEditingGroup} />
              : <div className="lo-group-head is-hero" data-flip={`head:${group}`}><FoldButton name={group} folded={isFolded} onFold={() => fold(foldIds)} />
                  {portrait(group, false) && <img className="lo-group-face" decoding="async" src={portrait(group, false)} alt="" />}
                  <span className="lo-group-name" role="heading" aria-level={3} onClick={() => fold(foldIds)} title={`Click to ${isFolded ? 'show' : 'collapse'}`}>{group}</span><span className="lo-group-count">{list.length}</span></div>}
            {isFolded ? null : <>
            {list.length === 0 && <p className="lo-group-empty">Empty. Drag a loadout card here, or pick this collection on a loadout's page.</p>}
            <div className="lo-grid">
              {list.map(l => !near.mounted(l.id) ? <article key={l.id} data-loadout={l.id} data-away="" className="lo-card is-away" style={{ height: near.height(l.id) }} aria-hidden /> : (
                <LoadoutCard key={l.id} p={cardP} l={l} groupBy={groupBy} canGenerate={canGenerate} busy={busy === l.id} anyBusy={busy !== null}
                  renaming={renaming === l.id} draft={renaming === l.id ? draft : ''} placeholder={drag.dragId === l.id} hovered={hovered} over={cardStyle === 'over'}
                  onPick={pickCard} onToggle={toggleCard} onStartRename={startRename} onDraft={setDraft} onCommit={commitCard} onCancelRename={cancelRename} />
              ))}
            </div>
            </>}
          </section>
          )
        })}

        {/* below the loadouts: Home is for switching them; this is the inbox of recent mods */}
        {builtins && <BuiltinMods blocked={p.blocked} alert={p.alert} />}
        {newStrip && <NewStrip {...p} />}
      </div>
    </div>
  )
}
