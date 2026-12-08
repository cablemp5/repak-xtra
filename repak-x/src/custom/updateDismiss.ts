// repakxtra: dismissing the Mod Updater's notice for one mod (its Needs update or May crash badge, the Library's strip,
// the header's yellow dot, and the Mod Updater's Needs an update with its count). The mod itself is not changed. A
// dismissal lasts until the mod's files or the game version change, so a later real problem is never hidden, and the
// mod's menu brings it back sooner (Show update notice again). Saved in localStorage, which every window shares.
import { useSyncExternalStore } from 'react'
import { modBase } from './loadoutIdentity'

const KEY = 'repakxtra.updateNotice.dismissed'
/** What the dismissal was made against: the mod's files (date and size) and the game build (xtra_game_build `updated`). */
export type Dismissal = { files: string; game: number }
type Dismissals = Record<string, Dismissal>

/** One key per mod: slashes, case, and on or off (.pak or .bak_repak) never make it another mod. */
export const noticeKey = (path: string) => modBase(path.replace(/\//g, '\\').toLowerCase())
/** The mod's files as the Library lists them: a replaced or rebuilt mod has another date or size. */
export const filesStamp = (m?: { modified_date?: number; file_size?: number } | null) => (m ? `${m.modified_date ?? ''}|${m.file_size ?? ''}` : undefined)

const read = (): Dismissals => {
  try {
    const v: unknown = JSON.parse(localStorage.getItem(KEY) ?? '{}')
    return v && typeof v === 'object' && !Array.isArray(v) ? v as Dismissals : {}
  } catch { return {} }
}
let version = 0
const listeners = new Set<() => void>()
const changed = () => { version++; listeners.forEach(l => l()) }
const write = (d: Dismissals) => { try { localStorage.setItem(KEY, JSON.stringify(d)) } catch { /* full or blocked: this session only */ } changed() }
// another window (the Mod Updater's or the main one) dismissed or brought one back
if (typeof window !== 'undefined' && typeof window.addEventListener === 'function') window.addEventListener('storage', e => { if (e.key === KEY) changed() })

/** Pure: whether a dismissal still holds. What is not known now (no file date, no game build) keeps it: never a badge
 *  the user dismissed coming back on a guess. */
export const holds = (d: Dismissal | undefined, files?: string, game?: number) =>
  Boolean(d) && (files === undefined || d!.files === files) && (!game || !d!.game || d!.game === game)

/** The kinds a dismissal hides: the ones the Mod Updater's notice counts (brokenMods.ts needsUpdater). Broken and
 *  Safety unknown keep their badge. */
export const hides = (kind: string) => kind === 'vfx' || kind === 'risky'

/** The verdicts left once the dismissed ones go (pure). `filesOf`: a mod's files stamp, `game`: the game build now. */
export const withoutDismissed = <V extends { path: string; kind: string }>(verdicts: V[], filesOf: (path: string) => string | undefined, game?: number, saved: Dismissals = read()) =>
  verdicts.filter(v => !hides(v.kind) || !holds(saved[noticeKey(v.path)], filesOf(v.path), game))

/** Drops the dismissals that ended (the mod's files or the game changed), for the mods whose files are known now. */
export function endStale(filesOf: (path: string) => string | undefined, game?: number) {
  const saved = read()
  const ended = Object.keys(saved).filter(k => { const f = filesOf(k); return f !== undefined && !holds(saved[k], f, game) })
  if (!ended.length) return
  ended.forEach(k => delete saved[k])
  write(saved)
}

export const isDismissed = (path: string) => Boolean(read()[noticeKey(path)])
/** Re-renders when a dismissal is made or ends, in any window. */
export const useDismissed = (path: string) => useSyncExternalStore(
  l => { listeners.add(l); return () => { listeners.delete(l) } },
  () => (void version, isDismissed(path)),
)

export function dismissNotice(path: string, files: string | undefined, game: number | undefined) {
  write({ ...read(), [noticeKey(path)]: { files: files ?? '', game: game ?? 0 } })
}
export function showNoticeAgain(path: string) {
  const saved = read()
  if (!(noticeKey(path) in saved)) return
  delete saved[noticeKey(path)]
  write(saved)
}

if (import.meta.env.DEV) {
  const p = 'C:/G/~mods/Glow_9999999_P.pak'
  const v = [{ path: p, kind: 'vfx' }, { path: 'C:/G/~mods/Other_9999999_P.pak', kind: 'vfx' }, { path: 'C:/G/~mods/Bad_9999999_P.pak', kind: 'broken' }]
  const saved = { [noticeKey(p)]: { files: '100|5', game: 7 }, [noticeKey('C:/G/~mods/Bad_9999999_P.pak')]: { files: '1|1', game: 7 } }
  const left = (files: string | undefined, game?: number) => withoutDismissed(v, path => (path === p ? files : '1|1'), game, saved).map(x => x.path)
  console.assert(!left('100|5', 7).includes(p) && left('100|5', 7).length === 2, 'a dismissed mod leaves the list, the others and a Broken stay')
  console.assert(noticeKey('C:/G/~mods/Glow_9999999_P.bak_repak') === noticeKey('c:\\g\\~MODS\\glow_9999999_p.pak'), 'on, off, slashes and case are one mod')
  console.assert(left('200|5', 7).includes(p), 'the dismissal ends when the mod\'s files change')
  console.assert(left('100|5', 8).includes(p), 'the dismissal ends when the game version changes')
  console.assert(!left(undefined, undefined).includes(p), 'unknown files or game keep it dismissed')
  dismissNotice(p, '100|5', 7)
  console.assert(isDismissed(p.replace('.pak', '.bak_repak')), 'saved, and found from the mod turned off')
  endStale(path => (noticeKey(path) === noticeKey(p) ? '100|5' : undefined), 8)
  console.assert(!isDismissed(p), 'a game update ends it in storage too')
  dismissNotice(p, '100|5', 7); showNoticeAgain(p)
  console.assert(!isDismissed(p), 'Show update notice again brings it back')
  localStorage.removeItem(KEY)
}
