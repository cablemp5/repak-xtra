// repakxtra: the mods on at the crash that match it, ranked: holds the crashed asset, scan flag, recent change, skin, hero
import { type ReactNode, useEffect, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { motion } from 'framer-motion'
import Checkbox from '../components/ui/Checkbox'
import { detectHeroesWithData } from '../utils/heroes'
import { useDialogFocus } from './dialogFocus'
import { type KeepDeps, turnOffWithUndo } from './keepOne'
import { nameKey } from './loadoutStore'
import { ModName, plural } from './modName'
import { type CrashFacts, type Tier, type Tiered, best, crashAdvice, crashPlace, grouped, picks, reasonFor } from './crashTiers'
import { crashTimeline, whenText } from './crashTimeline'
import { ENCRYPTED, devSeed, keptVerdict, rawVerdictOf, verdictLabel } from './brokenMods'
import { noticeKey, reasonHash } from './updateDismiss'
import { modStem } from './loadoutIdentity'
import { onKey } from './setupReport'
import type { Summary } from './CrashLog'
import { useFirstEvent } from './later'
import { BisectPanel } from './laterScreens'
import { OPEN_BISECT, readBisect } from './crashBisect'

type Mod = { path: string; enabled?: boolean; modified_date?: number }
type Details = { character_id?: string | null; character_name?: string | null; files?: string[] }
type Hero = { id: string; name: string }
export type CrashPayload = { crash_type?: string | null; asset_path?: string | null; character_id?: string | null; crash_folder?: string | null }
/** `why`: the row's own evidence under its name ("Needs update", "Turned on Nov 21, 9:42 PM") */
export type Suspect = { mod: Mod; reason: string; tier: Tier; why?: string; full?: string }
/** what the dialog knows beyond the toast: the hero from the game's log, the scan's flagged mods, and mods changed before the crash */
export type Evidence = { heroId?: string | null; flagged?: { path: string; why: string; full?: string }[]; changed?: { path: string; why: string }[] }

const OPEN = 'repakxtra-crash-suspects'
/** crashes from before the app started: suspects are the mods on now, since the report does not say which were on then */
export const previousCrashes = new Set<string>()

export function openSuspects(payload: CrashPayload) {
  window.dispatchEvent(new CustomEvent(OPEN, { detail: { payload, previous: previousCrashes.has(payload.crash_folder ?? '') } }))
}

/** Open the log directly or dismiss the toast to show the next steps. */
export function withSuspects(details: { label: string; onClick: () => void }, payload: CrashPayload, dismiss?: () => void): ReactNode {
  return (
    <span className="cs-toast-actions">
      <button type="button" className="toast-action-btn is-short is-quiet" onClick={e => { e.stopPropagation(); details.onClick() }}>{details.label}</button>
      <button type="button" className="toast-action-btn is-short" onClick={e => { e.stopPropagation(); dismiss?.(); openSuspects(payload) }}>See next steps</button>
    </span>
  )
}

/** Hero match: the mod's own hero id, or (multi-hero mods) any hero its files name. */
export function heroSuspects(on: Mod[], details: Record<string, Details | undefined>, heroes: Hero[], id: string): Suspect[] {
  const name = heroes.find(h => h.id === id)?.name
  if (!name) return []
  return on.filter(m => {
    const d = details[m.path]
    return d?.character_id === id || (Array.isArray(d?.files) && detectHeroesWithData(d.files, heroes).includes(name))
  }).map(mod => ({ mod, reason: name, tier: 'hero' as const }))
}

/** The suspects, and `failed` when the file check could not run (never read as "no match"). */
export async function findSuspects(p: CrashPayload, on: Mod[], details: Record<string, Details | undefined>, heroes: Hero[], ev: Evidence = {}): Promise<{ rows: Suspect[]; failed: boolean }> {
  let failed = false
  const heroId = p.character_id || ev.heroId || null
  const byPath = new Map(on.map(m => [m.path, m]))
  const extra = (tier: Tier, list: { path: string; why: string; full?: string }[] = []) => list.flatMap(x => { const mod = byPath.get(x.path); return mod ? [{ mod, tier, reason: reasonFor(tier), why: x.why, full: x.full }] : [] })
  const found: Suspect[] = [...extra('flagged', ev.flagged), ...extra('changed', ev.changed)]
  if ((p.asset_path || heroId) && on.length) {
    const rows = await invoke<Tiered[]>('xtra_crash_tiers', { assetPath: p.asset_path ?? '', heroId, modPaths: on.map(m => m.path) })
      .catch(() => { failed = true; return [] as Tiered[] })
    // the hero the backend matched on (the crashed asset's folder wins over the crash's id)
    const heroName = (r: Tiered) => heroes.find(h => h.id === (r.hero ?? heroId))?.name
    found.push(...rows.flatMap(r => { const mod = byPath.get(r.path); return mod ? [{ mod, tier: r.tier, reason: reasonFor(r.tier, heroName(r), r.other_skin) }] : [] }))
  }
  if (!found.some(s => s.tier === 'asset' || s.tier === 'skin' || s.tier === 'hero') && heroId) found.push(...heroSuspects(on, details, heroes, heroId))
  return { rows: best(found), failed }
}

/** mods a timeline says changed before the crash, newest change each; timeline names are file names without priority */
export function changedMods(events: { t: number; kind: string; ok: string[] }[], on: Mod[], onKeys?: string[]): { path: string; why: string }[] {
  const verb: Record<string, string> = { install: 'Installed', replace: 'Replaced with a new copy', enable: 'Turned on', update: 'Updated in the Mod Updater', loadout: 'Switched by a loadout' }
  // a saved key (on_key) has its suffix off already: only the priority suffix comes off it
  const bare = (file: string) => file.replace(/(_\d+)?_P$/i, '').toLowerCase()
  const name = (path: string) => bare(modStem(path.split(/[\\/]/).pop()!))
  const keyName = (key: string) => bare(key.split('/').pop()!)
  const latest = new Map<string, { t: number; kind: string }>()
  for (const e of events) if (verb[e.kind]) for (const n of e.ok) { const k = n.toLowerCase(); if ((latest.get(k)?.t ?? -1) <= e.t) latest.set(k, e) }
  // a name two mods share does not say which changed: counted over the saved keys, so a deleted mod still counts
  const count = new Map<string, number>()
  for (const n of onKeys ? onKeys.map(keyName) : on.map(m => name(m.path))) count.set(n, (count.get(n) ?? 0) + 1)
  return on.flatMap(m => { const e = count.get(name(m.path)) === 1 && latest.get(name(m.path)); return e ? [{ path: m.path, why: `${verb[e.kind]} ${whenText(e.t)}` }] : [] })
}

/** a dismissed notice is the user's choice about a badge, not a reason to drop crash evidence, so the verdict is read whole */
export const flaggedMods = (on: Mod[]) => on.flatMap(m => {
  const v = rawVerdictOf(m.path)
  const flagged = v && !v.reason.startsWith(ENCRYPTED) && (v.kind === 'risky' || (v.kind === 'vfx' && (!v.usmapWait || v.crash)))
  return flagged && keptVerdict(v) ? [{ path: m.path, why: shortWhy(verdictLabel(v.usmapWait && v.crash ? 'risky' : v.kind), v.reason), full: v.reason }] : []
})

/** The mod's file was written after the crash (seconds): a new copy, not the one the game had. */
export const replacedAfter = (m: Mod, crashTime?: number) => Boolean(crashTime && m.modified_date && m.modified_date > crashTime)

/** a comma ends the reason's opening unless a count follows, so a list stays whole; the row's ellipsis cuts a long one */
export const shortWhy = (label: string, reason: string) => { const head = reason.split(/[.:(]|, (?!(?:and )?\d)/)[0].trim(); return head ? `${label}. ${head}` : label }

function guidance(suspects: Suspect[] | null, place: ReturnType<typeof crashPlace>, failed: boolean, time?: number) {
  return suspects === null ? 'Checking the report…'
    : place?.notMods ? place.text
    : failed ? 'Could not check the game file. Try again or test mods in groups.'
    : !suspects.length ? 'No matching mods found. Try testing in groups.'
    : !suspects.some(s => s.mod.enabled) ? 'Matching mods are already off. Launch Rivals again.'
    : suspects.some(s => s.tier === 'asset' && s.mod.enabled && !replacedAfter(s.mod, time)) ? 'Turn off mods that replace the file, then retry.'
    : suspects.every(s => !s.mod.enabled || replacedAfter(s.mod, time))
      ? 'The matching files have changed since the crash. Try launching again.'
    : suspects.some(s => s.tier === 'asset' && s.mod.enabled) ? 'The file match changed. Try the other matches one at a time.'
    : suspects.some(s => s.tier === 'asset') ? 'File matches are already off. Try the others one at a time.'
    : suspects.every(s => s.tier === 'hero') ? 'Only the hero matches. Test one mod at a time.'
    : 'Turn off one possible match at a time, then retry.'
}

/** Use the same folder as the dialog so an older crash cannot explain a newer one. */
export async function crashSummary(p: CrashPayload) {
  const id = crashId(p.crash_folder)
  const facts = id ? await invoke<CrashFacts | null>('xtra_crash_by_id', { id }).catch(() => null) : null
  return crashAdvice(facts, p.asset_path)
}

const crashId = (folder?: string | null) => folder?.split(/[\\/]/).filter(Boolean).pop() ?? ''

const name = nameKey

/** Mounted once in App: opens on See suspects. */
export default function CrashSuspects({ deps, mods, details, heroes }: {
  deps: KeepDeps; mods: Mod[]; details: Record<string, Details | undefined>; heroes: Hero[]
}) {
  const [testing] = useState(() => Boolean(readBisect()))
  const asked = useFirstEvent(OPEN_BISECT, testing)
  const [crash, setCrash] = useState<{ payload: CrashPayload; previous: boolean } | null>(null)
  const [suspects, setSuspects] = useState<Suspect[] | null>(null)
  // atCrash: the mods on when it crashed are known (else the mods on now), place: where it crashed when not the game's code
  const [ctx, setCtx] = useState<{ atCrash: boolean; place: ReturnType<typeof crashPlace>; time?: number }>({ atCrash: false, place: null })
  const [failed, setFailed] = useState(false)
  const [picked, setPicked] = useState<Set<string>>(new Set())
  const [busy, setBusy] = useState(false)
  // focus moves into the dialog, Tab stays in it, and it goes back to the toast's button on close
  const { ref, onKeyDown } = useDialogFocus(Boolean(crash), () => { if (!busy) setCrash(null) })
  useEffect(() => {
    const open = (e: Event) => { setCrash((e as CustomEvent).detail); setSuspects(null); setFailed(false); setCtx({ atCrash: false, place: null }) }
    window.addEventListener(OPEN, open)
    return () => window.removeEventListener(OPEN, open)
  }, [])
  useEffect(() => {
    if (!crash) return
    let live = true
    void (async () => {
      const id = crashId(crash.payload.crash_folder)
      const quiet = <T,>(p: Promise<T>) => p.catch(() => null)
      // this crash's own report is read together with the others, so the list waits only for the slowest read
      const [facts, log, timeline] = await Promise.all([
        id ? quiet(invoke<(CrashFacts & { time: number }) | null>('xtra_crash_by_id', { id })) : null,
        // the hero the report does not name is read here once and handed to the log line, which otherwise reads it later
        crash.payload.character_id || !id ? null : quiet(invoke<Summary>('xtra_crash_log_summary', { id })),
        id ? crashTimeline(id) : null,
      ])
      const time = facts?.time
      const onThen = time ? await quiet(invoke<string[] | null>('xtra_mods_on_at', { time })) : null
      const keys = onThen && new Set(onThen)
      const on = keys ? mods.filter(m => keys.has(onKey(m.path))) : mods.filter(m => m.enabled)
      const found = await findSuspects(crash.payload, on, details, heroes, { heroId: crash.payload.character_id ? null : log?.hero_id, flagged: flaggedMods(on), changed: changedMods(timeline?.events ?? [], on, onThen ?? undefined) })
      if (!live) return
      const s = found.rows
      const place = crashPlace(facts)
      setCtx({ atCrash: Boolean(keys), place, time })
      setFailed(found.failed)
      setSuspects(s)
      // a crash outside the game's code pre-checks only mods holding the crashed file, skipping any turned off or replaced since
      setPicked(new Set(picks(s, place?.notMods).filter(x => x.mod.enabled && !replacedAfter(x.mod, time)).map(x => x.mod.path)))
    })()
    return () => { live = false }
  }, [crash])   // once per opening: the list does not reshuffle while it is open
  const bisect = testing || asked ? <BisectPanel asked={asked} deps={deps} mods={mods} /> : null
  if (!crash) return bisect
  const close = () => { if (!busy) setCrash(null) }
  const turnOff = async () => {
    const chosen = (suspects ?? []).filter(s => picked.has(s.mod.path) && s.mod.enabled).map(s => s.mod)
    setBusy(true)
    try {
      const done = await turnOffWithUndo(deps, chosen, 'Suspects off', chosen.length === 1 ? `Turned off ${name(chosen[0].path)}.` : `Turned off ${plural(chosen.length, 'mod')}.`)
      if (done) setCrash(null)
    } finally { setBusy(false) }
  }
  const testGroups = () => {
    if (busy) return
    close()
    window.dispatchEvent(new CustomEvent(OPEN_BISECT, { detail: crashId(crash.payload.crash_folder) }))
  }
  // every row already off: nothing to turn off, the way out is Close (and the test)
  const canTurnOff = Boolean(suspects?.some(s => s.mod.enabled))
  const next = guidance(suspects, ctx.place, failed, ctx.time)
  return (<>{bisect}
    <div className="modal-overlay" onClick={close}>
      <motion.div className="modal-content cs-modal" role="dialog" aria-modal="true" aria-label="Crash suspects" onClick={e => e.stopPropagation()}
        ref={ref} tabIndex={-1} onKeyDown={onKeyDown}
        initial={{ opacity: 0, scale: 0.97 }} animate={{ opacity: 1, scale: 1 }} transition={{ duration: 0.15 }}>
        <div className="modal-header">
          <div>
            <h2>Crash suspects</h2>
            <p className="cs-lead" role="status">{next}</p>
          </div>
          <button className="modal-close" disabled={busy} onClick={close} aria-label="Close">×</button>
        </div>
        <div className="modal-body cs-body">
          {suspects && suspects.length > 0 && <>
            {!ctx.atCrash && <p className="cs-note">No saved mod list. Showing current matches.</p>}
            {failed && ctx.place?.notMods && <p className="cs-note">Could not check the reported file.</p>}
            {grouped(suspects).map(g => (
              <section key={g.title} className="cs-group" aria-label={g.title}>
                <h3 className="cs-group-title">{g.title}</h3>
                <ul className="cs-list">{g.rows.map(s => (
                  <li key={s.mod.path}>
                    {/* a mod turned off since the crash stays listed (it was on then), but there is nothing to turn off */}
                    <Checkbox size="sm" isDisabled={busy || !s.mod.enabled} checked={picked.has(s.mod.path) && Boolean(s.mod.enabled)} onChange={(v: boolean) => setPicked(prev => {
                      const next = new Set(prev)
                      if (v) next.add(s.mod.path); else next.delete(s.mod.path)
                      return next
                    })}>
                      <span className="cs-row-text">
                        <span className="cs-name"><ModName name={name(s.mod.path)} /></span>
                        {(s.why || !s.mod.enabled || replacedAfter(s.mod, ctx.time)) && <span className="cs-why" title={s.full ?? s.why}>{[!s.mod.enabled && 'Off now', replacedAfter(s.mod, ctx.time) && 'Replaced after the crash', s.why].filter(Boolean).join('. ')}</span>}
                      </span>
                    </Checkbox>
                  </li>
                ))}</ul>
              </section>
            ))}
          </>}
        </div>
        <div className="modal-footer cs-footer">
          {suspects && canTurnOff && <button type="button" className="lo-text-btn cs-test" disabled={busy} onClick={testGroups}>Test in groups</button>}
          <button type="button" className="lo-text-btn" disabled={busy} onClick={close}>{canTurnOff ? 'Cancel' : 'Close'}</button>
          {suspects !== null && !canTurnOff && (
            <button type="button" className="btn-primary" disabled={busy} onClick={testGroups}>Find the crashing mod</button>
          )}
          {canTurnOff && (
            <button type="button" className="btn-primary" disabled={busy || picked.size === 0} onClick={turnOff}>
              {busy ? 'Turning off…' : picked.size ? `Turn off ${plural(picked.size, 'mod')}` : 'Turn off'}
            </button>
          )}
        </div>
      </motion.div>
    </div>
  </>)
}

if (import.meta.env.DEV && devSeed) {
  // a dismissed notice is the user's choice about a badge, never crash evidence: crash suspects still name the mod
  const p = 'C:/G/~mods/Crashy_9999999_P.pak'
  const wait = 'C:/G/~mods/Waiting_9999999_P.pak'
  const proven = 'C:/G/~mods/Proven_9999999_P.pak'
  const restoreWait = devSeed([
    { path: wait, kind: 'vfx', reason: "An update found it needs the game's new mappings before it can be rebuilt whole.", usmapWait: 1 },
    { path: p, kind: 'risky', reason: 'The mesh has bones the game no longer has.', usmapWait: 1 },
    { path: proven, kind: 'vfx', reason: 'Its effects use a layout that can crash the game.', usmapWait: 1, crash: true },
  ], {})
  console.assert(flaggedMods([{ path: wait }, { path: p }] as Mod[]).map(m => m.path).join() === p, 'a mapping wait by itself is not crash evidence')
  console.assert(flaggedMods([{ path: proven }] as Mod[])[0]?.why.startsWith('May crash.'), 'a confirmed VFX crash finding stays visible while mappings are pending')
  restoreWait()
  const restore = devSeed([{ path: p, kind: 'risky', reason: 'A Blueprint mod installed before the last game update.', stamp: 's' }], { [noticeKey(p)]: { stamp: 's', kind: 'risky', reason: reasonHash('A Blueprint mod installed before the last game update.') } })
  console.assert(flaggedMods([{ path: p } as Mod]).length === 1, 'a dismissed mod still counts as a crash suspect')
  restore()
}

if (import.meta.env.DEV) {
  const heroes = [{ id: '1026', name: 'Black Panther' }, { id: '1011', name: 'Hulk' }]
  const on = [{ path: 'a.pak', enabled: true }, { path: 'b.pak', enabled: true }, { path: 'c.pak', enabled: true }]
  const details = {
    'a.pak': { character_id: '1026' },
    'b.pak': { character_id: '', files: ['Marvel/Content/Marvel/Characters/1026/1026001/Meshes/SK_1026_1026001.uasset', 'Marvel/Content/Marvel/Characters/1011/1011001/Meshes/SK_1011.uasset'] },
    'c.pak': { character_id: '1011' },
  }
  const asset: Suspect = { tier: 'asset', mod: { path: 'a', enabled: true }, reason: 'file' }
  console.assert(guidance([], null, false) === 'No matching mods found. Try testing in groups.', 'one next step when nothing matches')
  const off = { ...asset, mod: { path: 'a', enabled: false } }
  console.assert(guidance([off, { ...asset, tier: 'hero' }], null, false).includes('already off'), 'never ask to disable an inactive file match')
  console.assert(guidance([asset], crashPlace({ faulting_class: 'Windows' }), false).includes('replace the file'), 'a Windows frame does not outweigh a file match')
  console.assert(guidance([off, { ...asset, tier: 'skin', mod: { path: 'b', enabled: true, modified_date: 2 } }], null, false, 1).includes('changed since the crash'), 'do not suggest testing a different copy')
  console.assert(guidance([{ ...asset, mod: { ...asset.mod, modified_date: 2 } }, { ...asset, tier: 'skin' }], null, false, 1).includes('other'), 'an unchanged skin match remains available if the exact file was replaced')
  console.assert(guidance([asset], crashPlace({ oom: true }), false).includes('memory'), 'memory guidance takes priority')
  const s = heroSuspects(on, details, heroes, '1026')
  console.assert(s.map(x => x.mod.path).join() === 'a.pak,b.pak' && s[0].reason === 'Black Panther', 'hero suspects: own id and multi-hero files', s)
  console.assert(heroSuspects(on, details, heroes, '9999').length === 0, 'an unknown hero id names no suspects')
  const mods = [{ path: 'C:/m/~mods/Cool Wheel_9999999_P.pak' }, { path: 'C:/m/~mods/Other_P.bak_repak' }, { path: 'C:/m/~mods/Kept.pak' }]
  const ch = changedMods([{ t: 100, kind: 'install', ok: ['Cool Wheel'] }, { t: 200, kind: 'enable', ok: ['cool wheel', 'Other'] }, { t: 300, kind: 'delete', ok: ['Kept'] }], mods)
  console.assert(ch.map(c => c.path.split('/').pop()).join() === 'Cool Wheel_9999999_P.pak,Other_P.bak_repak' && ch[0].why.startsWith('Turned on '), 'changed mods by name, newest change, never a delete', ch)
  console.assert(changedMods([{ t: 1, kind: 'install', ok: ['Cool Wheel'] }], [...mods, { path: 'C:/m/~mods/Sub/Cool Wheel_P.pak' }]).length === 0, 'a name two mods share names neither')
  console.assert(changedMods([{ t: 1, kind: 'install', ok: ['Cool Wheel'] }], mods, ['c:/m/~mods/cool wheel_9999999_p', 'c:/m/~mods/gone/cool wheel_p']).length === 0, 'one deleted since still shares the name')
  console.assert(changedMods([{ t: 1, kind: 'install', ok: ['X.pak'] }], [{ path: 'C:/m/~mods/X.pak.pak' }, { path: 'C:/m/~mods/X.pak' }], ['c:/m/~mods/x.pak', 'c:/m/~mods/x']).map(c => c.path).join() === 'C:/m/~mods/X.pak.pak', 'a saved key keeps a name with .pak in it')
  // the backend's own wording (xtra_mesh.rs, xtra_broken.rs, xtra_layout.rs), not paraphrases
  console.assert(shortWhy('X', "A game update rebuilt the skeleton this mod's mesh is bound to, and the mesh has bones it no longer has (root_b). The game can crash loading it. Turn it off until its author updates it.") === "X. A game update rebuilt the skeleton this mod's mesh is bound to" && shortWhy('X', "Its Niagara effects are in the layout of an older game build, whatever the file's date says (an earlier update made with old game mappings, or an old mod installed again). The game can crash on them. The Mod Updater rebuilds them on the new game files.") === "X. Its Niagara effects are in the layout of an older game build" && shortWhy('X', "A game update changed how animations are stored, and its 2 animations are still in the old form, so the emote does not play and the game can crash. The Mod Updater rewrites them in the new layout.") === "X. A game update changed how animations are stored" && shortWhy('X', "Made for an older game version: 2 of its files use a game class the game no longer has. The game can crash when it loads them. A newer version from its author fixes it.") === "X. Made for an older game version" && shortWhy('X', "The game's BP_X has 1 object, 1 variable, and 1 function this copy lacks (A, B, C).") === "X. The game's BP_X has 1 object, 1 variable, and 1 function this copy lacks" && shortWhy('X', '(odd)') === 'X', 'evidence openings of the real reasons, a list stays whole')
  console.assert(shortWhy('X', '2 objects in its WBP_Battle_Kill_1026_V3 are saved in an older layout than the game reads (A, B).') === 'X. 2 objects in its WBP_Battle_Kill_1026_V3 are saved in an older layout than the game reads', 'a layout-only reason, an opening over 80 characters kept whole for the ellipsis')
  console.assert(replacedAfter({ path: 'a', modified_date: 200 }, 100) && !replacedAfter({ path: 'a', modified_date: 50 }, 100) && !replacedAfter({ path: 'a' }, 100), 'a file written after the crash')
}
