// repakxtra: the install the mods go in when several exist: the recommended one first, and the one in use marked
import { useEffect, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { Check } from 'lucide-react'
import { FaSteam } from 'react-icons/fa'
import { SiEpicgames } from 'react-icons/si'
import { LoadingBayIcon } from './icons/loadingBay'
import { SetupRow } from './SetupRow'
import './installPicker.css'

export type Launcher = 'steam' | 'epic' | 'loadingbay'
export type Install = { paks: string; launcher: Launcher; reason: string | null; current: boolean }

/** Auto-detect returns the saved spelling for the same install, so keep a manual launcher there. */
export const detectedLauncher = (gamePath: string, path: string, launcher?: Launcher) =>
  gamePath !== path ? launcher : undefined

export const LAUNCHERS: Record<Launcher, [string, React.ReactNode]> = {
  steam: ['Steam', <FaSteam key="s" size={16} />], epic: ['Epic Games', <SiEpicgames key="e" size={16} />], loadingbay: ['Loading Bay', <LoadingBayIcon key="l" size={16} />],
}
/** The install's folder: its Paks folder without the part every install has. Pure. */
export const installFolder = (paks: string) => paks.replace(/[\\/]MarvelGame[\\/]Marvel[\\/]Content[\\/]Paks[\\/]?$/i, '')
/** The reason xtra_installs.rs gives the only install with mods in it. */
export const HAS_MODS = 'has your mods'
/** Its launcher's name, with the drive when another install has the same launcher. Pure. */
export const installName = (i: Install, all: Install[]) => {
  const name = LAUNCHERS[i.launcher]?.[0] ?? i.launcher
  return all.filter(x => x.launcher === i.launcher).length > 1 ? `${name} (${i.paks.slice(0, 2)})` : name
}
/** The install mods go to when nobody picked: the recommended one, or none when the evidence names none. Pure. */
export const recommended = (installs: Install[]) => installs.find(i => i.reason)

/** Opens Setup at its Game install card. */
export const openInstallSetup = () => window.dispatchEvent(new CustomEvent('repakxtra-open-setup', { detail: 'installs' }))

/** The installs found (asked again when the mods folder changes), and a way to ask again. Fewer than two: nothing to pick. */
export function useInstalls(gamePath: string, on = true): [Install[], () => void] {
  const [installs, setInstalls] = useState<Install[]>([])
  const [again, setAgain] = useState(0)
  useEffect(() => {
    if (!on) return
    let live = true
    invoke<Install[]>('xtra_game_installs').then(list => { if (live) setInstalls(list ?? []) }, () => undefined)
    return () => { live = false }
  }, [gamePath, on, again])
  return [installs.length > 1 ? installs : [], () => setAgain(n => n + 1)]
}

/** Setup's Game install: one segment per install, their folders folded under the name. `inUse`: undefined when the mods folder is in none of them. */
export function InstallCard({ installs, inUse, picking, disabled, onPick }: { installs: Install[]; inUse?: Install; picking: string | null; disabled: boolean; onPick: (i: Install) => void }) {
  const home = installs.find(i => i.reason === HAS_MODS)
  const shown = installs.find(i => i.paks === picking) ?? inUse
  const twice = `You have the game installed ${installs.length === 2 ? 'twice' : `${installs.length} times`}. Each one has its own mods`
  const line = picking && shown ? `Switching to ${installName(shown, installs)}…`
    : !home || !shown ? `${twice}.`
    : shown === home ? `${twice}, and yours are in ${installName(home, installs)}. They stay there if you switch.`
    : `Mods you add now go in ${installName(shown, installs)}. Your other mods are still in ${installName(home, installs)}.`
  return (
    <section className="su-card is-row su-installs">
      <SetupRow name="Game install" line={line}
        right={<div className="segmented-control" role="group" aria-label="Game install">
          {installs.map(i => <button key={i.paks} type="button" className={`segment-btn${i === shown ? ' active' : ''}`} aria-pressed={i === shown} disabled={disabled}
            title={installFolder(i.paks)} onClick={() => { if (i !== shown) onPick(i) }}>{LAUNCHERS[i.launcher]?.[1]} {installName(i, installs)}</button>)}
        </div>}
        more={<div className="su-row-text">
          {installs.map(i => <p key={i.paks} className="ins-where"><b>{installName(i, installs)}</b><span>{installFolder(i.paks)}{i.reason && ` · ${i.reason}`}</span></p>)}
          <p>Switching keeps your tags and loadouts.</p>
        </div>} />
    </section>
  )
}

/** One row per install, the whole row picks it. */
export default function InstallRows({ installs, busy, disabled, onPick }: { installs: Install[]; busy: string | null; disabled?: boolean; onPick: (i: Install) => void }) {
  return (
    <ul className="su-parts ins-rows">
      {installs.map(i => {
        const [name, icon] = LAUNCHERS[i.launcher] ?? [i.launcher, null]
        const folder = installFolder(i.paks)
        return (
          <li key={i.paks}>
            <button type="button" className="su-part ins-row" aria-current={i.current || undefined} disabled={i.current || disabled || Boolean(busy)} onClick={() => onPick(i)} title={folder}>
              <span className="ins-icon" aria-hidden="true">{icon}</span>
              <span className="su-part-text">
                <b>{name}{i.reason && <span className="fr-optional ins-why">Recommended</span>}</b>
                <span className="ins-path">{i.reason && `${i.reason[0].toUpperCase()}${i.reason.slice(1)} · `}{folder}</span>
              </span>
              <span className="su-part-links">
                {busy === i.paks ? <span className="t-text-in"><span className="t-shimmer">Switching</span></span>
                  : i.current ? <span className="su-ok ins-state t-text-in"><Check size={14} strokeWidth={2.5} aria-hidden="true" />In use</span>
                  : <span className="ins-use">Use this</span>}
              </span>
            </button>
          </li>
        )
      })}
    </ul>
  )
}

if (import.meta.env?.DEV) {
  console.assert(detectedLauncher('D:/Steam', 'C:/Epic', 'epic') === 'epic', 'accepting the detected Epic install switches to Epic')
  console.assert(detectedLauncher('C:/Epic', 'D:/Steam', 'steam') === 'steam', 'replacing a missing Epic install switches back to Steam')
  console.assert(!detectedLauncher('C:/Game', 'C:/Game', 'epic'), 'detecting the same folder keeps a manual choice')
  const of = (launcher: Launcher, reason: string | null): Install => ({ paks: 'D:\\x', launcher, reason, current: false })
  console.assert(installFolder('D:\\Games\\MarvelRivals\\MarvelGame\\Marvel\\Content\\Paks') === 'D:\\Games\\MarvelRivals' && installFolder('D:/G/MarvelGame/Marvel/Content/Paks/') === 'D:/G', 'the install folder')
  const one = of('steam', null), other = { ...one, paks: 'C:\\y' }
  console.assert(installName(other, [one, other]) === 'Steam (C:)' && installName(one, [one]) === 'Steam', 'the drive only when two share a launcher')
  console.assert(recommended([of('steam', null), of('epic', 'has your mods')])?.launcher === 'epic' && !recommended([of('steam', null), of('epic', null)]), 'the recommended one, or none')
}
