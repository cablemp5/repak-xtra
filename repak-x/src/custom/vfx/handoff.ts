// repakxtra: mods handed to the VFX window through localStorage, not a repakxtra.* key, which devStorage would copy to the shared file
import type { VfxReport } from './pipeline'
import { raiseWindow } from '../raiseWindow'

const KEY = 'repakxtra-vfx:queue'

/** `banner`: the app's own list (the update banner, a notice), never a Send by the user: a mod dismissed since stays out */
export type Handoff = { paths: string[]; start: boolean; at: number; banner?: boolean }
export type Fixed = { from: string; to: string; /** loadouts move from the original to the update (a no-op when the update kept the name) */ swap: boolean; /** where the original went (_BROKEN, _ORIGINAL, or kept) */ original?: string }
export const FIXED_EVENT = 'repakxtra:vfx-fixed'
/** the updater never deletes itself: Failed Delete asks the Library, which hears back which mods went */
export const DELETE_EVENT = 'repakxtra:vfx-delete'
export const DELETED_EVENT = 'repakxtra:vfx-deleted'
// Only the initial request carries paths. An id alone asks for status, or tells the updater to check disk.
export type DeleteMessage = { id: string; paths?: string[] }
export function deleteAction(request: DeleteMessage, active?: string, last?: string): 'wait' | 'check' | string[] {
  if (!request?.id || typeof request.id !== 'string' || active === request.id) return 'wait'
  if (active || last === request.id || !Array.isArray(request.paths)) return 'check'
  const paths = request.paths.filter(p => typeof p === 'string')
  return paths.length ? paths : 'check'
}
/** The Mod Updater finished its batch: the main window says so in a toast, since the updater is a window of its own. */
export type BatchDone = { text: string; problem: boolean }
export const BATCH_DONE_EVENT = 'repakxtra:vfx-batch-done'

export const sendToVfx = (paths: string[], start: boolean, banner = false) => localStorage.setItem(KEY, JSON.stringify({ paths, start, at: Date.now(), banner } satisfies Handoff))

/** The VFX window asks the main window to open a loadout's page (VfxNotice.tsx listens there), and brings it forward. */
export const OPEN_LOADOUT_EVENT = 'repakxtra:open-loadout'
export async function openLoadoutInMain(id: string) {
  const { emitTo } = await import('@tauri-apps/api/event')
  await emitTo('main', OPEN_LOADOUT_EVENT, id).catch(() => {})
}

/** The same for a mod, shown in the main window's Library. */
export const SHOW_MOD_EVENT = 'repakxtra:show-mod'
export async function showModInMain(path: string) {
  const { emitTo } = await import('@tauri-apps/api/event')
  await emitTo('main', SHOW_MOD_EVENT, path).catch(() => {})
}

/** Opens the VFX window, or brings it forward. */
export async function openVfxWindow() {
  const { WebviewWindow } = await import('@tauri-apps/api/webviewWindow')
  const existing = await WebviewWindow.getByLabel('vfx-updater')
  if (existing) return raiseWindow(existing)
  const w = new WebviewWindow('vfx-updater', { url: '/vfx-updater', title: 'Mod Updater', width: 760, height: 820, minWidth: 600, minHeight: 560, center: true, resizable: true, decorations: false, visible: false })
  // repakxtra: the window fails after this returns, so App hears it as an event and says it (every opener, one toast)
  w.once('tauri://error', e => { console.error('[VFX] Failed to create window:', e); window.dispatchEvent(new CustomEvent(VFX_WINDOW_FAILED, { detail: String((e as { payload?: unknown }).payload ?? e) })) })
}
/** window event: the Mod Updater window could not be made (detail: the error) */
export const VFX_WINDOW_FAILED = 'repakxtra:vfx-window-failed'

/** Hands mods to the VFX window and opens it: `start` updates them at once (the Update VFX mods notice). */
export async function fixInVfxWindow(paths: string[], start: boolean, banner = false) {
  if (paths.length) sendToVfx(paths, start, banner)
  await openVfxWindow()
}

/** The waiting handoff, taken (removed) so it is acted on once. */
export function takeHandoff(): Handoff | null {
  const raw = localStorage.getItem(KEY)
  if (!raw) return null
  localStorage.removeItem(KEY)
  try {
    const h = JSON.parse(raw)
    return Array.isArray(h?.paths) ? { paths: h.paths.filter((p: unknown) => typeof p === 'string'), start: Boolean(h.start), at: Number(h.at) || 0, banner: Boolean(h.banner) } : null
  } catch { return null }
}

export const onHandoff = (fn: (h: Handoff) => void) => {
  const listener = (e: StorageEvent) => { if (e.key === KEY && e.newValue) { const h = takeHandoff(); if (h) fn(h) } }
  window.addEventListener('storage', listener)
  return () => window.removeEventListener('storage', listener)
}

/** A right-click update's report (quick.ts), shown in the VFX window under its mod: Show report, or a failure's Open. */
const REPORT = 'repakxtra-vfx:report'
export const sendReport = (report: VfxReport) => localStorage.setItem(REPORT, JSON.stringify({ report, at: Date.now() }))
/** The waiting report, taken (removed) so it is shown once. */
export function takeReport(): VfxReport | null {
  const raw = localStorage.getItem(REPORT)
  if (!raw) return null
  localStorage.removeItem(REPORT)
  try { const r = JSON.parse(raw)?.report; return r && typeof r.mod === 'string' ? r as VfxReport : null } catch { return null }
}
export const onReport = (fn: (r: VfxReport) => void) => {
  const listener = (e: StorageEvent) => { if (e.key === REPORT && e.newValue) { const r = takeReport(); if (r) fn(r) } }
  window.addEventListener('storage', listener)
  return () => window.removeEventListener('storage', listener)
}

/** The utoc beside a mod's main file, which the fix reads (a mod record's utoc_path, or its .pak / .bak_repak). */
export const utocOf = (path: string) => (/\.utoc$/i.test(path) ? path : `${path.replace(/(\.pak)?(\.bak_repak|\.pak_disabled)?$/i, '')}.utoc`)

if (import.meta.env.DEV) {
  const request = { id: 'first', paths: ['mod.pak'] }
  const status = { id: request.id }
  console.assert(Array.isArray(deleteAction(request)), 'only the first request starts a deletion')
  console.assert(deleteAction(status, request.id) === 'wait' && deleteAction(request, request.id) === 'wait', 'the game-close prompt keeps the request active')
  console.assert(deleteAction(status) === 'check' && deleteAction(request, undefined, request.id) === 'check', 'a reload or lost reply checks disk without replaying Delete')
  console.assert(utocOf('C:/m/A_9999999_P.bak_repak') === 'C:/m/A_9999999_P.utoc' && utocOf('C:/m/A_P.pak') === 'C:/m/A_P.utoc', 'utoc beside on and off mods')
  console.assert(utocOf('C:/m/A_P.utoc') === 'C:/m/A_P.utoc', 'a utoc stays')
}
