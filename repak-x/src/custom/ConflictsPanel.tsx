// repakxtra: the conflicts screen (Check Conflicts, and a mod's own conflict check), in place of Repak X's ClashPanel.
// Mods that are on and change the same game files are grouped by exactly which files they share, and each group says
// in words what they replace ("Both replace Black Panther's materials"), with each mod's priority and switch below.
// Below them, mods hidden by a higher priority mod (xtra_load_order), then Duplicates.tsx. Each mod has one action: Use
// this one (a priority above the others) or, when no number settles it, Use only this one (the others go off).
import { useEffect, useMemo, useRef, useState } from 'react'
import { motion } from 'framer-motion'
import { invoke } from '@tauri-apps/api/core'
import { Check, ChevronRight, LoaderCircle } from 'lucide-react'
import { PriorityControl } from './PriorityControl'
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
type Mod = { path: string; priority?: number; enabled?: boolean }
/** The app's hero list: a hero's id and name, and per skin its id and name */
type Hero = { name: string; id: string; skinid?: string; skin_name?: string }
export type ConflictGroup = { mods: string[]; files: string[]; key?: string } // key: the card's own, kept through renames
/** xtra_why.rs Hidden: `winner` replaces `files` of `hidden` at a higher priority */
type Hidden = { hidden: string; winner: string; files: string[]; key?: string }
/** xtra_why.rs LoadOrder: enabled mods that share files. `tied`: the same priority, `unsure`: an order the app does not know,
 *  `unread`: what could not be listed */
export type Order = { hidden: Hidden[]; tied: [string, string][]; unsure: [string, string][]; unread: string[] }
/** Any app's built-in keeps its name (xtra_builtins.rs fixed_place), so its priority cannot change. */
const fixedName = (path: string) => /[\\/]\.repakxtra-builtin[\\/]/i.test(path)
const fileOf = (path: string) => path.split(/[\\/]/).pop() ?? ''
/** Any name but a built-in's takes a priority (set_mod_priority strips only its own suffixes), Unranked too. */
const renamable = (path: string) => !fixedName(path)

/** A mod's path without its on/off extension: the same mod before and after a switch. */
const stemOf = modBase
/** Pure: these paths after a priority change renamed `from` to `to`, so a group knows its mods by path and never by name. */
export const renamed = (paths: string[], from: string, to: string) => paths.map(p => (modId(p) === modId(from) ? to : p))

const onIn = (g: ConflictGroup, find: Find) => g.mods.map(find).filter((m): m is Mod => Boolean(m && m.enabled !== false))
type Find = (path: string) => Mod | undefined

const between = (list: [string, string][], a: Mod, b: Mod, find: Find) => list.some(([x, y]) => (find(x) === a && find(y) === b) || (find(x) === b && find(y) === a))
const beats = (o: Order, top: Mod, under: Mod, find: Find) => o.hidden.some(h => find(h.winner) === top && find(h.hidden) === under)
const has = (list: [string, string][], m: Mod, find: Find) => list.some(p => p.some(x => find(x) === m))

/** The mod that surely loads above the others in its group: the backend confirms each pair, everything could be read, and
 *  no other mod that shares a file with it beats it, ties with it, or loads in an order the app does not know. */
export function sureTop(g: ConflictGroup, o: Order | null, find: Find): Mod | undefined {
  if (!o || o.unread.length) return undefined
  const on = onIn(g, find)
  return on.length < 2 ? undefined : on.find(m => on.every(x => x === m || beats(o, m, x, find))
    && !has(o.tied, m, find) && !has(o.unsure, m, find) && !o.hidden.some(h => find(h.hidden) === m))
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
  if (on.some(m => on.some(x => beats(o, m, x, find)))) return null
  // "either one" only when they all tie, share files with nothing else, the game takes each name (_P), and all could be read
  const others = (m: Mod) => [...o.tied, ...o.hidden.map(h => [h.hidden, h.winner] as [string, string])].filter(p => p.some(x => find(x) === m)).flat().map(find)
  const either = !o.unread.length && on.every(m => /_P$/i.test(stemOf(m.path)) && !has(o.unsure, m, find)
    && others(m).every(c => c && on.includes(c)) && on.every(x => x === m || between(o.tied, m, x, find)))
  return either ? `Load order not set. The game may use ${on.length === 2 ? 'either one' : 'any of them'}.` : 'Load order not set between these.'
}

/** The priority that surely puts `mod` above every mod it shares a file with. Null when none does or none can be sure: a
 *  built-in's fixed name, an order the app does not know, something unread, or a mod here that is not confirmed against it
 *  (the game skips one of them). */
export function winAt(mod: Mod, others: Mod[], o: Order | null, find: Find): number | null {
  if (!o || o.unread.length || !renamable(mod.path) || has(o.unsure, mod, find)) return null
  const shares = [...o.tied, ...o.hidden.map(h => [h.hidden, h.winner] as [string, string])].filter(p => p.some(x => find(x) === mod))
    .map(([x, y]) => (find(x) === mod ? find(y) : find(x)))
  if (!others.every(x => shares.includes(x)) || shares.some(c => !c)) return null
  return Math.max(0, ...shares.map(c => c!.priority ?? 0)) + 1
}

/** The groups to show after a check: the ones shown before keep their place and key (the fresh copy when the check still
 *  has them, else as they were, to show as resolved), then the new ones, each with a new key. */
/** A card's own key, given once: a file name can be used again, so no path may name a card. */
let cards = 0
const cardKey = () => `card-${++cards}`
export const groupId = (g: ConflictGroup) => g.mods.map(modId).sort().join('|')
export function keepSeen(before: ConflictGroup[], now: ConflictGroup[]): ConflictGroup[] {
  const fresh = new Map(now.map(g => [groupId(g), g]))
  const old = new Set(before.map(groupId))
  return [...before.map(g => ({ ...(fresh.get(groupId(g)) ?? g), key: g.key })), ...now.filter(g => !old.has(groupId(g))).map(g => ({ ...g, key: cardKey() }))]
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
function Group({ g, heroes, find, done, hidden, order, ready, target, onSetPriority, onToggleMod, onKeep, onClose }: {
  g: ConflictGroup; heroes: Hero[]; find: (path: string) => Mod | undefined; done: boolean
  hidden?: boolean; order: Order | null; ready: boolean
  target?: boolean // the screen opened for one of its mods (a Conflict badge): marked for a moment
  onSetPriority?: SetPriority; onToggleMod?: (path: string) => void
  onKeep?: (keep: string, others: Mod[]) => unknown; onClose: () => void
}) {
  const [open, setOpen] = useState(false)
  const [prio, setPrio] = useState(false) // the priority steppers, folded: the action sets them (Tesler)
  const now = loadsNow(g, order, find)
  const top = sureTop(g, order, find)
  // the moment a group is fixed (Use only this one, a priority, a switch): a quiet success, as the badge turns green
  const was = useRef(done)
  const kept = useRef(false) // Use only this one: its Kept toast plays the success sound, so this one stays quiet
  useEffect(() => { if (!done && !ready) return; if (done && !was.current && !kept.current) cue('success', { emphasis: 'subtle' }); if (done !== was.current) kept.current = false; was.current = done }, [done, ready]) // a group read again after another change is no new success
  const d = describe(g, heroes)
  const [under, over] = g.mods.map(find)
  const hides = Boolean(hidden && order && !order.unread.length && under && over && beats(order, over, under, find) && !between(order.unsure, under, over, find)) // only while the check says so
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
              {hides && i === 0 && <span className="cf-role is-hidden">Hidden</span>}
              {hides && i === 1 && wins && <span className="cf-role is-wins">Wins</span>}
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
  const seenHidden = useRef<Hidden[]>([])
  // A priority change renames its file: the cards shown follow it by path at once. `moving` is each new path the mod list
  // has not shown yet (another change can bring a new list before it): until it has, nothing is judged
  const [moving, setMoving] = useState<string[]>([])
  const setPriority: SetPriority | undefined = onSetPriority && ((path, n, special) => onSetPriority(path, n, special, to => {
    seen.current = seen.current.map(g => ({ ...g, mods: renamed(g.mods, path, to) }))
    seenHidden.current = seenHidden.current.map(h => ({ ...h, hidden: renamed([h.hidden], path, to)[0], winner: renamed([h.winner], path, to)[0] }))
    setMoving(ps => [...ps.filter(p => p !== modId(path)), modId(to)])
  }))
  const merged = useRef<Clash[] | null>(null)
  const groups = useMemo(() => {
    if (merged.current !== clashes) { merged.current = clashes; seen.current = keepSeen(seen.current, groupConflicts(clashes)) }
    return seen.current
  }, [clashes, moving])
  const find = useMemo(() => { const byId = new Map(mods.map(m => [modId(m.path), m])); return (path: string) => byId.get(modId(path)) }, [mods])
  const missing = (ids: string[], list: Mod[]) => { const there = new Set(list.map(m => modId(m.path))); return ids.filter(id => !there.has(id)) } // ids against ids: an id is no path to take another id from (Skin.pak.pak)
  const renaming = missing(moving, mods).length > 0
  useEffect(() => { setMoving(ps => { const left = missing(ps, mods); return left.length < ps.length ? left : ps }) }, [mods]) // seen once: a delete later is no rename
  // The load order, read again whenever the mod list is (a switch, a rename, a file replaced in its folder). An answer
  // counts only for the list it was read for. A pair fixed here keeps its card to say Resolved, as the groups above do.
  const [read, setRead] = useState<{ mods: Mod[]; order: Order | null } | null>(null) // order null: it could not be read
  const req = useRef(0)
  const [again, setAgain] = useState(0) // Check again, after a read that failed
  useEffect(() => {
    const id = ++req.current
    const done = (order: Order | null) => { if (id === req.current) setRead({ mods, order }) }
    invoke<Order>('xtra_load_order').then(done, () => done(null))
  }, [clashes, mods, again])
  const ready = read?.mods === mods && !renaming
  const order = ready ? read.order : null
  const hiddenFailed = ready && !order
  const mergedOrder = useRef<Order | null>(null)
  const hidden = useMemo(() => {
    if (order && mergedOrder.current !== order) {
      mergedOrder.current = order
      const id = (h: Hidden) => [h.hidden, h.winner].map(modId).sort().join('|') // either way round: a pair that changed sides is the same card
      const fresh = new Map(order.hidden.map(h => [id(h), h]))
      const old = new Set(seenHidden.current.map(id))
      const mine = (h: Hidden) => !scope || [h.hidden, h.winner].some(p => modId(p) === modId(scope))
      seenHidden.current = [...seenHidden.current.map(h => ({ ...h, files: fresh.get(id(h))?.files ?? h.files })), ...order.hidden.filter(h => !old.has(id(h)) && mine(h)).map(h => ({ ...h, key: cardKey() }))]
    }
    return seenHidden.current
  }, [order, moving, scope])
  const spinHidden = useShownBusy(read === null)
  const [showHidden, setShowHidden] = useState(false) // folded: a load order question, rarer than a clash (Tesler, Occam)
  useEffect(() => {
    if (!target) return
    dialog.current?.querySelector('.cf-group.is-target')?.scrollIntoView({ block: 'start' })
    const t = setTimeout(() => setTarget(null), 2400)
    return () => clearTimeout(t)
  }, [target])
  // nothing is resolved while a rename is on its way (its mod is missing from the list), nor by priority until it is read again
  const settled = (g: ConflictGroup) => !renaming && resolved(g, order, find)
  const open = groups.filter(g => !settled(g)).length // still conflicting, as mods are switched here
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
            : groups.map(g => <Group key={g.key} g={g} heroes={characterData} find={find} done={settled(g)} target={Boolean(target && g.mods.some(m => modId(m) === target))}
                onSetPriority={setPriority} onToggleMod={onToggleMod} onKeep={onKeep} onClose={onClose} order={order} ready={ready} />)}
          {spinHidden && <p className="su-note why-checking"><LoaderCircle size={14} className="scan-status-spin" aria-hidden="true" /> Checking for hidden mods…</p>}
          {hiddenFailed && <p className="su-note">Could not read the load order, so no winner is named. <button type="button" className="su-link" onClick={() => { setRead(null); setAgain(n => n + 1) }}>Check again</button></p>}
          {hidden.length > 0 && !spinHidden && (
            <section className="cf-hidden" aria-labelledby="cf-hidden-title">
              <h3 id="cf-hidden-title" className="cf-section">
                <button type="button" aria-expanded={showHidden} aria-controls="cf-hidden-list" onClick={() => setShowHidden(v => !v)}>
                  <ChevronRight size={14} className="cf-caret" aria-hidden="true" />Priority order
                </button>
              </h3>
              <div id="cf-hidden-list" className="t-acc-panel" data-open={showHidden} ref={el => el?.toggleAttribute('inert', !showHidden)}>
                <div className="t-acc-panel-inner">
                  <p className="cf-sub">Mods that shared files at different priorities when this was checked. One marked Hidden loads below the other. Use this one gives a mod the higher priority.</p>
                  {hidden.map(h => { const g = { mods: [h.hidden, h.winner], files: h.files }
                    return <Group key={h.key} g={g} heroes={characterData} find={find} hidden order={order} ready={ready}
                      done={settled(g) && (onIn(g, find).length <= 1 || sureTop(g, order, find) === find(h.hidden))} onSetPriority={setPriority} onToggleMod={onToggleMod} onKeep={onKeep} onClose={onClose} /> })}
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
  const pathOf = (n: string) => `m/${n}_P.pak`
  const pair = ([a, b]: [string, string]): [string, string] => [pathOf(a), pathOf(b)]
  const O = (over: [string, string][], tie: [string, string][] = [], not: [string, string][] = [], unread: string[] = []): Order => ({ hidden: over.map(([h, w]) => ({ hidden: pathOf(h), winner: pathOf(w), files: [] })), tied: tie.map(pair), unsure: not.map(pair), unread })
  const ab = G('A', 'B'), tied = live([P('A', 1), P('B', 1)]), up = live([P('A', 2), P('B', 1)])
  console.assert(!resolved(ab, O([], [['A', 'B']]), tied) && resolved(ab, null, live([P('A', 1), P('B', 1, false)])) && resolved(ab, null, live([P('A', 1)])), 'a tie is open, one left on is resolved')
  console.assert(resolved(ab, O([['B', 'A']]), up) && !resolved(ab, null, up) && !resolved(ab, O([]), up), 'a higher number counts only once the backend confirms it')
  console.assert(!resolved(ab, O([['B', 'A']], [], [], ['m/X_P.pak']), up), 'something could not be read: nothing is sure')
  console.assert(resolved(G('A', 'B', 'C'), O([['B', 'A'], ['C', 'A']], [['B', 'C']]), live([P('A', 2), P('B', 1), P('C', 1)])), 'one above two tied ones: resolved')
  console.assert(loadsNow(ab, O([['B', 'A']]), up) === `${nameKey('m/A_P.pak')} loads above ${nameKey('m/B_P.pak')}.`, 'a sure winner is named')
  for (const [why, o] of [['an outside mod beats it', O([['B', 'A'], ['A', 'T']])], ['an outside mod ties with it', O([['B', 'A']], [['A', 'T']])],
    ['an order the app does not know with an outside mod, a higher number or not', O([['B', 'A']], [], [['A', 'T']])], ['a raw file shared inside the group too', O([['B', 'A']], [], [['A', 'B']])]] as [string, Order][])
    console.assert(loadsNow(ab, o, up) === null && !resolved(ab, o, up), `no winner named: ${why}`)
  console.assert(loadsNow(ab, O([], [['A', 'B']]), tied) === 'Load order not set. The game may use either one.' && loadsNow(ab, null, tied) === null, 'a tie names no winner')
  for (const o of [O([]), O([], [['A', 'B'], ['A', 'T']]), O([], [['A', 'B']], [['A', 'T']]), O([], [['A', 'B']], [], ['x'])])
    console.assert(loadsNow(ab, o, tied) === 'Load order not set between these.', 'a mod the game skips, a third mod, or one unread: not "either one"')
  const at = (o: Order | null, f: Find = tied) => winAt(f('m/A_P.pak')!, [f('m/B_P.pak')!], o, f)
  console.assert(at(O([], [['A', 'B']])) === 2 && at(O([['A', 'B']]), live([P('A', 1), P('B', 3)])) === 4, 'one above the other')
  console.assert([O([]), null, O([], [['A', 'B']], [], ['x']), O([], [['A', 'B']], [['A', 'T']]), O([], [['A', 'B'], ['A', 'Gone']])].every(o => at(o) === null), 'unconfirmed, not read, unsure, or not in the list: no number')
  console.assert(at(O([['A', 'T']], [['A', 'B']]), live([P('A', 1), P('B', 1), P('T', 5)])) === 6, 'above an outside mod too')
  // a priority change renames the mod and the new check no longer has the group
  const g1 = { mods: ['m/A_9999999_P.pak', 'm/B_9999999_P.pak'], files: [] }, g2 = { mods: ['m/C_P.pak', 'm/D_9999999_P.pak'], files: [] }
  const before = keepSeen([], [g1, g2]).map(g => ({ ...g, mods: renamed(g.mods, 'm/C_P.pak', 'm/C_99999999_P.pak') }))
  const after = keepSeen(before, [{ mods: ['m/C_99999999_P.pak', 'm/D_9999999_P.pak'], files: ['x'] }, { mods: ['m/E.pak', 'm/F.pak'], files: [] }])
  console.assert(after.length === 3 && after[0].mods === before[0].mods && after[1].files[0] === 'x' && after[1].key === before[1].key && after[2].mods[0] === 'm/E.pak', 'a fixed group stays, a renamed one is refreshed and keeps its card, a new one goes last', after)
  const reused = keepSeen(keepSeen([], [g1]).map(g => ({ ...g, mods: renamed(g.mods, 'm/A_9999999_P.pak', 'm/A_99999999_P.pak') })), [g1])
  console.assert(reused.length === 2 && reused[0].key !== reused[1].key, 'a path used again is a new card with its own key', reused)
  const two = renamed(renamed(['m/S_1.pak', 'm/S_2.pak'], 'm/S_1.pak', 'm/S_3.pak'), 'm/S_2.pak', 'm/S_1.pak')
  console.assert(two.join() === 'm/S_3.pak,m/S_1.pak', 'a reused name never takes over an older row')
  const inA = { mods: ['m/A/Skin.pak', 'm/A/Icons.pak'], files: [] }, inB = { mods: ['m/B/Skin.pak', 'm/B/Icons.pak'], files: [] }
  console.assert(keepSeen(keepSeen([], [inA, inB]), [inA, inB]).length === 2, 'the same names in two folders are two groups')
  console.assert(renamable('m/Plain.pak') && !renamable('m/.repakxtra-builtin/X.pak'), 'an Unranked mod takes a priority, a built-in does not')
}
