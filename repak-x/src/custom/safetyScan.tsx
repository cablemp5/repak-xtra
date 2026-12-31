// repakxtra: the ban risk check; flagged mods get a badge and a Turn off, and nothing is turned off by itself
import { useEffect, useState, useSyncExternalStore } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { ExternalLink, PowerOff, RotateCw, ShieldAlert } from 'lucide-react'
import type { useAlert } from '../components/AlertHandler'
import { openWhy } from './WhyNotWorking'
import { modsBlocked, turnOffWithUndo } from './keepOne'
import { modBase, nameKey } from './loadoutIdentity'
import { settled } from './optimisticRows'
import { ownStart, startCheck } from './ownChanges'
import { useUiPref } from './uiPrefs'
import { APP_NAME } from './edition'
import ConfirmRow from './ConfirmRow'
import { SetupOk, SetupRow, setupBtn } from './SetupRow'

type Alert = ReturnType<typeof useAlert>
/** of: the files it was found in (fileOf) */
export type Risk = { path: string; short: string; reason: string; of?: string }
type Plugin = { name: string; place: string; kind: 'banned' | 'unknown' | 'bundled' }

export const NOTICE = 'Marvel Rivals can ban accounts for mods that remove recoil, screen shake, or hit effects, change footsteps, change maps so players see differently, or enlarge enemies.'
/** the game publisher's notice on mod use and violations */
const NOTICE_URL = 'https://www.marvelrivals.com/20261015/41525_1316797.html'
const openUrl = (url: string) => import('@tauri-apps/plugin-shell').then(m => m.open(url)).catch(() => window.open(url, '_blank'))

const low = (path: string) => path.replace(/\//g, '\\').toLowerCase()
const norm = (path: string) => modBase(low(path))
/** A row's own risk: an on and an off copy of one name can hold different files. One not in `rows` was just switched, so it has what its other name had. */
const riskIn = (risks: Map<string, Risk>, rows: Set<string>, path: string) =>
  rows.has(low(path)) ? risks.get(low(path)) : [...risks.values()].find(r => norm(r.path) === norm(path))
/** null before the first check finishes, 'failed' when it could not run; `unread` mods never count as clean; `tries` reruns the check */
let store: { risks: Map<string, Risk>; rows: Set<string>; unread: string[]; state: null | 'done' | 'failed'; tries: number } = { risks: new Map(), rows: new Set(), unread: [], state: null, tries: 0 }
const listeners = new Set<() => void>()
const subscribe = (l: () => void) => { listeners.add(l); return () => { listeners.delete(l) } }
const set = (next: typeof store) => { store = next; listeners.forEach(l => l()) }

let answeredTries = 0
let names = new Map<string, string>()
const shownName = (path: string) => names.get(norm(path)) ?? nameKey(path)
export const riskOf = (path: string) => riskIn(store.risks, store.rows, path)
export const useRisk = (path: string) => useSyncExternalStore(subscribe, () => riskOf(path))
export const useRisks = () => useSyncExternalStore(subscribe, () => store.risks)
const useRiskState = () => useSyncExternalStore(subscribe, () => store.state)
const useUnread = () => useSyncExternalStore(subscribe, () => store.unread)
/** Runs the mods check again now (Setup's Try again). */
export const recheckRisks = () => set({ ...store, state: null, tries: store.tries + 1 })

type Checked = { path: string; modified_date?: number; file_size?: number; files_stamp?: string }
/** What the check said of a mod's files (null: nothing): on or off it is the same answer. A mod it could not read has none, so it is asked about again. */
let answers = new Map<string, Risk | null>()
const fileOf = (m: Checked) => `${norm(m.path)}|${m.modified_date ?? ''}|${m.file_size ?? ''}|${m.files_stamp ?? ''}`
/** The risks as the list is now, each under its mod's present path, and the mods still to ask about, which keep the badge these very files have. */
const standing = (mods: Checked[], said: Map<string, Risk | null>, shown: Map<string, Risk>) => {
  const risks = new Map<string, Risk>(), ask: Checked[] = []
  for (const m of mods) {
    let risk = said.get(fileOf(m))
    if (risk === undefined) { ask.push(m); risk = [...shown.values()].find(r => r.of === fileOf(m)) }
    if (risk) risks.set(low(m.path), risk.path === m.path ? risk : { ...risk, path: m.path })
  }
  return { risks, ask }
}

const ownChange = ownStart(1500)
/** Shows switched and deleted mods as they are at once, and checks added or replaced ones a moment later. `details`: the Library's read of the same files. */
export function useSafetyWatch(mods: (Checked & { custom_name?: string })[], details: () => Promise<void>) {
  // the Library's names for Setup's list (a renamed mod reads as it does there)
  names = new Map(mods.filter(m => m.custom_name).map(m => [norm(m.path), m.custom_name!]))
  // the whole path, .pak or .bak_repak, so the card's on and off stay true
  const key = mods.map(m => `${m.path.toLowerCase()}|${fileOf(m)}`).sort().join('\n')
  const tries = useSyncExternalStore(subscribe, () => store.tries)
  useEffect(() => {
    const own = ownChange(mods.map(fileOf))
    // no mods: nothing to check, and the card says so instead of Checking forever
    if (!key) { set({ ...store, risks: new Map(), rows: new Set(), unread: [], state: 'done' }); return }
    let live = true
    if (tries !== answeredTries) { answers = new Map(); answeredTries = tries }
    const { risks, ask } = standing(mods, answers, store.risks)
    const still = new Set(store.unread.map(norm))
    set({ ...store, risks, rows: new Set(mods.map(m => low(m.path))), unread: ask.map(m => m.path).filter(p => still.has(norm(p))), state: ask.length ? null : 'done' })
    if (!ask.length) return
    const cancel = startCheck(own, 1500, () => settled().then(details), () => {
      invoke<{ risks: Risk[]; unread: string[] }>('xtra_safety_mods', { modPaths: ask.map(m => m.path), stamps: ask.map(m => m.files_stamp ?? '') })
        .then(r => {
          if (!live) return
          const found = new Map(r.risks.map(x => [x.path, x])), unread = new Set(r.unread)
          for (const m of ask) {
            const risk = found.get(m.path)
            if (risk || !unread.has(m.path)) answers.set(fileOf(m), risk ? { ...risk, of: fileOf(m) } : null)
          }
          set({ ...store, risks: standing(mods, answers, new Map()).risks, unread: r.unread, state: 'done' })
        })
        // the badges so far stay, and Setup says the check failed instead of reading clean
        .catch(e => { console.warn('[safety] mod check failed', e); if (live) set({ ...store, state: 'failed' }) })
    })
    return () => { live = false; cancel() }
  }, [key, tries]) // eslint-disable-line react-hooks/exhaustive-deps
}

/** A button, so the keyboard reaches it and a screen reader says why: it opens Why isn't it working? for the mod. */
export function RiskBadge({ path, risk, name }: { path: string; risk: Risk; name?: string }) {
  if (!useUiPref('ban-risk')) return null
  return (
    <button type="button" className="mod-type-badge risk-badge is-ban" title={`${risk.reason} Click for what to do.`}
      aria-label={`Ban risk: ${risk.reason}`} onClick={e => { e.stopPropagation(); openWhy(path, name) }}>Ban risk</button>
  )
}

let toldAtStart = false
/** At start: a named plugin beside the game exe gets a toast that opens Setup at the Ban risk card (once per app start). */
export function checkBannedPlugins(alert: Alert, openSetup: () => void) {
  if (toldAtStart) return
  toldAtStart = true
  invoke<Plugin[]>('xtra_safety_plugins').then(ps => {
    const bad = ps.filter(p => p.kind === 'banned')
    if (!bad.length) return
    const id = alert.warning('Ban risk', `${bad.map(p => p.name).join(' and ')} ${bad.length === 1 ? 'is' : 'are'} in your game folder. Marvel Rivals' anti-cheat detects ${bad.length === 1 ? 'it' : 'them'}.`, {
      duration: 15000,
      action: { label: 'Review…', onClick: () => { alert.dismissAlert(id); openSetup() } },
    })
  }).catch(() => {})
}

const KIND: Record<'banned' | 'unknown', string> = {
  banned: 'Named in the notice as an anti-cheat trigger. Remove it',
  unknown: `Not from ${APP_NAME}. It loads code into the game, so keep it only if you trust it`,
}
const where = (p: Plugin) => p.place ? `Win64\\${p.place}` : 'Win64'

/** Setup's Ban risk card: the plugins beside the game exe, and how many mods carry a badge. */
export function SafetyCard({ alert }: { alert: Alert }) {
  const [plugins, setPlugins] = useState<Plugin[] | null>(null)
  const [failed, setFailed] = useState<string | null>(null)
  const [busy, setBusy] = useState<string | null>(null)
  const [asking, setAsking] = useState<Plugin | null>(null) // Remove asks first, in the plugin's row
  const [showList, setShowList] = useState(false) // the flagged mods' list, folded at first
  const all = useRisks(), state = useRiskState(), unread = useUnread()
  const isOnPath = (p: string) => /\.pak$/i.test(p)
  // switched-on mods first: they are the ones that matter in a match
  const listed = [...all.values()].sort((a, b) => Number(isOnPath(b.path)) - Number(isOnPath(a.path)) || shownName(a.path).localeCompare(shownName(b.path)))
  const on = listed.filter(r => isOnPath(r.path)).map(r => ({ path: r.path, enabled: true }))
  const turnOff = async (mods: typeof on, what: string) => {
    setBusy(what)
    try {
      // the Library's game guard and bypass setting apply to this switch and its Undo; the folder watcher reloads the list
      await turnOffWithUndo({ alert, isBlocked: modsBlocked, reload: async () => {} }, mods, 'Ban risk mods off',
        `Turned off ${mods.length === 1 ? shownName(mods[0].path) : `${mods.length} mods`}. The game loads the change from the next launch.`)
    } finally { setBusy(null) }
  }
  const load = () => invoke<Plugin[]>('xtra_safety_plugins').then(p => { setPlugins(p); setFailed(null) }).catch(e => setFailed(String(e)))
  useEffect(() => { void load() }, [])
  const remove = (p: Plugin) => {
    setAsking(null); setBusy(p.name)
    invoke<Plugin[]>('xtra_safety_remove_plugin', { name: p.name, place: p.place })
      .then(ps => { setPlugins(ps); alert.success('Removed', `${p.name} was moved to %APPDATA%\\repakxtra\\removed-plugins. Move it back by hand to undo.`); window.dispatchEvent(new Event('bypass-changed')) })
      .catch(e => alert.warning(`Could not remove ${p.name}`, String(e))).finally(() => setBusy(null))
  }
  const flagged = (plugins ?? []).filter(p => p.kind !== 'bundled')
  const banned = flagged.some(p => p.kind === 'banned')
  const n = all.size, some = (count: number, one: string, more: string) => (count === 1 ? one : `${count} ${more}`)
  // every problem there is, worst first: the first is the row's warning, the rest follow it
  const problems = [
    banned && "Marvel Rivals' anti-cheat detects a plugin in your game folder.",
    on.length > 0 && (n === 1 ? '1 mod could get your account banned, and it is on.' : `${n} mods could get your account banned, and ${on.length === n ? 'all of them are' : on.length === 1 ? '1 of them is' : `${on.length} of them are`} on.`),
    flagged.some(p => p.kind === 'unknown') && 'An unknown plugin is in your game folder.',
    failed && `Could not read the game folder. ${failed}`,
    state === 'failed' && 'Your mods could not be checked for ban risk.',
    unread.length > 0 && `${some(unread.length, '1 mod', 'mods')} could not be read, so ${unread.length === 1 ? 'it was' : 'they were'} not checked.`,
  ].filter(Boolean) as string[]
  const checking = !problems.length && (!plugins || state === null)
  const line = problems[0] ?? (checking ? 'Checking your mods…'
    : n ? `${some(n, '1 mod', 'mods')} could get your account banned. ${n === 1 ? 'It is off.' : 'All of them are off.'}`
    : 'Checks your mods for changes that can get your account banned, such as no recoil or altered maps.')
  const retry = Boolean(failed) || state === 'failed' || unread.length > 0
  return (
    <section className="su-card is-row su-safety-card">
      <SetupRow name="Ban risk" line={line} warn={problems.length > 0} note={problems.slice(1).join(' ')}
        right={<>
          {listed.length > 0 && <button type="button" className="su-link" aria-expanded={showList} aria-controls="su-risk-list" onClick={() => setShowList(v => !v)}>{showList ? 'Hide mods' : 'Show mods'}</button>}
          {on.length > 0 && <button type="button" className={setupBtn()} disabled={Boolean(busy || asking)} onClick={() => void turnOff(on, 'mods')}
            title="Switches them off like the Library does. The toast's Undo turns them back on">
            <PowerOff size={14} aria-hidden="true" />{busy === 'mods' ? 'Turning off…' : on.length === 1 ? 'Turn it off' : `Turn off all ${on.length}`}</button>}
          {retry && <button type="button" className={setupBtn()} disabled={Boolean(busy || asking)} onClick={() => { void load(); recheckRisks() }}><RotateCw size={14} aria-hidden="true" />Try again</button>}
          {banned && <span className="su-chip is-danger">Remove flagged files</span>}
          {!problems.length && !checking && !n && <SetupOk>Nothing flagged</SetupOk>}
        </>}
        more={<div className="su-row-text">
          <p>{NOTICE} It also names two plugins that trip its anti-cheat.</p>
          <p>This check reads each mod's file name and the names of the files inside it, so it can miss a mod or flag a plain recolor. <a className="su-link ob-out" href={NOTICE_URL}
            onClick={e => { e.preventDefault(); void openUrl(NOTICE_URL) }}>Read the notice<ExternalLink size={13} aria-hidden="true" /></a></p>
        </div>} />
      {listed.length > 0 && <div id="su-risk-list" className="t-acc-panel" data-open={showList} ref={el => el?.toggleAttribute('inert', !showList)}>
        <div className="t-acc-panel-inner"><ul className="su-risk-list" aria-label="Mods marked Ban risk">
          {listed.map(r => {
            const name = shownName(r.path), live = isOnPath(r.path)
            // an off mod needs no "turn it off" advice
            const why = live ? r.reason : r.reason.replace(/ Turn it off before you play online\.$/, '')
            return (
              <li key={r.path} className={`su-risk-mod${live ? ' is-on' : ' is-off'}`}>
                <div className="su-risk-line">
                  {/* a green dot after the name marks the mods that are on, like the Library's on state */}
                  <span className="su-risk-name" title={name}>{name}{live && <i className="su-risk-on" role="img" aria-label="on" />}</span>
                  {/* the few words, the full reason on hover */}
                  <span className="su-risk-why" title={why}>{r.short}</span>
                  {live && <button type="button" className="su-link su-risk-off" disabled={Boolean(busy || asking)}
                    onClick={() => void turnOff([{ path: r.path, enabled: true }], r.path)} aria-label={`Turn off ${name}`}>
                    {busy === r.path ? 'Turning off…' : 'Turn off'}</button>}
                  {/* an empty cell when off, so the grid's rows stay in step */}
                  {!live && <span className="su-link su-risk-off" aria-hidden="true" style={{ visibility: 'hidden' }}>Turn off</span>}
                </div>
              </li>
            )
          })}
        </ul></div>
      </div>}
      {flagged.length > 0 && <ul className="su-parts">
        {flagged.map(p => (
          <li key={`${p.place}/${p.name}`} className={`su-part is-${p.kind}`}>
            <ShieldAlert size={16} className="su-risk-icon" aria-hidden="true" />
            <div className="su-part-text">
              <b>{p.name}</b>
              <span>{where(p)} · {KIND[p.kind as 'banned' | 'unknown']}</span>
            </div>
            <span className="su-part-links">
              <button type="button" className="su-link" disabled={Boolean(busy || asking)} onClick={() => setAsking(p)}
                title="Moves it out of the game folder to %APPDATA%\repakxtra\removed-plugins">{busy === p.name ? 'Removing…' : 'Remove'}</button>
            </span>
            {asking === p && <ConfirmRow yes="Remove" onYes={() => remove(p)} onNo={() => setAsking(null)}
              text={`Remove ${p.name}? It moves to %APPDATA%\\repakxtra\\removed-plugins${p.kind === 'unknown' ? ', and whatever tool it belongs to stops working' : ''}.`} />}
          </li>
        ))}
      </ul>}
    </section>
  )
}

if (import.meta.env.DEV) {
  const m = (path: string, modified_date = 1) => ({ path, modified_date }), risk = { path: 'M\\A.pak', short: 's', reason: 'r', of: fileOf(m('M\\A.pak')) }
  const at = (r: Map<string, Risk>, p: string) => riskIn(r, new Set(), p)
  const said = new Map([[fileOf(m('M\\A.pak')), risk], [fileOf(m('M\\B.pak')), null]])
  const on = standing([m('M\\A.pak'), m('M\\B.pak')], said, new Map())
  console.assert(on.ask.length === 0 && on.risks.size === 1 && at(on.risks, 'M\\A.pak') === risk, 'a mod checked before is not asked about again')
  const off = standing([m('M\\A.bak_repak'), m('M\\B.pak')], said, on.risks)
  console.assert(off.ask.length === 0 && at(off.risks, 'M\\A.pak')?.path === 'M\\A.bak_repak', 'switched off it keeps its risk, listed as off')
  console.assert(standing([m('M\\B.pak')], said, off.risks).risks.size === 0, 'a deleted mod is no longer counted')
  const changed = standing([m('M\\A.pak', 2), m('M\\C.pak')], said, on.risks)
  console.assert(changed.ask.length === 2 && changed.risks.size === 0, 'neither a new mod nor one put in the place of another has a badge before it is checked')
  const again = standing([m('M\\A.bak_repak'), m('M\\B.pak')], new Map(), on.risks)
  console.assert(again.ask.length === 2 && again.risks.size === 1 && again.risks.has('m\\a.bak_repak'), 'checked again or switched, the same files keep their badge meanwhile')
  const rows = new Set(['m\\a.pak', 'm\\a.bak_repak'])
  const pair = standing([m('M\\A.pak', 2), m('M\\A.bak_repak')], new Map([...said, [fileOf(m('M\\A.pak', 2)), null]]), new Map())
  console.assert(!riskIn(pair.risks, rows, 'M\\A.pak') && Boolean(riskIn(pair.risks, rows, 'M\\A.bak_repak')), 'a clean copy that is on has no badge from the one that is off')
  const both = standing([m('M\\A.pak'), m('M\\A.bak_repak')], said, new Map())
  console.assert(both.risks.size === 2, 'of two risky copies each is listed')
  const beside = standing([m('M\\A.pak', 2), m('M\\A.bak_repak')], said, off.risks)
  console.assert(beside.ask.length === 1 && beside.risks.size === 1 && beside.risks.has('m\\a.bak_repak'), 'a copy put beside a risky one that is off has no badge before it is checked')
}
