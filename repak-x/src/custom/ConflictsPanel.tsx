// repakxtra: the conflicts screen (Check Conflicts, and a mod's own conflict check), in place of Repak X's ClashPanel.
// Mods that are on and change the same game files are grouped by exactly which files they share, and each group says
// in words what they replace ("Both replace Black Panther's materials"), with each mod's priority and switch below.
// Below them, mods hidden by a higher priority mod (xtra_hidden_mods), then Duplicates.tsx. Each mod has one action: Use
// this one (a priority above the others) or, when no number settles it, Use only this one (the others go off).
import { useEffect, useMemo, useRef, useState } from 'react'
import { motion } from 'framer-motion'
import { invoke } from '@tauri-apps/api/core'
import { Check, ChevronRight, LoaderCircle } from 'lucide-react'
import { PriorityControl, isSpecial, outranks, rankKey } from './PriorityControl'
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

type Clash = { file_path: string; mod_paths: string[]; files?: string[] }
type Mod = { path: string; priority?: number; enabled?: boolean }
/** The app's hero list: a hero's id and name, and per skin its id and name */
type Hero = { name: string; id: string; skinid?: string; skin_name?: string }
export type ConflictGroup = { mods: string[]; files: string[] }
/** xtra_why.rs Hidden: `winner` replaces `files` of `hidden` at a higher priority */
type Hidden = { hidden: string; winner: string; files: string[] }
/** Any app's built-in keeps its name (xtra_builtins.rs fixed_place), so its priority cannot change. */
const fixedName = (path: string) => /[\\/]\.repakxtra-builtin[\\/]/i.test(path)
const fileOf = (path: string) => path.split(/[\\/]/).pop() ?? ''
/** Any name but a built-in's takes a priority (set_mod_priority strips only its own suffixes), Unranked too. */
const renamable = (path: string) => !fixedName(path)

/** A mod's path without its on/off extension: the same mod before and after a switch. */
const stemOf = modBase
/** The same mod after a switch or a priority change too (its 9s and a leading !): its name alone. */
const sameMod = (p: string) => nameKey(p).replace(/^!/, '').toLowerCase()
/** The same mod in its folder: two folders can each hold a "Skin", and those are two mods. */
const sameModIn = (p: string) => `${p.replace(/[\\/][^\\/]*$/, '').toLowerCase()}|${sameMod(p)}`

/** A group is resolved once at most one mod is left on, or one of them outranks every other (same Special state, all
 *  numbered). Toggling ! on one of two tied mods makes their order unknown, not resolved. */
export const resolved = (g: ConflictGroup, find: (path: string) => Mod | undefined) => {
  const on = g.mods.map(find).filter((m): m is Mod => Boolean(m && m.enabled !== false))
  return on.length <= 1 || on.some(m => on.every(o => o === m || outranks(m, o)))
}

/** What loads now, in words. A winner is named only when its priority outranks every other mod that is on and the hidden
 *  check found each pair too: that check leaves out a mod the game skips, which a priority alone cannot tell. Null: nothing
 *  certain to say. `hidden`: every pair, null while it is read or when it could not be. */
export function loadsNow(g: ConflictGroup, hidden: Hidden[] | null, find: (path: string) => Mod | undefined): string | null {
  const on = g.mods.map(find).filter((m): m is Mod => Boolean(m && m.enabled !== false))
  if (on.length <= 1) return null
  const top = on.find(m => on.every(o => o === m || outranks(m, o)))
  if (top) return hidden && on.every(o => o === top || hidden.some(h => find(h.hidden) === o && find(h.winner) === top))
    ? `${nameKey(top.path)} loads above ${on.length === 2 ? nameKey(on.find(o => o !== top)!.path) : 'the others here'}.` : null
  // one of them is under a mod outside the group: the game may use neither
  const under = !hidden || on.some(o => hidden.some(h => find(h.hidden) === o && !unhidden(h, find)))
  return under ? 'Load order not set between these.' : `Load order not set. The game may use ${on.length === 2 ? 'either one' : 'any of them'}.`
}

/** The priority that puts `mod` above the other mods of its group and above every mod that hides it. Null when no number
 *  settles it: a built-in's fixed name, a ! mod against one without it, or an unranked one. */
export function winAt(mod: Mod, others: Mod[], hidden: Hidden[], find: (path: string) => Mod | undefined): number | null {
  if (!renamable(mod.path) || others.some(o => isSpecial(o.path) !== isSpecial(mod.path) || !((o.priority ?? 0) > 0))) return null
  return Math.max(topFor(mod.path, hidden, find), ...others.map(o => (o.priority ?? 0) + 1))
}

/** The groups to show after a check: the ones shown before keep their place (the fresh copy when the check still has
 *  them, else as they were, to show as resolved), then the new ones. A group is the same group whatever its mods'
 *  priorities and switches (sameMod). Pure. */
export function keepSeen(before: ConflictGroup[], now: ConflictGroup[]) {
  const id = (g: ConflictGroup) => g.mods.map(sameModIn).sort().join('|')
  const fresh = new Map(now.map(g => [id(g), g]))
  const old = new Set(before.map(id))
  return [...before.map(g => fresh.get(id(g)) ?? g), ...now.filter(g => !old.has(id(g)))]
}

/** A hidden pair is fixed once the hidden mod outranks its winner, or either one is off. A ! mod against one without
 *  it, or an unranked one, loads in an order the app does not set (xtra_conflicts.rs ordered), so it never counts as
 *  fixed by priority. */
export const unhidden = (h: Hidden, find: (path: string) => Mod | undefined) => {
  const a = find(h.hidden), b = find(h.winner)
  if (!a || !b || a.enabled === false || b.enabled === false) return true
  return outranks(a, b)
}

/** One above every mod that hides it, so a single click fixes all its pairs. It never adds a !. */
export const topFor = (path: string, hidden: Hidden[], find: (path: string) => Mod | undefined) =>
  Math.max(0, ...hidden.filter(h => find(h.hidden) === find(path) && !unhidden(h, find)).map(h => find(h.winner)?.priority ?? 0)) + 1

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

/** `hidden`: a hidden pair's card (the hidden mod first), whose winner has no action. `pairs`: every hidden pair, null while unknown. */
function Group({ g, heroes, find, done, hidden, pairs, ready, target, onSetPriority, onToggleMod, onKeep, onClose }: {
  g: ConflictGroup; heroes: Hero[]; find: (path: string) => Mod | undefined; done: boolean
  hidden?: boolean; pairs: Hidden[] | null; ready: boolean // ready: the pairs were read, or could not be. Until then no action is offered
  target?: boolean // the screen opened for one of its mods (a Conflict badge): marked for a moment
  onSetPriority?: (path: string, priority: number, special?: boolean) => void; onToggleMod?: (path: string) => void
  onKeep?: (keep: string, others: Mod[]) => unknown; onClose: () => void
}) {
  const [open, setOpen] = useState(false)
  const [prio, setPrio] = useState(false) // the priority steppers, folded: the action sets them (Tesler)
  const now = loadsNow(g, pairs, find)
  // the moment a group is fixed (Use only this one, a priority, a switch): a quiet success, as the badge turns green
  const was = useRef(done)
  const kept = useRef(false) // Use only this one: its Kept toast plays the success sound, so this one stays quiet
  useEffect(() => { if (done && !was.current && !kept.current) cue('success', { emphasis: 'subtle' }); if (done !== was.current) kept.current = false; was.current = done }, [done])
  const d = describe(g, heroes)
  const title = hidden ? `${nameKey(find(g.mods[1])?.path ?? g.mods[1])} hides ${nameKey(find(g.mods[0])?.path ?? g.mods[0])}` : d.title
  const portrait = d.hero ? resolveHeroImage(d.hero, heroes) : undefined
  return (
    <section className={`cf-group${done ? ' is-resolved' : ''}${target ? ' is-target' : ''}`}>
      <div className="cf-head">
        {portrait && <img className="cf-hero" src={portrait} alt="" />}
        {done && <span className="cf-resolved" role="status"><Check size={13} strokeWidth={2.5} />Resolved</span>}
        <div className="cf-what">
          <h3>{title}</h3>
          <p>
            {hidden && <>{d.subject.replace(/^the same /, 'same ').replace(/^./, c => c.toUpperCase())} · </>}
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
          const hiddenA = hidden ? find(g.mods[0]) : undefined
          const hiddenB = hidden ? find(g.mods[1]) : undefined
          const stillHidden = Boolean(hidden && !done && hiddenA && hiddenB && outranks(hiddenB, hiddenA))
          const tiedNow = Boolean(hidden && !done && hiddenA && hiddenB && rankKey(hiddenA) === rankKey(hiddenB))
          const orderUnknown = Boolean(hidden && !done && hiddenA && hiddenB && !stillHidden && !tiedNow)
          const wins = mod && othersOn.length > 0 && othersOn.every(o => outranks(mod, o))
          const at = mod && !wins && pairs ? winAt(mod, othersOn, pairs, find) : null // unread pairs: no number surely wins
          return (
            <li key={stemOf(path)} className={`cf-mod${on ? '' : ' is-off'}`}>
              <span className="cf-mod-name" title={now}><ModName name={name} /></span>
              {stillHidden && <span className={`cf-role ${i === 0 ? 'is-hidden' : 'is-wins'}`}>{i === 0 ? 'Hidden' : 'Wins'}</span>}
              {tiedNow && i === 0 && <span className="cf-role">Tied</span>}
              {orderUnknown && i === 0 && <span className="cf-role">Order unknown</span>}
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
  onSetPriority?: (path: string, priority: number, special?: boolean) => void; onToggleMod?: (path: string) => void
  onKeep?: (keep: string, others: Mod[]) => unknown; onClose: () => void
  onRemoveDuplicates?: (paths: string[]) => Promise<unknown> // repakxtra: Duplicates' copies to Recently deleted
}) {
  useHeroImages()
  const [target, setTarget] = useState(at ? modId(at) : null)
  const { ref: dialog, onKeyDown: trap } = useDialogFocus(true, onClose) // focus inside, Tab stays inside, Esc closes, back to the opener on close
  // Every group seen since the screen opened stays, in its place: a priority change makes the app check again, and a
  // group it fixed is no longer in the new list, so it would vanish instead of saying Resolved (as Use only this one does)
  const seen = useRef<ConflictGroup[]>([])
  const groups = useMemo(() => (seen.current = keepSeen(seen.current, groupConflicts(clashes))), [clashes])
  // The list is not checked again after a switch or a priority change, so a mod may now have another extension or
  // name suffix: matched by its stem, then by its name alone
  const find = useMemo(() => {
    const byStem = new Map(mods.map(m => [stemOf(m.path), m]))
    const byName = new Map(mods.map(m => [sameModIn(m.path), m])) // in its own folder: never a same-named mod elsewhere
    return (path: string) => byStem.get(stemOf(path)) ?? byName.get(sameModIn(path))
  }, [mods])
  // Hidden pairs, read again whenever the conflict check runs (a priority change or a switch makes App check again).
  // Only the newest read paints, and a pair fixed here keeps its card to say Resolved, as the groups above do.
  const [hidden, setHidden] = useState<Hidden[] | null>(null)
  const [hiddenFailed, setHiddenFailed] = useState(false)
  const req = useRef(0)
  const seenHidden = useRef<Hidden[]>([])
  const [pairs, setPairs] = useState<Hidden[] | null>(null) // every pair, scope or not: Use this one must clear winners the scope leaves out
  useEffect(() => {
    const id = ++req.current
    invoke<Hidden[]>('xtra_hidden_mods').then(r => {
      if (id !== req.current) return
      setPairs(r)
      const key = (h: Hidden) => `${sameModIn(h.hidden)}>${sameModIn(h.winner)}`
      const fresh = new Map(r.map(h => [key(h), h]))
      const old = new Set(seenHidden.current.map(key))
      const mine = (h: Hidden) => !scope || [h.hidden, h.winner].some(p => sameModIn(p) === sameModIn(scope))
      setHidden(seenHidden.current = [...seenHidden.current.map(h => fresh.get(key(h)) ?? h), ...r.filter(h => !old.has(key(h)) && mine(h))])
      setHiddenFailed(false)
    }, () => { if (id === req.current) { setHiddenFailed(true); setPairs(null) } })
  }, [clashes])
  const spinHidden = useShownBusy(hidden === null && !hiddenFailed)
  const [showHidden, setShowHidden] = useState(false) // folded: a load order question, rarer than a clash (Tesler, Occam)
  useEffect(() => {
    if (!target) return
    dialog.current?.querySelector('.cf-group.is-target')?.scrollIntoView({ block: 'start' })
    const t = setTimeout(() => setTarget(null), 2400)
    return () => clearTimeout(t)
  }, [target])
  const open = groups.filter(g => !resolved(g, find)).length // still conflicting, as mods are switched here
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
            : groups.map(g => <Group key={g.mods.map(stemOf).join('|')} g={g} heroes={characterData} find={find} done={resolved(g, find)} target={Boolean(target && g.mods.some(m => modId(m) === target))}
                onSetPriority={onSetPriority} onToggleMod={onToggleMod} onKeep={onKeep} onClose={onClose} pairs={pairs} ready={pairs !== null || hiddenFailed} />)}
          {spinHidden && <p className="su-note why-checking"><LoaderCircle size={14} className="scan-status-spin" aria-hidden="true" /> Checking for hidden mods…</p>}
          {hiddenFailed && <p className="su-note">Could not check for mods hidden by a higher priority mod.</p>}
          {hidden && hidden.length > 0 && !spinHidden && (
            <section className="cf-hidden" aria-labelledby="cf-hidden-title">
              <h3 id="cf-hidden-title" className="cf-section">
                <button type="button" aria-expanded={showHidden} aria-controls="cf-hidden-list" onClick={() => setShowHidden(v => !v)}>
                  <ChevronRight size={14} className="cf-caret" aria-hidden="true" />Hidden by a higher priority mod
                </button>
              </h3>
              <div id="cf-hidden-list" className="t-acc-panel" data-open={showHidden} ref={el => el?.toggleAttribute('inert', !showHidden)}>
                <div className="t-acc-panel-inner">
                  <p className="cf-sub">These mods are on, but a mod with a higher priority replaces the same files, so the game shows that mod's versions. Use this one gives the hidden one the higher priority.</p>
                  {hidden.map(h => <Group key={`${stemOf(h.hidden)}>${stemOf(h.winner)}`} g={{ mods: [h.hidden, h.winner], files: h.files }} heroes={characterData} find={find}
                    done={unhidden(h, find)} hidden pairs={pairs} ready onSetPriority={onSetPriority} onToggleMod={onToggleMod} onKeep={onKeep} onClose={onClose} />)}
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
  const live = (ms: Mod[]) => (p: string) => ms.find(m => m.path === p)
  const g3 = { mods: ['A.pak', 'B.pak', 'C.pak'], files: [] }
  console.assert(!resolved(g3, live([{ path: 'A.pak', priority: 1 }, { path: 'B.pak', priority: 1 }, { path: 'C.pak', priority: 1, enabled: false }])), 'two on at one priority: open')
  console.assert(resolved(g3, live([{ path: 'A.pak', priority: 1 }, { path: 'B.pak', priority: 2 }, { path: 'C.pak', priority: 3 }])), 'each at its own priority: resolved')
  console.assert(resolved(g3, live([{ path: 'A.pak', priority: 1 }, { path: 'B.pak', enabled: false }])), 'one left on (C gone): resolved')
  // a priority change renames the mod (A_9999999_P -> A_99999999_P) and the new check no longer has the group
  const ab = { mods: ['m/A_9999999_P.pak', 'm/B_9999999_P.pak'], files: [] }, cd = { mods: ['m/C_9999999_P.pak', 'm/D_9999999_P.pak'], files: [] }
  const after = keepSeen([ab, cd], [{ mods: ['m/C_99999999_P.pak', 'm/D_9999999_P.pak'], files: ['x'] }, { mods: ['m/E.pak', 'm/F.pak'], files: [] }])
  const inA = { mods: ['m/A/Skin.pak', 'm/A/Icons.pak'], files: [] }, inB = { mods: ['m/B/Skin.pak', 'm/B/Icons.pak'], files: [] }
  const both = keepSeen([inA, inB], [inA, inB])
  console.assert(both[0] === inA && both[1] === inB, 'the same names in two folders are two groups', both)
  const pairs = [{ hidden: 'm/A_9999999_P.pak', winner: 'm/B_99999999_P.pak', files: [] }, { hidden: 'm/A_9999999_P.pak', winner: 'm/C_999999999_P.pak', files: [] }]
  const lib = live([{ path: 'm/A_9999999_P.pak', priority: 1 }, { path: 'm/B_99999999_P.pak', priority: 2 }, { path: 'm/C_999999999_P.pak', priority: 3 }])
  console.assert(topFor('m/A_9999999_P.pak', pairs, lib) === 4 && !unhidden(pairs[0], lib), 'one above every mod that hides it')
  const bang = live([{ path: 'm/A_99999999_P.pak', priority: 2 }, { path: 'm/!B_9999999_P.pak', priority: 1 }])
  console.assert(!unhidden({ hidden: 'm/A_99999999_P.pak', winner: 'm/!B_9999999_P.pak', files: [] }, bang), 'a ! winner is never outranked by number')
  console.assert(unhidden({ hidden: 'm/!A_99999999_P.pak', winner: 'm/!B_9999999_P.pak', files: [] }, live([{ path: 'm/!A_99999999_P.pak', priority: 2 }, { path: 'm/!B_9999999_P.pak', priority: 1 }])), 'two ! mods order by number')
  console.assert(unhidden(pairs[0], live([{ path: 'm/A_9999999_P.pak', priority: 3 }, { path: 'm/B_99999999_P.pak', priority: 2 }])), 'outranking its winner fixes the pair')
  console.assert(!resolved({ mods: ['!A_9999999_P.pak', 'B_9999999_P.pak'], files: [] }, live([{ path: '!A_9999999_P.pak', priority: 1 }, { path: 'B_9999999_P.pak', priority: 1 }])), 'toggling ! on one of two tied mods makes order unknown, not resolved')
  console.assert(!resolved({ mods: ['!A.pak', 'B.pak'], files: [] }, live([{ path: '!A.pak', priority: 0 }, { path: 'B.pak', priority: 0 }])), 'unranked and ! have unknown order, not resolved')
  console.assert(resolved({ mods: ['!A_P.pak', '!B_P.pak'], files: [] }, live([{ path: '!A_P.pak', priority: 2 }, { path: '!B_P.pak', priority: 1 }])), 'two ! mods at distinct numbers are resolved')
  console.assert(!resolved({ mods: ['!A_P.pak', '!B_P.pak'], files: [] }, live([{ path: '!A_P.pak', priority: 1 }, { path: '!B_P.pak', priority: 1 }])), 'two ! mods at one number are tied')
  const P = (n: string, priority: number, enabled = true) => ({ path: `m/${n}_P.pak`, priority, enabled })
  const gab = { mods: ['m/A_P.pak', 'm/B_P.pak'], files: [] }, pair = { hidden: 'm/B_P.pak', winner: 'm/A_P.pak', files: [] }
  console.assert(loadsNow(gab, [], live([P('A', 1), P('B', 1)])) === 'Load order not set. The game may use either one.', 'a tie names no winner')
  console.assert(loadsNow(gab, [pair], live([P('A', 2), P('B', 1)])) === `${nameKey('m/A_P.pak')} loads above ${nameKey('m/B_P.pak')}.`, 'a confirmed winner is named')
  console.assert(loadsNow(gab, [], live([P('A', 2), P('B', 1)])) === null && loadsNow(gab, null, live([P('A', 2), P('B', 1)])) === null, 'a higher number the hidden check does not confirm names no winner')
  console.assert(loadsNow(gab, null, live([P('A', 1), P('B', 1)])) === 'Load order not set between these.', 'pairs not read: no word on what the game uses')
  console.assert(loadsNow(gab, [{ hidden: 'm/A_P.pak', winner: 'm/T_P.pak', files: [] }], live([P('A', 1), P('B', 1), P('T', 3)])) === 'Load order not set between these.', 'under a third mod: the game may use neither')
  console.assert(loadsNow(gab, [pair], live([P('A', 2), P('B', 1, false)])) === null, 'one left on: nothing to say')
  const w = (a: Mod, b: Mod, h: Hidden[] = [], more: Mod[] = []) => winAt(a, [b], h, live([a, b, ...more]))
  console.assert(w(P('A', 1), P('B', 1)) === 2 && w(P('A', 0), P('B', 3)) === 4, 'one above the other')
  console.assert(w(P('!A', 1), P('B', 1)) === null && w(P('A', 1), P('B', 0)) === null && winAt({ path: 'm/.repakxtra-builtin/X.pak', priority: 1 }, [P('B', 1)], [], live([])) === null, 'no number settles a ! mix, an unranked mod, or a built-in')
  console.assert(w(P('A', 1), P('B', 1), [{ hidden: 'm/A_P.pak', winner: 'm/T_P.pak', files: [] }], [P('T', 5)]) === 6, 'above a third mod that hides it too')
  console.assert(resolved({ mods: ['m/A_P.pak', 'm/B_P.pak', 'm/C_P.pak'], files: [] }, live([P('A', 2), P('B', 1), P('C', 1)])), 'one above two tied ones: resolved')
  console.assert(renamable('m/Plain.pak') && !renamable('m/.repakxtra-builtin/X.pak'), 'an Unranked mod takes a priority, a built-in does not')
  console.assert(after.length === 3 && after[0] === ab && after[1].files[0] === 'x' && after[2].mods[0] === 'm/E.pak', 'a fixed group stays, a still open one is refreshed, a new one goes last', after)
}
