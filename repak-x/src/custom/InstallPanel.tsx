// repakxtra: the dialog is laid out as the loadout it makes; installing without one is a quiet link in the footer
import { memo, useEffect, useMemo, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { motion } from 'framer-motion'
import { Camera, ChevronDown, ImagePlus, Pencil, Type, WandSparkles, X } from 'lucide-react'
import Switch from '../components/ui/Switch'
import Checkbox from '../components/ui/Checkbox'
import CustomDropdown from '../components/CustomDropdown'
import bundledHeroes from '../data/character_data.json'
import { type CharacterDataEntry, FALLBACK_HERO_ID, resolveHeroImage, useHeroImages } from '../utils/heroImages'
import { commitInstallLoadout, installedKey, setInstallDraft, startingLoadouts } from './installLoadout'
import { OTHER, OTHER_LABEL, addGroup, byRecent, useGroups, useLoadouts } from './loadoutStore'
import { useMediaUrl } from './loadoutMedia'
import { silhouetteOf } from './silhouettes'
import { useKoPortraits } from './ko/portraits'
import { installsPlain, useUiPref, blenderPreviews } from './uiPrefs'
import { PreviewsUnavailable, usePreviewsAvailable, prepareInstallPreview, warmPreviews, hasPreview } from './previews'
import { nameKey } from './loadoutIdentity'
import { useDialogFocus } from './dialogFocus'
import { useStableCallback } from '../hooks/useStableCallback'
import { updatesAfter, type Dropped } from './vfx/autoUpdate'
import { NameWarning, nameProblem } from './typedName'
// Not for this dialog: the dropdown, switch tile and button styles other dialogs share (they loaded with InstallModPanel)
import '../components/InstallModPanel.css'
import './install.css'
// each hero's default skin as a shape, shown on the cover until the loadout's own preview exists

type Folder = { id: string; name: string; is_root?: boolean }
type ModInput = {
  path: string; mod_name?: string; mod_type?: string; is_dir?: boolean
  contains_uassets?: boolean; contains_raw_assets?: boolean; auto_to_repak?: boolean; auto_force_legacy?: boolean
  /** the pak's folder inside its archive */
  variant?: string | null
  [key: string]: unknown
}
type ModSetting = {
  enabled: boolean; obfuscate: boolean; toRepak: boolean; forceLegacy: boolean; hybrid: boolean; compression: string
  customName: string; selectedTags: string[]; loadouts?: string[]; installSubfolder: string | null; row: string
}
type Props = {
  mods: ModInput[]
  /** Why the window is open again: an archive changed, so its mods were read again. */
  changed?: string
  installedMods?: { path: string }[]
  allTags: string[]
  folders?: Folder[]
  currentFolderId?: string
  onCreateTag?: (tag: string) => void
  onDeleteTag?: (tag: string) => void
  onCreateFolder?: (name: string) => Promise<string | null>
  onInstall: (modsWithSettings: any[]) => void // eslint-disable-line @typescript-eslint/no-explicit-any
  onCancel: () => void
  onNewTag: (callback: (tag: string) => void) => void
  onNewFolder: (callback: (name: string) => void) => void
  onMergeHybrid?: (path1: string, path2: string) => void
  characterData?: CharacterDataEntry[]
  /** Files the KO Editor just built: they are not offered a preview (the card leaves the box unticked). */
  koBuilt?: string[]
}

/** The dropdown's value for the mods folder itself (an empty value reads as nothing picked). */
const ROOT = '__root'
/** The loadout picker's values for a new loadout and for none (the rest are loadout ids). */
const NEW = '__new'
const NONE = '__none'

/** A row's identity: every pak of one archive carries the archive's path, and two of them can share a name in different folders. */
const rowOf = (mod: ModInput) => `${mod.path}
${mod.mod_name ?? ''}
${mod.variant ?? ''}`

/** A folder drop is never repaked (InstallModPanel's rule). */
const repakLocked = (mod: ModInput) => Boolean(mod.is_dir)

/** The starting switches for each dropped mod, the same as InstallModPanel's. */
const initialSetting = (mod: ModInput, currentFolderId?: string): ModSetting => {
  const canPatch = mod.contains_uassets !== false
  const hybrid = Boolean(mod.contains_uassets && mod.contains_raw_assets)
  const toRepak = hybrid ? true : !canPatch ? false : repakLocked(mod) ? false : Boolean(mod.auto_to_repak)
  const forceLegacy = hybrid ? false : mod.contains_uassets === false ? true : Boolean(mod.auto_force_legacy)
  return {
    enabled: true, obfuscate: false, toRepak, forceLegacy, hybrid, compression: 'Oodle', customName: '', selectedTags: [],
    installSubfolder: currentFolderId && currentFolderId !== 'all' ? currentFolderId : null, row: rowOf(mod),
  }
}

/** Each mod's switches in the mods' order: the ones it has, by row, or its starting ones. A row nothing changed keeps its object. */
function settingsFor(mods: ModInput[], stored: ModSetting[], currentFolderId?: string): ModSetting[] {
  let byRow: Map<string, ModSetting> | undefined
  return mods.map((m, i) => {
    const row = rowOf(m), here = stored[i]
    if (here?.row === row) return here
    byRow ??= new Map([...stored].reverse().map(s => [s.row, s])) // the first of a row wins
    return byRow.get(row) ?? initialSetting(m, currentFolderId)
  })
}

/** Whether each mod shares its archive and its name with another one and only its folder there tells them apart. */
function twinsOf(mods: ModInput[]): boolean[] {
  const key = (m: ModInput) => JSON.stringify([m.path, m.mod_name])
  const seen = new Map<string, number>()
  for (const m of mods) seen.set(key(m), (seen.get(key(m)) ?? 0) + 1)
  return mods.map(m => Boolean(m.variant) && seen.get(key(m))! > 1)
}

/** "Character - Category [Extra, More]" split apart, as InstallModPanel reads it. */
function parseModType(modType?: string) {
  if (!modType) return { character: null as string | null, category: 'Unknown', additional: [] as string[] }
  const additional = modType.match(/\[(.*?)\]/)?.[1].split(',').map(s => s.trim()) ?? []
  const base = modType.replace(/\[.*?\]/, '').trim()
  const parts = base.split(' - ')
  return parts.length >= 2
    ? { character: parts.slice(0, -1).join(' - '), category: parts[parts.length - 1], additional }
    : { character: null, category: base, additional }
}

/** The name a mod reads as: its file name without the extension and the load priority suffix. */
export const plainName = (name = '') => name.replace(/\.(pak|off|zip|rar|7z)$/i, '').replace(/\.pak$/i, '').replace(/_\d+_P$/i, '')

/** Pure: a name field's value once Enter commits it: trimmed, and empty means the suggested name (null). */
export const committedName = (v: string) => v.trim() || null
/** Enter commits a name field but never installs; an IME finishing a word with Enter is left alone */
const enterCommits = (commit: () => void) => (e: React.KeyboardEvent<HTMLInputElement>) => {
  if (e.key !== 'Enter' || e.nativeEvent.isComposing) return
  e.preventDefault()
  e.stopPropagation()
  commit()
  e.currentTarget.blur()
}

/** archive name without a Nexus download's id, version, time and random tail (xtra_nexus.rs parses both formats) */
export function archiveName(path: string) {
  const file = (path.split(/[\\/]/).pop() ?? path).replace(/\.(zip|rar|7z)$/i, '')
  const now = file.match(/^(.+)[_ ]\d+[_ ][0-9A-Za-z.-]+[_ ]\d{4}-\d{2}-\d{2}T\d{2}-\d{2}Z[_ ][0-9A-Za-z]+$/i)
  const old = file.match(/^(.+?)-\d+-[0-9A-Za-z]+(?:-[0-9A-Za-z]+)*-\d{9,11}$/)
  return (now?.[1] ?? old?.[1] ?? file).trim()
}
const ARCHIVE = /\.(zip|rar|7z)$/i
/** The selected entries of one archive keep that archive's name, even when its PAK names differ. */
export function archiveLoadoutName(paths: string[]) {
  const sources = [...new Set(paths)]
  return sources.length === 1 && ARCHIVE.test(sources[0]) ? archiveName(sources[0]) : ''
}

const badge = (s: string) => `${s.toLowerCase().replace(/\s+/g, '-')}-badge`

/** A name for the new loadout: the one mod's name, the hero every mod shares, or New loadout. Pure. */
export function suggestName(mods: { name: string; character: string | null }[]) {
  if (mods.length === 1) return mods[0].name || 'New loadout'
  const heroes = new Set(mods.map(m => m.character?.split(' - ')[0] ?? null))
  const [hero] = heroes
  return heroes.size === 1 && hero && !hero.startsWith('Multiple') ? hero : 'New loadout'
}

/** a quiet menu drawn like the Collection dropdown; Esc closes the menu, not the dialog */
function TargetPicker({ options, value, onChange }: { options: { value: string; label: string; name?: string }[]; value: string; onChange: (v: string) => void }) {
  const [open, setOpen] = useState(false)
  const wrap = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (!open) return
    wrap.current?.querySelector<HTMLButtonElement>('[aria-checked="true"]')?.focus()
    const outside = (e: MouseEvent) => { if (!wrap.current?.contains(e.target as Node)) setOpen(false) }
    const keys = (e: KeyboardEvent) => {
      if (e.key === 'Escape') { e.stopPropagation(); setOpen(false); wrap.current?.querySelector<HTMLButtonElement>('.ip-target-btn')?.focus(); return }
      if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return
      e.preventDefault()
      const all = [...(wrap.current?.querySelectorAll<HTMLButtonElement>('[role="menuitemradio"]') ?? [])]
      const at = all.indexOf(document.activeElement as HTMLButtonElement)
      all[(at + (e.key === 'ArrowDown' ? 1 : -1) + all.length) % all.length]?.focus()
    }
    document.addEventListener('mousedown', outside)
    window.addEventListener('keydown', keys, true)
    return () => { document.removeEventListener('mousedown', outside); window.removeEventListener('keydown', keys, true) }
  }, [open])
  const current = options.find(o => o.value === value)?.label ?? options[0]?.label
  return (
    <div className="ip-target" ref={wrap}>
      <button type="button" className="ip-target-btn" aria-haspopup="menu" aria-expanded={open} onClick={() => setOpen(v => !v)}
        title="Make a new loadout, or add these mods to one you have">
        {current}<ChevronDown size={14} aria-hidden="true" />
      </button>
      {open && (
        <div className="xtra-menu ip-target-menu" role="menu" aria-label="Which loadout">
          {[...options.slice(1), options[0]].map((o, i, all) => (
            <div key={o.value} className="ip-target-group">
              {i === all.length - 1 && all.length > 1 && <div className="ip-target-sep" role="separator" />}
              <button type="button" role="menuitemradio" aria-checked={o.value === value} className={`xtra-item${o === options[0] ? ' is-new' : ''}`}
                title={o.name ?? o.label} onClick={() => { onChange(o.value); setOpen(false) }}>
                <span className="ip-target-name">{o === options[0] ? `+ ${o.label}` : o.name ?? o.label}</span>
              </button>
            </div>
          ))}
        </div>
      )}
    </div>
  )
}

/** An existing loadout's own picture, for the cover when the mods join it. */
function Cover({ id, rev, image }: { id: string; rev?: number; image?: string }) {
  const url = useMediaUrl(id, rev) ?? image
  return url ? <img src={url} alt="" /> : null
}

type RowProps = {
  mod: ModInput; s: ModSetting; type: ReturnType<typeof parseModType>; hero?: string; heroes: CharacterDataEntry[]
  /** Another mod of the same archive has its name: its folder tells them apart. */
  twin: boolean
  isOpen: boolean; canLeave: boolean; folder: string
  /** None while the folders are unknown. */
  folderOptions: { value: string; label: string }[] | null
  update: (mod: ModInput, patch: Partial<ModSetting>) => void; toggleOpen: (row: string) => void; newFolderFor: (mod: ModInput) => void
}
/** One dropped mod. Kept as it is while only other rows change. */
const InstallRow = memo(function InstallRow({ mod, s, type: { category, additional }, hero, heroes, twin, isOpen, canLeave, folder, folderOptions, update, toggleOpen, newFolderFor }: RowProps) {
  useHeroImages()
  const [wasOpen, setWasOpen] = useState(isOpen) // Advanced is built the first time it opens, then stays for its closing motion
  if (isOpen && !wasOpen) setWasOpen(true)
  const portrait = resolveHeroImage(hero, heroes, undefined, FALLBACK_HERO_ID) // no hero: the Library's own placeholder
  const off = s.enabled === false
  const shown = s.customName || (twin ? `${mod.variant} / ${plainName(mod.mod_name)}` : plainName(mod.mod_name))
  const problem = nameProblem(s.customName)
  const noCooked = mod.contains_uassets === false || mod.contains_raw_assets === false
  return (
    <li className={`ip-row${off ? ' is-off' : ''}${isOpen ? ' is-open' : ''}`}>
      {/* Like a Library row: round hero icon and name, then on the right Leave out, its type and Advanced */}
      <div className="ip-row-main">
        <button type="button" className="ip-row-open" aria-expanded={isOpen} disabled={off} onClick={() => toggleOpen(rowOf(mod))}
          title={isOpen ? 'Hide its details' : 'File name, folder, and install options'}>
          {portrait ? <img className="ip-row-hero" src={portrait} alt="" title={hero ?? undefined} /> : <span className="ip-row-hero" />}
          <span className="ip-row-name">{shown}</span>
        </button>
        {canLeave && (off
          ? <button type="button" className="lo-text-btn ip-add-back" onClick={() => update(mod, { enabled: true })}>Add back</button>
          : <button type="button" className="lo-icon ip-leave" title="Leave this mod out" aria-label={`Leave ${shown} out`}
              onClick={() => update(mod, { enabled: false })}><X size={14} /></button>)}
        <span className="ip-badges">
          <span className={`category-badge ${badge(category)}`}>{category}</span>
          {additional.map(t => <span key={t} className={`additional-badge ${badge(t)}`}>{t}</span>)}
          {mod.contains_uassets === false && <span className="no-uassets-badge" title="No UAsset files: audio, config, or other raw files">Raw Assets</span>}
        </span>
        <button type="button" className="ip-row-advanced" aria-expanded={isOpen} disabled={off} onClick={() => toggleOpen(rowOf(mod))}
          title={isOpen ? 'Hide its file name, folder, and install options' : 'File name, folder, and install options'}>
          Advanced<ChevronDown size={14} className="ip-row-caret" aria-hidden="true" />
        </button>
      </div>
      <div className="t-acc-panel" data-open={isOpen} ref={el => el?.toggleAttribute('inert', !isOpen)}>
        <div className="t-acc-panel-inner">
          {wasOpen && <div className="ip-details">
            <div className="ip-detail-row">
              <label className="ip-name-wrap">
                <input className="ip-name" value={s.customName} placeholder={plainName(mod.mod_name)} title={`Leave empty to keep ${plainName(mod.mod_name)}`} aria-label="Mod name" aria-invalid={Boolean(problem)} spellCheck={false}
                  onChange={e => update(mod, { customName: e.target.value })} onKeyDown={enterCommits(() => update(mod, { customName: committedName(s.customName) ?? '' }))} />
                <span className="ip-suffix" title="Every installed mod ends in its load priority">_9999999_P</span>
              </label>
              {folderOptions && (
                <div className="ip-field">
                  <span className="ip-label">Folder</span>
                  <CustomDropdown options={folderOptions} value={folder}
                    onChange={(v: string) => update(mod, { installSubfolder: v === ROOT ? null : v })} onAddNew={() => newFolderFor(mod)} addNewLabel="+ New folder…" />
                </div>
              )}
            </div>
            {problem && <NameWarning>{problem}</NameWarning>}
            <div className="ip-switches">
              <Switch size="sm" color="success" checked={s.hybrid} isDisabled={noCooked}
                onChange={(v: boolean) => { if (!noCooked) update(mod, v ? { hybrid: true, toRepak: true, forceLegacy: false } : { hybrid: false }) }}
                className={`install-toggle hybrid-toggle${noCooked ? ' locked' : s.hybrid ? ' active' : ''}`}
                title="Build a Hybrid IoStore bundle holding both raw assets and cooked UAssets">
                <div className="install-toggle__text">
                  <span className="install-toggle__label">Hybrid IoStore</span>
                  <span className="install-toggle__hint">{noCooked ? 'Needs raw and cooked assets' : s.hybrid ? 'Hybrid bundle on' : 'Merge raw and cooked assets'}</span>
                </div>
              </Switch>
              <Switch size="sm" color="warning" checked={mod.contains_uassets === false ? true : s.hybrid ? false : s.forceLegacy}
                isDisabled={mod.contains_uassets === false || s.hybrid || Boolean(mod.contains_uassets && mod.contains_raw_assets)}
                onChange={(v: boolean) => { if (mod.contains_uassets !== false) update(mod, { forceLegacy: v }) }}
                className={`install-toggle legacy-toggle${mod.contains_uassets === false ? ' active locked' : s.hybrid || (mod.contains_uassets && mod.contains_raw_assets) ? ' locked' : s.forceLegacy ? ' active' : ''}`}
                title="For audio and config mods (mods without UAssets)">
                <div className="install-toggle__text">
                  <span className="install-toggle__label">Legacy PAK format</span>
                  <span className="install-toggle__hint">{mod.contains_uassets === false ? 'Forced for mods without UAssets' : mod.contains_uassets && mod.contains_raw_assets ? 'Not for Hybrid mods' : s.forceLegacy ? 'Skipping IoStore conversion' : 'For audio and config mods'}</span>
                </div>
              </Switch>
              {mod.contains_uassets !== false && (
                <Switch size="sm" color="secondary" checked={s.hybrid ? true : s.toRepak} onChange={(v: boolean) => update(mod, { toRepak: v })}
                  isDisabled={repakLocked(mod) || s.hybrid}
                  className={`install-toggle repak-toggle${repakLocked(mod) || s.hybrid ? ' locked' : ''}${s.toRepak ? ' active' : ''}`}
                  title={repakLocked(mod) ? 'Folder drops cannot be repaked' : 'Repaks the pak into IoStore format'}>
                  <div className="install-toggle__text">
                    <span className="install-toggle__label">Send to Repak</span>
                    <span className="install-toggle__hint">{repakLocked(mod) ? 'Not for folder drops' : 'Repak into IoStore format'}</span>
                  </div>
                </Switch>
              )}
            </div>
          </div>}
        </div>
      </div>
    </li>
  )
})

let dropCheck = 0

export default function InstallPanel({ mods, changed, installedMods, folders = [], currentFolderId, onCreateFolder, onInstall, onCancel, onNewFolder, onMergeHybrid, characterData, koBuilt }: Props) {
  useHeroImages()
  const heroes = characterData?.length ? characterData : (bundledHeroes as CharacterDataEntry[])
  const loadouts = useLoadouts()
  const groups = useGroups()
  const canGenerate = usePreviewsAvailable()
  const [stored, setSettings] = useState<ModSetting[]>(() => mods.map(m => initialSetting(m, currentFolderId)))
  // by row, every render: mods added while the dialog is open (a drop, a Nexus download) have a row before the effect below stores it
  const settings = useMemo(() => settingsFor(mods, stored, currentFolderId), [mods, stored, currentFolderId])
  // Installing from a loadout's page: that loadout. Otherwise a new one, or none with Settings' classic installer
  const [target, setTarget] = useState(() => startingLoadouts()[0] ?? (installsPlain() ? NONE : NEW))
  const [name, setName] = useState<string | null>(null) // null: untouched, the suggested name shows (and follows the mods)
  const titleRef = useRef<HTMLInputElement>(null)
  const [label, setLabel] = useState(OTHER)
  const [naming, setNaming] = useState(false) // the collection picker's + New collection: a name field in its place
  const [previewPick, setPreviewPick] = useState<boolean | null>(null) // null: untouched, on unless every mod is raw (audio has nothing to render) or built in the KO Editor
  const [open, setOpen] = useState<Set<string>>(new Set()) // mod rows showing their details, by row
  // A second drop while open adds to the list: rows already here keep what was typed or switched
  useEffect(() => {
    setSettings(prev => settingsFor(mods, prev, currentFolderId))
  }, [mods]) // eslint-disable-line react-hooks/exhaustive-deps
  const update = useStableCallback((mod: ModInput, patch: Partial<ModSetting>) => {
    if ('toRepak' in patch && repakLocked(mod)) delete patch.toRepak
    const same = mods.indexOf(mod), i = same >= 0 ? same : mods.findIndex(m => rowOf(m) === rowOf(mod))
    setSettings(prev => settingsFor(mods, prev, currentFolderId).map((s, j) => (j === i ? { ...s, ...patch } : s)))
  })
  const toggleOpen = useStableCallback((row: string) => setOpen(prev => { const next = new Set(prev); if (!next.delete(row)) next.add(row); return next }))

  const rootFolder = folders.find(f => f.is_root)
  const subfolders = useMemo(() => folders.filter(f => !f.is_root).sort((a, b) => a.id.localeCompare(b.id)), [folders])
  const folderOptions = useMemo(() => [
    { value: ROOT, label: rootFolder?.name ?? '~mods' },
    ...subfolders.map(f => ({ value: f.id, label: f.id.split(/[/\\]/).join(' / ') })),
  ], [rootFolder, subfolders])
  const folderOf = (s: ModSetting) => (!s.installSubfolder || s.installSubfolder === rootFolder?.id ? ROOT : s.installSubfolder)
  const newFolderFor = useStableCallback((mod: ModInput) => onNewFolder(async folder => {
    if (!folder?.trim() || !onCreateFolder) return
    const id = await onCreateFolder(folder.trim()).catch(() => null)
    if (id) update(mod, { installSubfolder: id })
  }))

  const parsed = useMemo(() => mods.map(m => parseModType(m.mod_type)), [mods])
  const twins = useMemo(() => twinsOf(mods), [mods])
  // only a mod that may be a KO prompt (a UI mod, or KO in its name) asks for its hero's logo: each ask reads the mod's files
  const koMods = useMemo(() => mods.filter((m, i) => [parsed[i].category, ...parsed[i].additional].includes('UI') || /(^|[^a-z0-9])ko([^a-z0-9]|$)/i.test(plainName(m.mod_name ?? m.path.split(/[\\/]/).pop()))), [mods]) // eslint-disable-line react-hooks/exhaustive-deps
  const koPortraits = useKoPortraits(koMods)
  const picked = mods.map((_, i) => i).filter(i => settings[i]?.enabled !== false)
  const count = picked.length
  const badName = picked.some(i => nameProblem(settings[i].customName))
  const automatic = useUiPref('automatic-previews')
  const preview = previewPick ?? (automatic && (count === 0 || picked.some(i => mods[i]?.contains_uassets !== false && !koBuilt?.includes(mods[i]?.path ?? ''))))
  // a skin table mod names no hero in its files, so its table is read for the one hero whose skins it changes
  const [tableHero, setTableHero] = useState<Record<string, string | null>>({})
  useEffect(() => {
    let live = true, frame = 0
    const found: Record<string, string | null> = {}
    const paths = new Set(mods.filter((m, i) => !parsed[i].character && !(m.path in tableHero)).map(m => m.path)) // an archive's mods share its path
    for (const path of paths) {
      void invoke<string | null>('xtra_skin_table_hero', { modPath: path })
        .catch(() => null)
        .then(id => {
          if (!live) return
          found[path] = id ? heroes.find(h => h.id === id)?.name ?? null : null
          frame ||= requestAnimationFrame(() => { frame = 0; setTableHero(t => ({ ...t, ...found })) }) // answers that land together draw once
        })
    }
    return () => { live = false; cancelAnimationFrame(frame) }
  }, [mods]) // eslint-disable-line react-hooks/exhaustive-deps
  // the badges these mods would get, asked while the window is open. Install never waits for them
  const autoUpdate = useUiPref('update-new-mods')
  const [found, setFound] = useState<Dropped[]>([])
  const sources = [...new Set(mods.map(m => m.path))].sort().join('\n')
  useEffect(() => {
    if (!autoUpdate || !sources) return
    let live = true
    const id = dropCheck = Math.max(dropCheck + 1, Date.now()) // goes up across a reload too
    invoke<Dropped[]>('xtra_drop_verdicts', { paths: sources.split('\n'), id }).then(d => { if (live) setFound(d ?? []) }, e => { if (live) console.warn('[install] not checked for updates', e) })
    return () => { live = false; void invoke('xtra_drop_stop', { id }).catch(() => {}) }
  }, [autoUpdate, sources])
  const pickedRows = picked.join()
  const willUpdate = useMemo(() => autoUpdate && updatesAfter(mods as { path: string; mod_name?: string; variant?: string | null }[], picked, found), [autoUpdate, mods, pickedRows, found]) // eslint-disable-line react-hooks/exhaustive-deps
  const heroOf = (i: number) => heroes.find(h => h.id === koPortraits[mods[i].path]?.hero)?.name ?? parsed[i].character?.split(' - ')[0] ?? tableHero[mods[i].path] ?? undefined
  // The cover's hero: the one the picked mods share, else the first picked mod's (a mod of no hero: no shape)
  const coverIndex = picked.find(i => { const hero = heroOf(i); return hero && !hero.startsWith('Multiple') })
  const coverLogo = coverIndex === undefined ? undefined : koPortraits[mods[coverIndex].path]?.logo
  const coverShape = coverLogo ?? silhouetteOf(coverIndex === undefined ? undefined : heroOf(coverIndex), heroes)
  // every picked mod from one zip: the loadout takes the zip's name
  const zip = archiveLoadoutName(picked.map(i => mods[i].path))
  const suggestion = zip || suggestName(picked.map(i => ({ name: settings[i]?.customName || plainName(mods[i].mod_name), character: parsed[i].character })))
  const existing = target === NEW || target === NONE ? undefined : loadouts.find(l => l.id === target)
  const into = target === NONE ? NONE : existing?.id ?? NEW // a loadout deleted while the dialog was open: back to a new one
  const loadoutName = existing?.name ?? (name?.trim() || suggestion)
  const where = [...new Set(picked.map(i => folderOf(settings[i])))]
  const whereText = where.length === 1 ? folderOptions.find(o => o.value === where[0])?.label ?? where[0] : `${where.length} folders`
  const willPreview = preview && canGenerate

  // Only a directly readable pak can render before Install without unpacking or rebuilding it.
  const first = picked[0]
  const source = first !== undefined && count === 1 && into === NEW && willPreview && !blenderPreviews()
    && !settings[first]?.toRepak && !settings[first]?.customName
    ? mods[first]?.path : undefined
  const destination = first === undefined ? undefined : installedKey(mods[first] ?? {}).toLowerCase()
  const existingName = source && installedMods?.some(m => {
    const key = nameKey(m.path).toLowerCase()
    return key === nameKey(source).toLowerCase() || key === destination
  })
  const prepared = useRef<ReturnType<typeof prepareInstallPreview>>()
  useEffect(() => {
    if (!willPreview || into === NONE) return
    if (!source || existingName || !/\.pak$/i.test(source) || hasPreview(nameKey(source))) { warmPreviews(); return }
    const early = prepareInstallPreview(source)
    prepared.current = early
    return () => { early.cancel(); prepared.current = undefined }
  }, [source, into, willPreview, existingName])

  // What Install does with the loadout, handed to App's install flow (commitInstallLoadout) when Install is pressed
  useEffect(() => {
    setInstallDraft(count === 0 || into === NONE ? null : into === NEW ? { name: loadoutName, label, preview: willPreview, prepared: prepared.current } : { into, preview: willPreview })
  }, [count, into, loadoutName, label, willPreview, source, existingName])
  useEffect(() => () => setInstallDraft(null), [])

  const install = () => {
    if (count === 0 || badName) return
    const asLoadout = into !== NONE
    const keptPaths = new Set(picked.map(i => mods[i].path))
    const out = mods
      .map((mod, i) => {
        const s = settings[i]
        const sub = s?.installSubfolder
        // The root folder's id is its on-disk name (~mods): the backend wants an empty subfolder for it
        return {
          ...mod, ...s, row: undefined, customName: s?.customName.trim() ?? '', toRepak: repakLocked(mod) ? false : Boolean(s?.toRepak), forceLegacy: Boolean(s?.forceLegacy),
          installSubfolder: !sub || sub === rootFolder?.id ? '' : sub,
          loadouts: asLoadout && into !== NEW ? [into] : [], // joining a loadout that exists: every mod joins it
        }
      })
      // a mod left out of an archive still goes, switched off: the backend unpacks everything and skips it by name
      .filter(m => m.enabled !== false || keptPaths.has(m.path))
    commitInstallLoadout()
    onInstall(out)
  }

  // Esc: App closes the dialog. Enter is each control's own: the Install button installs, a name field commits its name
  const focus = useDialogFocus() // focus inside, Tab stays inside, back to the opener on close

  const targetOptions = [{ value: NEW, label: 'New loadout' }, ...byRecent(loadouts).map(l => ({ value: l.id, label: `Add to ${l.name}`, name: l.name }))]
  const hybridPair = mods.length > 1 && mods.some(m => m.contains_uassets !== false) && mods.some(m => m.contains_raw_assets && m.contains_uassets === false)

  return (
    <div className="modal-overlay ip-overlay">
      <motion.div ref={focus.ref} onKeyDown={focus.onKeyDown} tabIndex={-1} className="modal-content ip-modal" role="dialog" aria-modal="true" aria-labelledby="ip-heading"
        initial={{ opacity: 0, y: 8, scale: 0.99 }} animate={{ opacity: 1, y: 0, scale: 1 }} transition={{ duration: 0.18, ease: [0.22, 1, 0.36, 1] }}>
        <h2 id="ip-heading" className="xtra-sr-only">Install mods</h2>{/* the dialog's name: the visible title is a field to type in */}
        <button type="button" className="modal-close ip-close" onClick={onCancel} aria-label="Close">×</button>

        {into === NONE ? (
          // No loadout: a plain install into the Library, one click back to saving it as a loadout
          <header className="ip-plain-head">
            <h2 className="ip-title is-static">Install {count === 1 ? 'a mod' : `${count} mods`}</h2>
            <p className="ip-meta">Into the Library only. No loadout is made or changed.</p>
            <button type="button" className="lo-text-btn ip-back" onClick={() => setTarget(NEW)}>Save as a loadout instead</button>
          </header>
        ) : (
          // The loadout, the way its page shows it: picture, name, collection, preview
          <header className="ip-hero">
            <div className={`ip-cover${willPreview ? ' is-preview' : ''}`}>
              {existing && (existing.mediaRev || existing.image)
                ? <Cover id={existing.id} rev={existing.mediaRev} image={existing.image} />
                : <>
                    {willPreview && coverShape && <span className={`ip-cover-shape${coverLogo ? ' is-ko-logo' : ''}`} style={{ maskImage: `url(${coverShape})`, WebkitMaskImage: `url(${coverShape})` }} />}
                    {willPreview
                      // the hero's shape with a quiet note in its middle: its icon over two short lines
                      ? <span className="ip-cover-after"><WandSparkles size={14} aria-hidden="true" /><span>Preview in</span><span>Loadouts</span></span>
                      // no render: the other ways to give it a cover, which its page has
                      : <span className="ip-cover-note">
                          <span className="ip-cover-ways" aria-hidden="true"><Camera size={15} /><ImagePlus size={15} /><Type size={15} /></span>
                          <span>Capture, image, or text on its page</span>
                        </span>}
                  </>}
            </div>
            <div className="ip-info">
              <TargetPicker options={targetOptions} value={into} onChange={setTarget} />
              {into === NEW
                ? <span className="ip-title-wrap">
                    <input ref={titleRef} className="ip-title" value={name ?? suggestion} aria-label="Loadout name" spellCheck={false}
                      onChange={e => setName(e.target.value)} onKeyDown={enterCommits(() => setName(n => (n === null ? null : committedName(n))))} />
                    <button type="button" className="lo-icon ip-pen" title="Rename the loadout" aria-label="Rename the loadout"
                      onClick={() => { titleRef.current?.focus(); titleRef.current?.select() }}>
                      <Pencil size={15} />
                    </button>
                  </span>
                : <h2 className="ip-title is-static">{loadoutName}</h2>}
              <p className="ip-meta">{count === 0 ? 'No mods picked' : <>
                {count} {count === 1 ? 'mod' : 'mods'} ready to install in {where.length === 1 ? <>your <code className="ip-folder">{whereText}</code> folder</> : whereText}
              </>}</p>
              <div className="ip-settings">
                {/* a div, not a label: a label passes a click on a menu item back to the trigger, which opened the list again */}
                {into === NEW && (
                  <div className="ip-setting">
                    <span>Collection</span>
                    {naming
                      ? <input className="ip-coll-name" autoFocus placeholder="New collection" aria-label="New collection name" spellCheck={false}
                          onBlur={e => { if (e.target.value.trim()) setLabel(addGroup(e.target.value)); setNaming(false) }}
                          onKeyDown={e => { e.stopPropagation(); if (e.key === 'Enter') e.currentTarget.blur(); if (e.key === 'Escape') { e.currentTarget.value = ''; e.currentTarget.blur() } }} />
                      : <CustomDropdown options={[...groups.map(g => ({ value: g, label: g })), { value: OTHER, label: OTHER_LABEL }]}
                          value={groups.includes(label) ? label : OTHER} onChange={(v: string) => setLabel(v)}
                          onAddNew={() => setNaming(true)} addNewLabel="+ New collection" />}
                  </div>
                )}
                {canGenerate
                  ? <Checkbox checked={preview} onChange={(v: boolean) => setPreviewPick(v)} size="sm" color="primary" className="ip-check">
                      <span>{into === NEW ? 'Generate preview' : 'Render preview again'}</span>
                    </Checkbox>
                  : <PreviewsUnavailable className="lo-text-btn ip-setup" />}
              </div>
            </div>
          </header>
        )}

        <div className="ip-body">
          {changed && <div className="ip-note" role="alert"><div>
            <strong>{changed}</strong>
            <span>It was read again. Check what is in it now, then install.</span>
          </div></div>}
          {hybridPair && (
            <div className="ip-note">
              <div>
                <strong>These go together as one Hybrid mod</strong>
                <span>You dropped cooked assets and raw assets. Merging packs both into one IoStore mod.</span>
              </div>
              <button type="button" className="lo-text-btn" onClick={() => {
                const cooked = mods.find(m => m.contains_uassets !== false)
                const raw = mods.find(m => m.contains_raw_assets && m.contains_uassets === false)
                if (cooked && raw) onMergeHybrid?.(cooked.path, raw.path)
              }}>Merge as Hybrid</button>
            </div>
          )}

          <h3 className="lo-group-head ip-section">{into === NEW ? 'In this loadout' : into === NONE ? 'Mods' : `Joining ${loadoutName}`}<span className="lo-group-count">{count}</span></h3>
          {mods.length === 0 ? <p className="ip-empty">No mods were found in what you dropped.</p> : (
            <ul className="ip-rows">
              {mods.map((mod, i) => {
                const row = rowOf(mod), s = settings[i], type = parsed[i]
                return s && type && <InstallRow key={row} mod={mod} s={s} type={type} hero={type.character ?? heroOf(i)} heroes={heroes} twin={twins[i] ?? false}
                  isOpen={(open.has(row) || Boolean(nameProblem(s.customName))) && s.enabled !== false} canLeave={mods.length > 1} folder={folderOf(s)} folderOptions={folders.length ? folderOptions : null}
                  update={update} toggleOpen={toggleOpen} newFolderFor={newFolderFor} />
              })}
            </ul>
          )}
        </div>

        <div className="modal-footer ip-foot">
          {into !== NONE
            ? <button type="button" className="lo-text-btn ip-plain" onClick={() => setTarget(NONE)}
                title="Install into the Library only, with no loadout made or changed">{willUpdate ? 'Install and update without a loadout' : 'Install without a loadout'}</button>
            : <span className="ip-plain-spacer" />}
          <button type="button" className="lo-text-btn" onClick={onCancel}>Cancel</button>
          <button type="button" className="btn-primary ip-install" onClick={install} disabled={count === 0 || badName} title={badName ? 'Change the mod name first' : undefined}>
            {into === NEW ? (willUpdate ? 'Install, update, and save loadout' : 'Install and save loadout')
              : into === NONE ? (willUpdate ? 'Install and update' : `Install ${count} ${count === 1 ? 'mod' : 'mods'}`)
              : `Install into ${loadoutName}${willUpdate ? ' and update' : ''}`}
          </button>
        </div>
      </motion.div>
    </div>
  )
}

if (import.meta.env.DEV) {
  const drop: ModInput[] = [{ path: 'a.zip', mod_name: 'x.pak', variant: 'red' }, { path: 'a.zip', mod_name: 'x.pak', variant: 'blue' }, { path: 'b.pak', mod_name: 'x.pak' }]
  const first = settingsFor(drop, []), typed = first.map((s, i) => (i === 1 ? { ...s, customName: 'Mine' } : s))
  console.assert(settingsFor(drop, typed).every((s, i) => s === typed[i]), 'an edit leaves the other rows as they were, so only its own draws again')
  const more = settingsFor([{ path: 'new.pak' }, ...drop], typed)
  console.assert(more[2] === typed[1] && more[1] === typed[0] && more[3] === typed[2] && more[0].customName === '' && more[0].enabled, 'mods added while open: every row keeps its own settings, same names in one archive too')
  console.assert(twinsOf(drop).join() === 'true,true,false' && twinsOf([{ path: 'a.zip', mod_name: 'x.pak', variant: 'red' }]).join() === 'false', 'only same-named mods of one archive show their folder')
  console.assert(plainName('Alpha_Skin_9999999_P.pak') === 'Alpha_Skin', 'plain name drops the suffix and extension')
  console.assert(suggestName([{ name: 'A', character: null }]) === 'A', 'one mod: its name')
  console.assert(suggestName([{ name: 'A', character: 'Black Panther - Galactic' }, { name: 'B', character: 'Black Panther' }]) === 'Black Panther', 'shared hero')
  console.assert(suggestName([{ name: 'A', character: 'Hulk' }, { name: 'B', character: 'Black Panther' }]) === 'New loadout', 'mixed heroes')
  console.assert(committedName('  Mine ') === 'Mine' && committedName('   ') === null, 'Enter commits a trimmed name, empty goes back to the suggestion')
  console.assert(archiveName('C:\\Downloads\\Catboy Panther.zip') === 'Catboy Panther', 'a zip: its name')
  for (const ext of ['zip', '7z', 'rar', 'ZIP']) {
    console.assert(archiveLoadoutName([`C:/mods/My loadout.${ext}`, `C:/mods/My loadout.${ext}`]) === 'My loadout', `${ext} loadout uses the archive name for all its PAKs`)
  }
  console.assert(archiveLoadoutName(['A.zip', 'B.zip']) === '' && archiveLoadoutName([]) === '', 'multiple sources use a normal suggestion')
  console.assert(archiveName('D:/x/Mialygosa Magik 1.3.1 12984 5 2026-09-21T17-38Z YLrVJSM1X.zip') === 'Mialygosa Magik 1.3.1', 'a Nexus download: its name part')
  console.assert(archiveName('D:/x/Void Panther-1234-2-5-1729999999.7z') === 'Void Panther', 'an older Nexus download')
}
