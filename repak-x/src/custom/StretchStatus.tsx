// repakxtra: the stretched resolution mods rebuild by themselves after a game update, so the header says so beside Launch, and says when one failed
import { LoaderCircle, RotateCcw, TriangleAlert } from 'lucide-react'
import { useEffect, useRef } from 'react'
import type { useAlert } from '../components/AlertHandler'
import { STRETCH_HUD, refreshBuiltins, retryable, toggleBuiltin, useBuiltins, waitingFor, type Builtin } from './BuiltinMods'
import { stretchModsWanted } from './StretchSetting'

/** What the header shows for a stretched resolution mod. While no setting needs it, an error only means its files are still to be taken out. Pure. */
export const stretchSetup = (mod: Pick<Builtin, 'on' | 'error'> | undefined, building: boolean, needed: boolean): 'building' | 'failed' | null =>
  building ? 'building' : needed && mod?.on && mod.error ? 'failed' : null
const WITHOUT = (id: string) => id === STRETCH_HUD ? 'keep the black bars' : 'turn off wider people'

/** Hidden in a narrow header, which leaves "stretch". */
const FULL_NAME = <span className="stretch-full">ed resolution</span>

export default function StretchStatus({ launchWaiting, gameRunning, alert }: { launchWaiting: boolean; gameRunning: boolean; alert: ReturnType<typeof useAlert> }) {
  const { stretch, busy, building } = useBuiltins()
  // a switch made or a game update landed while Rivals ran
  const ran = useRef(gameRunning)
  useEffect(() => { if (ran.current && !gameRunning) void refreshBuiltins(); ran.current = gameRunning }, [gameRunning])
  const need = stretchModsWanted()
  const setup = (b: Builtin) => stretchSetup(b, building.has(b.id), Boolean(need[b.id]))
  const failed = stretch.filter(b => setup(b) === 'failed'), retries = failed.filter(b => retryable(b.error))
  if (launchWaiting && busy.size) {
    const text = waitingFor([...building])
    return <span className="stretch-status" role="status" title={`${text}. Rivals starts once this is done`}><LoaderCircle size={14} className="scan-status-spin" aria-hidden="true" /><span className="stretch-full">{text}</span><span className="stretch-short">{building.size ? 'Building mods' : 'Finishing'}</span></span>
  }
  if (stretch.some(b => setup(b) === 'building')) {
    return <span className="stretch-status" role="status" title="Building what stretched resolution needs from your game files. If you press Launch now, Rivals starts once it is ready">
      <LoaderCircle size={14} className="scan-status-spin" aria-hidden="true" /><span>Setting up stretch{FULL_NAME}</span></span>
  }
  if (!failed.length) return null
  return <>
    <span className="stretch-status is-warn" role="status" tabIndex={0} title={`${[...new Set(failed.map(b => b.error?.replace(/\.$/, '')))].join('. ')}. To play without it, ${failed.map(b => WITHOUT(b.id)).join(' and ')} under Advanced in Stretched resolution settings`}>
      <TriangleAlert size={14} aria-hidden="true" /><span>Stretch{FULL_NAME} setup failed</span></span>
    {retries.length > 0 && <button type="button" className="lo-text-btn stretch-retry" aria-label="Try again" disabled={gameRunning} title={gameRunning ? 'Close Marvel Rivals to try again' : 'Set it up again'}
      onClick={() => { for (const b of retries) void toggleBuiltin(b.id, true, alert) }}><RotateCcw size={13} aria-hidden="true" /> Try again</button>}
  </>
}
