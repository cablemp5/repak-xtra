// repakxtra: loadout pieces the Library uses: Add to loadout, switching with its guards (runChanges), and Ctrl+N hotkeys
import { recordActivity } from './crashTimeline'
import { cue } from './sounds'
import { showKeptOff } from './safeOff'
import { useEffect, useRef } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { looksOf, skinLabel, skinLooks, type SkinDetails } from './loadoutSkins'
export { skinLook } from './loadoutSkins'
import { Check, ListPlus } from 'lucide-react'
import CustomDropdown from '../components/CustomDropdown'
import type { useAlert } from '../components/AlertHandler'
import {
  type Loadout, type Mod, byRecent, changesToTurnOff, changesToTurnOn, deleteLoadout, flipMods, hotkeySlots, isActive, modKey,
  nameKey, nextLoadoutName, openLoadout, patchLoadout, readLoadouts, useLoadouts, withMods, writeLoadouts,
} from './loadoutStore'
import { canonKey } from './loadoutIdentity'
import { changeRows, flipChange, someStayed } from './optimisticRows'
import { isTyping } from './hotkeys'
import { modalOpen } from './dialogFocus'
import { plural } from './modName'
import { type Verdict, verdictOf } from './brokenMods'
import { brokenShown } from './uiPrefs'
import { RECENTLY_DELETED } from './showInLibrary'
import { defaultName } from './smartGroups'
import { heroOfName } from './heroFilter'
import { fixInUpdater } from './vfx/handoff'
import { GAME_RUNNING } from './keepOne'

export type LoadoutProps = {
  mods: Mod[]            // every installed mod
  scopeMods: Mod[]       // mods currently shown (folder, hero, type, tag and search filters)
  scopeLabel: string     // what the current filters mean, e.g. "Black Panther"
  blocked: boolean       // game running and the lock is not bypassed
  isBlocked: () => boolean // the same, read live (Undo toasts outlive the component that made them)
  reload: () => Promise<unknown>
  alert: ReturnType<typeof useAlert>
  modDetails?: Record<string, SkinDetails | undefined>
  selected?: string[]    // paths picked in the Library: + makes a loadout of exactly these
  onModContextMenu?: (e: React.MouseEvent, mod: Mod, rename?: () => void) => void // a mod row's right-click: the Library's menu for that row (rename: the row's own)
}

/** The name the mods themselves give (one hero, or the words they share), not taken yet. Null when it is not clear. */
const nameFor = (paths: string[], details: LoadoutProps['modDetails']) =>
  defaultName(paths.map(p => ({ key: modKey(p), hero: heroOfName(details?.[p]?.character_name) })), readLoadouts().map(l => l.name))
/** A loadout just made from mods: its name was worked out from them, or it says where to give it one. */
function created(alert: LoadoutProps['alert'], l: Loadout, what: string, named: boolean) {
  const id = alert.success(`${l.name} created`, named ? `${what}.` : `${what}. Rename it on its page.`, {
    action: { label: 'Open', onClick: () => { alert.dismissAlert(id); openLoadout(l.id, true) } },
  })
}

/** A new loadout holding exactly these mods (all of them on), named "Loadout N" when no name is given. */
export function createFromMods(paths: string[], name?: string | null) {
  const keys = [...new Set(paths.map(modKey))]
  const l: Loadout = { id: crypto.randomUUID(), name: name || nextLoadoutName(readLoadouts().map(x => x.name)), label: 'Other', ...withMods({ on: [], scope: [] }, keys) }
  writeLoadouts([...readLoadouts(), l])
  return l
}

/** Selection bar: add every selected mod to a loadout (it also starts managing them), or start a new one with them. */
export function AddToLoadoutField({ paths, alert, details }: { paths: string[]; alert: LoadoutProps['alert']; details?: LoadoutProps['modDetails'] }) {
  const loadouts = useLoadouts()
  return (
    <div className="bulk-field" title="Add the selected mods to a loadout">
      <CustomDropdown
        icon={<ListPlus size={15} />}
        options={byRecent(loadouts).map(l => ({ value: l.id, label: l.name }))}
        value=""
        placeholder="Add to loadout"
        disabled={paths.length === 0}
        addNewLabel="+ New loadout"
        onAddNew={() => {
          const name = nameFor(paths, details)
          const l = createFromMods(paths, name)
          created(alert, l, `With the ${plural(l.on.length, 'selected mod')}`, Boolean(name))
        }}
        onChange={(id: string) => {
          const l = readLoadouts().find(x => x.id === id)
          if (!l) return
          const keys = [...new Set(paths.map(modKey))]
          patchLoadout(id, withMods(l, keys)) // one write however many mods
          addedTo(alert, l, `${plural(keys.length, 'mod')}.`)
        }}
      />
    </div>
  )
}

export function addedTo(alert: LoadoutProps['alert'], l: Loadout, what: string) {
  const id = alert.success(`Added to ${l.name}`, what, { action: { label: 'Open', onClick: () => { alert.dismissAlert(id); openLoadout(l.id) } } })
}

/** The Library's right-click "Add to loadout" submenu: a new loadout with these mods, then every loadout. */
export function LoadoutMenuItems({ paths, alert, close, details }: { paths: string[]; alert: LoadoutProps['alert']; close: () => void; details?: LoadoutProps['modDetails'] }) {
  const loadouts = useLoadouts()
  const keys = [...new Set(paths.map(modKey))]
  const addTo = (l: Loadout) => {
    patchLoadout(l.id, withMods(l, keys))
    addedTo(alert, l, `${plural(keys.length, 'mod')}.`)
    close()
  }
  const create = () => {
    const name = nameFor(paths, details)
    const l = createFromMods(paths, name)
    created(alert, l, `With ${plural(l.on.length, 'mod')}`, Boolean(name))
    close()
  }
  return (
    <>
      <div className="context-menu-item" onClick={create}>+ New loadout</div>
      {loadouts.length > 0 && <div className="context-menu-separator" />}
      <div className="scrollable-menu-list" style={{ maxHeight: '300px', overflowY: 'auto', paddingRight: '4px' }}>
        {/* the loadout just made or worked on first: it is the likely one */}
        {byRecent(loadouts).map(l => {
          const has = keys.every(k => l.on.some(o => canonKey(o) === k))
          return (
            <div key={l.id} className={`context-menu-item${has ? ' is-disabled' : ''}`} onClick={() => !has && addTo(l)}
              title={has ? `Already in ${l.name}` : undefined}>
              {l.name}{has && <Check size={13} className="lo-menu-check" />}
            </div>
          )
        })}
      </div>
    </>
  )
}

/** delete waits 10 s for Undo, then 7 days in Recently deleted; returns false when it cannot be kept there */
export function deleteWithUndo(p: LoadoutProps, l: Loadout) {
  let restore: () => unknown
  try { restore = deleteLoadout(l.id) } catch (e) {
    p.alert.warning(`${l.name} not deleted`, `It could not be kept in Recently deleted, so it stays. ${String(e)}`)
    return false
  }
  const id = p.alert.info(`Deleted ${l.name}`, 'Its mods were not changed. Kept for 7 days in', {
    link: RECENTLY_DELETED,
    duration: 10000,
    action: { label: 'Undo', onClick: () => {
      p.alert.dismissAlert(id)
      try { restore() } catch (e) { p.alert.warning(`${l.name} not restored`, String(e)) }
    } },
  })
  return true
}

let switching = '' // the loadout being switched: one at a time, whether from the sidebar, Ctrl+N, a card or a page

/** applies a set of flips behind the game-running guard, and says when another loadout that is on changes the same hero's look */
export async function runChanges(p: LoadoutProps, l: Loadout, changes: Mod[], verb: 'on' | 'off') {
  if (p.blocked) {
    p.alert.warning(...GAME_RUNNING)
    return
  }
  if (switching) {
    p.alert.info('One switch at a time', `${switching} is still switching. Try ${l.name} again in a moment.`)
    return
  }
  if (changes.length === 0) {
    const installed = changesToTurnOn(l, p.mods).length + changesToTurnOff(l, p.mods).length
    p.alert.info('Nothing to switch', installed ? `${l.name}'s mods are already ${verb}.` : `${l.name} has no installed mods.`)
    return
  }
  switching = l.name || 'A loadout'
  // the rows switch on click, so the loadout shows on at once (optimisticRows.ts); the folder watcher's event reloads the list
  const flip = changeRows(p.mods, changes.map(flipChange))
  let settled = false
  try {
    const wasOn = readLoadouts().filter(o => o.id !== l.id && isActive(o, p.mods))
    // Snapshot details before toggle/reload renames their keys, and fill gaps if a switch beats the initial scan.
    const details = { ...p.modDetails }
    if (verb === 'on' && wasOn.length) {
      const relevant = new Set([l, ...wasOn].flatMap(o => o.on.map(canonKey)))
      const missing = p.mods.filter(m => relevant.has(modKey(m.path)) && (!details[m.path] || (!details[m.path]!.files?.length && !details[m.path]!.files_partial /* repakxtra: a partial list is complete for skins */ && !skinLooks(details[m.path]!).size)))
      const loaded = await Promise.allSettled(missing.map(async m => { details[m.path] = await invoke<SkinDetails>('get_mod_details', { modPath: m.path }) }))
      if (loaded.some(r => r.status === 'rejected')) p.alert.warning('Skin check incomplete', 'Some mods could not be read, so clashes with other loadouts may be missed. See Check conflicts in the Library.')
    }
    if (p.isBlocked()) { p.alert.warning(...GAME_RUNNING); return }
    // Mods that will not work or may crash, read before the switch renames their files
    const flagged = verb === 'on' && brokenShown() ? changes.map(m => verdictOf(m.path)).filter((v): v is Verdict => Boolean(v)) : []
    const started = Math.floor(Date.now() / 1000)
    const failed = await flipMods(changes)
    settled = true
    // refused whole (the game has one of them loaded, or Repak X is open): the moved files went back, and the reason names them
    if (failed.refused) {
      flip.undo()
      flip.done()
      if (someStayed(failed.reason)) void p.reload() // a mod the game loaded meanwhile stayed switched: only the files say which
      p.alert.warning(`${l.name} not switched`, failed.reason)
      return
    }
    flip.undo(path => failed.some(m => m.path === path)) // a mod that failed alone goes back, the rest stay switched
    flip.settleSkipped(path => !failed.some(m => m.path === path)) // and one that could not move at once (its other copy was there) shows now
    flip.done()
    showKeptOff(p.alert, failed.keptOff ?? [], p.reload) // repakxtra: mods turned off because they can crash stay off
    const flipped = new Set(changes.filter(m => !failed.includes(m)).map(m => m.path))
    if ([...flipped].some(f => /\.pak\.bak_repak$/i.test(f))) void p.reload() // an older X.pak.pak comes on under that name: the files tell
    const after = p.mods.map(m => (flipped.has(m.path) ? { ...m, enabled: !m.enabled } : m))
    const stuck = failed.filter(m => !failed.keptOff?.some(k => k.path === m.path)) // kept off: its own toast above
    void recordActivity('loadout', [...flipped], failed.map(m => m.path), `${l.name || 'a loadout'} ${verb}`, started) // What changed? (crashTimeline.ts): kept off for safety counts as not switched
    if (stuck.length) {
      p.alert.warning(`${l.name} partly ${verb}`, failed.reason ?? `Could not switch ${stuck.map(m => nameKey(m.path)).join(', ')}. Close anything using those files, then try again.`)
    } else {
      p.alert.success(`${l.name} ${verb}`, `${plural(changes.length - failed.length, 'mod')} switched.`)
    }
    if (verb === 'off') {
      const alsoOff = wasOn.filter(o => !isActive(o, after))
      if (alsoOff.length) p.alert.info(`${alsoOff.map(o => o.name).join(', ')} also off`, `${alsoOff.length === 1 ? 'It shares' : 'They share'} mods with ${l.name}.`)
      return
    }
    const risky = flagged.filter(v => v.kind === 'risky').map(v => nameKey(v.path))
    const broken = flagged.filter(v => v.kind === 'broken').map(v => nameKey(v.path))
    const actionable = flagged.filter(v => v.kind === 'vfx' && !v.usmapWait)
    const vfx = actionable.map(v => nameKey(v.path))
    const waiting = flagged.filter(v => v.kind === 'vfx' && v.usmapWait).map(v => nameKey(v.path))
    if (vfx.length) p.alert.warning('Made for the old game files', `${vfx.join(', ')} ${vfx.length === 1 ? 'is a VFX, UI, or material mod' : 'are VFX, UI, or material mods'} from before the last game update. The Mod Updater rebuilds ${vfx.length === 1 ? 'it' : 'them'}.`,
      { duration: 15000, action: { label: 'Open Mod Updater', onClick: () => fixInUpdater(actionable.map(v => v.path), false, true) } })
    if (waiting.length) p.alert.info('Waiting for mappings', `${waiting.join(', ')} ${waiting.length === 1 ? 'needs' : 'need'} the new game mappings before the Mod Updater can rebuild ${waiting.length === 1 ? 'it' : 'them'}.`)
    if (risky.length) p.alert.warning('May crash the game', `${risky.join(', ')} ${risky.length === 1 ? 'is a Blueprint mod' : 'are Blueprint mods'} from before the last game update. If the game crashes, turn ${risky.length === 1 ? 'it' : 'them'} off and look for an updated version.`, { duration: 15000 })
    if (broken.length) p.alert.warning('Will not work in this game version', `${broken.join(', ')} ${broken.length === 1 ? 'replaces' : 'replace'} game files an update renamed or removed.`, { duration: 15000 })
    const mine = looksOf(after, details, l)
    for (const o of wasOn) {
      const both = [...looksOf(after, details, o)].filter(h => mine.has(h))
      if (!both.length) continue
      const keep = new Set(l.on.map(canonKey))
      const id = p.alert.warning(`${o.name} is also on`, `It changes ${both.map(skinLabel).join(', ')} too, and the game shows only one look.`, {
        duration: 12000,
        action: {
          label: 'Turn it off', // the name is in the title: a long one in the button squeezed the toast's text away
          onClick: () => { p.alert.dismissAlert(id); runChanges(p, o, changesToTurnOff(o, after).filter(m => !keep.has(modKey(m.path))), 'off') },
        },
      })
    }
  } finally {
    if (!settled) { flip.undo(); flip.done() } // the game started meanwhile, or something threw before the switch: nothing moved
    switching = ''
  }
}

/** Ctrl+1..9 toggles the loadout pinned to that number; mounted once by App and draws nothing */
export default function LoadoutHotkeys(p: LoadoutProps) {
  const loadouts = useLoadouts()
  const busy = useRef(false)
  const apply = async (l: Loadout) => {
    busy.current = true
    try {
      const active = isActive(l, p.mods)
      const changes = active ? changesToTurnOff(l, p.mods) : changesToTurnOn(l, p.mods)
      if (!p.blocked && !switching && changes.length) cue('toggle', { direction: active ? 'back' : 'forward' })
      await runChanges(p, l, changes, active ? 'off' : 'on')
    } finally { busy.current = false }
  }
  const latest = useRef({ loadouts, apply })
  latest.current = { loadouts, apply }
  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!e.ctrlKey || e.shiftKey || e.altKey || !/^[1-9]$/.test(e.key) || isTyping(e.target) || modalOpen()) return
      const l = hotkeySlots(latest.current.loadouts).get(Number(e.key))
      if (!l || busy.current) return
      e.preventDefault()
      latest.current.apply(l)
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [])
  return null
}
