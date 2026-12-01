// repakxtra: the conflicts screen (Check Conflicts, and a mod's own conflict check), in place of Repak X's ClashPanel.
// Mods that are on and change the same game files are grouped by exactly which files they share, and each group says
// in words what they replace ("Both replace Black Panther's materials"), with each mod's priority and switch below.
// Below them, mods hidden by a higher priority mod (xtra_load_order), then Duplicates.tsx. Each mod has one action: Use
// this one (a priority above the others) or, when no number settles it, Use only this one (the others go off).
import { useEffect, useMemo, useRef, useState } from 'react'
import { motion } from 'framer-motion'
import { invoke } from '@tauri-apps/api/core'
import { Check, ChevronRight, LoaderCircle } from 'lucide-react'
import { PriorityControl, isSpecial, outranks } from './PriorityControl'
import Switch from '../components/ui/Switch'
import { resolveHeroImage, useHeroImages } from '../utils/heroImages'
import { nameKey } from './loadoutStore'
import { ModName, plural } from './modName'
import { useDialogFocus } from './dialogFocus'
import { cue } from './sounds'
import { LoadoutTag } from './LoadoutTag'
import { useShownBusy } from './shownBusy'
import Duplicates, { type DupMod } from './Duplicates'
import { modBase } from './loadoutIdentity'
import { modId } from './showInLibrary'

type SetPriority = (path: string, priority: number, special?: boolean, onMoved?: (to: string) => void) => void
type Clash = { file_path: string; mod_paths: string[]; files?: string[] }
type Mod = { path: string; priority?: number; enabled?: boolean; modified_date?: number; file_size?: number }
/** The app's hero list: a hero's id and name, and per skin its id and name */
type Hero = { name: string; id: string; skinid?: string; skin_name?: string }
export type ConflictGroup = { mods: string[]; files: string[] }
/** xtra_why.rs Hidden: `winner` replaces `files` of `hidden` at a higher priority */
type Hidden = { hidden: string; winner: string; files: string[] }
/** xtra_why.rs LoadOrder: `loose` is every other two enabled mods that share a file, `unread` the ones it could not list */
export type Order = { hidden: Hidden[]; loose: [string, string][]; unread: string[] }
/** Any app's built-in keeps its name (xtra_builtins.rs fixed_place), so its priority cannot change. */
const fixedName = (path: string) => /[\\/]\.repakxtra-builtin[\\/]/i.test(path)
const fileOf = (path: string) => path.split(/[\\/]/).pop() ?? ''
/** Any name but a built-in's takes a priority (set_mod_priority strips only its own suffixes), Unranked too. */
const renamable = (path: string) => !fixedName(path)

/** A mod's path without its on/off extension: the same mod before and after a switch. */
const stemOf = modBase
/** Where a priority change put each file (modId to modId), so a group knows its mods by path and never by name. */
export type Moved = Map<string, string>
export const followed = (moved: Moved, path: string) => moved.get(modId(path)) ?? modId(path)
/** Pure: `moved` after `from` became `to`. Every older name of it leads there too. */
export function withMove(moved: Moved, from: string, to: string): Moved {
  const a = modId(from), b = modId(to), next: Moved = new Map()
  for (const [k, v] of moved) if (k !== b) next.set(k, v === a ? b : v)
  if (a !== b) next.set(a, b)
  return next
}

const onIn = (g: ConflictGroup, find: Find) => g.mods.map(find).filter((m): m is Mod => Boolean(m && m.enabled !== false))
type Find = (path: string) => Mod | undefined

/** Every other enabled mod that shares a file with this one, as the list knows it (undefined: one the list does not hold). */
const contenders = (mod: Mod, o: Order, find: Find) => [
  ...o.hidden.filter(h => find(h.hidden) === mod || find(h.winner) === mod).map(h => find(h.hidden) === mod ? find(h.winner) : find(h.hidden)),
  ...o.loose.filter(p => p.some(x => find(x) === mod)).map(([x, y]) => find(x) === mod ? find(y) : find(x)),
]

/** The mod that surely loads above the others in its group: the backend confirms each pair, every mod could be read, and no
 *  other mod sharing a file with it ties with it, beats it, or loads in an order the app does not know. */
export function sureTop(g: ConflictGroup, o: Order | null, find: Find): Mod | undefined {
  if (!o || o.unread.length) return undefined
  const on = onIn(g, find)
  return on.length < 2 ? undefined : on.find(m =>
    on.every(x => x === m || (outranks(m, x) && o.hidden.some(h => find(h.hidden) === x && find(h.winner) === m)))
    && contenders(m, o, find).every(c => c && outranks(m, c)))
}

/** A group is resolved once at most one mod is left on, or one of them surely loads above the others. */
export const resolved = (g: ConflictGroup, o: Order | null, find: Find) => onIn(g, find).length <= 1 || Boolean(sureTop(g, o, find))

/** What loads now, in words. Null: nothing certain to say. */
export function loadsNow(g: ConflictGroup, o: Order | null, find: Find): string | null {
  const on = onIn(g, find)
  if (on.length <= 1 || !o) return null
  const top = sureTop(g, o, find)
  if (top) return `${nameKey(top.path)} loads above ${on.length === 2 ? nameKey(on.find(m => m !== top)!.path) : 'the others here'}.`
  // a known order between two of them that is not sure as a whole: no word on it
  if (on.some(m => on.some(x => outranks(m, x)))) return null
  // "either one" only when they share files with nothing else, the game takes each name (_P), and all could be read
  const either = !o.unread.length && on.every(m => /_P$/i.test(stemOf(m.path)) && contenders(m, o, find).every(c => c && on.includes(c))
    && on.every(x => x === m || o.loose.some(p => p.map(find).includes(m) && p.map(find).includes(x))))
  return either ? `Load order not set. The game may use ${on.length === 2 ? 'either one' : 'any of them'}.` : 'Load order not set between these.'
}

/** The priority that surely puts `mod` above every mod it shares a file with. Null when none does or none can be sure: a
 *  built-in's fixed name, a ! mod against one without it, an unranked one, or a mod that could not be read or is not
 *  confirmed against the others here (the game skips it). */
export function winAt(mod: Mod, others: Mod[], o: Order | null, find: Find): number | null {
  if (!o || o.unread.length || !renamable(mod.path)) return null
  const all = contenders(mod, o, find)
  if (!others.every(x => all.includes(x))) return null
  let top = 0
  for (const c of all) {
    if (!c || isSpecial(c.path) !== isSpecial(mod.path) || !((c.priority ?? 0) > 0)) return null
    top = Math.max(top, c.priority!)
  }
  return top + 1
}

/** The groups to show after a check: the ones shown before keep their place (the fresh copy when the check still has
 *  them, else as they were, to show as resolved), then the new ones. A group is the same group whatever its mods'
 *  priorities and switches (`moved`). Pure. */
export const groupId = (g: ConflictGroup, moved: Moved) => g.mods.map(m => followed(moved, m)).sort().join('|')
export function keepSeen(before: ConflictGroup[], now: ConflictGroup[], moved: Moved) {
  const fresh = new Map(now.map(g => [groupId(g, moved), g]))
  const old = new Set(before.map(g => groupId(g, moved)))
  return [...before.map(g => fresh.get(groupId(g, moved)) ?? g), ...now.filter(g => !old.has(groupId(g, moved)))]
}

/** Mods grouped by exactly the files they share: three mods that all change the same seven materials are one group, not
 *  three pairs. A record without files (a mod's own check, where file_path is the file) counts that one file. Files are
 *  counted per asset (a .uasset and its .uexp are one). */
export function groupConflicts(clashes: Clash[]): ConflictGroup[] {
  const modsOf = new Map<string, Set<string>>() // asset -> mod paths
  const loose: ConflictGroup[] = []
  for (const c of clashes) {
    const files = c.files?.length ? c.files : c.file_path.includes('/') ? [c.file_path] : []
    if (!files.length) { loose.push({ mods: [...new Set(c.mod_paths)], files: [] }); continue }
    for (const f of files) {
      const asset = f.replace(/\.(uasset|uexp|ubulk|uptnl)$/i, '')
      const set = modsOf.get(asset) ?? new Set<string>()
      c.mod_paths.forEach(m => set.add(m))
      modsOf.set(asset, set)
    }
  }
  const groups = new Map<string, ConflictGroup>()
  for (const [asset, set] of modsOf) {
    const mods = [...set].sort((a, b) => a.localeCompare(b))
    const key = mods.map(stemOf).join('|')
    const g = groups.get(key) ?? { mods, files: [] }
    g.files.push(asset)
    groups.set(key, g)
  }
  return [...groups.values(), ...loose].sort((a, b) => b.mods.length - a.mods.length || b.files.length - a.files.length)
}

/** What a game file is, in words, by its folder and name prefix (MI_ material, SK_ mesh, T_ texture...). Effects first:
 *  VFX keeps its own Materials and Textures folders. */
const KINDS: [RegExp, string][] = [
  [/\/(VFX|Effects?|Niagara|Particles?)\/|\/(NS|FX)_[^/]*$/i, 'effects'],
  [/\/(Wwise\w*|Audio|Sounds?)\/|\.(bnk|wem)$/i, 'sounds'],
  [/\/UI\//i, 'UI'],
  [/\/Anim\w*\/|\/(AS|AM|ABP|BS)_[^/]*$/i, 'animations'],
  [/\/Meshe?s?\/|\/(SK|SM)_[^/]*$/i, 'mesh'],
  [/\/Materials?\/|\/MI?_[^/]*$/i, 'materials'],
  [/\/Textures?\/|\/T_[^/]*$/i, 'textures'],
  [/\/Blueprints?\/|\/BP_[^/]*$/i, 'blueprints'],
]
export const kindOf = (file: string) => KINDS.find(([r]) => r.test(`/${file}`))?.[1] ?? 'files'

/** "a", "a and b", "a, b, and c" */
const list = (xs: string[]) => (xs.length < 3 ? xs.join(' and ') : `${xs.slice(0, -1).join(', ')}, and ${xs[xs.length - 1]}`)
const possessive = (name: string) => (name.endsWith('s') ? `${name}'` : `${name}'s`)

/** A group in words: "Both replace Black Panther's materials", "These 3 mods replace Magik's effects and sounds", "Both
 *  replace the same effects" (shared files, no hero), plus the skin when they all belong to one ("Default skin"). */
export function describe(g: ConflictGroup, heroes: Hero[]) {
  const ids = new Set<string>()
  const skins = new Set<string>()
  const kinds = new Map<string, number>()
  for (const f of g.files) {
    const m = f.match(/\/Characters\/(\d{4})\/(\d{7})?/i)
    if (m) { ids.add(m[1]); if (m[2]) skins.add(m[2]) }
    const k = kindOf(f)
    kinds.set(k, (kinds.get(k) ?? 0) + 1)
  }
  // A hero missing from the app's list keeps its place, without a name: never folded into the one that is known
  const named = [...ids].map(id => heroes.find(h => h.id === id)?.name).filter((n): n is string => Boolean(n))
  const unknown = ids.size - named.length
  const names = unknown ? [...named, unknown === 1 ? 'an unknown hero' : 'unknown heroes'] : named
  const whose = names.length === 1 ? possessive(names[0]) : names.length === 2 ? `${possessive(names[0])} and ${possessive(names[1])}`
    : names.length ? "several heroes'" : 'the same'
  const ranked = [...kinds.entries()].sort((a, b) => b[1] - a[1]).map(([k]) => k)
  const what = ranked.length ? list(ranked.length > 3 ? [...ranked.slice(0, 3), 'more'] : ranked) : 'files'
  const who = g.mods.length === 2 ? 'Both' : `These ${g.mods.length} mods`
  const skin = skins.size === 1 ? heroes.find(h => h.skinid === [...skins][0])?.skin_name : undefined
  const known = ids.size === 1 ? heroes.find(h => h.id === [...ids][0])?.name : undefined // one hero, in the list: its portrait
  return { title: `${who} replace ${whose} ${what}`, subject: `${whose} ${what}`, hero: known, skin }
}

/** `hidden`: a hidden pair's card (the hidden mod first), `order`: null while it is read or when it could not be. `ready`: it was read for these mods, or failed. */
function Group({ g, heroes, find, done: doneNow, hidden, order, ready, target, onSetPriority, onToggleMod, onKeep, onClose }: {
  g: ConflictGroup; heroes: Hero[]; find: (path: string) => Mod | undefined; done: boolean
  hidden?: boolean; order: Order | null; ready: boolean
  target?: boolean // the screen opened for one of its mods (a Conflict badge): marked for a moment
  onSetPriority?: SetPriority; onToggleMod?: (path: string) => void
  onKeep?: (keep: string, others: Mod[]) => unknown; onClose: () => void
}) {
  const [open, setOpen] = useState(false)
  const [prio, setPrio] = useState(false) // the priority steppers, folded: the action sets them (Tesler)
  // until the order of the mods as they are now is read, the group keeps its last state
  const settled = useRef(doneNow)
  if (ready || doneNow) settled.current = doneNow
  const done = settled.current
  const now = loadsNow(g, order, find)
  const top = sureTop(g, order, find)
  // the moment a group is fixed (Use only this one, a priority, a switch): a quiet success, as the badge turns green
  const was = useRef(done)
  const kept = useRef(false) // Use only this one: its Kept toast plays the success sound, so this one stays quiet
  useEffect(() => { if (done && !was.current && !kept.current) cue('success', { emphasis: 'subtle' }); if (done !== was.current) kept.current = false; was.current = done }, [done])
  const d = describe(g, heroes)
  const hides = hidden && order?.hidden.some(h => find(h.hidden) && find(h.hidden) === find(g.mods[0]) && find(h.winner) === find(g.mods[1])) // only while the check says so
  const title = hides ? `${nameKey(find(g.mods[1])?.path ?? g.mods[1])} hides ${nameKey(find(g.mods[0])?.path ?? g.mods[0])}` : d.title
  const portrait = d.hero ? resolveHeroImage(d.hero, heroes) : undefined
  return (
    <section className={`cf-group${done ? ' is-resolved' : ''}${target ? ' is-target' : ''}`}>
      <div className="cf-head">
        {portrait && <img className="cf-hero" src={portrait} alt="" />}
        {done && <span className="cf-resolved" role="status"><Check size={13} strokeWidth={2.5} />Resolved</span>}
        <div className="cf-what">
          <h3>{title}</h3>
          <p>
            {hides && <>{d.subject.replace(/^the same /, 'same ').replace(/^./, c => c.toUpperCase())} · </>}
            {d.skin && <>{d.skin} skin · </>}
            {g.files.length
              ? <button type="button" className="cf-files-btn" aria-expanded={open} onClick={() => setOpen(v => !v)}>
                  {plural(g.files.length, 'file')} <ChevronRight size={12} className="cf-caret" />
                </button>
              : 'Same files'}
          </p>
          {now && <p className="cf-now" role="status">{now}</p>}
        </div>
      </div>
      {open && <ul className="cf-files">{g.files.map(f => <li key={f}>{f.replace(/^Marvel\/Content\//, '')}</li>)}</ul>}
      <ul className="cf-mods">
        {g.mods.map((path, i) => {
          const mod = find(path)
          const now = mod?.path ?? path
          const on = mod?.enabled !== false
          const name = nameKey(now)
          const othersOn = g.mods.map(find).filter((m): m is Mod => Boolean(m && m !== mod && m.enabled !== false))
          const wins = mod !== undefined && mod === top
          const at = mod && !wins ? winAt(mod, othersOn, order, find) : null
          return (
            <li key={stemOf(path)} className={`cf-mod${on ? '' : ' is-off'}`}>
              <span className="cf-mod-name" title={now}><ModName name={name} /></span>
              {hides && <span className={`cf-role ${i === 0 ? 'is-hidden' : 'is-wins'}`}>{i === 0 ? 'Hidden' : 'Wins'}</span>}
              <LoadoutTag path={now} onOpen={onClose} />
              {ready && mod && on && othersOn.length > 0 && !wins && at !== null && onSetPriority && (
                <button type="button" className="lo-text-btn cf-keep" onClick={() => onSetPriority(now, at)}
                  title={`Give it priority ${at}, above ${othersOn.length === 1 ? 'the other mod' : 'the other mods'}, which ${othersOn.length === 1 ? 'stays' : 'stay'} on`}>
                  Use this one
                </button>
              )}
              {ready && mod && on && othersOn.length > 0 && !wins && at === null && onKeep && (
                <button type="button" className="lo-text-btn cf-keep" onClick={() => { kept.current = true; void Promise.resolve(onKeep(now, othersOn)).finally(() => { setTimeout(() => { kept.current = false }, 1000) }) }}
                  title={`Turn off the other ${othersOn.length === 1 ? 'mod' : `${othersOn.length} mods`} in this group that ${othersOn.length === 1 ? 'is' : 'are'} on`}>
                  Use only this one
                </button>
              )}
              {prio && mod && onSetPriority && (
                <span className="cf-priority">
                  <PriorityControl path={now} priority={mod.priority} onChange={(p, special) => onSetPriority(now, p, special)} />
                </span>
              )}
              {mod && onToggleMod && (
                <Switch size="sm" color="primary" checked={on} title={on ? `Turn ${name} off` : `Turn ${name} on`}
                  aria-label={on ? `Turn ${name} off` : `Turn ${name} on`} onChange={() => onToggleMod(now)} />
              )}
            </li>
          )
        })}
      </ul>
      {onSetPriority && (
        <button type="button" className="cf-files-btn cf-prio-btn" aria-expanded={prio} onClick={() => setPrio(v => !v)}>
          Set priorities <ChevronRight size={12} className="cf-caret" />
        </button>
      )}
    </section>
  )
}

/** `scope`: a mod's own conflict check, whose hidden section lists only that mod's pairs. */
export default function ConflictsPanel({ clashes, mods = [], characterData = [], scope, at, onSetPriority, onToggleMod, onKeep, onRemoveDuplicates, onClose }: {
  clashes: Clash[]; mods?: Mod[]; characterData?: Hero[]; scope?: string | null; at?: string | null // the mod whose groups it opens at
  onSetPriority?: SetPriority; onToggleMod?: (path: string) => void
  onKeep?: (keep: string, others: Mod[]) => unknown; onClose: () => void
  onRemoveDuplicates?: (paths: string[]) => Promise<unknown> // repakxtra: Duplicates' copies to Recently deleted
}) {
  useHeroImages()
  const [target, setTarget] = useState(at ? modId(at) : null)
  const { ref: dialog, onKeyDown: trap } = useDialogFocus(true, onClose) // focus inside, Tab stays inside, Esc closes, back to the opener on close
  // Every group seen since the screen opened stays, in its place: a priority change makes the app check again, and a
  // group it fixed is no longer in the new list, so it would vanish instead of saying Resolved (as Use only this one does)
  const seen = useRef<ConflictGroup[]>([])
  const [moved, setMoved] = useState<Moved>(() => new Map())
  const groups = useMemo(() => (seen.current = keepSeen(seen.current, groupConflicts(clashes), moved)), [clashes, moved])
  const setPriority: SetPriority | undefined = onSetPriority && ((path, n, special) => onSetPriority(path, n, special, to => setMoved(m => withMove(m, path, to))))
  // a mod may have another extension (a switch) or name (a priority change here) since the check: found by where it went
  const find = useMemo(() => {
    const byId = new Map(mods.map(m => [modId(m.path), m]))
    return (path: string) => byId.get(followed(moved, path))
  }, [mods, moved])
  // The load order, read again whenever the enabled mods change. An answer counts only for the mods it was read for. A
  // pair fixed here keeps its card to say Resolved, as the groups above do.
  const key = useMemo(() => mods.filter(m => m.enabled !== false).map(m => `${m.path}|${m.modified_date ?? ''}|${m.file_size ?? ''}`).sort().join('\n'), [mods])
  const [read, setRead] = useState<{ key: string; order: Order | null } | null>(null) // order null: it could not be read
  const req = useRef(0)
  useEffect(() => {
    const id = ++req.current
    const done = (order: Order | null) => { if (id === req.current) setRead({ key, order }) }
    invoke<Order>('xtra_load_order').then(done, () => done(null))
  }, [clashes, key])
  const ready = read?.key === key
  const order = ready ? read.order : null
  const hiddenFailed = ready && !order
  const seenHidden = useRef<Hidden[]>([])
  const hidden = useMemo(() => {
    if (!read?.order) return seenHidden.current
    const id = (h: Hidden) => `${followed(moved, h.hidden)}>${followed(moved, h.winner)}`
    const fresh = new Map(read.order.hidden.map(h => [id(h), h]))
    const old = new Set(seenHidden.current.map(id))
    const mine = (h: Hidden) => !scope || [h.hidden, h.winner].some(p => followed(moved, p) === followed(moved, scope))
    return (seenHidden.current = [...seenHidden.current.map(h => fresh.get(id(h)) ?? h), ...read.order.hidden.filter(h => !old.has(id(h)) && mine(h))])
  }, [read, moved, scope])
  const spinHidden = useShownBusy(read === null)
  const [showHidden, setShowHidden] = useState(false) // folded: a load order question, rarer than a clash (Tesler, Occam)
  useEffect(() => {
    if (!target) return
    dialog.current?.querySelector('.cf-group.is-target')?.scrollIntoView({ block: 'start' })
    const t = setTimeout(() => setTarget(null), 2400)
    return () => clearTimeout(t)
  }, [target])
  const lastOpen = useRef<number | null>(null)
  const openNow = groups.filter(g => !resolved(g, order, find)).length // still conflicting, as mods are switched here
  if (ready || lastOpen.current === null) lastOpen.current = openNow
  const open = Math.min(lastOpen.current, openNow) // while the order is read again, the count does not jump up and back
  const allDone = groups.length > 0 && open === 0
  return (
    <div className="modal-overlay" onClick={onClose}>
      <motion.div ref={dialog} className="modal-content cf-modal" role="dialog" aria-modal="true" aria-label="Conflicts" tabIndex={-1}
        onKeyDown={trap} onClick={e => e.stopPropagation()}
        initial={{ opacity: 0, scale: 0.97 }} animate={{ opacity: 1, scale: 1 }} transition={{ duration: 0.15 }}>
        <div className="modal-header">
          <div className="cf-intro">
            <h2>
              Conflicts
              {open > 0 && <span className="cf-count" aria-label={`${open} unresolved`}>{open}</span>}
              {allDone && <span className="cf-count is-done"><Check size={12} strokeWidth={2.5} />All resolved</span>}
            </h2>
            <p className="cf-sub">
              {allDone
                ? 'Every conflict below is resolved: in each group one mod is left on, or one loads above the others.'
                : groups.length
                  ? 'Mods that are on, at the same priority, and change the same game files. Only one version of each file loads. Pick the one to use in each group.'
                  : 'Mods that are on, at the same priority, and change the same game files show here.'}
            </p>
          </div>
          <button className="modal-close" onClick={onClose} aria-label="Close">×</button>
        </div>
        <div className="modal-body cf-body">
          {groups.length === 0
            ? <p className="cf-empty">No conflicts: no two mods that are on share files at the same priority.</p>
            : groups.map(g => <Group key={groupId(g, moved)} g={g} heroes={characterData} find={find} done={resolved(g, order, find)} target={Boolean(target && g.mods.some(m => modId(m) === target))}
                onSetPriority={setPriority} onToggleMod={onToggleMod} onKeep={onKeep} onClose={onClose} order={order} ready={ready} />)}
          {spinHidden && <p className="su-note why-checking"><LoaderCircle size={14} className="scan-status-spin" aria-hidden="true" /> Checking for hidden mods…</p>}
          {hiddenFailed && <p className="su-note">Could not check for mods hidden by a higher priority mod.</p>}
          {hidden.length > 0 && !spinHidden && (
            <section className="cf-hidden" aria-labelledby="cf-hidden-title">
              <h3 id="cf-hidden-title" className="cf-section">
                <button type="button" aria-expanded={showHidden} aria-controls="cf-hidden-list" onClick={() => setShowHidden(v => !v)}>
                  <ChevronRight size={14} className="cf-caret" aria-hidden="true" />Hidden by a higher priority mod
                </button>
              </h3>
              <div id="cf-hidden-list" className="t-acc-panel" data-open={showHidden} ref={el => el?.toggleAttribute('inert', !showHidden)}>
                <div className="t-acc-panel-inner">
                  <p className="cf-sub">These mods are on, but a mod with a higher priority replaces the same files, so the game shows that mod's versions. Use this one gives the hidden one the higher priority.</p>
                  {hidden.map(h => { const g = { mods: [h.hidden, h.winner], files: h.files }
                    return <Group key={`${followed(moved, h.hidden)}>${followed(moved, h.winner)}`} g={g} heroes={characterData} find={find} hidden order={order} ready={ready}
                      done={onIn(g, find).length <= 1 || (sureTop(g, order, find) !== undefined && sureTop(g, order, find) === find(h.hidden))} onSetPriority={setPriority} onToggleMod={onToggleMod} onKeep={onKeep} onClose={onClose} /> })}
                </div>
              </div>
            </section>
          )}
          {!scope && <Duplicates mods={mods as DupMod[]} onRemove={onRemoveDuplicates} />}{/* repakxtra: the whole library's, not in a mod's own check */}
        </div>
        <div className="modal-footer cf-footer">
          <button type="button" className="btn-primary" onClick={onClose}>Done</button>
        </div>
      </motion.div>
    </div>
  )
}

if (import.meta.env.DEV) {
  const mat = (n: string) => `Marvel/Content/Marvel/Characters/1026/1026001/Materials/MI_1026001_${n}.uasset`
  const groups = groupConflicts([
    { file_path: 'x', mod_paths: ['A.pak', 'B.pak'], files: [mat('Body'), mat('Head'), mat('Body').replace('.uasset', '.uexp')] },
    { file_path: 'x', mod_paths: ['A.pak', 'C.pak'], files: [mat('Body'), mat('Head')] },
    { file_path: 'x', mod_paths: ['B.pak', 'C.pak'], files: [mat('Body'), mat('Head')] },
    { file_path: 'x', mod_paths: ['D.pak', 'E.pak'], files: ['Marvel/Content/Marvel/VFX/Materials/Common/Trail/MI_Trail_1_010.uasset'] },
  ])
  console.assert(groups.length === 2 && groups[0].mods.join() === 'A.pak,B.pak,C.pak' && groups[0].files.length === 2, 'three mods sharing the same files are one group', groups)
  const heroes = [{ name: 'Black Panther', id: '1026', skinid: '1026001', skin_name: 'Default' }]
  const d = describe(groups[0], heroes)
  console.assert(d.title === "These 3 mods replace Black Panther's materials" && d.skin === 'Default', 'a group in words', d)
  console.assert(describe(groups[1], heroes).title === 'Both replace the same effects', 'shared effects, no hero')
  const mixed = describe({ mods: ['A', 'B'], files: [mat('Body'), 'Marvel/Content/Marvel/Characters/1099/1099001/Meshes/SK_1099.uasset'] }, heroes)
  console.assert(mixed.title === "Both replace Black Panther's and an unknown hero's materials and mesh" && !mixed.hero, 'an unknown hero keeps its place, no single portrait', mixed)
  console.assert(kindOf('Marvel/Content/Marvel/Characters/1026/1026001/Meshes/SK_1026_1026001.uasset') === 'mesh' && kindOf('x/UI/Textures/T_Icon.uasset') === 'UI', 'kinds')
  console.assert(groupConflicts([{ file_path: 'Characters: 1026 - Priority: 1', mod_paths: ['A.pak', 'B.pak'] }])[0].files.length === 0, 'records without files still list their mods')
  const live = (ms: Mod[]): Find => { const by = new Map(ms.map(m => [modId(m.path), m])); return p => by.get(modId(p)) }
  const P = (n: string, priority: number, enabled = true): Mod => ({ path: `m/${n}_P.pak`, priority, enabled })
  const G = (...ns: string[]): ConflictGroup => ({ mods: ns.map(n => `m/${n}_P.pak`), files: [] })
  const O = (hidden: [string, string][], loose: [string, string][] = [], unread: string[] = []): Order => ({ hidden: hidden.map(([h, w]) => ({ hidden: `m/${h}_P.pak`, winner: `m/${w}_P.pak`, files: [] })), loose: loose.map(([a, b]) => [`m/${a}_P.pak`, `m/${b}_P.pak`]), unread })
  const ab = G('A', 'B'), tied = live([P('A', 1), P('B', 1)]), up = live([P('A', 2), P('B', 1)])
  console.assert(!resolved(ab, O([], [['A', 'B']]), tied) && resolved(ab, null, live([P('A', 1), P('B', 1, false)])) && resolved(ab, null, live([P('A', 1)])), 'a tie is open, one left on is resolved')
  console.assert(resolved(ab, O([['B', 'A']]), up) && !resolved(ab, null, up) && !resolved(ab, O([]), up), 'a higher number counts only once the backend confirms it')
  console.assert(!resolved(ab, O([['B', 'A']], [], ['m/X_P.pak']), up), 'a mod that could not be read: nothing is sure')
  console.assert(resolved(G('A', 'B', 'C'), O([['B', 'A'], ['C', 'A']], [['B', 'C']]), live([P('A', 2), P('B', 1), P('C', 1)])), 'one above two tied ones: resolved')
  console.assert(loadsNow(ab, O([['B', 'A']]), up) === `${nameKey('m/A_P.pak')} loads above ${nameKey('m/B_P.pak')}.`, 'a sure winner is named')
  for (const [why, o, f] of [['an outside mod beats it', O([['B', 'A'], ['A', 'T']]), live([P('A', 2), P('B', 1), P('T', 3)])], ['an outside mod ties with it', O([['B', 'A']], [['A', 'T']]), live([P('A', 2), P('B', 1), P('T', 2)])],
    ['an outside ! mod', O([['B', 'A']], [['A', '!T']]), live([P('A', 2), P('B', 1), P('!T', 1)])], ['an outside unranked mod', O([['B', 'A']], [['A', 'T']]), live([P('A', 2), P('B', 1), P('T', 0)])], ['one the list does not hold', O([['B', 'A']], [['A', 'Own']]), up]] as [string, Order, Find][])
    console.assert(loadsNow(ab, o, f) === null && !resolved(ab, o, f), `no winner named: ${why}`)
  console.assert(loadsNow(ab, O([], [['A', 'B']]), tied) === 'Load order not set. The game may use either one.' && loadsNow(ab, null, tied) === null, 'a tie names no winner')
  console.assert(loadsNow(ab, O([]), tied) === 'Load order not set between these.' && loadsNow(ab, O([], [['A', 'B'], ['A', 'T']]), live([P('A', 1), P('B', 1), P('T', 0)])) === 'Load order not set between these.', 'a mod the game skips, or a third contender: not "either one"')
  const win = (a: Mod, b: Mod, o: Order | null, more: Mod[] = []) => winAt(a, [b], o, live([a, b, ...more]))
  console.assert(winAt(tied('m/A_P.pak')!, [tied('m/B_P.pak')!], O([], [['A', 'B']]), tied) === 2, 'one above the other')
  console.assert(win(P('A', 1), P('B', 1), O([])) === null && win(P('A', 1), P('B', 1), null) === null && win(P('A', 1), P('B', 1), O([], [['A', 'B']], ['x'])) === null, 'unconfirmed, unread, or not known: no number')
  console.assert(win(P('!A', 1), P('B', 1), O([], [['!A', 'B']])) === null && win(P('A', 1), P('B', 0), O([], [['A', 'B']])) === null, 'a ! mix or an unranked mod: no number')
  const far = live([P('A', 1), P('B', 1), P('T', 5)]), bang = live([P('A', 1), P('B', 1), P('!T', 1)])
  console.assert(winAt(far('m/A_P.pak')!, [far('m/B_P.pak')!], O([['A', 'T']], [['A', 'B']]), far) === 6 && winAt(bang('m/A_P.pak')!, [bang('m/B_P.pak')!], O([], [['A', 'B'], ['A', '!T']]), bang) === null, 'above an outside mod too, none past an outside ! mod')
  // a priority change renames the mod (A_9999999_P -> A_99999999_P, A_P -> A_9999999_P) and the new check no longer has the group
  const g1 = { mods: ['m/A_9999999_P.pak', 'm/B_9999999_P.pak'], files: [] }, g2 = { mods: ['m/C_P.pak', 'm/D_9999999_P.pak'], files: [] }
  const mv = withMove(new Map(), 'm/C_P.pak', 'm/C_99999999_P.pak')
  const after = keepSeen([g1, g2], [{ mods: ['m/C_99999999_P.pak', 'm/D_9999999_P.pak'], files: ['x'] }, { mods: ['m/E.pak', 'm/F.pak'], files: [] }], mv)
  console.assert(after.length === 3 && after[0] === g1 && after[1].files[0] === 'x' && after[2].mods[0] === 'm/E.pak', 'a fixed group stays, a renamed one is refreshed, a new one goes last', after)
  const twice = withMove(withMove(new Map(), 'm/A_P.pak', 'm/A_9999999_P.pak'), 'm/A_9999999_P.pak', 'm/A_99999999_P.pak')
  console.assert(followed(twice, 'm/A_P.pak') === modId('m/A_99999999_P.pak') && followed(withMove(twice, 'm/A_99999999_P.pak', 'm/A_P.pak'), 'm/A_P.pak') === modId('m/A_P.pak'), 'a mod renamed twice, and back')
  const inA = { mods: ['m/A/Skin.pak', 'm/A/Icons.pak'], files: [] }, inB = { mods: ['m/B/Skin.pak', 'm/B/Icons.pak'], files: [] }
  console.assert(keepSeen([inA, inB], [inA, inB], new Map())[0] === inA, 'the same names in two folders are two groups')
  console.assert(renamable('m/Plain.pak') && !renamable('m/.repakxtra-builtin/X.pak'), 'an Unranked mod takes a priority, a built-in does not')
}
