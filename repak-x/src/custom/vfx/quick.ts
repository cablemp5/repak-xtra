// repakxtra: Update VFX from a right-click: the window's run for one mod, with a progress toast, sharing the window's lock
import { invoke } from '@tauri-apps/api/core'
import { emit } from '@tauri-apps/api/event'
import { scanPending } from '../scanProgress'
import type { useAlert } from '../../components/AlertHandler'
import { opKind, opText, runOp } from '../opDialogs'
import { endUpdate, ENCRYPTED, mappingsChanged, rawVerdictOf, startUpdates, verdictLabel, verdictsChanged } from '../brokenMods'
import { modKey, nameKey, renameModKey } from '../loadoutStore'
import { renameSource } from '../nexusSource'
import { readFilter } from './filter'
import { fixInUpdater, openUpdater, sendReport, utocOf } from './handoff'
import { NEVER_TOUCH, NEVER_UNSURE, plainToastError, readAhead, readAheadDone, STEPS, fixVfxMod, repairOutcome, type VfxReport } from './pipeline'
import { failText } from './failureText'
import { claimRun, newRunToken, readKeepEncrypted, readNaming, readOriginals, readRepairPolicy, readSafety, releaseRun, runLock, updateFree } from './prefs'
import { modStem } from '../loadoutIdentity'
import { markOwn } from '../ownChanges'
import { fileName } from './updating'
import { RECENTLY_DELETED, openSettings } from '../showInLibrary'

type Alert = ReturnType<typeof useAlert>
let reserved = false // one right-click update at a time in this window, taken before anything is awaited

export const nameOf = (p: string) => modStem(fileName(p)).replace(/(_\d+)?_P$/i, '')
const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? '' : 's'}`

/** The USMAP in use: the one set in the VFX Updater, or the newest from rivals-depot when it has none yet. */
async function findUsmap(): Promise<string | null> {
  const set = await invoke<{ usmapPath?: string | null }>('vfx_get_settings').then(s => s?.usmapPath ?? null).catch(() => null)
  if (set && await invoke<boolean>('vfx_usmap_exists', { path: set }).catch(() => false)) return set
  const r = await invoke<{ localPath?: string | null; skipped?: boolean }>('vfx_check_usmap_update', { force: false }).catch(() => null)
  if (!r?.localPath || r.skipped) return null
  void mappingsChanged()
  return r.localPath
}

/** An update that left nothing to say but that it is done. */
export const cleanUpdate = (r: VfxReport) => r.status === 'fixed' && Boolean(r.placed) && !r.warnings.length && !r.counts.left && !r.counts.ownGame

type Mod = { path: string; utoc_path?: string | null }
/** Several new mods updated in one run: the lock is held from the first to the last, and the Library reads them once. */
export type Batch = { token: string; paths: string[]; held: boolean; read: boolean; placed: boolean; judged: boolean; own: string[] }
export const newBatch = (mods: Mod[]): Batch => ({ token: newRunToken(), held: false, read: false, placed: false, judged: false, own: [],
  paths: mods.filter(m => !rawVerdictOf(m.path)?.reason?.startsWith(ENCRYPTED)).map(m => m.utoc_path || utocOf(m.path)) })
/** Ends the run, also one that stopped part-way: what it did put in place shows, and is judged again. */
export async function endBatch(b: Batch, reload: () => unknown) {
  try {
    if (b.read) await readAheadDone()
    if (b.placed) { markOwn(b.own); await emit('mods_dir_changed').catch(() => {}); await reload() }
  } finally {
    if (b.held) await releaseRun(b.token)
    if (b.judged) await verdictsChanged() // after the lock: a mod whose classes are still to be read waits while it is held
  }
}

/** Updates one VFX mod in place, with a toast for progress and one for the result. `auto` (nobody clicked): 'later' in place of asking, a clean result is the caller's to say, and so is endBatch. */
export async function updateVfxModInPlace(mod: Mod, alert: Alert, reload: () => unknown, auto?: Batch, installedAs?: string | null): Promise<VfxReport | 'later' | undefined> {
  const name = nameOf(mod.path)
  const open = { label: 'Open Mod Updater', onClick: () => openUpdater() }
  const busy = (what?: string | null) => alert.warning(`${name} was not updated`, `${what ?? 'Another mod'} is updating. Try again when it is done.`, { action: open })
  const waitForScan = () => {
    if (!scanPending()) return false
    if (auto) return true
    alert.warning(`${name} was not updated`, 'Finish scanning mods before updating.', { action: open })
    return true
  }
  const later = auto ? 'later' as const : undefined
  if (waitForScan()) return later
  if (reserved) { if (!auto) busy(); return later }
  // repakxtra: the door first, before any dialog: a never-touch mod is left as it is (xtra_never_touch.rs)
  const answer = await invoke<{ path: string; state: string }[]>('xtra_vfx_never_touch', { modPaths: [mod.path] }).catch(() => [])
  const state = answer.find(a => a.path === mod.path)?.state ?? 'unknown' // one that cannot be told is no "no"
  if (state === 'never' && auto) return
  if (state === 'never') { alert.info(`${name} was not updated`, NEVER_TOUCH); return }
  if (state !== 'ordinary') { alert.warning(`${name} was not updated`, NEVER_UNSURE, { action: { label: 'Try again', onClick: () => { void updateVfxModInPlace(mod, alert, reload) } } }); return }
  if (reserved) { if (!auto) busy(); return later }
  reserved = true // asked again after the door's await, and set before the next one: a second click finds it taken
  const token = auto?.token ?? newRunToken()
  let id: number | null = null
  const modPath = mod.utoc_path || utocOf(mod.path)
  const decryptOnly = rawVerdictOf(mod.path)?.reason?.startsWith(ENCRYPTED)
  const again = { label: 'Try again', onClick: () => { void updateVfxModInPlace(mod, alert, reload) } }
  let changed = false, mine: string[] = []
  try {
    const other = auto?.held ? null : await runLock()
    if (other) { if (!auto) busy(other.name); return later } // it holds files of its own: not asked about them
    // asked before anything runs: the game open or the mod loaded asks and waits (opDialogs.tsx), anything else says why
    const ask = (run: boolean) => invoke('xtra_vfx_ready', { ...(decryptOnly && !readKeepEncrypted() ? { rebuild: [], decrypt: [modPath] } : { rebuild: [modPath], decrypt: [] }), run })
    const ready = await (auto ? ask(false).then(() => true) : runOp('update this mod', () => ask(false), { modes: false }))
      .catch(e => {
        if (auto && /^(locked|loaded)$/.test(opKind(e) ?? '')) return 'later' as const // the game is open
        alert.warning(`${name} was not updated`, opText(e), { action: again }); return null })
    if (ready === 'later') return later
    if (!ready) return
    const paks = await invoke<string | null>('get_game_path').then(d => (d ? d.replace(/[\\/][^\\/]*$/, '') : null)).catch(() => null)
    const usmap = await findUsmap()
    if (!paks || !usmap) {
      alert.warning(`${name} was not updated`, !paks ? 'The game folder is not set. Choose it in Settings, then update the mod again.' : 'There are no game mappings yet. Open the Mod Updater to get them.',
        { action: paks ? open : { label: 'Open Settings', onClick: () => openSettings('general') } })
      return
    }
    if (waitForScan()) return later
    if (!(await claimRun(token, name))) {
      if (auto) return later
      const holder = await runLock()
      if (holder) busy(holder.name)
      else if (!waitForScan()) alert.warning(`${name} was not updated`, 'Try again when the scan finishes.', { action: open })
      return
    }
    if (auto) auto.held = true
    if (waitForScan()) return later
    const refused: unknown = await ask(true).then(() => null, e => e ?? 'refused') // its files too, now that no scan reads mods
    const held = refused ? opText(refused) : null
    // held by the game: its end starts this again. By any other program: said, since nothing would tell when it lets go
    if (auto && /^(locked|loaded)$/.test(opKind(refused) ?? '') && await invoke<boolean>('check_game_running').catch(() => false)) return later
    if (held) { alert.warning(`${name} was not updated`, held, { action: again }); return }
    if (waitForScan()) return later
    mine = startUpdates([mod.path])
    id = alert.showAlert({ color: 'default', title: `Updating ${name}`, description: `${STEPS[0]}…`, isLoading: true, duration: 0, progressValue: 0 })
    const originals = readOriginals(), naming = readNaming()
    if (auto && !auto.read && auto.paths.length > 1 && readRepairPolicy() === 'bestEffort') auto.read = await readAhead(auto.paths, { gamePaksPath: paks, usmapPath: usmap, filter: readFilter() })
    const r = await fixVfxMod({
      modPath, mainPath: mod.path, usmapPath: usmap, gamePaksPath: paks, filter: readFilter(), policy: readRepairPolicy(),
      keepName: naming === 'broken', turnOffOriginal: originals !== 'keep', trashOriginal: originals === 'trash',
      safeOff: readSafety() !== 'on' && ['broken', 'vfx', 'risky'].includes(rawVerdictOf(mod.path)?.kind ?? ''), keepEncrypted: readKeepEncrypted(),
      decryptOnly, ownFilesOnly: Boolean(auto), automatic: Boolean(auto), installedAs,
      onStep: s => { if (id !== null) alert.updateToast(id, { description: `Step ${s.step} of ${STEPS.length}: ${s.title}`, progressValue: ((s.step - 0.5) / STEPS.length) * 100 }) },
    })
    if (r.status === 'fixed' && r.placed) {
      // a new name (_UPDATED) moves the loadouts that held the original; with the name kept they already hold the update
      renameModKey(modKey(r.placed.source), modKey(r.placed.fixed))
      renameSource(nameKey(r.placed.source), nameKey(r.placed.fixed), nameKey(r.placed.original)) // its Nexus source on the update and the kept original
      const own = [r.placed.source, r.placed.fixed, r.placed.original]
      if (auto) auto.own.push(...own)
      else { markOwn(own); await emit('mods_dir_changed').catch(() => {}); await reload() }
    }
    if (auto) auto.placed ||= Boolean(r.placed || r.decrypted)
    else if (r.decrypted) await emit('mods_dir_changed').catch(() => {})
    // its Needs update flag goes, or reads Waiting for mappings (xtra_broken.rs, its Outcome kept by the pipeline)
    changed = r.status !== 'cancelled'
    if (id !== null) alert.dismissAlert(id)
    id = null
    if (r.status === 'refused') alert.showAlert({ color: 'warning', duration: 0, title: `${name} was not updated`, description: r.error, ...(r.never ? {} : { action: again }) })
    else if (!auto || !(cleanUpdate(r) || (r.status === 'nothing' && !r.turnedOff && !r.offError))) resultToast(r, name, alert, mod.path)
    return r
  } finally {
    mine.forEach(p => endUpdate(p, changed))
    if (id !== null) alert.dismissAlert(id)
    if (auto) auto.judged ||= changed
    else await releaseRun(token)
    reserved = false
    if (!auto) {
      updateFree()
      if (changed) await verdictsChanged() // after the lock, as in endBatch
    }
  }
}

/** The result, as a new toast: Show report keeps every warning and asset one click away (the VFX Updater shows it). */
export function resultToast(r: VfxReport, name: string, alert: Alert, path: string) {
  const show = { label: 'Show report', onClick: () => { sendReport(r); openUpdater() } }
  if (r.decrypted) {
    alert.showAlert({ color: 'success', duration: 6000, title: `Decrypted: ${name}`, description: "The game's Season 11 check can read it now. The encrypted copy is kept for 7 days in", link: RECENTLY_DELETED })
  } else if (r.status === 'fixed' && r.placed) {
    const warned = r.warnings.length, left = r.counts.left
    const where = left ? 'The original is off and kept for a full update later.' : r.placed.trashed ? 'The original is in Recently deleted.' : r.placed.turnedOff ? 'The original is off.' : ''
    alert.showAlert({
      color: warned || left || r.counts.ownGame ? 'warning' : 'success', duration: warned || left || r.counts.ownGame ? 0 : 6000, title: `${repairOutcome(r)}: ${name}`, action: show, link: !left && r.placed.trashed ? RECENTLY_DELETED : undefined,
      description: [
        r.counts.updated ? `Rebuilt ${plural(r.counts.updated, 'asset')}.` : '',
        left ? `Left out ${plural(left, 'Niagara file')} made for an older game build, so those effects show their usual colors.` : '',
        r.counts.ownGame ? `${plural(r.counts.ownGame, 'Niagara file')} could not be carried and ${r.counts.ownGame === 1 ? 'shows' : 'show'} the game's own colors.` : '',
        r.gray ? `${plural(r.gray, 'material')} may show gray in the game.` : '',
        where, warned ? `${plural(warned, 'warning')} in the report.` : '',
      ].filter(Boolean).join(' '),
    })
  } else if (r.status === 'mappings') {
    alert.showAlert({ color: 'default', duration: 0, title: `${name} is waiting for game mappings`, description: 'Mappings usually arrive within 24 hours of a game update. The mod was not changed.',
      action: { label: 'Open Mod Updater', onClick: () => { fixInUpdater([path], false) } } })
  } else if (r.status === 'nothing' && r.offError) {
    alert.showAlert({ color: 'warning', duration: 0, title: `${name} could not be turned off`, description: `${plainToastError(r.error ?? '')} Safety could not turn it off (${r.offError.replace(/[.!]?\s*$/, '')}), so it is still on.` })
  } else if (r.status === 'nothing') {
    alert.showAlert({ color: r.turnedOff ? 'warning' : 'default', duration: r.turnedOff ? 0 : 6000, title: r.turnedOff ? `${name} was turned off` : `${name} needs no update`,
      description: `${plainToastError(r.error ?? '')}${r.turnedOff ? ' It is off now, so it cannot crash the game.' : ''}` })
  } else {
    // a problem is yellow, never red
    const why = failText(r)
    alert.showAlert({ color: 'warning', duration: 0, title: `${name} was not updated`, description: `${why.text}${why.help ? ' Look for a newer version from its author.' : ''}`, action: { ...show, label: 'Show' } })
  }
}

/** What Check for VFX update found (xtra_vfx_check.rs): the mod's material instances by the game version they were built for. */
export type VfxCheck = { verdict: 'outdated' | 'current' | 'custom' | 'unknown' | 'none'; outdated: string[]; current: string[]; unknown: string[]; oldLayout?: string[]; why?: 'empty' | 'unreadable' | 'elsewhere' | 'layout' | 'classes' | 'names' | 'names_unread' | null }

/** Why a check could not tell, for one material and for several, in words that never guess past what it saw. */
const WHY = {
  empty: ['carries no shader data of its own to compare', 'carry no shader data of their own to compare'],
  unreadable: ["could not be compared, since the game's older files could not be read", "could not be compared, since the game's older files could not be read"],
  elsewhere: ['matches no game version (the modder built it)', 'match no game version (the modder built them)'],
  layout: ["could not have its layout read (no older game mappings read it)", "could not have their layout read (no older game mappings read them)"],
  classes: ['could not be listed by type, so materials not named MI_ may be missing', 'could not be listed by type, so materials not named MI_ may be missing'],
} as const

/** Checks one mod's materials against this game version and the earlier ones still in the game (its flag follows). */
export async function checkVfxMod(path: string): Promise<VfxCheck> {
  const usmap = await findUsmap()
  if (!usmap) throw new Error('There are no game mappings yet. Open the Mod Updater to get them.')
  return invoke<VfxCheck>('xtra_vfx_check', { modPath: path, usmapPath: usmap })
}

/** What a check means, in words: a toast's title and text (the VFX Updater's log uses them too). */
export function checkWords(c: VfxCheck, name: string): { title: string; text: string; color: 'warning' | 'success' | 'default' } {
  if (c.why === 'names') return { color: 'warning', title: `${name} needs a VFX update`, text: "A numbered package name differs from the game's copy. Try the Mod Updater or get a corrected copy from the author." }
  if (c.why === 'names_unread') return { color: 'warning', title: `${verdictLabel('unknown')}: ${name}`, text: "The numbered package names could not be compared with the game's copies." }
  const all = c.outdated.length + c.current.length + c.unknown.length
  const some = (n: number) => (n === all ? (all === 1 ? 'Its material is' : `All ${all} of its materials are`) : `${n} of its ${all} materials ${n === 1 ? 'is' : 'are'}`)
  const layout = c.oldLayout?.length ?? 0
  if (c.verdict === 'outdated' && layout) return { color: 'warning', title: `${name} needs a VFX update`, text: `${some(layout)} stored in an older game build's layout, which can crash the game. The update rewrites ${layout === 1 ? 'it' : 'them'}.` }
  if (c.verdict === 'outdated') return { color: 'warning', title: `${name} needs a VFX update`, text: `${some(c.outdated.length)} still built for an earlier game version.` }
  if (c.verdict === 'current') return { color: 'success', title: `${name} is up to date`, text: `${all === 1 ? 'Its material is' : `All ${all} of its materials are`} built for this game version.` }
  if (c.verdict === 'custom') return { color: 'default', title: `${name} uses its own materials`, text: `${some(c.unknown.length)} built by the modder, so ${c.unknown.length === 1 ? 'it matches' : 'they match'} no game version. ${all - c.unknown.length ? 'The rest are built for this game version, and every' : 'Every'} layout reads correctly. Nothing here needs an update.` }
  if (c.verdict === 'unknown' && !c.unknown.length) return { color: 'warning', title: `${verdictLabel('unknown')}: ${name}`, text: 'Its files could not be listed by type. Some materials may not have been checked. This is a precaution, not a confirmed fault.' }
  if (c.verdict === 'unknown') {
    const one = c.unknown.length === 1
    return { color: 'warning', title: `${verdictLabel('unknown')}: ${name}`, text: `${one ? 'Its material' : `${c.unknown.length} of its materials`} ${WHY[c.why ?? 'elsewhere'][one ? 0 : 1]}. This is a precaution, not a confirmed fault or a required repair.` }
  }
  return { color: 'default', title: `${name} has nothing to check`, text: 'It has no material instances of the game\'s.' }
}

/** Right-click > Check for VFX update: one mod, with a toast while it runs and one for what it found. */
export async function checkVfxModInPlace(mod: { path: string; utoc_path?: string | null }, alert: Alert, reload: () => unknown) {
  const name = nameOf(mod.path)
  const id = alert.showAlert({ color: 'default', title: `Checking ${name}`, description: 'Comparing its materials with this game version and the earlier ones.', isLoading: true, duration: 0 })
  try {
    const c = await checkVfxMod(mod.path)
    alert.dismissAlert(id)
    const w = checkWords(c, name)
    const update = { label: 'Update', onClick: () => { void updateVfxModInPlace(mod, alert, reload) } }
    alert.showAlert({ color: w.color, duration: c.verdict === 'outdated' ? 0 : 6000, title: w.title, description: w.text, action: c.verdict === 'outdated' ? update : undefined })
    await verdictsChanged() // its Needs VFX update flag follows the check
  } catch (e) {
    alert.dismissAlert(id)
    alert.warning(`${name} was not checked`, String(e instanceof Error ? e.message : e))
  }
}

if (import.meta.env.DEV) {
  const said = (unknown: string[], why: VfxCheck['why']) => checkWords({ verdict: 'unknown', outdated: [], current: [], unknown, why }, 'A').text
  const uncertain = checkWords({ verdict: 'unknown', outdated: [], current: [], unknown: ['custom'], why: 'elsewhere' }, 'A')
  console.assert(uncertain.title === 'Safety unknown: A' && uncertain.color === 'warning' && uncertain.text.includes('not a confirmed fault'), 'unverified compatibility is a precaution, not a required repair')
  console.assert(checkWords({ verdict: 'unknown', outdated: [], current: [], unknown: [], why: 'classes' }, 'A').title === 'Safety unknown: A', 'unreadable asset lists use the same inconclusive wording')
  console.assert(said(['e'], 'empty').startsWith('Its material carries no shader data of its own to compare'), 'one, no shader data')
  console.assert(said(['a', 'b'], 'elsewhere').startsWith('2 of its materials match no game version (the modder built them)'), 'several, built by the modder')
  const own = checkWords({ verdict: 'custom', outdated: [], current: ['a'], unknown: ['b', 'c'], why: 'elsewhere' }, 'A')
  console.assert(own.title === 'A uses its own materials' && own.color === 'default' && own.text.startsWith('2 of its 3 materials are built by the modder'), 'the modder\'s own materials are no warning', own.text)
}
