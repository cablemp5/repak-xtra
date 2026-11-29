// repakxtra: which install of the game mods go in, when there are several (Steam, Epic Games, Loading Bay). First run's
// step 1 and Setup's first card show the same rows: the recommended one first (xtra_installs.rs), the one in use marked.
import { useEffect, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { Check } from 'lucide-react'
import { FaSteam } from 'react-icons/fa'
import { SiEpicgames } from 'react-icons/si'
import { LoadingBayIcon } from './icons/loadingBay'
import './installPicker.css'

export type Launcher = 'steam' | 'epic' | 'loadingbay'
export type Install = { paks: string; launcher: Launcher; reason: string | null; current: boolean }

const LAUNCHERS: Record<Launcher, [string, React.ReactNode]> = {
  steam: ['Steam', <FaSteam key="s" size={16} />], epic: ['Epic Games', <SiEpicgames key="e" size={16} />], loadingbay: ['Loading Bay', <LoadingBayIcon key="l" size={16} />],
}
/** The install's folder: its Paks folder without the part every install has. Pure. */
export const installFolder = (paks: string) => paks.replace(/[\\/]MarvelGame[\\/]Marvel[\\/]Content[\\/]Paks[\\/]?$/i, '')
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
  const of = (launcher: Launcher, reason: string | null): Install => ({ paks: 'D:\\x', launcher, reason, current: false })
  console.assert(installFolder('D:\\Games\\MarvelRivals\\MarvelGame\\Marvel\\Content\\Paks') === 'D:\\Games\\MarvelRivals' && installFolder('D:/G/MarvelGame/Marvel/Content/Paks/') === 'D:/G', 'the install folder')
  console.assert(recommended([of('steam', null), of('epic', 'has your mods')])?.launcher === 'epic' && !recommended([of('steam', null), of('epic', null)]), 'the recommended one, or none')
}
