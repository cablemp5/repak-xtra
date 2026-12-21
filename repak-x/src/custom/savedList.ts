// repakxtra: a display-only Library snapshot. No saved path enters selection, scans or live actions.
import { useState } from 'react'
import { loadoutable, modKey } from './loadoutStore'
import { modsRoot } from './loadoutIdentity'

const KEY = 'repakxtra-cache.library-v1' // outside the repakxtra.* settings shared between copies
type Row = { path: string; enabled?: boolean; modified_date?: number; file_size?: number; priority?: number; custom_name?: string; custom_tags?: string[] }
type Snapshot = { root: string; rows: Row[] }

export function parseSaved(text: string | null): Snapshot | null {
  if (!text) return null
  try {
    const data = JSON.parse(text)
    if (!data?.root || typeof data.root !== 'string' || !Array.isArray(data.rows) || !data.rows.length) return null
    return data.rows.every((m: Row) => typeof m?.path === 'string' && m.path.replace(/\\/g, '/').toLowerCase().startsWith(data.root + '/')
      && typeof m.enabled === 'boolean' && (m.custom_name == null || typeof m.custom_name === 'string')
      && (m.custom_tags == null || (Array.isArray(m.custom_tags) && m.custom_tags.every(t => typeof t === 'string')))
      && [m.priority, m.modified_date, m.file_size].every(n => n == null || Number.isFinite(n))) ? data : null
  } catch { return null }
}

export const previewRows = (saved: Snapshot | null, root: string) => saved?.root === root ? saved.rows : null

const refuse = () => undefined
export const savedActions = {
  onToggleMod: refuse, onDeleteMod: async () => false, onToggleSelection: refuse, onSelect: refuse, onSelectGroup: refuse,
  onContextMenu: refuse, onSetPriority: refuse, onRemoveTag: refuse, onRename: refuse, onCheckConflicts: refuse,
  onDropToFolder: refuse, dragCount: () => 0, onDeleteBlocked: refuse, onRenameBlocked: refuse,
}

export function useSavedList(hideSplash: () => void) {
  const [saved, setSaved] = useState<Snapshot | null>(null)
  const show = () => {
    let value
    try { value = parseSaved(localStorage.getItem(KEY)) } catch { return }
    if (!previewRows(value, modsRoot())) return
    setSaved(value)
    requestAnimationFrame(hideSplash)
  }
  const finish = (list?: Row[]) => {
    setSaved(null)
    const root = modsRoot()
    try {
      if (!root || !list?.length) { localStorage.removeItem(KEY); return }
      const rows = list.filter(m => loadoutable(modKey(m.path))).map(({path, enabled, modified_date, file_size, priority, custom_name, custom_tags}) =>
        ({path, enabled, modified_date, file_size, priority, custom_name, custom_tags}))
      rows.sort((a, b) => (b.modified_date ?? 0) - (a.modified_date ?? 0))
      localStorage.setItem(KEY, JSON.stringify({ root, rows }))
    } catch (error) {
      console.warn('Could not save the Library preview', error)
      try { localStorage.removeItem(KEY) } catch (e) { console.warn('Could not clear the Library preview', e) }
    }
  }
  const rows = previewRows(saved, modsRoot())
  const actions: Partial<typeof savedActions> = rows ? savedActions : {}
  return { rows, show, finish, actions }
}

if (import.meta.env.DEV) {
  const snapshot = parseSaved(JSON.stringify({ root: 'c:/mods', rows: [{ path: 'C:\\mods\\gone.pak', enabled: true }] }))
  console.assert(previewRows(snapshot, 'c:/mods')?.length === 1 && !previewRows(snapshot, 'd:/mods'), 'the saved list is for one folder')
  console.assert(!parseSaved('{') && !parseSaved('{"root":"c:/mods","rows":[{}]}'), 'a damaged snapshot never becomes a list')
  console.assert(!previewRows(null, 'c:/mods'), 'the live listing retires even a removed saved row')
}
