// repakxtra: one loadout as a page (Home > card). Its picture beside the name, collection, on/off and actions; below
// them its mods (switch, rename, Remove with Undo), then every other mod, searchable, sortable and filterable by type,
// to add. The two lists stack at every width. Every change saves at once; a quiet "Saved" beside the name says so.
import { useEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { save as pickSavePath } from '@tauri-apps/plugin-dialog'
import { ArrowLeft, Check, ChevronLeft, ChevronRight, Ellipsis, Pencil, Plus, Search, Trash2, X } from 'lucide-react'
import Switch from '../components/ui/Switch'
import { type LoadoutProps, deleteWithUndo } from './Loadouts'
import { CardMedia, ModRow, OnDot, typeClass } from './loadoutBits'
import { deleteMedia } from './loadoutMedia'
import CustomDropdown from '../components/CustomDropdown'
import { HeroFilter, heroOfName } from './heroFilter'
import {
  type Loadout, type Mod, OTHER, OTHER_LABEL, loadoutable, addGroup, captureKey, addModToLoadout, changesToTurnOff, changesToTurnOn, displayName, duplicateLoadout, groupKey, setLoadoutGroup,
  useGroups, hotkeyOf, hotkeySlots, modKey, openLoadout, patchLoadout, pinHotkey, readLoadouts, removeModFromLoadout,
  renameModKey, repakXOpen, takeFresh, useLoadouts, memberName, nameKey, pickMember, modsByKey, coverFills, pickCover,
} from './loadoutStore'
import { candidatesFor, keysByName, memberFolder } from './loadoutIdentity'
import { renameSource } from './nexusSource'
import { plural } from './modName'
import { SwapText } from './motion'
import { GeneratePreviewsButton, previewMade, previewSetKey, usePreviewState, usePreviewVersion } from './previews'
import { CaptureButton, captureTarget } from './CapturePreview'
import { useExportPreview } from './exportPreview'
import { Rotate3DButton, Viewer3DWindow, useLoadout3d, usePrepare3d } from './viewer3d/Rotate3D'
import { heroLabel, loadoutHero } from './silhouettes'

const PAGE = 60

/** "Saved" with a check, fading in and out after each change to the loadout (not on first paint). */
function SavedNote({ sig }: { sig: string }) {
  const last = useRef(sig)
  const [n, setN] = useState(0)
  useEffect(() => { if (sig !== last.current) { last.current = sig; setN(x => x + 1) } }, [sig])
  return n ? <span key={n} className="lp-saved" role="status"><Check size={12} />Saved</span> : null
}

type MoreItem = { label: string; onClick: () => void; disabled?: boolean; danger?: boolean }

/** Ctrl+N drawn as two key caps. */
const Keys = ({ n }: { n: number }) => <span className="lp-keys"><kbd>Ctrl</kbd><span className="key-separator">+</span><kbd>{n}</kbd></span>

/** The page's occasional actions in one menu of real buttons: Tab and arrow keys reach them, Esc closes the menu (not the
 *  page), an outside click closes it. Hotkey opens its choices in place of the actions (Esc or Left goes back): None or
 *  Ctrl+1..9, each naming the loadout that holds it now, which loses it when picked here. */
function MoreMenu({ items, danger, l, loadouts }: { items: MoreItem[]; danger: MoreItem; l: Loadout; loadouts: Loadout[] }) {
  const [open, setOpen] = useState(false)
  const [view, setView] = useState<'actions' | 'keys' | 'back'>('actions') // back: the actions again, after the keys
  const keysView = view === 'keys'
  const wrap = useRef<HTMLDivElement>(null)
  const slots = hotkeySlots(loadouts), mine = hotkeyOf(l, loadouts)
  const close = () => { setOpen(false); setView('actions'); wrap.current?.querySelector<HTMLButtonElement>('.lp-more-btn')?.focus() }
  useEffect(() => {
    if (!open) return
    // Opening a view focuses its first choice; the keys start on the current one, going back on the Hotkey row
    wrap.current?.querySelector<HTMLButtonElement>(keysView ? '[aria-checked="true"]' : view === 'back' ? '.lp-more-sub' : '[role="menuitem"]:not(:disabled)')?.focus()
    const outside = (e: MouseEvent) => { if (!wrap.current?.contains(e.target as Node)) { setOpen(false); setView('actions') } }
    const keys = (e: KeyboardEvent) => {
      if (keysView && (e.key === 'Escape' || e.key === 'ArrowLeft')) { e.stopPropagation(); e.preventDefault(); setView('back'); return }
      if (e.key === 'Escape') { e.stopPropagation(); close(); return }
      if (!keysView && e.key === 'ArrowRight' && document.activeElement?.classList.contains('lp-more-sub')) { e.preventDefault(); setView('keys'); return }
      if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp') return
      e.preventDefault()
      const all = [...(wrap.current?.querySelectorAll<HTMLButtonElement>('[role^="menuitem"]:not(:disabled)') ?? [])]
      const at = all.indexOf(document.activeElement as HTMLButtonElement)
      all[(at + (e.key === 'ArrowDown' ? 1 : -1) + all.length) % all.length]?.focus()
    }
    document.addEventListener('mousedown', outside)
    window.addEventListener('keydown', keys, true)
    return () => { document.removeEventListener('mousedown', outside); window.removeEventListener('keydown', keys, true) }
  }, [open, view])
  const pin = (n: number) => { pinHotkey(l.id, n); close() }
  const action = (it: MoreItem) => (
    <button key={it.label} type="button" role="menuitem" className={`xtra-item${it.danger ? ' is-danger' : ''}`} disabled={it.disabled} onClick={() => { close(); it.onClick() }}>
      {it.label}
      {it.danger && <Trash2 size={14} className="context-menu-trash" aria-hidden="true" />}{/* the Library menu's Delete icon */}
    </button>
  )
  return (
    <div className="lp-more" ref={wrap}>
      <button type="button" className="lo-text-btn lp-more-btn" aria-haspopup="menu" aria-expanded={open} onClick={() => { setOpen(v => !v); setView('actions') }} title="More actions">
        <Ellipsis size={15} /> More
      </button>
      {open && (
        <div className="xtra-menu lp-more-menu" role="menu" aria-label={keysView ? 'Hotkey' : 'More actions'}>
          {!keysView ? (
            <div className={`lp-more-view${view === 'back' ? ' is-back' : ''}`} key="actions">
              {items.map(action)}
              <button type="button" role="menuitem" aria-haspopup="menu" className="xtra-item lp-more-sub" onClick={() => setView('keys')}
                title={mine ? `Ctrl+${mine} turns ${l.name} on or off` : `Give ${l.name} a Ctrl+1 to 9 hotkey`}>
                Hotkey
                <span className="lp-more-value">{mine ? <Keys n={mine} /> : 'None'}<ChevronRight size={14} /></span>
              </button>
              {action(danger)}
            </div>
          ) : (
            <div className="lp-more-view is-keys" key="keys">
              <button type="button" role="menuitem" className="xtra-item lp-more-back" onClick={() => setView('back')}>
                <ChevronLeft size={14} />Hotkey
              </button>
              <button type="button" role="menuitemradio" aria-checked={!mine} className="xtra-item lp-key-row" onClick={() => pin(0)}>
                None{!mine && <Check size={14} />}
              </button>
              {[1, 2, 3, 4, 5, 6, 7, 8, 9].map(n => {
                const holder = slots.get(n), me = n === mine
                return (
                  <button key={n} type="button" role="menuitemradio" aria-checked={me} className="xtra-item lp-key-row" onClick={() => pin(n)}
                    title={me ? `${l.name} has Ctrl+${n}` : holder ? `Moves Ctrl+${n} from ${holder.name} to ${l.name}` : `Ctrl+${n} turns ${l.name} on or off`}>
                    <Keys n={n} />
                    {me ? <Check size={14} /> : holder && <span className="lp-key-holder">{holder.name}</span>}
                  </button>
                )
              })}
            </div>
          )}
        </div>
      )}
    </div>
  )
}

/** Windows file names cannot hold these; the zip is named after the loadout. */
const fileName = (name: string) => name.replace(/[<>:"/\\|?*]+/g, '_').trim() || 'loadout'

export default function LoadoutPage({ p, l, busy, onToggle, onBack, onPickMedia, onSetCapture }: {
  p: LoadoutProps
  l: Loadout
  busy: boolean
  onToggle: (on: boolean) => void
  onBack: () => void
  onPickMedia: () => void
  onSetCapture: (image: Blob) => Promise<boolean>
}) {
  const [name, setName] = useState(l.name)
  const nameRef = useRef<HTMLInputElement>(null)
  const groups = useGroups()
  const loadouts = useLoadouts()
  const [newGroup, setNewGroup] = useState<string | null>(null) // typing a new collection's name
  const [q, setQ] = useState('')
  const [type, setType] = useState<string | null>(null)
  const [hero, setHero] = useState('') // '' = every hero
  const [limit, setLimit] = useState(PAGE)
  const [sort, setSort] = useState<'name' | 'newest'>('newest')
  const [exporting, setExporting] = useState(false)
  const previewExport = useExportPreview(l.name, p.alert)
  const [threeD, setThreeD] = useState(false)
  const previewState = usePreviewState(previewSetKey(l.id)) // no 3D while its preview renders
  useEffect(() => setThreeD(false), [l.id])
  const searchRef = useRef<HTMLInputElement>(null)
  const freshId = useRef<string | null>(null) // just made: Enter on its name goes on to Search mods to add
  useEffect(() => { setName(l.name) }, [l.id, l.name])
  // A loadout just made opens with its name selected, so making one starts with naming it
  useEffect(() => { if (takeFresh(l.id)) { freshId.current = l.id; nameRef.current?.focus(); nameRef.current?.select() } }, [l.id])

  const byKey = modsByKey(p.mods)
  const byName = (a: string, b: string) => memberName(a).localeCompare(memberName(b)) || a.localeCompare(b)
  const mine = [...new Set(l.on.map(displayName))].sort(byName)
  const rotate = mine.map(k => byKey.get(k)?.path).filter((x): x is string => Boolean(x)) // its installed mods' files
  const can3d = useLoadout3d(previewSetKey(l.id), rotate.map(path => ({ path, categories: [p.modDetails?.[path]?.category, ...(p.modDetails?.[path]?.additional_categories ?? [])] })), nameKey, usePreviewVersion())
  usePrepare3d(can3d && rotate.length > 0, previewSetKey(l.id), rotate, previewSetKey(l.id))
  const inLoadout = new Set(mine)
  const categoryOf = (k: string) => { const m = byKey.get(k); return (m && p.modDetails?.[m.path]?.category) || 'Unknown' }
  const age = (k: string) => byKey.get(k)?.modified_date ?? 0
  const others = [...byKey.keys()].filter(k => !inLoadout.has(k) && loadoutable(k))
    .sort((a, b) => (sort === 'newest' ? age(b) - age(a) : 0) || byName(a, b))
  // A member with no installed mod: one to pick when installed mods could be it (a name saved before folders counted
  // that two folders hold, or a mod moved while the app was closed), else missing
  const installedByName = keysByName(byKey.keys())
  const choices = new Map(mine.filter(k => !byKey.has(k)).map(k => [k, candidatesFor(k, installedByName).filter(c => !inLoadout.has(c))]))
  const missing = mine.filter(k => !byKey.has(k) && !choices.get(k)?.length)
  const unsure = mine.filter(k => choices.get(k)?.length)
  const types = [...new Set(others.map(categoryOf))].sort()
  // the one hero a mod is for (a mod for several heroes, or none, has none here)
  const heroOf = (k: string) => { const m = byKey.get(k); return heroOfName(m && p.modDetails?.[m.path]?.character_name) }
  const heroes = [...new Set(others.map(heroOf).filter(Boolean))].sort()
  const needle = q.trim().toLowerCase()
  const matches = others.filter(k => (!needle || memberName(k).toLowerCase().includes(needle)) && (!type || categoryOf(k) === type) && (!hero || heroOf(k) === hero))
  const onMods = changesToTurnOff(l, p.mods)
  const offMods = changesToTurnOn(l, p.mods)
  const onNow = onMods.length
  const present = onMods.length + offMods.length
  const active = present > 0 && offMods.length === 0
  const partial = !active && onNow > 0 // partly on: a click turns it off, the way a half-checked box clears
  const switchTitle = present === 0 ? 'No installed mods' : active || partial ? `Turn ${l.name}'s mods off` : `Turn ${l.name}'s mods on`
  const hasMedia = Boolean(l.mediaRev || l.image)
  const group = groups.find(g => groupKey(g) === groupKey(l.label))

  /** Undo adds the removed mods back to the loadout as it is now, so mods added meanwhile stay. */
  const addBack = (keys: string[]) => keys.forEach(k => {
    const now = readLoadouts().find(x => x.id === l.id)
    if (now) addModToLoadout(now, k)
  })
  /** Remove one mod, with Undo. */
  const removeWithUndo = (k: string) => {
    removeModFromLoadout(l, k)
    const id = p.alert.info(`Removed from ${l.name}`, memberName(k), {
      duration: 10000,
      action: { label: 'Undo', onClick: () => { p.alert.dismissAlert(id); addBack([k]) } },
    })
  }
  const dropMissing = () => {
    const gone = [...missing]
    const goneSet = new Set(gone)
    patchLoadout(l.id, { on: l.on.filter(k => !goneSet.has(displayName(k))) })
    const id = p.alert.info(`Removed ${gone.length} missing from ${l.name}`, 'They are no longer installed.', {
      duration: 10000,
      action: { label: 'Undo', onClick: () => { p.alert.dismissAlert(id); addBack(gone) } },
    })
  }

  /** Renames the mod's files (the Library's rename); every loadout holding it follows. rename_mod shows its own error. */
  const renameMod = async (mod: Mod, to: string) => {
    const from = modKey(mod.path)
    const next = to.trim()
    if (!next || next === nameKey(mod.path)) return
    if (p.isBlocked()) { p.alert.warning('Game running', 'Close the game, then rename it again. Mods cannot be renamed while it is running.'); return }
    try {
      const path = await invoke<string>('rename_mod', { modPath: mod.path, newName: next })
      renameModKey(from, modKey(path), true)
      renameSource(nameKey(mod.path), nameKey(path)) // its Nexus source too, as the Library's rename does
      await p.reload()
    } catch (e) {
      const why = repakXOpen(e)   // other errors show the backend's own Rename failed toast
      if (why) p.alert.warning('Not renamed', why); else console.warn('Rename failed:', e)
    }
  }

  /** Every installed mod of the loadout in one zip named after it. */
  const exportZip = async () => {
    const paths = mine.map(k => byKey.get(k)?.path).filter((x): x is string => Boolean(x))
    if (!paths.length) { p.alert.info('Nothing to export', `${l.name} has no installed mods.`); return }
    const dest = await pickSavePath({ title: `Export ${l.name}`, defaultPath: `${fileName(l.name)}.zip`, filters: [{ name: 'Zip', extensions: ['zip'] }] }).catch(() => null)
    if (!dest) return
    setExporting(true) // one export at a time from this page
    const id = p.alert.showAlert({ title: `Exporting ${l.name}`, description: plural(paths.length, 'mod'), isLoading: true, duration: 0 })
    try {
      await invoke<number>('export_loadout_zip', { paths, dest })
      p.alert.updateToast(id, {
        color: 'success', isLoading: false, duration: 8000, title: `Exported ${l.name}`,
        description: `${plural(paths.length, 'mod')} in ${dest.split(/[/\\]/).pop()}${missing.length ? ` (${missing.length} not installed, left out)` : ''}.`,
        action: { label: 'Show in folder', onClick: () => { p.alert.dismissAlert(id); invoke('open_in_explorer', { path: dest }).catch(() => undefined) } },
      })
    } catch (e) {
      p.alert.updateToast(id, { color: 'warning', isLoading: false, duration: 8000, title: 'Export failed', description: String(e) })
    } finally {
      setExporting(false)
    }
  }

  const removeImage = () => { deleteMedia(l.id); patchLoadout(l.id, { image: undefined, mediaRev: undefined, mediaType: undefined, mediaBeat: undefined }) }
  const removeCapture = () => { deleteMedia(captureKey(l.id)); patchLoadout(l.id, { captureRev: undefined }) }
  const target = captureTarget(p, l)

  const commit = () => {
    const n = name.trim()
    if (n && n !== l.name) patchLoadout(l.id, { name: n })
    else setName(l.name)
  }
  /** Adding or removing a row's mod takes the row (and its focused button) away: focus goes to the same button on the
   *  next row, or to Search mods to add when it was the last. */
  const keepFocus = (e: React.MouseEvent<HTMLElement>, act: () => void) => {
    const button = e.currentTarget, row = button.closest('li')
    const next = (row?.nextElementSibling ?? row?.previousElementSibling)?.querySelector<HTMLElement>(`.${[...button.classList].join('.')}`)
    const had = document.activeElement === button
    act()
    if (had) requestAnimationFrame(() => (next?.isConnected ? next : searchRef.current)?.focus())
  }
  /** A candidate's folder as spelled on disk (keys keep it lowercase). */
  const folderName = (k: string) => {
    const f = memberFolder(k), parts = byKey.get(k)?.path.split(/[/\\]/).slice(0, -1)
    return !f ? 'the mods folder' : parts ? parts.slice(-f.split('/').length).join('/') : f
  }

  return (
    <div className="lp">
      <button type="button" className="lo-text-btn lp-back" onClick={onBack} title="Back to all loadouts" data-hotkey="Esc">
        <ArrowLeft size={14} /> Loadouts
      </button>

      <div className="lp-top">
        {/* The picture card and its Cover switch: Preview, Capture, Image or Text, each with its own way to fill it. A new
            empty loadout has it too (its placeholder), so every loadout's page has the same shape */}
        <CardMedia p={p} l={l} className="lp-media" onClick={onPickMedia} onRemoveImage={removeImage} onRemoveCapture={removeCapture}
          title={hasMedia ? 'Change image or video (or paste one)' : 'Add an image, GIF, or video (or paste one)'}
          capture={{ ...target, button: (className, label, note) => <CaptureButton p={p} l={l} onUse={onSetCapture} className={className} label={label} note={note} /> }}
          generate={className => <GeneratePreviewsButton className={className} label="Generate previews" set={previewSetKey(l.id)} name={l.name} stopOnly
            paths={mine.map(k => byKey.get(k)?.path).filter((x): x is string => Boolean(x))} />}
          />
        <div className="lp-info">
          <span className="lp-name-wrap">
            <input ref={nameRef} className="lp-name" value={name} title="Rename" aria-label="Loadout name" onChange={e => setName(e.target.value)} onBlur={commit}
              onKeyDown={e => {
                e.stopPropagation()
                if (e.key === 'Enter') { (e.target as HTMLInputElement).blur(); if (freshId.current === l.id) { freshId.current = null; searchRef.current?.focus() } }
                if (e.key === 'Escape') setName(l.name)
              }} />{/* Esc cancels: blurring here would save the typed text */}
            <button type="button" className="lo-icon lp-pen" title="Rename loadout" aria-label="Rename loadout" onClick={() => { nameRef.current?.focus(); nameRef.current?.select() }}>
              <Pencil size={14} />
            </button>
            {/* Beside the name, where a document says it saved; its mods switching counts too: every change here applies at once */}
            <SavedNote sig={JSON.stringify([l.name, l.label, l.hotkey ?? null, l.on, l.mediaRev ?? null, Boolean(l.image), mine.map(k => (byKey.get(k)?.enabled ? 1 : 0)).join('')])} />
          </span>
          <div className="lp-group">
            <span>Collection</span>
            {newGroup === null
              ? <CustomDropdown
                  options={[...groups.map(g => ({ value: g, label: g })), { value: OTHER, label: OTHER_LABEL }]}
                  value={group ?? OTHER}
                  onChange={(v: string) => setLoadoutGroup(l.id, v)}
                  onAddNew={() => setNewGroup('')} addNewLabel="+ New collection" />
              : <input autoFocus value={newGroup} placeholder="New collection name" aria-label="New collection name" onChange={e => setNewGroup(e.target.value)}
                  onBlur={() => { if (newGroup.trim()) setLoadoutGroup(l.id, addGroup(newGroup.trim())); setNewGroup(null) }}
                  onKeyDown={e => { e.stopPropagation(); if (e.key === 'Enter') (e.target as HTMLInputElement).blur(); if (e.key === 'Escape') setNewGroup(null) }} />}
          </div>
          <div className="lp-actions">
            <label className="lp-switch">
              <Switch size="sm" color="primary" checked={active} isDisabled={present === 0} disabled={busy || present === 0}
                onChange={(on: boolean) => onToggle(on && !partial)} title={switchTitle} aria-label={switchTitle} />
              {/* On, Off, or how far it is on, each with its dot (green, red, yellow) */}
              <span className="lp-switch-state">
                <SwapText text={busy ? 'Switching…' : active ? 'On' : onNow ? `${onNow}/${present}` : 'Off'} />
                {!busy && present > 0 && onNow < present && <OnDot on={onNow} of={present} />}{/* fully on: the switch and On say it, no dot */}
              </span>
            </label>
            {/* Rotate in 3D: the loadout's mods together on its hero, in a centered window so the model shows big */}
            {rotate.length > 0 && can3d && previewState?.kind !== 'running' && <Rotate3DButton on={false} hasImage onClick={() => setThreeD(true)} className="lo-text-btn" />}
            {threeD && rotate.length > 0 && <Viewer3DWindow title={l.name} viewKey={previewSetKey(l.id)} paths={rotate} set={previewSetKey(l.id)} onClose={() => setThreeD(false)}
              sub={[heroLabel(loadoutHero(l.on, p.mods, p.modDetails) ?? ''), plural(rotate.length, 'mod') + ' on the model'].filter(Boolean).join(', ')} />}
            {/* The rest are occasional: one menu instead of a wrapping row of equal buttons */}
            <MoreMenu items={[
              ...((l.cover ?? pickCover(l, coverFills(l, previewMade(l)))) === 'text' ? [] : [
                { label: previewExport.busy ? 'Exporting preview…' : 'Export preview as PNG', onClick: previewExport.exportPng, disabled: previewExport.busy }]),
              { label: 'Duplicate', onClick: () => openLoadout(duplicateLoadout(l).id, true) },
              { label: exporting ? 'Exporting…' : 'Export as zip', onClick: exportZip, disabled: exporting },
              ...(missing.length ? [{ label: `Remove ${plural(missing.length, 'missing mod')}`, onClick: dropMissing }] : []),
              ...(hasMedia ? [{ label: 'Remove image', onClick: removeImage }] : []),
            ]} l={l} loadouts={loadouts} danger={{ label: 'Delete', danger: true, onClick: () => { if (deleteWithUndo(p, l)) onBack() } }} />
          </div>
        </div>
      </div>

      {/* Empty: no In this loadout yet, so Add mods sits under the name. Its section keeps its place in the page when the
          first mod comes in above it, so the focused row and the search stay */}
      {mine.length > 0 && <section className="lp-section">
        <h2 className="lo-group-head">In this loadout<span className="lo-group-count">{mine.length}</span>
          {missing.length > 0 && <span className="lp-head-note">{missing.length} not installed</span>}
          {unsure.length > 0 && <span className="lp-head-note">{plural(unsure.length, 'mod')} to pick</span>}</h2>
        <ul className="mod-rows">
          {mine.map(k => (
            <ModRow key={k} p={p} k={k} mod={byKey.get(k)} onToggle onRename={renameMod} unsure={Boolean(choices.get(k)?.length)}>
              {choices.get(k)?.slice(0, 3).map(c => (
                <button key={c} type="button" className="row-action is-offer" onClick={() => pickMember(l, k, c)}
                  title={`${l.name} means the ${memberName(c)} in ${folderName(c)}`}>
                  Use the one in {folderName(c)}
                </button>
              ))}
              <button type="button" className="lo-icon row-remove" title={`Remove ${memberName(k)} from ${l.name}`} aria-label={`Remove ${memberName(k)} from ${l.name}`} onClick={e => keepFocus(e, () => removeWithUndo(k))}>
                <X size={14} />
              </button>
            </ModRow>
          ))}
        </ul>
      </section>}

      <section className="lp-section">
        <h2 className="lo-group-head">Add mods<span className="lo-group-count">{matches.length}</span>
          {mine.length === 0 && <span className="lp-head-note">No mods in {l.name} yet</span>}</h2>
        <div className="lp-filters">
          <label className="lp-search">
            <Search size={14} />
            <input ref={searchRef} value={q} placeholder="Search mods" aria-label="Search mods to add" onChange={e => { setQ(e.target.value); setLimit(PAGE) }}
              onKeyDown={e => { e.stopPropagation(); if (e.key === 'Escape') setQ('') }} />
          </label>
          <HeroFilter heroes={heroes} value={hero} onChange={v => { setHero(v); setLimit(PAGE) }} />
          <div className="mod-state-filter lp-sort" role="group" aria-label="Sort mods to add">
            <button type="button" aria-pressed={sort === 'newest'} onClick={() => setSort('newest')}>Newest</button>
            <button type="button" aria-pressed={sort === 'name'} onClick={() => setSort('name')}>A to Z</button>
          </div>
          <div className="lp-types" role="group" aria-label="Filter by type">
            <button type="button" aria-pressed={type === null} onClick={() => setType(null)}>All</button>
            {types.map(t => (
              <button key={t} type="button" aria-pressed={type === t} className={typeClass(t)} onClick={() => { setType(type === t ? null : t); setLimit(PAGE) }}>
                <span className="lo-mod-dot is-filled" />{t}
              </button>
            ))}
          </div>
        </div>
        {matches.length === 0
          ? <p className="lp-empty">No mods match{needle ? ` “${q.trim()}”` : ''}{type ? ` in ${type}` : ''}{hero ? ` for ${hero}` : ''}.</p>
          : (
            <ul className="mod-rows">
              {matches.slice(0, limit).map(k => (
                <ModRow key={k} p={p} k={k} mod={byKey.get(k)} onRename={renameMod}>
                  <button type="button" className="lo-icon row-add" onClick={e => keepFocus(e, () => addModToLoadout(l, k))} title={`Add ${memberName(k)} to ${l.name}`} aria-label={`Add ${memberName(k)} to ${l.name}`}>
                    <Plus size={14} />
                  </button>
                </ModRow>
              ))}
            </ul>
          )}
        {matches.length > limit && (
          <button type="button" className="lo-text-btn lp-show-more" onClick={() => setLimit(limit + PAGE)}>Show {Math.min(PAGE, matches.length - limit)} more</button>
        )}
      </section>
    </div>
  )
}
