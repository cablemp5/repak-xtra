// repakxtra: mods handed to the Mod Updater page through localStorage, not a repakxtra.* key, which devStorage would copy to the shared file
import type { VfxReport } from './pipeline'
import { modalOpen } from '../dialogFocus'
import { setView } from '../loadoutStore'

const KEY = 'repakxtra-vfx:queue'

/** Whether the updater is what the user looks at. */
export const updaterInFront = () => document.documentElement.dataset.view === 'updater' && !modalOpen()
/** localStorage tells only other windows about a change, and the page reads it in this one. */
const hand = (key: string, value: string) => {
  localStorage.setItem(key, value)
  window.dispatchEvent(new StorageEvent('storage', { key, newValue: value }))
}

/** `banner`: the app's own list (the update banner, a notice), never a Send by the user: a mod dismissed since stays out */
export type Handoff = { paths: string[]; start: boolean; at: number; banner?: boolean }
export type Fixed = { from: string; /** the next one lists the mods: they come faster than the Library can */ deferReload?: boolean }
export const FIXED_EVENT = 'repakxtra:vfx-fixed'
/** What the updater is doing, drawn by its page and the banner (updaterText.ts): starting waits for its lists, blocked never started, idle was cancelled. */
export type Progress = { phase: 'starting' | 'game' | 'running' | 'done' | 'failed' | 'blocked' | 'idle'; total: number
  at?: number; name?: string; why?: string
  /** of the total: updated (fully or in part), waiting for the game's new files, can't be updated (of those: turned off, on and may crash the game), and not in yet though another try may pass (`why`: what was in the way) */
  fixed?: number; partial?: number; waiting?: number; failed?: number; off?: number; risky?: number; retry?: number }
export const PROGRESS_EVENT = 'repakxtra:vfx-progress'
/** Asks the updater to stop: a run after its current step, a wait at once. */
export const STOP_EVENT = 'repakxtra:vfx-stop'

export const sendToVfx = (paths: string[], start: boolean, banner = false) => hand(KEY, JSON.stringify({ paths, start, at: Date.now(), banner } satisfies Handoff))

/** Another window asks the main window to open a loadout's page (VfxNotice.tsx listens there), and brings it forward. */
export const OPEN_LOADOUT_EVENT = 'repakxtra:open-loadout'
export async function openLoadoutInMain(id: string) {
  const { emitTo } = await import('@tauri-apps/api/event')
  await emitTo('main', OPEN_LOADOUT_EVENT, id).catch(() => {})
}

/** Shows the Mod Updater page. */
export function openUpdater() {
  window.dispatchEvent(new Event(UPDATER_SHOWN))
  setView('updater')
}
/** window event: the Mod Updater page opens, so App closes the dialogs over it */
export const UPDATER_SHOWN = 'repakxtra:updater-shown'

/** Runs once mods or a report are handed over, so the page can load and take them. */
export const onHanded = (fn: () => void) => {
  const listener = (e: StorageEvent) => { if ((e.key === KEY || e.key === REPORT) && e.newValue) fn() }
  window.addEventListener('storage', listener)
  return () => window.removeEventListener('storage', listener)
}

/** Hands mods to the updater and opens it: `start` updates them at once. */
export function fixInUpdater(paths: string[], start: boolean, banner = false) {
  if (paths.length) sendToVfx(paths, start, banner)
  openUpdater()
}

/** A press of Update the updater never took (it did not open) starts nothing later. */
const START_MS = 60_000
/** The waiting handoff, taken (removed) so it is acted on once. */
export function takeHandoff(): Handoff | null {
  const raw = localStorage.getItem(KEY)
  if (!raw) return null
  localStorage.removeItem(KEY)
  try {
    const h = JSON.parse(raw)
    return Array.isArray(h?.paths) ? { paths: h.paths.filter((p: unknown) => typeof p === 'string'), start: Boolean(h.start) && Date.now() - Number(h.at) < START_MS, at: Number(h.at) || 0, banner: Boolean(h.banner) } : null
  } catch { return null }
}

export const onHandoff = (fn: (h: Handoff) => void) => {
  const listener = (e: StorageEvent) => { if (e.key === KEY && e.newValue) { const h = takeHandoff(); if (h) fn(h) } }
  window.addEventListener('storage', listener)
  return () => window.removeEventListener('storage', listener)
}

/** A right-click update's report (quick.ts), shown on the page under its mod: Show report, or a failure's Open. */
const REPORT = 'repakxtra-vfx:report'
export const sendReport = (report: VfxReport) => hand(REPORT, JSON.stringify({ report, at: Date.now() }))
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
  console.assert(utocOf('C:/m/A_9999999_P.bak_repak') === 'C:/m/A_9999999_P.utoc' && utocOf('C:/m/A_P.pak') === 'C:/m/A_P.utoc', 'utoc beside on and off mods')
  console.assert(utocOf('C:/m/A_P.utoc') === 'C:/m/A_P.utoc', 'a utoc stays')
}
