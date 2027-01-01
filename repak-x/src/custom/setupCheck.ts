import { LOADER_NAME } from './edition'
import { noteGalactaCheck } from './setupReport'
import type { BypassState } from './setupStatus'
import { savedItem } from './storageCarryOver'

type FileCheck = { name: string; place: string; size: number; sha256: string; found: 'missing' | 'same' | 'old' | 'other' | 'blocked' }
export type Bypass = { state: BypassState; files: FileCheck[] }
export type Galacta = { installed: string | null; file: string | null; disabled: boolean; latest: string | null; published: string | null; notes: string | null; url: string | null; up_to_date: boolean | null; other_loader: string | null }
/** What is wrong with the loader, for Setup's warning and the header dot: missing, off, or another loader on too. Another one on instead is a choice. */
export const loaderProblem = (g: Galacta) => g.other_loader ? (g.installed && !g.disabled ? `${g.other_loader} is on too. Two loaders load the same mods twice, so turn one off in the Library.` : null)
  : !g.installed ? `${LOADER_NAME} is not installed. Galacta versions of mods and in-game skin swapping need it.`
  : g.disabled ? `${LOADER_NAME} is off. Galacta versions of mods do not load until it is on.` : null

export const AUTO_KEY = 'repakxtra.setup.autoCheck'
export const autoCheck = () => savedItem(AUTO_KEY) !== '0'

let lastCheck: Galacta | null = null // the newest online Galacta check this run: Setup opens knowing it
export const remember = (g: Galacta) => { if (g.latest) { lastCheck = g; noteGalactaCheck(g) } return g }
/** The offline status with the last online check's release info, while Galacta is still where that check found it. */
export const withLastCheck = (g: Galacta): Galacta => lastCheck && !g.latest && lastCheck.installed === g.installed
  ? { ...g, latest: lastCheck.latest, published: lastCheck.published, notes: lastCheck.notes, url: lastCheck.url, up_to_date: lastCheck.up_to_date }
  : g
export const forgetCheck = () => { lastCheck = null }
