// repakxtra: the loadouts and settings in a backup (xtra_snapshot_app.rs keeps them); Restore adds what is gone and never replaces a loadout or a choice
import { invoke } from '@tauri-apps/api/core'
import { currentMonitor } from '@tauri-apps/api/window'
import { collect } from './devStorage'
import { type Loadout, OTHER, captionBackgroundKey, captureKey, groupKey, parseDeleted, refreshLoadouts } from './loadoutStore'
import { getMedia } from './loadoutMedia'
import { NO_RULES, writeRules } from './smartGroups'
import { savedItem } from './storageCarryOver'
import { SCALE_KEY, defaultPref, scaleFor } from './uiPrefs'
import { DEFAULT_FILTER } from './vfx/filter'
import { KEEP_ENCRYPTED, KEEP_NAME, ORIGINALS, REPAIR_POLICY, SAFE_OFF, TURN_OFF, originalsChoice } from './vfx/prefs'

type Entries = Record<string, string>
type AppSettings = Record<string, unknown>
const LOADOUTS = 'repakxtra.loadouts', GROUPS = 'repakxtra.groups', DELETED = 'repakxtra.deletedLoadouts', NEXUS = 'repakxtra.nexusSources'

// caches, one-time markers, an old folder path, and unfinished work: out of date by the time a backup is restored. Any other key is saved, so a new setting is never left out
const SKIP = new Set(['bisect', 'deletedLoadouts', 'defaults.v2', 'discordClaim', 'eta.v1', 'filters.shapes', 'fps', 'galacta.welcomeSeen', 'hotkeysPinned',
  'koPreviewVersion', 'koPreviews', 'loadouts.backupV1', 'loadouts.keptBoth', 'mediaCarriedOver', 'nexusScanned', 'onboarded2', 'previewNone', 'previewNoneByRenderer',
  'previewQueue', 'previewRan', 'profile', 'releaseLook', 'scannedVersion', 'setup.galactaFolder', 'updateNotice.dismissed', 'vfx.times', 'vfx.times.v2', 'vfxNotice', 'view'].map(k => `repakxtra.${k}`))
// safety settings and warnings: one at its default may be set so on purpose, so Restore never changes it
const STAY = [KEEP_ENCRYPTED, SAFE_OFF, 'repakxtra.show.ban-risk', 'repakxtra.show.broken', 'repakxtra.show.conflicts']
STAY.forEach(k => SKIP.add(k))
/** The entries a backup holds. Pure. */
export function forBackup(all: Entries): Entries {
  const kept = Object.fromEntries(Object.entries(all).filter(([k]) => !SKIP.has(k) && !k.startsWith('repakxtra.hint.')))
  if (TURN_OFF in kept) {
    kept[ORIGINALS] = originalsChoice(kept[ORIGINALS], kept[TURN_OFF])
    delete kept[TURN_OFF]
  }
  return kept
}

/** What a setting outside uiPrefs.tsx reads as while nothing is saved, spelled as its switch saves it. */
const DEFAULTS: Entries = {
  [KEEP_NAME]: '1', [ORIGINALS]: 'trash', [REPAIR_POLICY]: 'bestEffort', 'repakxtra.vfx.filter': JSON.stringify(DEFAULT_FILTER),
  'repakxtra.filters.closed': '["heroes","types"]', 'repakxtra.install.advanced': '0', 'repakxtra.loadoutGroupBy': 'group', 'repakxtra.setup.autoCheck': '1', 'repakxtra.smartAdvanced': '0', 'repakxtra.smartRules': writeRules(NO_RULES),
  'repakxtra.viewerSound': '0',
}

const loadoutsIn = (json: string | undefined): Loadout[] => {
  let list: unknown
  try { list = JSON.parse(json ?? '[]') } catch { /* refused below */ }
  const keys = (v: unknown) => Array.isArray(v) && v.every(k => typeof k === 'string' && k.trim())
  const valid = (l: Loadout) => typeof l?.id === 'string' && l.id.trim() && typeof l.name === 'string' && keys(l.on) && keys(l.scope)
    && [l.image, l.caption, l.captionIcon, l.captionColor].every(v => v === undefined || typeof v === 'string')
    && [l.mediaRev, l.mediaBeat, l.captionBackgroundRev, l.captureRev, l.edited].every(v => v === undefined || Number.isFinite(v))
    && [l.muted, l.captionBlur, l.captionDark].every(v => v === undefined || typeof v === 'boolean')
    && (l.mediaType === undefined || l.mediaType === 'image' || l.mediaType === 'video')
    && (l.cover === undefined || ['image', 'capture', 'preview', 'text'].includes(l.cover))
    && (l.hotkey === undefined || (Number.isInteger(l.hotkey) && l.hotkey >= 1 && l.hotkey <= 9))
    && (l.previewAlias === undefined || (keys(l.previewAlias) && l.previewAlias.length === 2))
  if (!Array.isArray(list) || !list.every(valid)) throw new Error('A list of loadouts is unreadable')
  return list.map(l => typeof l.label === 'string' ? l : { ...l, label: OTHER })
}

/** The entries to write so what is gone comes back. Throws, changing nothing, when either list of loadouts is unreadable. Pure. */
export function merge(now: Entries, backup: Entries, screenScale: string | null = null, at = Date.now()) {
  const saved = forBackup(backup), set: Entries = {}
  let waiting = 0, settings = 0, groups = 0, links = 0
  const list = loadoutsIn(now[LOADOUTS]), had = new Set(list.map(l => l.id)), back: Loadout[] = []
  const deleted = new Set(parseDeleted(now[DELETED] ?? null).filter(r => r.expires > at).map(r => r.loadout.id))
  loadoutsIn(saved[LOADOUTS]).forEach((l, i) => {
    if (had.has(l.id)) return
    if (deleted.has(l.id)) { waiting++; return }
    had.add(l.id)
    const own = l.hotkey && list.some(x => x.hotkey === l.hotkey) ? { ...l, hotkey: undefined } : l
    list.splice(Math.min(i, list.length), 0, own)
    back.push(own)
  })
  if (back.length) set[LOADOUTS] = JSON.stringify(list)
  // a collection comes back with a loadout of it: one gone on its own was renamed or removed by hand
  if (saved[GROUPS]) {
    const own: string[] = JSON.parse(now[GROUPS] || '[]'), known = new Set(own.map(groupKey)), wanted = new Set(back.map(l => groupKey(l.label)))
    const add = (JSON.parse(saved[GROUPS]) as string[]).filter(g => !known.has(groupKey(g)) && (now[GROUPS] === undefined || wanted.has(groupKey(g))))
    if (add.length) set[GROUPS] = JSON.stringify([...own, ...add])
    groups = add.length
  }
  const normal = (k: string) => k === SCALE_KEY ? screenScale : DEFAULTS[k] ?? defaultPref(k)
  const unchosen = (k: string, v: string) => v === normal(k) || (k === 'repakxtra.show.blender-previews' && v === 'auto') // uiPrefs.tsx upgradePreviewRenderer saves auto
  for (const [k, v] of Object.entries(saved)) {
    const cur = k === ORIGINALS ? originalsChoice(now[ORIGINALS], now[TURN_OFF]) : now[k]
    if (k === LOADOUTS || k === GROUPS || cur === v || (cur === undefined && v === normal(k))) continue
    if (k === NEXUS) { // one entry for each mod: only the mods it lacks
      const mine = JSON.parse(cur || '{}'), next = { ...JSON.parse(v), ...mine }
      links = Object.keys(next).length - Object.keys(mine).length
      if (links) set[k] = JSON.stringify(next)
    } else if (cur === undefined || unchosen(k, cur)) { set[k] = v; settings++ }
  }
  return { set, loadouts: back.length, groups, links, waiting, settings }
}

/** Writes every entry, or none: a full store puts back what was there. */
export function writeAll(store: Pick<Storage, 'getItem' | 'setItem' | 'removeItem'>, set: Entries) {
  const before = Object.keys(set).map(k => [k, store.getItem(k)] as const)
  try { for (const [k, v] of Object.entries(set)) store.setItem(k, v) } catch (e) {
    for (const [k] of before) store.removeItem(k) // room first, so the old values fit
    for (const [k, v] of before) if (v !== null) store.setItem(k, v)
    throw e
  }
}

/** The loadouts without the pictures and videos that are no longer on this PC, so their cards show what they still have. */
export async function withoutLostMedia(json: string, has: (key: string) => Promise<boolean>) {
  return JSON.stringify(await Promise.all(loadoutsIn(json).map(async l => {
    const lost = async (rev: number | undefined, key: string) => Boolean(rev) && !await has(key)
    return {
      ...l,
      ...(await lost(l.mediaRev, l.id) ? { mediaRev: undefined, mediaType: undefined, mediaBeat: undefined } : {}),
      ...(await lost(l.captureRev, captureKey(l.id)) ? { captureRev: undefined } : {}),
      ...(await lost(l.captionBackgroundRev, captionBackgroundKey(l.id)) ? { captionBackgroundRev: undefined } : {}),
    }
  })))
}

// a key the old prefix still holds (storageCarryOver.ts) counts as saved
const current = (keys: string[]): Entries => ({ ...collect(localStorage), ...Object.fromEntries(keys.flatMap(k => { const v = savedItem(k); return v === null ? [] : [[k, v]] })) })
/** What a new backup is given. */
export function pageForBackup() {
  const page = forBackup(current([LOADOUTS, GROUPS, ORIGINALS, TURN_OFF]))
  loadoutsIn(page[LOADOUTS]) // never prune a good backup for one that cannot be restored
  return page
}

async function restorePage(page: Entries) {
  if (page[LOADOUTS]) page = { ...page, [LOADOUTS]: await withoutLostMedia(page[LOADOUTS], key => getMedia(key).then(Boolean, () => true)) }
  const m = await currentMonitor().catch(() => null)
  const out = merge(current([...Object.keys(page), ORIGINALS, TURN_OFF]), page, m && String(scaleFor(m.size.height / m.scaleFactor))) // read and written with no wait between
  writeAll(localStorage, out.set)
  refreshLoadouts()
  window.dispatchEvent(new StorageEvent('storage', { key: 'repakxtra.restored' })) // uiPrefs.tsx applies its settings as if another window saved them
  return out
}

/** App.tsx lists the mods and tags again: their tags and Nexus links came back outside its own actions. */
export const LIBRARY_BACK = 'repakxtra-library-back'
/** App.tsx takes these settings into its own state, which it would otherwise save over them. */
export const SETTINGS_BACK = 'repakxtra-settings-back'
/** Only the settings that come back, over the ones in use at this moment. Pure. */
const onto = (now: AppSettings, saved: AppSettings, changed: string[]): AppSettings => ({ ...now, ...Object.fromEntries(changed.map(k => [k, saved[k]])) })
async function restoreSettings(settings: AppSettings, changed: string[]) {
  if (!changed.length) return
  const before = await invoke<AppSettings>('get_app_settings')
  try { await invoke('save_app_settings', { settings: onto(before, settings, changed) }) } catch (e) {
    await invoke('save_app_settings', { settings: before }).catch(() => undefined) // the running app keeps what its file still says
    throw e
  }
  window.dispatchEvent(new CustomEvent(SETTINGS_BACK, { detail: Object.fromEntries(changed.map(k => [k, settings[k]])) }))
}

const count = (n: number, w: string) => `${n} ${w}${n === 1 ? '' : 's'}`
/** Puts back a backup's loadouts and settings after its files. `back`: what came back, in words. A part that fails changes nothing of its own. */
export async function restoreApp(id: string, gamePath: string): Promise<{ back: string[]; notes: string[]; failed: string[] }> {
  const out = { back: [] as string[], notes: [] as string[], failed: [] as string[] }
  const r = await invoke<{ page: Entries; settings: AppSettings; changed: string[]; tags: number } | null>('snapshot_restore_app', { id, gamePath })
    .catch(e => { out.failed.push(`Its loadouts and settings were not put back. ${e}`); return null })
  if (!r) return out
  let settings = 0
  // first: a setting changed while the page's part waits stays
  try { await restoreSettings(r.settings, r.changed); settings += r.changed.length } catch (e) { out.failed.push(`Some settings were not put back. ${e}`) }
  try {
    const p = await restorePage(r.page)
    if (p.loadouts) out.back.push(count(p.loadouts, 'loadout'))
    if (p.groups) out.back.push(count(p.groups, 'collection'))
    if (p.links) out.back.push(`Nexus links on ${count(p.links, 'mod')}`)
    if (p.waiting) out.notes.push(`${count(p.waiting, 'loadout')} you deleted ${p.waiting === 1 ? 'is' : 'are'} still in Recently deleted.`)
    settings += p.settings
    if (p.settings) out.notes.push('Restart repakxtra to see every setting.')
  } catch (e) { out.failed.push(`Its loadouts and some settings were not put back. ${e instanceof Error ? e.message : e}.`) }
  window.dispatchEvent(new Event(LIBRARY_BACK))
  if (settings) out.back.push(count(settings, 'setting'))
  if (r.tags) out.back.push(`tags on ${count(r.tags, 'mod')}`)
  return out
}

if (import.meta.env.DEV) {
  const L = (id: string, more: Partial<Loadout> = {}): Loadout => ({ id, name: id, label: 'Other', on: ['|M'], scope: ['|M'], ...more })
  const J = JSON.stringify, ids = (e: Entries) => loadoutsIn(e[LOADOUTS]).map(l => l.id).join()
  const all = { [LOADOUTS]: J([L('a', { label: 'Gone', hotkey: 1 }), L('b'), L('c')]), [GROUPS]: '["Gone","Empty"]', 'repakxtra.sound': '0', 'repakxtra.uiScale2': '125', 'repakxtra.show.tools': '1',
    [NEXUS]: '{"m":{"id":1},"n":{"id":2}}', 'repakxtra.scannedVersion': '7', 'repakxtra.view': 'library', 'repakxtra.setup.galactaFolder': 'C:/mods', 'repakxtra.hint.x': '1', 'repakxtra.bisect': '{}', 'repakxtra.aNewSetting': 'x' }
  const saved = forBackup(all)
  console.assert(!('repakxtra.scannedVersion' in saved) && !('repakxtra.hint.x' in saved) && !('repakxtra.bisect' in saved) && !('repakxtra.view' in saved) && !('repakxtra.setup.galactaFolder' in saved) && saved['repakxtra.aNewSetting'] === 'x', 'caches, markers, the last open screen, and a folder path stay out, an unknown setting goes in')
  { // everything lost
    const r = merge({}, saved)
    console.assert(J(Object.entries(r.set).sort()) === J(Object.entries(saved).sort()) && r.loadouts === 3 && r.settings === 4 && r.links === 2 && r.groups === 2, 'a round trip gives back every entry')
    console.assert(Object.keys(merge(r.set, saved).set).length === 0, 'a second restore changes nothing')
  }
  { // one loadout lost, another edited since, its hotkey and a setting taken by newer choices
    const now = { ...saved, [LOADOUTS]: J([L('b', { name: 'edited', hotkey: 1 }), L('c'), L('new')]), [GROUPS]: '["Mine"]', 'repakxtra.sound': '1', 'repakxtra.uiScale2': '90', 'repakxtra.show.tools': '0', [NEXUS]: '{"m":{"id":9}}', 'repakxtra.aNewSetting': 'y' }
    const r = merge(now, saved, '100'), list = loadoutsIn(r.set[LOADOUTS])
    console.assert(ids(r.set) === 'a,b,c,new' && list[1]?.name === 'edited' && list[1].hotkey === 1 && !list[0]?.hotkey, 'the lost one returns to its place, newer edits and hotkeys stay')
    console.assert(r.set[GROUPS] === '["Mine","Gone"]', 'only the collection it was in returns')
    console.assert(r.set['repakxtra.sound'] === '0' && r.set['repakxtra.show.tools'] === '1', 'a setting back at its default is filled in')
    console.assert(!('repakxtra.uiScale2' in r.set) && !('repakxtra.aNewSetting' in r.set), 'a setting chosen since stays')
    console.assert(merge(now, saved, '90').set['repakxtra.uiScale2'] === '125', 'the size a first start picks for the screen is a default')
    console.assert(r.set[NEXUS] === '{"m":{"id":9},"n":{"id":2}}', 'newer Nexus sources stay')
  }
  { // deleted by hand
    const rec = (expires: number) => J({ v: 1, items: [{ loadout: L('a'), deleted: 1, expires, at: 0 }] }), now = (e: number) => ({ ...saved, [LOADOUTS]: J([L('b'), L('c')]), [DELETED]: rec(e) })
    const r = merge(now(10), saved, null, 5)
    console.assert(r.waiting === 1 && !r.loadouts && !r.set[LOADOUTS] && !r.set[GROUPS], 'one in Recently deleted stays there')
    console.assert(merge(now(5), saved, null, 5).loadouts === 1, 'one past its 7 days there comes back')
  }
  for (const [now, backup] of [[{ [LOADOUTS]: '[{' }, saved], [{ ...saved, [DELETED]: '{}' }, saved], [{}, { [LOADOUTS]: '[{"id":"a"}]' }],
    [{ [LOADOUTS]: '' }, saved], [{}, { [LOADOUTS]: J([{ ...L('a'), on: [null] }]) }], [{ [LOADOUTS]: J([{ ...L('a'), scope: [42] }]) }, saved],
    ...[{ caption: 7 }, { previewAlias: 'oops' }, { captionIcon: {} }, { edited: 'today' }, { muted: 0 }].map(bad => [{}, { [LOADOUTS]: J([{ ...L('a'), ...bad }]) }])] as [Entries, Entries][]) {
    let threw = false
    try { merge(now, backup) } catch { threw = true }
    console.assert(threw, 'an unreadable list stops the restore')
  }
  console.assert(J(onto({ a: 1, b: 'changed since' }, { a: 2, b: 'old' }, ['a'])) === '{"a":2,"b":"changed since"}', 'a setting changed during the restore stays')
  { // a first start saves these two on its own
    const first = { 'repakxtra.filters.closed': '["heroes","types"]', 'repakxtra.show.blender-previews': 'auto' }, chosen = { 'repakxtra.filters.closed': '["types"]', 'repakxtra.show.blender-previews': '1' }
    console.assert(merge(first, chosen).settings === 2 && merge({ ...first, 'repakxtra.filters.closed': '[]' }, chosen).settings === 1, 'what a first start saves counts as a default')
  }
  console.assert(Object.keys(merge(saved, {}).set).length === 0, 'a backup with no entries changes nothing')
  const restored = merge({}, { [LOADOUTS]: J([{ ...L('old'), label: 7 }]) }).set[LOADOUTS]
  console.assert(restored !== undefined && JSON.parse(restored)[0]?.label === OTHER, 'legacy non-text labels read as Unsorted')
  const legacy = { 'repakxtra.vfx.turnOff': '0' }, off = { [ORIGINALS]: 'off' }
  console.assert(!merge(legacy, off).settings && !merge(off, legacy).settings, 'a newer choice about originals stays')
  console.assert(merge({}, legacy).set[ORIGINALS] === 'keep' && forBackup({ ...legacy, ...off })[ORIGINALS] === 'off', 'old backups use the current preference')
  console.assert(Object.keys(merge({ [SAFE_OFF]: '1', 'repakxtra.show.ban-risk': '1' }, Object.fromEntries(STAY.map(k => [k, k === KEEP_ENCRYPTED ? '1' : '0']))).set).length === 0, 'safety settings and warnings stay as they are')
  { // room for less than the restore needs
    const m = new Map([['a', '1'], ['b', '2']])
    const full = { getItem: (k: string) => m.get(k) ?? null, removeItem: (k: string) => void m.delete(k), setItem: (k: string, v: string) => { if (v.length > 5) throw new Error('full'); m.set(k, v) } }
    let threw = false
    try { writeAll(full, { a: '9', c: '3', b: 'too long' }) } catch { threw = true }
    console.assert(threw && J([...m].sort()) === '[["a","1"],["b","2"]]', 'a full store keeps what it had')
  }
  withoutLostMedia(J([L('a', { mediaRev: 2, mediaType: 'video', captureRev: 3 }), L('b', { mediaRev: 1 })]), async k => k !== 'a').then(json => {
    const [a, b] = loadoutsIn(json)
    console.assert(!a?.mediaRev && !a?.mediaType && a?.captureRev === 3 && b?.mediaRev === 1, 'only a picture that is gone is dropped')
  })
}
