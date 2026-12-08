// repakxtra: Update VFX from a right-click (the Library's menu, a loadout page's rows): the VFX Updater's run for one mod,
// right where it is, with no window to open. A toast follows the steps on a progress bar, then a fresh toast says what
// happened (a fresh one, so closing the progress toast never hides a failure); Show report opens the VFX Updater on the
// whole report. It uses the window's choices (Advanced > Names and Originals) and its USMAP, and takes the backend run
// lock (prefs.ts), so it never runs beside the window or beside another right-click update. When the update gets a new
// name, the loadouts that held the original hold it.
import { useSyncExternalStore } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { emit } from '@tauri-apps/api/event'
import type { useAlert } from '../../components/AlertHandler'
import { opText, runOp } from '../opDialogs'
import { ENCRYPTED, devSeed, rawVerdictOf, verdictLabel, verdictOf, verdictsChanged } from '../brokenMods'
import { noticeKey, reasonHash } from '../updateDismiss'
import { modKey, nameKey, renameModKey } from '../loadoutStore'
import { renameSource } from '../nexusSource'
import { readFilter } from './filter'
import { fixInVfxWindow, openVfxWindow, sendReport, utocOf } from './handoff'
import { plainToastError, STEPS, fixVfxMod, repairOutcome, type VfxReport } from './pipeline'
import { claimRun, newRunToken, readKeepEncrypted, readNaming, readOriginals, readRepairPolicy, readSafety, releaseRun, runLock } from './prefs'
import { modStem } from '../loadoutIdentity'
import { RECENTLY_DELETED, openSettings } from '../showInLibrary'

type Alert = ReturnType<typeof useAlert>
let reserved = false // one right-click update at a time in this window, taken before anything is awaited

// the mod a right-click update is working on (its path without the extension, so on and off match): its name shimmers
// in the Library and on loadout pages while the toast follows the steps
let updating: string | null = null
const watchers = new Set<() => void>()
const fileKey = (p: string) => modStem(p.replace(/\\/g, '/')).toLowerCase()
const setUpdating = (path: string | null) => { updating = path && fileKey(path); watchers.forEach(f => f()) }
const watch = (f: () => void) => { watchers.add(f); return () => { watchers.delete(f) } }
/** Whether a right-click update is working on the mod at `path` (any of its files). */
export const useVfxUpdating = (path?: string | null) => useSyncExternalStore(watch, () => Boolean(path && updating === fileKey(path)))
const fileName = (p: string) => p.replace(/\\/g, '/').split('/').pop() ?? p
const nameOf = (p: string) => modStem(fileName(p)).replace(/(_\d+)?_P$/i, '')
const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? '' : 's'}`

/** Whether the VFX Updater can update a mod: VFX, or any mod with a material instance (MI_*.uasset) or a KO prompt
 *  (WBP_Battle_Kill_*.uasset), as xtra_vfx.rs `updatable` decides (a skin's glow or shine material sorts as Mesh or Texture).
 *  A Needs VFX update flag counts too: the backend finds material instances by class (a UI material named M_..._Inst). */
// a mod that may crash for what no update rebuilds (a mesh with more bones than its skeleton) is never offered one, nor a
// screen shake or FOV slider mod (update_guarded, which the backend works out from the mod's whole file list: the
// Library's own list is shortened, xtra_library_files.rs), nor a Broken one (none of what it replaces is in the game, or
// the game cannot read its textures: an update rebuilds neither). All read the verdict itself, whatever the user dismissed
export const canUpdateVfx = (d?: { category?: string; files?: string[]; update_guarded?: boolean } | null, path?: string) => {
  const v = path !== undefined ? rawVerdictOf(path) : undefined
  return !d?.update_guarded && !v?.guarded && !v?.offOnly && v?.kind !== 'broken' && (
    d?.category === 'VFX' || Boolean(d?.files?.some(f => /^(mi_|wbp_battle_kill_).*\.uasset$/i.test(fileName(f)))) || v?.kind === 'vfx')
}

/** Whether the Library offers Send to Mod Updater for a mod: never a screen shake or FOV slider mod, by the backend's
 *  answer from its whole file list (the Mod Updater would refuse it). */
export const canSendToUpdater = (d?: { update_guarded?: boolean } | null) => Boolean(d) && !d!.update_guarded // details not read yet: not offered

if (import.meta.env.DEV) {
  console.assert(!canSendToUpdater({ update_guarded: true }) && canSendToUpdater({ update_guarded: false }), 'Send to Mod Updater is never offered on a screen shake or FOV slider mod')
  console.assert(!canSendToUpdater(undefined) && !canSendToUpdater(null), 'nor before its details are read (not known to be neither)')
  console.assert(canUpdateVfx({ category: 'VFX' }) && canUpdateVfx({ category: 'Texture', files: ['Marvel\\Content\\X\\mi_Body_Glow.uasset'] }), 'VFX or a material instance')
  console.assert(!canUpdateVfx({ category: 'Texture', files: ['a/T_Body.uasset', 'a/MI_Body.uexp', 'a/Mission_MI_01.bnk'] }) && !canUpdateVfx(undefined), 'no material instance')
  console.assert(canUpdateVfx({ category: 'UI', files: ['Marvel/Content/Marvel/UI/Blueprints/Battle/Custom/1026/WBP_Battle_Kill_1026_V3.uasset'] }), 'a KO prompt')
  // the Library's shortened list of a screen shake mod can lack every camera shake: the backend's answer decides
  const shortList = ['Marvel/Content/Marvel/VFX/Particles/NS_Hit.uasset', 'Marvel/Content/Marvel/VFX/Materials/MI_Hit.uasset']
  console.assert(!canUpdateVfx({ category: 'VFX', files: shortList, update_guarded: true }) && canUpdateVfx({ category: 'VFX', files: shortList, update_guarded: false }), 'a screen shake or FOV slider mod is never offered an update, by the backend answer')
  console.assert(canUpdateVfx({ category: 'VFX', files: ['Marvel/Content/Marvel/VFX/noshake_glow/MI_Glow.uasset'] }), 'never by its name')
  // a mod whose notice the user dismissed is offered no more than its verdict allows: the badge goes, Turn off only stays
  if (devSeed) {
    const p = 'C:/G/~mods/Mesh_9999999_P.pak', g = 'C:/G/~mods/Shake_9999999_P.pak', b = 'C:/G/~mods/Gone_9999999_P.pak'
    const restore = devSeed([{ path: p, kind: 'risky', reason: 'x', offOnly: true, stamp: 's' }, { path: g, kind: 'vfx', reason: 'x', guarded: true, offOnly: true, stamp: 't' }, { path: b, kind: 'broken', reason: 'x', stamp: 'u' }],
      { [noticeKey(p)]: { stamp: 's', kind: 'risky', reason: reasonHash('x') }, [noticeKey(g)]: { stamp: 't', kind: 'vfx', reason: reasonHash('x') }, [noticeKey(b)]: { stamp: 'u', kind: 'broken', reason: reasonHash('x') } })
    console.assert(verdictOf(p) === undefined && rawVerdictOf(p)?.offOnly === true, 'dismissed: no badge, the verdict kept')
    console.assert(!canUpdateVfx({ category: 'Mesh', files: ['Marvel/Content/Marvel/Characters/1026/MI_Body.uasset'] }, p), 'a dismissed off-only mesh mod is never offered Update')
    console.assert(!canUpdateVfx({ category: 'VFX', files: shortList }, g), 'nor a dismissed guarded one')
    console.assert(verdictOf(b) === undefined && rawVerdictOf(b)?.kind === 'broken' && !canUpdateVfx({ category: 'VFX', files: shortList }, b), 'nor a dismissed Broken one')
    restore()
  }
}

/** The USMAP in use: the one set in the VFX Updater, or the newest from rivals-depot when it has none yet. */
async function findUsmap(): Promise<string | null> {
  const set = await invoke<{ usmapPath?: string | null }>('vfx_get_settings').then(s => s?.usmapPath ?? null).catch(() => null)
  if (set && await invoke<boolean>('vfx_usmap_exists', { path: set }).catch(() => false)) return set
  const r = await invoke<{ localPath?: string | null; skipped?: boolean }>('vfx_check_usmap_update', { force: false }).catch(() => null)
  return r?.localPath && !r.skipped ? r.localPath : null
}

/** Updates one VFX mod in place, with a toast for progress and one for the result. */
export async function updateVfxModInPlace(mod: { path: string; utoc_path?: string | null }, alert: Alert, reload: () => unknown) {
  const name = nameOf(mod.path)
  const open = { label: 'Open Mod Updater', onClick: () => { void openVfxWindow() } }
  const busy = (what?: string | null) => alert.warning(`${name} was not updated`, `${what ?? 'Another mod'} is updating. Try again when it is done.`, { action: open })
  if (reserved) { busy(); return }
  reserved = true // before the first await: a second click finds it taken
  const token = newRunToken()
  let id: number | null = null
  const modPath = mod.utoc_path || utocOf(mod.path)
  const decryptOnly = rawVerdictOf(mod.path)?.reason?.startsWith(ENCRYPTED)
  const again = { label: 'Try again', onClick: () => { void updateVfxModInPlace(mod, alert, reload) } }
  let changed = false
  try {
    const other = await runLock()
    if (other) { busy(other.name); return } // it holds files of its own: not asked about them
    // asked before anything runs: the game open or the mod loaded asks and waits (opDialogs.tsx), anything else says why
    const ask = (run: boolean) => invoke('xtra_vfx_ready', { ...(decryptOnly && !readKeepEncrypted() ? { rebuild: [], decrypt: [modPath] } : { rebuild: [modPath], decrypt: [] }), run })
    const ready = await runOp('update this mod', () => ask(false), { modes: false })
      .catch(e => { alert.warning(`${name} was not updated`, opText(e), { action: again }); return null })
    if (!ready) return
    const paks = await invoke<string | null>('get_game_path').then(d => (d ? d.replace(/[\\/][^\\/]*$/, '') : null)).catch(() => null)
    const usmap = await findUsmap()
    if (!paks || !usmap) {
      alert.warning(`${name} was not updated`, !paks ? 'The game folder is not set. Choose it in Settings, then update the mod again.' : 'There are no game mappings yet. Open the Mod Updater to get them.',
        { action: paks ? open : { label: 'Open Settings', onClick: () => openSettings('general') } })
      return
    }
    if (!(await claimRun(token, name))) { busy((await runLock())?.name); return }
    const held = await ask(true).then(() => null, opText) // its files too, now that no scan reads mods
    if (held) { alert.warning(`${name} was not updated`, held, { action: again }); return }
    setUpdating(mod.path)
    id = alert.showAlert({ color: 'default', title: `Updating ${name}`, description: `${STEPS[0]}…`, isLoading: true, duration: 0, progressValue: 0 })
    const originals = readOriginals(), naming = readNaming()
    const r = await fixVfxMod({
      modPath, usmapPath: usmap, gamePaksPath: paks, filter: readFilter(), policy: readRepairPolicy(),
      keepName: naming === 'broken', turnOffOriginal: originals !== 'keep', trashOriginal: originals === 'trash',
      safeOff: readSafety() !== 'on' && ['broken', 'vfx', 'risky'].includes(rawVerdictOf(mod.path)?.kind ?? ''), keepEncrypted: readKeepEncrypted(),
      decryptOnly,
      onStep: s => { if (id !== null) alert.updateToast(id, { description: `Step ${s.step} of ${STEPS.length}: ${s.title}`, progressValue: ((s.step - 0.5) / STEPS.length) * 100 }) },
    })
    if (r.status === 'fixed' && r.placed) {
      // a new name (_UPDATED) moves the loadouts that held the original; with the name kept they already hold the update
      renameModKey(modKey(r.placed.source), modKey(r.placed.fixed))
      renameSource(nameKey(r.placed.source), nameKey(r.placed.fixed), nameKey(r.placed.original)) // its Nexus source on the update and the kept original
      await emit('mods_dir_changed').catch(() => {})
      await reload()
    }
    if (r.decrypted) await emit('mods_dir_changed').catch(() => {})
    // its Needs update flag goes, or reads Waiting for mappings (xtra_broken.rs, its Outcome kept by the pipeline)
    changed = r.status !== 'cancelled'
    if (id !== null) alert.dismissAlert(id)
    id = null
    if (r.status === 'refused') alert.showAlert({ color: 'warning', duration: 0, title: `${name} was not updated`, description: r.error, action: again })
    else resultToast(r, name, alert, mod.path)
  } finally {
    setUpdating(null)
    if (id !== null) alert.dismissAlert(id)
    await releaseRun(token)
    reserved = false
    if (changed) await verdictsChanged() // after the lock: a mod whose classes are still to be read waits while it is held
  }
}

/** The result, as a new toast: Show report keeps every warning and asset one click away (the VFX Updater shows it). */
function resultToast(r: VfxReport, name: string, alert: Alert, path: string) {
  const show = { label: 'Show report', onClick: () => { sendReport(r); void openVfxWindow() } }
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
        where, warned ? `${plural(warned, 'warning')} in the report.` : '',
      ].filter(Boolean).join(' '),
    })
  } else if (r.status === 'mappings') {
    alert.showAlert({ color: 'default', duration: 0, title: `${name} is waiting for game mappings`, description: 'Mappings usually arrive within 24 hours of a game update. The mod was not changed.',
      action: { label: 'Open Mod Updater', onClick: () => { void fixInVfxWindow([path], false) } } })
  } else if (r.status === 'nothing' && r.offError) {
    alert.showAlert({ color: 'warning', duration: 0, title: `${name} could not be turned off`, description: `${plainToastError(r.error ?? '')} Safety could not turn it off (${r.offError.replace(/[.!]?\s*$/, '')}), so it is still on.` })
  } else if (r.status === 'nothing') {
    alert.showAlert({ color: r.turnedOff ? 'warning' : 'default', duration: r.turnedOff ? 0 : 6000, title: r.turnedOff ? `${name} was turned off` : `${name} needs no update`,
      description: `${plainToastError(r.error ?? '')}${r.turnedOff ? ' It is off now, so it cannot crash the game.' : ''}` })
  } else {
    // a problem is yellow, never red
    alert.showAlert({ color: 'warning', duration: 0, title: `${name} was not updated`, description: `${plainToastError(r.error ?? 'Something went wrong.')} It stays as it was.`, action: show })
  }
}

/** What Check for VFX update found (xtra_vfx_check.rs): the mod's material instances by the game version they were built for. */
export type VfxCheck = { verdict: 'outdated' | 'current' | 'custom' | 'unknown' | 'none'; outdated: string[]; current: string[]; unknown: string[]; oldLayout?: string[]; why?: 'empty' | 'unreadable' | 'elsewhere' | 'layout' | 'classes' | null }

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
  console.assert(said(['e'], 'empty') === 'Its material carries no shader data of its own to compare. This is a precaution, not a confirmed fault or a required repair.', 'one, no shader data')
  console.assert(said(['a', 'b'], 'elsewhere').startsWith('2 of its materials match no game version (the modder built them)'), 'several, built by the modder')
  const own = checkWords({ verdict: 'custom', outdated: [], current: ['a'], unknown: ['b', 'c'], why: 'elsewhere' }, 'A')
  console.assert(own.title === 'A uses its own materials' && own.color === 'default' && own.text.startsWith('2 of its 3 materials are built by the modder'), 'the modder\'s own materials are no warning', own.text)
}
