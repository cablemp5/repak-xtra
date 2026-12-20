// repakxtra: loadouts in the install panel: a mod can join existing loadouts, and the install saves as a new one unless unticked
import { useEffect, useState, useSyncExternalStore } from 'react'
import { createPortal } from 'react-dom'
import { Plus, X } from 'lucide-react'
import Checkbox from '../components/ui/Checkbox'
import type { useAlert } from '../components/AlertHandler'
import { normalizeModBaseName } from '../utils/format'
import { type Mod, displayName, modKey, nameKey, openLoadout, openLoadoutId, readLoadouts, useLoadouts, withMods, writeLoadouts } from './loadoutStore'
import { plural } from './modName'
import { type prepareInstallPreview, PreviewsUnavailable, generatePreviews, previewSetKey, usePreviewsAvailable } from './previews'

/** A new loadout (name, collection) or an existing one the mods join (into), and whether to render its preview. */
type Options = { name: string; preview: boolean; label?: string; prepared?: ReturnType<typeof prepareInstallPreview> } | { into: string; preview: boolean }
let draft: Options | null = null   // what the open panel shows
let pending: Options | null = null // what the install in progress asked for
const draftListeners = new Set<() => void>()
const setDraft = (next: Options | null) => {
  if (JSON.stringify(next) === JSON.stringify(draft)) return
  draft = next
  draftListeners.forEach(l => l())
}

export const setInstallDraft = (next: Options | null) => setDraft(next)
export const commitInstallLoadout = () => {
  pending = draft
  if (pending && 'name' in pending) pending.prepared?.commit()
}

export type InstallTicket = { job: Options | null }
export const discardInstallPreview = ({ job }: InstallTicket) => {
  if (job && 'name' in job) job.prepared?.discard()
}
export const takeInstallLoadout = (): InstallTicket => {
  const ticket = { job: pending }
  pending = null
  return ticket
}

/** The new loadout the open panel will make, if any (its footer says so in words). */
export const useInstallLoadoutDraft = () =>
  useSyncExternalStore(l => { draftListeners.add(l); return () => { draftListeners.delete(l) } }, () => draft)

/** save as a loadout and make its preview, both on by default; the name shows the suggestion until something is typed */
export function InstallAsLoadout({ count, suggested = 'New loadout', startOn = true }: { count: number; suggested?: string; startOn?: boolean }) {
  const [on, setOn] = useState(startOn)
  const [name, setName] = useState('')
  const [preview, setPreview] = useState(true)
  const canGenerate = usePreviewsAvailable() // no preview kit: nothing is queued, and the row says where to set it up
  useEffect(() => { setDraft(on && count > 0 ? { name: name.trim() || suggested, preview: preview && canGenerate } : null) }, [on, name, preview, count, canGenerate, suggested])
  useEffect(() => () => setDraft(null), [])
  if (count < 1) return null
  return (
    <section className={`ip-loadout${on ? '' : ' is-off'}`} aria-label="After installing">
      <Checkbox checked={on} onChange={(v: boolean) => setOn(v)} size="sm" color="primary" className="ip-loadout-check">
        <span>{count === 1 ? 'Save as a new loadout' : `Save these ${count} mods as a new loadout`}</span>
      </Checkbox>
      <input className="ip-loadout-name" value={name} placeholder={suggested} aria-label="New loadout name" disabled={!on} spellCheck={false}
        onChange={e => setName(e.target.value)} onKeyDown={e => { if (e.key !== 'Enter') e.stopPropagation() }} />
      {canGenerate
        ? <Checkbox checked={preview} onChange={(v: boolean) => setPreview(v)} size="sm" color="primary" isDisabled={!on} disabled={!on} className="ip-loadout-check">
            <span>Generate its preview</span>
          </Checkbox>
        : <PreviewsUnavailable className="lo-text-btn ip-loadout-setup" />}
    </section>
  )
}

/** One mod's row in the install panel: the loadouts it joins once installed (ids, kept in the mod's settings). */
export function InstallToLoadouts({ ids, onChange }: { ids: string[]; onChange: (ids: string[]) => void }) {
  const loadouts = useLoadouts()
  const [at, setAt] = useState<{ x: number; y: number } | null>(null)
  useEffect(() => {
    if (!at) return
    const close = () => setAt(null)
    window.addEventListener('click', close)
    return () => window.removeEventListener('click', close)
  }, [at])
  const rest = loadouts.filter(l => !ids.includes(l.id))
  return (
    <div className="ip-field ip-joins">
      <span className="ip-label">Add to</span>
      {loadouts.filter(l => ids.includes(l.id)).map(l => (
        <span key={l.id} className="ip-chip">
          {l.name}
          <button type="button" aria-label={`Do not add to ${l.name}`} title={`Do not add to ${l.name}`} onClick={() => onChange(ids.filter(i => i !== l.id))}><X size={12} /></button>
        </span>
      ))}
      <span className="ip-join-wrap" onClick={e => e.stopPropagation()}>
        <button type="button" className={`ip-join${ids.length ? ' is-icon' : ''}`} aria-haspopup="menu" aria-expanded={Boolean(at)}
          title="Also add this mod to a loadout you have"
          onClick={e => { const r = e.currentTarget.getBoundingClientRect(); setAt(at ? null : { x: r.left, y: r.bottom + 4 }) }}>
          <Plus size={13} />{ids.length ? null : <span>Loadout</span>}
        </button>
        {/* On the page itself: inside the dialog's moving (transformed) sheet a fixed menu would be placed from the sheet */}
        {at && createPortal(
          <div className="xtra-menu ip-join-menu" role="menu" style={{ position: 'fixed', top: at.y, left: at.x }} onClick={e => e.stopPropagation()}>
            {rest.length === 0
              ? <div className="ip-join-empty">{loadouts.length ? 'Already in every loadout' : 'No loadouts yet'}</div>
              : rest.map(l => (
                <button type="button" role="menuitem" key={l.id} className="xtra-item" onClick={() => { onChange([...ids, l.id]); setAt(null) }}>
                  {l.name}
                </button>
              ))}
          </div>, document.body)}
      </span>
    </div>
  )
}

/** The installed file's name, the same name App's install flow gives the file (normalizeModBaseName). */
export const installedKey = (m: { customName?: string; mod_name?: string }) =>
  nameKey(`${normalizeModBaseName(m.customName || m.mod_name || 'Unnamed_Mod')}.pak`)

type Installed = { path?: string; outputPath?: string; customName?: string; mod_name?: string; loadouts?: string[] }

/** a mod the install left out as already installed: the name it came as, its Library copy, and the path dropped */
export type SameMod = { index?: number; name: string; path: string; source?: string }
const samePath = (a = '', b = '') => a.replace(/\\/g, '/').toLowerCase() === b.replace(/\\/g, '/').toLowerCase()
/** the left-out mod an install row stands for: its own path, or for an archive of several paks, the row's name */
export const sameRow = (same: SameMod[], rows: Installed[], row: Installed, index?: number) => {
  const only = rows.filter(r => samePath(r.path, row.path)).length === 1
  return same.find(s => s.index != null ? s.index === index : samePath(s.source, row.path) && (only || s.name === (row.customName || row.mod_name || '')))
}
type Landed = { keys: string[]; loadouts?: string[] }

/** Only paths returned by this install belong to it, even if another job changed the same folder. */
export const landedKeys = (outputs: string[], onDisk: Set<string>) =>
  [...new Set(outputs.map(modKey))].filter(key => onDisk.has(key))

/** Each loadout's id with the keys of the mods that join it (only mods found on disk). Pure. */
export const joinsByLoadout = (installed: Landed[], onDisk: Set<string>) => {
  const joins = new Map<string, string[]>()
  for (const m of installed) {
    for (const key of m.keys.filter(k => onDisk.has(k))) for (const id of m.loadouts ?? []) joins.set(id, [...(joins.get(id) ?? []), key])
  }
  return joins
}

/** A new install card joins the loadout whose page is open, so installing from a loadout adds to it. */
export const startingLoadouts = () => { const id = openLoadoutId(); return id && readLoadouts().some(l => l.id === id) ? [id] : [] }

/** `listed` is the folder list App's reload shows, so both read the same files */
export async function finishInstallLoadout(installed: Installed[], alert: ReturnType<typeof useAlert>, kept: { path: string; loadouts?: string[] }[], listed: Promise<Mod[]>, ticket: InstallTicket) {
  const { job } = ticket
  const joining = [...installed, ...kept].filter(m => m.loadouts?.length)
  if (!job && joining.length === 0) return
  const all = await listed.catch(() => [] as Mod[])
  const here = new Set(all.map(m => modKey(m.path)))
  const landed = [...installed.map(m => ({ keys: landedKeys(m.outputPath ? [m.outputPath] : [], here), loadouts: m.loadouts })),
    ...kept.map(m => ({ keys: landedKeys([m.path], here), loadouts: m.loadouts }))]
  const found = (l: Landed) => l.keys.length > 0
  if (joining.length) {
    const joins = joinsByLoadout(landed, here)
    writeLoadouts(readLoadouts().map(l => joins.has(l.id) ? { ...l, ...withMods(l, joins.get(l.id)!), edited: Date.now() } : l)) // joined: most recent in pickers
    const lost = landed.filter(l => l.loadouts?.length && !found(l)).length
    if (lost) alert.warning('Not added to its loadout', `${lost} installed mod${lost === 1 ? ' was' : 's were'} not found in the mods folder. Refresh the Library, then add ${lost === 1 ? 'it' : 'them'} there.`)
  }
  if (!job) return
  if ('into' in job) { // the mods joined an existing loadout above: render its preview again with them in it
    const into = readLoadouts().find(l => l.id === job.into)
    if (!into || !job.preview) return
    const keys = new Set(into.on.map(displayName))
    const error = await generatePreviews({ paths: all.filter(m => keys.has(modKey(m.path))).map(m => m.path), set: previewSetKey(into.id), name: into.name, force: true })
    if (error) alert.warning('Preview not started', error)
    return
  }
  const wanted = new Set(landed.flatMap(l => l.keys))
  const onDisk = all.filter(m => wanted.has(modKey(m.path)))
  const keys = [...new Set(onDisk.map(m => modKey(m.path)))]
  if (keys.length === 0) {
    discardInstallPreview(ticket)
    alert.warning('Loadout not created', `None of the ${plural(landed.length, 'installed mod')} were found in the mods folder. Refresh the Library, then make it there.`)
    return
  }
  const source = installed[0], landedFile = onDisk[0]
  const early = job.prepared && !kept.length && installed.length === 1 && onDisk.length === 1 && landedFile && source
    && source.path === job.prepared.path && nameKey(landedFile.path) === installedKey(source) ? job.prepared : undefined
  if (!early) discardInstallPreview(ticket)
  const id = early?.id ?? crypto.randomUUID()
  const previewAlias: [string, string] | undefined = early && landedFile && nameKey(early.path) !== nameKey(landedFile.path)
    ? [nameKey(early.path), nameKey(landedFile.path)] : undefined
  const existing = readLoadouts()
  writeLoadouts([...existing, { id, name: job.name, label: job.label || 'Other', scope: keys, on: keys, previewAlias }])
  const missing = landed.filter(l => !found(l)).length
  if (!existing.length && !missing && installed.length && onDisk.every(m => m.enabled)) {
    openLoadout(id)
    alert.success(`${job.name} installed`, 'Your loadout is on. You can switch it off here.')
  } else alert.success(`Loadout ${job.name} created`, `${keys.length} mod${keys.length === 1 ? '' : 's'}${missing ? `. ${missing} could not be found` : ''}.${job.preview && !early ? ' Generating its preview.' : ''}`,
    { duration: 10000, action: { label: 'Open', onClick: () => openLoadout(id) } })
  if (!job.preview) return
  const render = async () => {
    const error = await generatePreviews({ paths: onDisk.map(m => m.path), set: previewSetKey(id), name: job.name, show: true })
    if (error) alert.warning('Preview not started', error)
  }
  if (early) early.finish(() => void render())
  else await render()
}

if (import.meta.env.DEV) {
  console.assert(installedKey({ customName: 'My Mod v2' }) === 'My_Mod_v2', 'installed key matches the file name the install writes')
  console.assert(installedKey({ mod_name: 'ElectricBluePantherIcons_UPDATED_9999999_P' }) === 'ElectricBluePantherIcons_UPDATED', 'existing priority suffix is dropped')
  const j = joinsByLoadout([{ keys: ['A'], loadouts: ['x', 'y'] }, { keys: ['B'], loadouts: ['x'] }, { keys: ['Gone'], loadouts: ['x'] }], new Set(['A', 'B']))
  console.assert(j.get('x')?.join() === 'A,B' && j.get('y')?.join() === 'A' && j.size === 2, 'mods join their picked loadouts; missing ones are skipped')
  const output = 'C:/Game/~mods/skins/B2_9999999_P.pak'
  const disk = new Set(['|A', '|B2', modKey(output)])
  console.assert(landedKeys([output], disk).join() === modKey(output), 'a renamed install does not claim the preceding job or a duplicate in another folder')
  console.assert(!landedKeys([], disk).length && !landedKeys(['C:/Game/~mods/Missing.pak'], disk).length, 'no guessing from other files on disk')
  // already installed: a renamed row by its typed name, a single-pak archive's row by its path, never a multi-pak archive's other rows
  const same: SameMod[] = [{ name: 'Mine', path: 'm/Mine_9999999_P.pak', source: 'D:/x.pak' }, { name: 'Inner_P', path: 'm/Inner_P.pak', source: 'D:\\dl\\One.zip' }, { name: 'A', path: 'm/A.pak', source: 'D:/two.zip' }]
  const rows = [{ path: 'D:/x.pak', mod_name: 'x', customName: 'Mine' }, { path: 'D:/dl/one.zip', mod_name: 'One' }, { path: 'D:/two.zip', mod_name: 'A' }, { path: 'D:/two.zip', mod_name: 'B' }, { path: 'D:/loose/Inner_P.pak', mod_name: 'Inner_P' }]
  console.assert(rows.map(r => sameRow(same, rows, r)?.path ?? '-').join() === 'm/Mine_9999999_P.pak,m/Inner_P.pak,m/A.pak,-,-', 'rows left out as already installed', rows.map(r => sameRow(same, rows, r)?.path))
  console.assert(sameRow([{ index: 1, name: 'A', path: 'b' }], rows, { path: 'D:/x.pak', mod_name: 'A' }, 0) === undefined, 'the original row index separates same-named copies')
}
