import { useEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { Wrench } from 'lucide-react'
import type { useAlert } from '../components/AlertHandler'
import { LOADER_NAME } from './edition'
import type { Install } from './InstallPicker'
import { BlenderDialog, SetupPanel } from './laterScreens'
import { isNewerKit } from './previewKit'
import { checkBannedPlugins } from './safetyScan'
import { type Bypass, type Galacta, autoCheck, forgetCheck, loaderProblem, remember } from './setupCheck'
import { checkSnapshotLoss } from './SnapshotCard'
import { blenderPreviews } from './uiPrefs'

type Alert = ReturnType<typeof useAlert>
let startupChecked = false
let bypassToastShown = false

/** Header button. Shows a dot when the bypass is missing or Galacta has an update, and checks once at start. */
export default function SetupButton({ alert, gamePath, onPickInstall }: { alert: Alert; gamePath: string; onPickInstall: (i: Install) => Promise<unknown> }) {
  const [open, setOpen] = useState(false)
  const [focus, setFocus] = useState<string | null>(null)
  const [attention, setAttention] = useState(false)
  const [warn, setWarn] = useState(false) // the loader is missing, off, or another one is on too: a yellow dot
  const checkLoader = () => invoke<Galacta>('setup_galacta_status', { online: false }).then(g => { setWarn(Boolean(loaderProblem(g))); return g }).catch(() => {})
  const firstCheck = useRef<ReturnType<typeof checkLoader>>(undefined)
  useEffect(() => {
    firstCheck.current = checkLoader()
    const un = listen('mods_dir_changed', checkLoader) // turned on or off in the Library
    return () => { void un.then(off => off()) }
  }, [])
  useEffect(() => { // openPreviewSetup (previews.tsx): a Generate button on a PC without the preview kit
    const show = (e: Event) => { setFocus((e as CustomEvent<string>).detail ?? null); setOpen(true) }
    window.addEventListener('repakxtra-open-setup', show)
    return () => window.removeEventListener('repakxtra-open-setup', show)
  }, [])

  const recheck = () => { checkLoader(); invoke<Bypass>('setup_bypass_status').then(b => setAttention(b.state !== 'installed')).catch(() => {}) }
  useEffect(() => {
    const changed = () => { forgetCheck(); recheck() } // Galacta can be another version now
    window.addEventListener('bypass-changed', changed)
    return () => window.removeEventListener('bypass-changed', changed)
  }, [])
  useEffect(() => {
    invoke<Bypass>('setup_bypass_status').then(b => {
      if (b.state !== 'installed') setAttention(true)
      if (b.state !== 'outdated' || bypassToastShown) return
      bypassToastShown = true   // once per app start, like the update toasts below
      const id = alert.info('Signature bypass update', 'A newer version is out. It also works with the performance DLC launcher.', {
        duration: 12000,
        action: { label: 'Update', onClick: () => { alert.dismissAlert(id); setOpen(true) } },
      })
    }).catch(() => {})
    checkSnapshotLoss(alert, () => { setFocus('snapshots'); setOpen(true) }) // repakxtra: files gone since the newest snapshot
    checkBannedPlugins(alert, () => { setFocus('safety'); setOpen(true) }) // repakxtra: a plugin the anti-cheat notice names
    if (!autoCheck() || startupChecked) return
    startupChecked = true   // once per app start, even when React mounts this twice
    // not installed here: no update to tell of, so its release is not asked for or downloaded
    Promise.resolve(firstCheck.current).then(here => here && !here.installed ? null : invoke<Galacta>('setup_galacta_status', { online: true })).then(g => {
      if (!g) return
      remember(g)
      if (!g.installed || g.up_to_date !== false) return
      setAttention(true)
      const id = alert.info(`${LOADER_NAME} update`, `${g.latest} is out.`, {
        duration: 12000,
        action: { label: 'Update', onClick: () => { alert.dismissAlert(id); setOpen(true) } },
      })
    }).catch(() => {})   // offline: no update check, no noise
    // An installed preview kit with a newer release: the same kind of toast, opening Setup at its card
    if (!blenderPreviews()) return
    Promise.all([invoke<{ version: string | null }>('preview_kit_status'), invoke<{ version: string } | null>('preview_kit_latest')]).then(([k, r]) => {
      if (!blenderPreviews() || !k.version || !r || !isNewerKit(r.version, k.version)) return
      setAttention(true)
      const id = alert.info('Preview kit update', `Kit v${r.version} is out (you have v${k.version}).`, {
        duration: 12000,
        action: { label: 'Update', onClick: () => { alert.dismissAlert(id); setOpen(true) } },
      })
    }).catch(() => {})
  }, [])

  return (
    <>
      <button type="button" className="btn-settings su-btn" data-tour="setup-btn" data-hotkey="Ctrl+S" onClick={() => setOpen(true)} title="What the game needs to load mods" aria-label={attention || warn ? "Setup, needs attention" : "Setup"}>
        <Wrench size={16} /> <span className="hdr-label">Setup</span> {(attention || warn) && <i className={`su-dot${warn ? ' is-warn' : ''}`} aria-label="Needs attention" />}
      </button>
      {open && (focus === 'blender'
        ? <BlenderDialog alert={alert} onClose={() => { setOpen(false); setFocus(null) }} />
        : <SetupPanel alert={alert} focus={focus} gamePath={gamePath} onPickInstall={onPickInstall} onClose={() => { setOpen(false); setFocus(null); recheck(); checkLoader() }} />)}
    </>
  )
}
