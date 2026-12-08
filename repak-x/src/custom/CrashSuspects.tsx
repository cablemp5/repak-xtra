// repakxtra: crash suspects. The crash toast's "See suspects" opens a small list of the mods that were on when it crashed
// (saved as the game started, xtra_mods_on_at) and match the crash: the ones holding the asset that crashed
// (xtra_crash.rs xtra_crash_tiers), the ones the scan flagged, the ones changed since the launch before it
// (crashTimeline.ts), then the ones changing the same skin, then the same hero (the crash's, else the game log's). When
// none match, the hero detection the Library uses (multi-hero mods). Checked ones turn off together, with Undo. Below
// the list, the same game log line and What changed? as Settings > Crash reports.
import { Fragment, type ReactNode, useEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { motion } from 'framer-motion'
import Checkbox from '../components/ui/Checkbox'
import { detectHeroesWithData } from '../utils/heroes'
import { useDialogFocus } from './dialogFocus'
import { type KeepDeps, turnOffWithUndo } from './keepOne'
import { nameKey } from './loadoutStore'
import { ModName, plural } from './modName'
import { type CrashFacts, type Tier, type Tiered, best, crashPlace, grouped, picks, reasonFor } from './crashTiers'
import { crashTimeline, whenText } from './crashTimeline'
import { ENCRYPTED, devSeed, keptVerdict, rawVerdictOf, verdictLabel } from './brokenMods'
import { noticeKey, reasonHash } from './updateDismiss'
import { modStem } from './loadoutIdentity'
import { onKey } from './setupReport'
import CrashLog, { type Summary } from './CrashLog'
import CrashChanges from './CrashChanges'
import BisectPanel from './BisectPanel'
import { OPEN_BISECT } from './crashBisect'
import { APP_NAME } from './edition'

type Mod = { path: string; enabled?: boolean; modified_date?: number }
type Details = { character_id?: string | null; character_name?: string | null; files?: string[] }
type Hero = { id: string; name: string }
export type CrashPayload = { crash_type?: string | null; asset_path?: string | null; character_id?: string | null; crash_folder?: string | null }
/** `why`: the row's own evidence under its name ("Needs update", "Turned on Nov 21, 9:42 PM") */
export type Suspect = { mod: Mod; reason: string; tier: Tier; why?: string; full?: string }
/** What the dialog knows beyond the toast: the hero from the game's log, the mods the scan flagged, and the mods changed
 *  before the crash, each with its row's evidence */
export type Evidence = { heroId?: string | null; flagged?: { path: string; why: string; full?: string }[]; changed?: { path: string; why: string }[] }

const OPEN = 'repakxtra-crash-suspects'
/** Crash folders the startup check reported (crashes from before the app started): their suspects are the mods on now,
 *  since the report does not say which were on then. Checked when See suspects is clicked, so the order in which the
 *  toast and the check's answer arrive does not matter. */
export const previousCrashes = new Set<string>()

/** The crash toast's buttons: upstream's own action, then See suspects. Short labels: they never break inside a word.
 *  See suspects closes the toast (`dismiss`), so it never sits over the dialog it opens. It is the light primary,
 *  Details the quiet one beside it. */
export function withSuspects(details: { label: string; onClick: () => void }, payload: CrashPayload, dismiss?: () => void): ReactNode {
  return (
    <span className="cs-toast-actions">
      <button type="button" className="toast-action-btn is-short is-quiet" onClick={e => { e.stopPropagation(); details.onClick() }}>{details.label}</button>
      <button type="button" className="toast-action-btn is-short" onClick={e => { e.stopPropagation(); dismiss?.(); window.dispatchEvent(new CustomEvent(OPEN, { detail: { payload, previous: previousCrashes.has(payload.crash_folder ?? '') } })) }}>See suspects</button>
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

/** The mods (of `on`) a timeline says were installed, replaced, turned on, or updated before the crash, newest change
 *  each, as the row's evidence. A timeline keeps mod names (xtra_activity.rs mod_name): the file name without its
 *  priority suffix. Pure. */
export function changedMods(events: { t: number; kind: string; ok: string[] }[], on: Mod[], onKeys?: string[]): { path: string; why: string }[] {
  const verb: Record<string, string> = { install: 'Installed', replace: 'Replaced with a new copy', enable: 'Turned on', update: 'Updated in the Mod Updater', loadout: 'Switched by a loadout' }
  // a saved key (on_key) has its suffix off already: only the priority suffix comes off it
  const bare = (file: string) => file.replace(/(_\d+)?_P$/i, '').toLowerCase()
  const name = (path: string) => bare(modStem(path.split(/[\\/]/).pop()!))
  const keyName = (key: string) => bare(key.split('/').pop()!)
  const latest = new Map<string, { t: number; kind: string }>()
  for (const e of events) if (verb[e.kind]) for (const n of e.ok) { const k = n.toLowerCase(); if ((latest.get(k)?.t ?? -1) <= e.t) latest.set(k, e) }
  // a name two mods that were on share (one per folder) does not say which of them changed: neither. Counted over the
  // saved session's keys when known, so one deleted since still counts
  const count = new Map<string, number>()
  for (const n of onKeys ? onKeys.map(keyName) : on.map(m => name(m.path))) count.set(n, (count.get(n) ?? 0) + 1)
  return on.flatMap(m => { const e = count.get(name(m.path)) === 1 && latest.get(name(m.path)); return e ? [{ path: m.path, why: `${verb[e.kind]} ${whenText(e.t)}` }] : [] })
}

/** The mods (of `on`) whose scan badge says they can crash the game: Needs update or May crash, with the badge's reason. */
// the verdict itself: a dismissed notice is the user's choice about a badge, never a reason to leave crash evidence out
export const flaggedMods = (on: Mod[]) => on.flatMap(m => {
  const v = rawVerdictOf(m.path)
  // an encrypted mod's Needs update is about the Mod Updater reading it, not about crashing the game
  return v && keptVerdict(v) && !v.reason.startsWith(ENCRYPTED) && (v.kind === 'vfx' || v.kind === 'risky') ? [{ path: m.path, why: shortWhy(verdictLabel(v.kind), v.reason), full: v.reason }] : []
})

/** The report names the hero: by id, or by the crashed file's folder (xtra_crash.rs hero_skin: any characters/NNNN) */
export const heroNamed = (p: CrashPayload) => Boolean(p.character_id) || /(^|\/)characters\/\d{4}\//i.test(p.asset_path ?? '')

/** The mod's file was written after the crash (seconds): a new copy, not the one the game had. */
const replacedAfter = (m: Mod, crashTime?: number) => Boolean(crashTime && m.modified_date && m.modified_date > crashTime)

/** A flagged row's evidence: the badge and the reason's opening words (the full reason is the row's tooltip). Pure. */
// a comma ends the opening unless a count follows it: a list ("1 object, 1 variable, and 1 function") stays whole. No length
// cap: the row's ellipsis cuts a long one, and the full reason is the tooltip
export const shortWhy = (label: string, reason: string) => { const head = reason.split(/[.:(]|, (?!(?:and )?\d)/)[0].trim(); return head ? `${label}. ${head}` : label }

/** The UECC folder's name, the id the crash's history and log are read by. */
const crashId = (folder?: string | null) => folder?.split(/[\\/]/).filter(Boolean).pop() ?? ''

const name = nameKey

/** Mounted once in App: opens on See suspects. */
export default function CrashSuspects({ deps, mods, details, heroes }: {
  deps: KeepDeps; mods: Mod[]; details: Record<string, Details | undefined>; heroes: Hero[]
}) {
  const [crash, setCrash] = useState<{ payload: CrashPayload; previous: boolean } | null>(null)
  const [suspects, setSuspects] = useState<Suspect[] | null>(null)
  // atCrash: the mods on when it crashed are known (else the mods on now), place: where it crashed when not the game's code
  const [ctx, setCtx] = useState<{ atCrash: boolean; place: string | null; time?: number; log?: Summary | null }>({ atCrash: false, place: null })
  const [failed, setFailed] = useState(false)
  const [picked, setPicked] = useState<Set<string>>(new Set())
  const [busy, setBusy] = useState(false)
  const [showFile, setShowFile] = useState(false)
  const [copied, setCopied] = useState(false) // Copy says Copied for 2 s
  const copiedTimer = useRef<ReturnType<typeof setTimeout>>()
  const copySeq = useRef(0) // scopes clipboard completion and feedback to the open report
  useEffect(() => {
    copySeq.current++
    clearTimeout(copiedTimer.current)
    setCopied(false)
    return () => { copySeq.current++; clearTimeout(copiedTimer.current) }
  }, [crash])
  // focus moves into the dialog, Tab stays in it, and it goes back to the toast's button on close
  const { ref, onKeyDown } = useDialogFocus(Boolean(crash), () => setCrash(null))
  useEffect(() => {
    const open = (e: Event) => { setCrash((e as CustomEvent).detail); setSuspects(null); setFailed(false); setShowFile(false); setCtx({ atCrash: false, place: null }) }
    window.addEventListener(OPEN, open)
    return () => window.removeEventListener(OPEN, open)
  }, [])
  useEffect(() => {
    if (!crash) return
    let live = true
    void (async () => {
      const id = crashId(crash.payload.crash_folder)
      const quiet = <T,>(p: Promise<T>) => p.catch(() => null)
      // this crash's own report (the toast may be of an older one than the newest), read together, so the list waits for
      // the slowest read only (Doherty)
      const [facts, log, timeline] = await Promise.all([
        id ? quiet(invoke<(CrashFacts & { time: number }) | null>('xtra_crash_by_id', { id })) : null,
        // the hero the report does not name: read once here and handed to the log line below (CrashLog). With the hero
        // named, CrashLog reads it after the list shows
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
      setCtx({ atCrash: Boolean(keys), place: place?.text ?? null, time, log })
      setFailed(found.failed)
      setSuspects(s)
      // a crash outside the game's code: only a mod holding the crashed file, the rest are less likely the cause. One
      // turned off since: not again. One whose file changed after the crash (a fixed copy at the same path) is not the
      // copy that crashed
      setPicked(new Set(picks(s, heroNamed(crash.payload), place?.notMods).filter(x => x.mod.enabled && !replacedAfter(x.mod, time)).map(x => x.mod.path)))
    })()
    return () => { live = false }
  }, [crash])   // once per opening: the list does not reshuffle while it is open
  const bisect = <BisectPanel deps={deps} mods={mods} />
  if (!crash) return bisect
  const close = () => setCrash(null)
  const turnOff = async () => {
    const chosen = (suspects ?? []).filter(s => picked.has(s.mod.path) && s.mod.enabled).map(s => s.mod)
    setBusy(true)
    const done = await turnOffWithUndo(deps, chosen, 'Suspects off', chosen.length === 1 ? `Turned off ${name(chosen[0].path)}.` : `Turned off ${plural(chosen.length, 'mod')}.`)
    setBusy(false)
    if (done) close()
  }
  const p = crash.payload
  const id = crashId(p.crash_folder)
  const was = ctx.atCrash ? 'was' : 'is'
  // every row already off: nothing to turn off, the way out is Close (and the test)
  const canTurnOff = Boolean(suspects?.some(s => s.mod.enabled))
  return (<>{bisect}
    <div className="modal-overlay" onClick={close}>
      <motion.div className="modal-content cs-modal" role="dialog" aria-modal="true" aria-label="Crash suspects" onClick={e => e.stopPropagation()}
        ref={ref} tabIndex={-1} onKeyDown={onKeyDown}
        initial={{ opacity: 0, scale: 0.97 }} animate={{ opacity: 1, scale: 1 }} transition={{ duration: 0.15 }}>
        <div className="modal-header">
          <div>
            <h2>Crash suspects</h2>
            {/* the plain words first, the error and the file for whoever wants them, with Copy (Tesler) */}
            <p className="cs-lead">{suspects?.length === 0 ? `No mod that ${was} on matches this crash.` : `These mods that ${ctx.atCrash ? 'were on when it crashed' : 'are on'} match the crash, closest first.`}</p>
            {(p.crash_type || p.asset_path) && (
              <details className="cs-file" onToggle={e => setShowFile(e.currentTarget.open)}>
                <summary>Crash details</summary>
                {showFile && <div className="cs-details">
                  {/* the path may break only before a slash, never inside a folder name */}
                  <p className="cs-sub">{p.crash_type && <>{p.crash_type}<br /></>}{(p.asset_path ?? 'The crash report names no asset.').split('/').map((s, i) => <Fragment key={i}>{i > 0 && <><wbr />/</>}{s}</Fragment>)}</p>
                  <button type="button" className="lo-text-btn" onClick={() => {
                    const seq = ++copySeq.current
                    void navigator.clipboard.writeText([p.crash_type, p.asset_path].filter(Boolean).join('\n')).then(() => {
                      if (seq !== copySeq.current) return
                      setCopied(true); clearTimeout(copiedTimer.current); copiedTimer.current = setTimeout(() => setCopied(false), 2000)
                    }, () => {})
                  }}>{copied ? 'Copied' : 'Copy'}</button>
                </div>}
              </details>
            )}
          </div>
          <button className="modal-close" onClick={close} aria-label="Close">×</button>
        </div>
        <div className="modal-body cs-body">
          {ctx.place && <p className="cs-place">{ctx.place}</p>}
          {suspects !== null && !ctx.atCrash && (crash.previous
            ? <p className="cs-note">This crash happened before {APP_NAME} started, and its report does not say which mods were on. These are the mods that are on now.</p>
            : <p className="cs-note">Which mods were on when it crashed was not saved. These are the mods that are on now.</p>)}
          {suspects === null
            ? <p className="cs-empty">Looking through the mods that are on…</p>
            : suspects.length === 0
              ? <p className="cs-empty">{failed ? 'The mods could not be checked just now. Open this again, or find the mod by testing the game.' : `${APP_NAME} can still find it by testing: it switches groups of mods off while you launch the game, and puts them all back at the end.`}</p>
              // one group per match strength, closest first: a heading instead of the same reason on every row (common
              // region, chunking), and a word when only hero matches came up (they are the weakest)
              : <>
                  {failed && <p className="cs-note">The mods that hold the crashed file or change its hero could not be checked just now. Open this again to check them.</p>}
                  {suspects.every(s => s.tier === 'hero') && <p className="cs-note">Only hero matches came up. These mods change the hero the crash names, which makes them less likely the cause.</p>}
                  {grouped(suspects).map(g => (
                    <section key={g.title} className="cs-group" aria-label={g.title}>
                      <h3 className="cs-group-title">{g.title}</h3>
                      <ul className="cs-list">{g.rows.map(s => (
                        <li key={s.mod.path}>
                          {/* a mod turned off since the crash stays listed (it was on then), but there is nothing to turn off */}
                          <Checkbox size="sm" isDisabled={!s.mod.enabled} checked={picked.has(s.mod.path) && Boolean(s.mod.enabled)} onChange={(v: boolean) => setPicked(prev => {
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
                  {/* the matches are a guess from file names: the test finds the mod for sure */}
                  <p className="cs-note">Not sure it is one of these? <button type="button" className="bs-link" onClick={() => { close(); window.dispatchEvent(new Event(OPEN_BISECT)) }}>Find the crashing mod</button> by playing.</p>
                </>}
          {/* the same game log line and What changed? as Settings > Crash reports (Jakob), folded, after the list */}
          {id && suspects !== null && (
            <section className="cs-log" aria-label="About this crash">
              <h3 className="cs-group-title">About this crash</h3>
              <CrashLog id={id} time={ctx.time ?? Math.floor(Date.now() / 1000)} alert={deps.alert} modPaths={mods.map(m => m.path)} summary={ctx.log} />
              <CrashChanges id={id} />
            </section>
          )}
        </div>
        <div className="modal-footer cs-footer">
          {/* the reassurance at the risky click: it can be undone, and the button says how many */}
          {canTurnOff && <span className="cs-undo">You can undo this from the notice that follows.</span>}
          <button type="button" className="lo-text-btn" onClick={close}>{canTurnOff ? 'Cancel' : 'Close'}</button>
          {suspects !== null && !canTurnOff && (
            <button type="button" className="btn-primary" onClick={() => { close(); window.dispatchEvent(new Event(OPEN_BISECT)) }}>Find the crashing mod</button>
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
  console.assert(!heroNamed({ asset_path: '/Game/Marvel/Characters/1033' }), 'a path ending at the hero folder is not one (xtra_heroes.rs)')
  console.assert(heroNamed({ asset_path: '/Game/Marvel/characters/1033/1033001/Meshes/SK' }) && !heroNamed({ asset_path: '/Game/Marvel/UI/T_Icon' }) && heroNamed({ character_id: '1026' }), "the crashed file's folder names the hero")
  console.assert(replacedAfter({ path: 'a', modified_date: 200 }, 100) && !replacedAfter({ path: 'a', modified_date: 50 }, 100) && !replacedAfter({ path: 'a' }, 100), 'a file written after the crash')
}
