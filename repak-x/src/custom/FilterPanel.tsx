// repakxtra: sidebar filters as T3-style rows. Heroes with portrait and count (skins expand under
// their hero), types with a color dot and count, then Nexus (installed from Nexus Mods, nexusSource.tsx) and Project
// Galacta with their logos. Everything is multi-select; one Clear resets them all.
import { useEffect, useMemo, useState } from 'react'
import { Check, ChevronRight } from 'lucide-react'
import { resolveHeroImage, useHeroImages } from '../utils/heroImages'
import { NEXUS_TYPE, sourceOf, useNexusVersion } from './nexusSource'
import { useUiPref } from './uiPrefs'
import { loadoutable, modKey, useView } from './loadoutStore'
import { modsRoot } from './loadoutIdentity'
import { heroLabel } from './silhouettes'
import { firstRun, savedItem } from './storageCarryOver'
import nexusLogo from './logos/nexus.png'
import { RarityIcon } from './icons/rivals'
import { skinRarity } from './skinRarity'
import './skeletons.css' // the loading rows' look, here too: the other screens that bring it load later

type Details = { character_name?: string; category?: string }
type Character = { name: string; id: string; skinid?: string; skin_name?: string }
type Props = {
  availableCharacters: string[]
  availableCategories: string[]
  selectedCharacters: Set<string>
  selectedCategories: Set<string>
  setSelectedCharacters: (next: Set<string>) => void
  setSelectedCategories: (next: Set<string>) => void
  modDetails: Record<string, Details>
  characterData: Character[]
  /** This mods folder's details are still being read: the sections hold their place with skeleton rows */
  loading?: boolean
  /** How many mods are listed: the first read's guess at the rows, before any read of this folder was seen */
  loadingCount?: number
}

/** The rows each section showed after this folder's last read: the skeleton draws the same, so nothing moves when the
 *  details land unless the library changed. h: hero rows (with Multiple heroes and No hero), more: a Show all line, t: type rows */
type Shape = { h: number; more: boolean; t: number }
const SHAPE_KEY = 'repakxtra.filters.shapes' // by mods folder
const savedShapes = (): Record<string, Shape> => { try { return JSON.parse(localStorage.getItem(SHAPE_KEY) || '{}') ?? {} } catch { return {} } }
/** The skeleton's rows: the folder's last shape, else a guess from the mods listed (a first read) */
export const skeletonShape = (saved: Shape | null, mods: number) =>
  saved ?? { h: Math.min(COLLAPSED_HEROES, mods), more: mods > COLLAPSED_HEROES, t: Math.min(5, mods) }

/** The heights a folder's first read guessed (each open section's rows, and the whole panel), held for this visit */
const reserved: Record<string, Record<string, number>> = {} // by mods folder: heroes, types, panel

/** A section's rows while the mods are read (skeletons.css .sk-row): a round lead like a portrait, then a name */
const SKELETON_WIDTHS = [62, 48, 70, 54, 44, 58, 40, 56]
const skeletonRows = (n: number, round: boolean) => Array.from({ length: n }, (_, i) => (
  <div key={i} className="fp-row-wrap sk-row fp-sk-row" aria-hidden="true">
    <span className="fp-row"><span className="fp-lead"><span className={`sk-box${round ? ' is-round' : ' is-dot'}`} /></span><span className="sk-line" style={{ width: `${SKELETON_WIDTHS[i % SKELETON_WIDTHS.length]}%` }} /></span>
  </div>
))

const COLLAPSED_HEROES = 6
const CLOSED_KEY = 'repakxtra.filters.closed' // the sections folded shut, kept between runs
// A new user starts with every section shut, saved on the first run: anyone who used the app before keeps all of them
// open, also with nothing saved here
if (firstRun && savedItem(CLOSED_KEY) === null) try { localStorage.setItem(CLOSED_KEY, '["heroes","types"]') } catch { /* full: they start open */ }
const GALACTA = 'Project Galacta'   // an additional category the classifier appends ("Skin [Project Galacta]")
const SPECIAL: Record<string, string> = { __multi: 'Multiple heroes', __generic: 'No hero' }
/** The Library title's filter line: a hero picked whole reads as just the hero; skins show only when picked one by one */
export const filterScope = (chars: Set<string>, cats: Set<string>) =>
  [...[...chars].filter(c => !(c.includes(' - ') && chars.has(c.split(' - ')[0]))).map(c => SPECIAL[c] ?? heroLabel(c)), ...cats].join(', ')

const toggled = (set: Set<string>, ids: string[]) => {
  const next = new Set(set)
  const all = ids.every(id => next.has(id))
  ids.forEach(id => (all ? next.delete(id) : next.add(id)))
  return next
}

export default function FilterPanel(p: Props) {
  useHeroImages()
  const nexusVersion = useNexusVersion()
  const showNexus = useUiPref('nexus')   // Settings > On each mod hides the Nexus tag, and with it this filter
  const nexusCount = useMemo(() => Object.keys(p.modDetails || {}).filter(path => sourceOf(path)).length, [p.modDetails, nexusVersion]) // eslint-disable-line react-hooks/exhaustive-deps
  const [showAllHeroes, setShowAllHeroes] = useState(false)
  const [openHero, setOpenHero] = useState<string | null>(null)
  const [closed, setClosed] = useState<Set<string>>(() => { try { return new Set(JSON.parse(savedItem(CLOSED_KEY) || '[]')) } catch { return new Set() } })
  const fold = (id: string) => setClosed(prev => {
    delete reserved[modsRoot()] // a fold moves the rows on purpose: the first read's held heights end here
    const next = new Set(prev)
    if (!next.delete(id)) next.add(id)
    localStorage.setItem(CLOSED_KEY, JSON.stringify([...next]))
    return next
  })
  /** A section's label folds it open or shut (transitions.dev Accordion). Shut, it still shows how many of its filters are
   *  on, so a hidden filter is never a surprise. */
  const section = (id: string, label: string, picked: number, body: React.ReactNode) => {
    const open = !closed.has(id)
    return (
      <>
        {/* a first read's guessed heading takes no focus or click: it may go away when the details land */}
        <button type="button" className="fp-section-label fp-section-btn" aria-expanded={open} onClick={() => fold(id)}
          ref={el => {
            el?.toggleAttribute('inert', guessed)
            const held = reserved[modsRoot()], panel = el?.nextElementSibling
            const slot = guessed && held && el && panel ? panel.getBoundingClientRect().bottom - el.getBoundingClientRect().top : 0
            if (guessed && held && slot > 0) held[`${id}Slot`] = slot // never a hidden Library's zero
          }}>
          {label}{!open && picked > 0 && <span className="fp-section-picked">{picked} on</span>}
          <ChevronRight size={14} className="fp-section-caret" aria-hidden="true" />
        </button>
        <div className="t-acc-panel" data-open={open} ref={el => el?.toggleAttribute('inert', !open)}>
          {/* a first read's guessed rows: their height is measured, and the real rows keep it (scrolling inside when longer)
              for the rest of the visit, so nothing below moves when the details land */}
          <div className="t-acc-panel-inner" ref={el => { const held = reserved[modsRoot()]; if (guessed && open && held && el?.offsetHeight) held[id] = el.offsetHeight }}
            style={!guessed && open && kept?.[id] ? { height: kept[id], overflowY: 'auto' } : undefined}>{body}</div>
        </div>
      </>
    )
  }

  const { heroes, typeCounts } = useMemo(() => {
    const counts: Record<string, number> = {}
    const types: Record<string, number> = {}
    for (const [path, d] of Object.entries(p.modDetails || {})) {
      // the Project Galacta mod itself names the Galacta hero: it alone does not make Galacta a hero to filter by
      if (d?.character_name && loadoutable(modKey(path))) counts[d.character_name] = (counts[d.character_name] || 0) + 1
      // main category plus the additive ones upstream appends as "... [Blueprint, Project Galacta]"
      const extra = (d as { mod_type?: string })?.mod_type?.match(/\[([^\]]+)\]$/)?.[1].split(', ') ?? []
      for (const cat of new Set([d?.category, ...extra])) if (cat) types[cat] = (types[cat] || 0) + 1
    }
    const groups: Record<string, { name: string; skins: string[]; count: number }> = {}
    for (const c of p.availableCharacters) {
      if (SPECIAL[c]) continue
      const base = c.includes(' - ') ? c.split(' - ')[0] : c
      const g = (groups[base] ||= { name: base, skins: [], count: 0 })
      if (c !== base) g.skins.push(c)
      g.count += counts[c] || 0
    }
    const list = Object.values(groups).filter(g => g.count > 0 || g.name !== 'Galacta').sort((a, b) => b.count - a.count || a.name.localeCompare(b.name))
    return { heroes: list, typeCounts: types }
  }, [p.availableCharacters, p.modDetails])

  const rarityOf = useMemo(() => new Map(p.characterData.map(c => [`${c.name} - ${c.skin_name}`, skinRarity(c.skinid)])), [p.characterData])
  const specials = p.availableCharacters.filter(c => SPECIAL[c])
  const visibleHeroes = showAllHeroes ? heroes : heroes.slice(0, COLLAPSED_HEROES)
  const active = p.selectedCharacters.size + p.selectedCategories.size
  // while this folder is read, never the last folder's rows: they would say nothing about the mods listed now
  const skeleton = Boolean(p.loading)
  useView() // a render when the Library shows again: the measuring refs then see real heights, not a hidden panel's zero
  const root = modsRoot()
  // another mods folder starts with Show all and the skins shut, the layout its saved shape describes
  const [shownRoot, setShownRoot] = useState(root)
  if (shownRoot !== root) { setShownRoot(root); setShowAllHeroes(false); setOpenHero(null) }
  // the Types rows drawn below, under the same condition that draws the section
  const typeRows = p.availableCategories.length === 0 ? 0 : p.availableCategories.filter(cat => cat !== GALACTA).length + (showNexus && nexusCount > 0 ? 1 : 0) + (p.availableCategories.includes(GALACTA) ? 1 : 0)
  const known = skeleton ? savedShapes()[root] ?? null : null
  const shape = skeleton ? skeletonShape(known, p.loadingCount ?? 0) : null
  const guessed = skeleton && !known
  for (const k of Object.keys(reserved)) if (k !== root) delete reserved[k] // held for one visit of one folder only
  const kept = guessed ? (reserved[root] ??= {}) : skeleton ? null : reserved[root] ?? null
  // a guessed section the library turns out not to have keeps its slot as blank space for the visit
  const spacer = (id: string) => kept?.[`${id}Slot`] ? <div className="fp-held" aria-hidden="true" style={{ height: kept[`${id}Slot`] }} /> : null
  const heroRows = Math.min(COLLAPSED_HEROES, heroes.length) + specials.length
  useEffect(() => {
    if (skeleton || !root || heroRows + typeRows === 0) return // nothing drawn (an empty or unreadable folder): keep the last good shape
    try { localStorage.setItem(SHAPE_KEY, JSON.stringify({ ...savedShapes(), [root]: { h: heroRows, more: heroes.length > COLLAPSED_HEROES, t: typeRows } })) } catch { /* full: the next skeleton guesses */ }
  }, [skeleton, root, heroRows, heroes.length, typeRows])

  const row = (key: string, label: string, count: number | undefined, pressed: boolean, onClick: () => void, lead: React.ReactNode, trail?: React.ReactNode) => (
    <div className="fp-row-wrap" key={key}>
      <button type="button" className="fp-row" aria-pressed={pressed} onClick={onClick} title={label}>
        <span className="fp-lead">{lead}</span>
        <span className="fp-label">{label}</span>
        {count !== undefined && <span className="fp-count">{count}</span>}
        <Check className="fp-check" size={14} strokeWidth={2} aria-hidden />
      </button>
      {trail}
    </div>
  )

  return (
    <div className="filter-panel" ref={el => { const held = reserved[root]; if (guessed && held && el?.offsetHeight) held.panel = el.offsetHeight }}
      style={!skeleton && kept?.panel ? { minHeight: kept.panel } : undefined}>{/* also held: a guessed section the library turns out not to have */}
      <div className="fp-head">
        <span className="fp-title">Filters</span>
        {active > 0 && (
          <button type="button" className="fp-clear" title="Clear the hero and type filters" data-hotkey="X" onClick={() => { p.setSelectedCharacters(new Set()); p.setSelectedCategories(new Set()) }}>
            Clear {active}
          </button>
        )}
      </div>

      {/* this folder is still being read: Heroes and Types hold their place with the rows they had after its last read,
          and the same heading buttons stay mounted, so focus and folds carry over */}
      {(shape ? shape.h > 0 : heroes.length > 0 || specials.length > 0) ? section('heroes', 'Heroes', p.selectedCharacters.size, shape
        ? <>{skeletonRows(shape.h, true)}
            {shape.more && <div className="fp-more sk-row fp-sk-more" aria-hidden="true"><span className="sk-line" /></div>}</>
        : <>
      {visibleHeroes.map(h => {
        const ids = [h.name, ...h.skins]
        const pressed = ids.some(id => p.selectedCharacters.has(id))
        const img = resolveHeroImage(h.name, p.characterData)
        const isOpen = openHero === h.name
        return (
          <div key={h.name}>
            {row(h.name, heroLabel(h.name), h.count, pressed, () => p.setSelectedCharacters(toggled(p.selectedCharacters, ids)),
              img ? <img src={img} alt="" className="fp-avatar" /> : <span className="fp-avatar fp-avatar-empty" />,
              h.skins.length > 0 && (
                <button type="button" className="fp-expand" aria-expanded={isOpen} aria-label={`${heroLabel(h.name)} skins`}
                  onClick={() => setOpenHero(isOpen ? null : h.name)}>
                  <ChevronRight size={14} />
                </button>
              ))}
            {h.skins.length > 0 && (
              // transitions.dev: Accordion. Height grows from 0fr to 1fr, no measuring
              <div className="t-acc-panel fp-skins" data-open={isOpen} ref={el => el?.toggleAttribute("inert", !isOpen)}>
                <div className="t-acc-panel-inner">
                  {h.skins.map(s =>
                    row(s, s.split(' - ')[1], undefined, p.selectedCharacters.has(s),
                      () => p.setSelectedCharacters(toggled(p.selectedCharacters, [s])),
                      rarityOf.get(s) ? <RarityIcon rarity={rarityOf.get(s)!} size={14} /> : <span className="fp-rarity-gap" />))}
                </div>
              </div>
            )}
          </div>
        )
      })}
      {heroes.length > COLLAPSED_HEROES && (
        <button type="button" className="fp-more" onClick={() => setShowAllHeroes(v => !v)}>
          {showAllHeroes ? 'Show fewer' : `Show all ${heroes.length}`}
        </button>
      )}
      {specials.map(s => row(s, SPECIAL[s], undefined, p.selectedCharacters.has(s),
        () => p.setSelectedCharacters(toggled(p.selectedCharacters, [s])), <span className="fp-avatar fp-avatar-empty" />))}
      </>) : spacer('heroes')}

      {(shape ? shape.t > 0 : p.availableCategories.length > 0) ? section('types', 'Types', p.selectedCategories.size, shape
        ? skeletonRows(shape.t, false)
        : <>
      {p.availableCategories.filter(cat => cat !== GALACTA).map(cat =>
        row(cat, cat, typeCounts[cat], p.selectedCategories.has(cat),
          () => p.setSelectedCategories(toggled(p.selectedCategories, [cat])),
          <span className={`fp-dot ${cat.toLowerCase().replace(/\s+/g, '-')}-badge`} />))}
      {showNexus && nexusCount > 0 && row(NEXUS_TYPE, NEXUS_TYPE, nexusCount, p.selectedCategories.has(NEXUS_TYPE),
        () => p.setSelectedCategories(toggled(p.selectedCategories, [NEXUS_TYPE])), <img src={nexusLogo} alt="" className="fp-logo" />)}
      {p.availableCategories.includes(GALACTA) && row(GALACTA, GALACTA, typeCounts[GALACTA], p.selectedCategories.has(GALACTA),
        () => p.setSelectedCategories(toggled(p.selectedCategories, [GALACTA])), <i className="fp-logo pg-logo" aria-hidden="true" />)}
      </>) : spacer('types')}
    </div>
  )
}

if (import.meta.env.DEV) {
  const last = { h: 1, more: false, t: 2 }
  console.assert(skeletonShape(last, 40) === last, 'the skeleton redraws the folder\'s last rows, whatever the mod count')
  const one = skeletonShape(null, 1), many = skeletonShape(null, 40)
  console.assert(one.h === 1 && !one.more && one.t === 1 && many.h === 6 && many.more && many.t === 5, 'a first read guesses no more rows than mods listed')
}
