// repakxtra: dismissing every notice on one mod (its Needs update, May crash, Broken, or Safety unknown badge, the
// Library's strip, the header's yellow dot, the Problems filter, and the Mod Updater's Needs an update with its count:
// a dismissed mod looks like a mod with no notice everywhere the notices are shown). Display only: the
// mod is not changed, and what Update, Turn off, and the wait for mappings may do still reads the verdict itself
// (brokenMods.ts rawVerdictOf). A dismissal holds for the verdict's stamp (xtra_broken.rs notice_stamp: every file of
// the mod and the game build it was judged on), so a changed mod or a game update brings the notice back, and the mod's
// menu brings it back sooner (Show notices again). Saved in localStorage, which every window shares.
import { useSyncExternalStore } from 'react'
import { modBase } from './loadoutIdentity'

export const KEY = 'repakxtra.updateNotice.dismissed'
/** What the dismissal was made against: the stamp of the verdict it hid, its kind, and a hash of its reason (reasonHash).
 *  One without all three (only unreleased builds wrote those) hides nothing and goes at the next check. */
export type Dismissal = { stamp: string; kind?: string; reason?: string }
export type Dismissals = Record<string, Dismissal>
type Store = Pick<Storage, 'getItem' | 'setItem'>

/** A short hash of a notice's reason (FNV-1a, 8 hex digits): the same kind with other words is another notice. */
export const reasonHash = (reason: string) => {
  let h = 0x811c9dc5
  for (let i = 0; i < reason.length; i++) h = Math.imul(h ^ reason.charCodeAt(i), 0x01000193)
  return (h >>> 0).toString(16).padStart(8, '0')
}

/** One key per mod: slashes, case, and on or off (.pak or .bak_repak) never make it another mod. */
export const noticeKey = (path: string) => modBase(path.replace(/\//g, '\\').toLowerCase())

/** Pure: whether `v` is dismissed in `saved`. Only for the files and game build it was made against (the stamp), the
 *  kind it hid, and the words it said: a different notice on the same mod shows (Needs update that becomes Broken, or
 *  "may look wrong" that becomes "the game can crash"). No stamp, no dismissal. */
export const dismissedIn = (saved: Dismissals, v?: { path: string; kind: string; stamp?: string; reason?: string } | null) => {
  const d = v && v.stamp ? saved[noticeKey(v.path)] : undefined
  return Boolean(d && d.stamp === v!.stamp && d.kind === v!.kind && d.reason !== undefined && d.reason === reasonHash(v!.reason ?? ''))
}

/** Pure: whether the Mod Updater leaves `v` out of Needs an update and its ticks for a dismissal. Only the kinds it counts
 *  (Needs update and May crash, brokenMods.ts needsUpdater): its other lists read the verdict as they always did. */
export const leavesUpdater = (saved: Dismissals, v?: { path: string; kind: string; stamp?: string; reason?: string } | null) =>
  Boolean(v && (v.kind === 'vfx' || v.kind === 'risky') && dismissedIn(saved, v))

/** The dismissals kept in `store`, with what changes them. The app's own is `live` (localStorage). The self-checks below
 *  make their own on a store in memory: never the saved ones, which other copies of the app share (devStorage.ts). */
export function dismissals(store: () => Store | undefined) {
  let cache: Dismissals | null = null
  let version = 0
  const listeners = new Set<() => void>()
  const read = (): Dismissals => {
    if (cache) return cache
    try {
      const v: unknown = JSON.parse(store()?.getItem(KEY) ?? '{}')
      cache = v && typeof v === 'object' && !Array.isArray(v) ? v as Dismissals : {}
    } catch { cache = {} }
    return cache
  }
  const changed = () => { cache = null; version++; listeners.forEach(l => l()) }
  const write = (d: Dismissals) => { try { store()?.setItem(KEY, JSON.stringify(d)) } catch { /* full or blocked: this session only */ } cache = d; version++; listeners.forEach(l => l()) }
  return {
    read,
    changed,
    version: () => version,
    subscribe: (l: () => void) => { listeners.add(l); return () => { listeners.delete(l) } },
    /** Whether this mod has a dismissal saved (it may be for a verdict it no longer has: endStale drops those). */
    saved: (path: string) => noticeKey(path) in read(),
    dismiss: (path: string, stamp: string, kind: string, reason: string) => write({ ...read(), [noticeKey(path)]: { stamp, kind, reason: reasonHash(reason) } }),
    showAgain: (path: string) => {
      const saved = { ...read() }
      if (!(noticeKey(path) in saved)) return
      delete saved[noticeKey(path)]
      write(saved)
    },
    /** Drops the dismissals that ended: their mod's verdict now has another stamp (its files or the game changed), kind,
     *  or reason, and ones saved without a stamp, a kind, or a reason. A mod with no verdict in this check keeps its own
     *  (a check can leave a mod out for now), and it never holds for another verdict anyway. */
    endStale: (verdicts: { path: string; kind: string; stamp?: string; reason?: string }[]) => {
      const saved = read()
      const now = new Map(verdicts.map(v => [noticeKey(v.path), v]))
      const whole = (d?: Dismissal) => Boolean(d?.stamp && d.kind && d.reason)
      const ended = Object.keys(saved).filter(k => !whole(saved[k]) || (now.has(k) && !dismissedIn(saved, now.get(k))))
      if (!ended.length) return
      const kept = { ...saved }
      ended.forEach(k => delete kept[k])
      write(kept)
    },
  }
}

const storage = () => (typeof localStorage === 'undefined' ? undefined : localStorage)
export const live = dismissals(storage)
// another window (the Mod Updater's or the main one) dismissed or brought one back
if (typeof window !== 'undefined' && typeof window.addEventListener === 'function') window.addEventListener('storage', e => { if (e.key === KEY) live.changed() })

/** Re-renders when a dismissal is made or ends, in any window. */
export const useDismissVersion = () => useSyncExternalStore(live.subscribe, live.version)

if (import.meta.env.DEV) {
  const before = storage()?.getItem(KEY) ?? null
  const mem = new Map<string, string>()
  const d = dismissals(() => ({ getItem: k => mem.get(k) ?? null, setItem: (k, v) => { mem.set(k, v) } }))
  const p = 'C:/G/~mods/Glow_9999999_P.pak'
  const glow = { path: p, kind: 'vfx', stamp: '7|100.1|200.2', reason: 'Check for update found its materials still built for an earlier game version, so they may look wrong.' }
  d.dismiss(p, glow.stamp, glow.kind, glow.reason)
  console.assert(dismissedIn(d.read(), glow) && dismissedIn(d.read(), { ...glow, path: p.replace('.pak', '.bak_repak') }), 'dismissed, and found from the mod turned off')
  console.assert(noticeKey('C:/G/~mods/Glow_9999999_P.bak_repak') === noticeKey('c:\\g\\~MODS\\glow_9999999_p.pak'), 'on, off, slashes and case are one mod')
  console.assert(!dismissedIn(d.read(), { ...glow, path: 'C:/G/~mods/Other_9999999_P.pak' }), 'another mod keeps its notice')
  // every kind the notices show can be dismissed, and stays hidden while it is unchanged (owner decisions 2026-12-07)
  const one = (kind: string) => ({ [noticeKey(p)]: { stamp: glow.stamp, kind, reason: reasonHash(glow.reason) } })
  for (const kind of ['vfx', 'risky', 'broken', 'unknown']) console.assert(dismissedIn(one(kind), { ...glow, kind }), `a dismissed ${kind} notice stays hidden while unchanged`)
  console.assert(leavesUpdater(one('vfx'), glow) && leavesUpdater(one('risky'), { ...glow, kind: 'risky' }) && !leavesUpdater(one('broken'), { ...glow, kind: 'broken' }) && !leavesUpdater(one('unknown'), { ...glow, kind: 'unknown' }), 'the Mod Updater leaves out only what it counts')
  // a different notice on the same files and game shows: the dismissal was for the kind it hid, and it ends
  console.assert(!dismissedIn(d.read(), { ...glow, kind: 'broken' }), 'a dismissed Needs update that becomes Broken shows Broken')
  d.endStale([{ ...glow, kind: 'broken' }])
  console.assert(!d.saved(p), 'and its dismissal ends')
  // the same kind with other words is another notice: a milder one dismissed never hides a crash found later
  d.dismiss(p, glow.stamp, glow.kind, glow.reason)
  const crash = { ...glow, reason: "Its materials are stored in the layout of an older game build, whatever the file's date says, so the game can crash loading them." }
  console.assert(!dismissedIn(d.read(), crash), 'a dismissed "may look wrong" shows again as "the game can crash"')
  d.endStale([crash])
  console.assert(!d.saved(p), 'and its dismissal ends')
  // one saved without a kind or a reason (only unreleased builds wrote those): it hides nothing and goes at the next check
  for (const old of [{ stamp: glow.stamp }, { stamp: glow.stamp, kind: glow.kind }]) {
    mem.set(KEY, JSON.stringify({ [noticeKey(p)]: old }))
    d.changed()
    console.assert(!dismissedIn(d.read(), glow) && !dismissedIn(d.read(), { ...glow, kind: 'broken' }), `an entry without ${old.kind ? 'a reason' : 'a kind'} hides nothing`)
    d.endStale([glow])
    console.assert(!d.saved(p), `an entry without ${old.kind ? 'a reason' : 'a kind'} goes`)
  }
  d.dismiss(p, glow.stamp, glow.kind, glow.reason)
  // the stamp holds every file of the mod and the game build (xtra_broken.rs notice_stamp): another one is another verdict
  console.assert(!dismissedIn(d.read(), { ...glow, stamp: '7|100.1|200.3' }), 'a rewritten .ucas or a replaced .utoc ends it')
  console.assert(!dismissedIn(d.read(), { ...glow, stamp: '8|100.1|200.2' }), 'a game update ends it')
  console.assert(!dismissedIn(d.read(), { ...glow, stamp: undefined }) && !dismissedIn({ [noticeKey(p)]: { stamp: '' } }, { ...glow, stamp: '' }), 'no stamp, no dismissal')
  d.endStale([{ ...glow, stamp: '8|100.1|200.2' }])
  console.assert(!d.saved(p), 'a game update ends it in storage too')
  d.dismiss(p, glow.stamp, glow.kind, glow.reason)
  d.endStale([])
  console.assert(d.saved(p), 'a check that left the mod out keeps it')
  d.showAgain(p)
  console.assert(!d.saved(p), 'Show notices again brings it back')
  // an entry saved before stamps (files and game only) never holds, and goes at the next check
  mem.set(KEY, JSON.stringify({ [noticeKey(p)]: { files: '100|5', game: 0 } }))
  d.changed()
  console.assert(!dismissedIn(d.read(), glow), 'an old entry hides nothing')
  d.endStale([glow])
  console.assert(!d.saved(p), 'an old entry without a stamp goes')
  console.assert((storage()?.getItem(KEY) ?? null) === before, 'the self-checks never touch the saved dismissals')
}
