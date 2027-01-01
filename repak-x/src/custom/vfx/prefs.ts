// repakxtra: the VFX Updater's choices, and the run lock: every run shares one temp folder that make_dirs clears
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'

export const TURN_OFF = 'repakxtra.vfx.turnOff' // an older key: '1' turned originals off, '0' left them on
export const KEEP_NAME = 'repakxtra.vfx.keepName' // '0': updates end in _UPDATED
export const ORIGINALS = 'repakxtra.vfx.originals' // what happens to an original: off, trash or keep
export type Naming = 'broken' | 'updated'
export type Originals = 'off' | 'trash' | 'keep'

export const SAFE_OFF = 'repakxtra.vfx.safeOff' // a known crasher nothing rebuilds: '1' (or an old 'trash') turns it off, '0' leaves it on
export type Safety = 'off' | 'on'
/** a known crasher nothing rebuilds is off by default or left on; never deleted, and a failed update is never turned off */
export const readSafety = (): Safety => (localStorage.getItem(SAFE_OFF) === '0' ? 'on' : 'off')
/** turns the mod off (xtra_safe_off.rs) and returns its new path, or null if already off; its Needs update flag stays */
export async function retireUnsafe(modPath: string, reason: string, snapshot?: string): Promise<string | null> {
  return invoke<string | null>('xtra_vfx_turn_off', { modPath, reason, snapshot })
}
export const REPAIR_POLICY = 'repakxtra.vfx.repairPolicy'
export type RepairPolicy = 'strict' | 'bestEffort'
/** Best effort (the default): a candidate that passes the checks goes in, partial or not. Strict installs only what it can prove whole. */
export const readRepairPolicy = (): RepairPolicy => (localStorage.getItem(REPAIR_POLICY) === 'strict' ? 'strict' : 'bestEffort')
export const KEEP_ENCRYPTED = 'repakxtra.vfx.keepEncrypted' // '1': encrypted mods stay encrypted (an update is encrypted again)
/** encrypted mods stay encrypted when on; off by default, since the game's file check reports them and updates decrypt */
export const readKeepEncrypted = () => localStorage.getItem(KEEP_ENCRYPTED) === '1'
export const readNaming = (): Naming => (localStorage.getItem(KEEP_NAME) === '0' ? 'updated' : 'broken')
export function readOriginals(): Originals {
  return originalsChoice(localStorage.getItem(ORIGINALS), localStorage.getItem(TURN_OFF))
}
export function originalsChoice(v?: string | null, old?: string | null): Originals {
  if (v === 'off' || v === 'trash' || v === 'keep') return v
  return old === '1' ? 'off' : old === '0' ? 'keep' : 'trash' // untouched: the original goes to Recently deleted, out of the way and one click back
}

void invoke('xtra_vfx_page_loaded').catch(() => {}) // before this page can start a run: one from before a reload is gone

export type RunLock = { token: string; window: string; name?: string | null }
/** A fresh token for one run. */
export const newRunToken = () => `${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 10)}`
/** Takes the lock for this run (or renews what it is updating). False when another run holds it. */
export const claimRun = (token: string, name?: string) => invoke<boolean>('xtra_vfx_claim', { token, name: name ?? null }).catch(() => false)
export const releaseRun = (token: string) => invoke('xtra_vfx_release', { token }).catch(() => {})
/** The run holding the lock now, if any. */
export const runLock = () => invoke<RunLock | null>('xtra_vfx_lock').catch(() => null)
let active = false
const ACTIVE = 'xtra-update-active'
/** Whether the Mod Updater page has an update on its way: the lock is held only while mods change, this from the press to the end. */
export const updateActive = () => active
export const setUpdateActive = (on: boolean) => { if (on !== active) void invoke('xtra_vfx_active', { on }).catch(() => {}); active = on; window.dispatchEvent(new Event(ACTIVE)) }
export const onUpdateActive = (fn: () => void) => { window.addEventListener(ACTIVE, fn); return () => window.removeEventListener(ACTIVE, fn) }
/** This window's own update let go of its place without a run: its lock never said so. */
export const UPDATE_FREE = 'xtra-update-free'
export const updateFree = () => { window.dispatchEvent(new Event(UPDATE_FREE)) }
/** Calls fn with the holder whenever the lock is taken or let go, in any window. */
export function onRunChange(fn: (held: RunLock | null) => void) {
  const un = listen<RunLock | null>('vfx_lock_changed', e => fn(e.payload ?? null))
  return () => { un.then(f => f()) }
}
