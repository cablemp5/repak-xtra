// repakxtra: a window to pick, sound by sound, which mod's version wins, then write one merged mod
import { useEffect, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { Combine } from 'lucide-react'
import { MergeSoundsWindow } from './laterScreens'
import { modBase } from './loadoutIdentity'

export type Picks = Record<string, Record<string, string>> // sound key -> sound id -> the picked mod's path
type Info = { name: string; sources: string[]; picks: Picks }
export type Open = { paths: string[]; name?: string; picks?: Picks; replace?: string }

const EVENT = 'repakxtra-merge-sounds'
/** Opens the window for these mods (from the selection bar, or a merged pack's Change picks). */
export const openMergeSounds = (o: Open) => window.dispatchEvent(new CustomEvent<Open>(EVENT, { detail: o }))

export const name = (p: string) => modBase(p.split(/[\\/]/).pop()!).replace(/_\d+_P$/i, '')
export const list = (xs: string[]) => xs.length < 3 ? xs.join(' and ') : `${xs.slice(0, -1).join(', ')}, and ${xs[xs.length - 1]}`
const isAudio = (d?: { mod_type?: string; category?: string }) => /Audio/.test(d?.mod_type ?? '') || d?.category === 'Audio'

/** The selection bar's Merge sounds: shown when two or more of the selected mods are sound mods. */
export function MergeSoundsButton({ paths, details }: { paths: string[]; details: Record<string, { mod_type?: string; category?: string } | undefined> }) {
  const sounds = paths.filter(p => isAudio(details[p]))
  if (sounds.length < 2) return null
  return (
    <button type="button" className="btn-ghost bulk-merge-sounds" onClick={() => openMergeSounds({ paths: sounds })}
      title="Merge these sound mods into one pack, so sounds that clash both play, and pick whose version plays where they change the same sound">
      <Combine size={16} aria-hidden="true" /><span className="bulk-btn-label">Merge sounds</span>
    </button>
  )
}

/** Mounted once in the app: the window, opened by openMergeSounds. `onDone` reloads the mod list. */
export function MergeSoundsHost({ onDone }: { onDone: () => void }) {
  const [open, setOpen] = useState<Open | null>(null)
  useEffect(() => {
    const on = (e: Event) => setOpen((e as CustomEvent<Open>).detail)
    window.addEventListener(EVENT, on)
    invoke('sound_merge_cleanup').catch(() => undefined) // the earlier automatic merger's pak and setting, once
    return () => window.removeEventListener(EVENT, on)
  }, [])
  return open ? <MergeSoundsWindow key={open.paths.join('|')} open={open} onClose={() => setOpen(null)} onDone={onDone} /> : null
}

/** A merged pack's details: what it was made from, and Change picks. Nothing for any other mod. */
export function MergedPackNote({ path }: { path: string }) {
  const [info, setInfo] = useState<Info | null>(null)
  useEffect(() => {
    let live = true
    invoke<Info | null>('sound_merge_info', { path }).then(i => { if (live) setInfo(i) }).catch(() => undefined)
    return () => { live = false }
  }, [path])
  if (!info) return null
  return (
    <div className="detail-section sound-merge-note">
      <h3>Sounds</h3>
      <p>Merged from {info.sources.length ? list(info.sources.map(name)) : 'mods that are gone now'}.</p>
      {info.sources.length > 1 && (
        <button type="button" className="mod-preview-btn" onClick={() => openMergeSounds({ paths: info.sources, name: info.name, picks: info.picks, replace: path })}>
          <Combine size={14} aria-hidden="true" />Change picks
        </button>
      )}
    </div>
  )
}
