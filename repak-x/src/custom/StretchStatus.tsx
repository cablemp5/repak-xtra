// repakxtra: the stretched resolution HUD rebuilds by itself after a game update, so the header says so beside Launch, and says when it failed
import { LoaderCircle, RotateCcw, TriangleAlert } from 'lucide-react'
import { useEffect } from 'react'
import type { useAlert } from '../components/AlertHandler'
import { STRETCH_HUD, retryable, settleHud, toggleBuiltin, useBuiltins, type Builtin } from './BuiltinMods'
import { stretchHudWanted } from './StretchSetting'

/** What the header shows for the stretched resolution HUD. While no setting needs it, an error only means its files are still to be taken out. Pure. */
export const stretchSetup = (hud: Pick<Builtin, 'on' | 'error'> | undefined, building: boolean, needed: boolean): 'building' | 'failed' | null =>
  building ? 'building' : needed && hud?.on && hud.error ? 'failed' : null

/** Hidden in a narrow header, which leaves "stretch". */
const FULL_NAME = <span className="stretch-full">ed resolution</span>

export default function StretchStatus({ launchWaiting, gameRunning, alert }: { launchWaiting: boolean; gameRunning: boolean; alert: ReturnType<typeof useAlert> }) {
  const { hud, building } = useBuiltins()
  // Off picked while Rivals ran
  useEffect(() => { if (!gameRunning) void settleHud() }, [gameRunning])
  const state = stretchSetup(hud, building.has(STRETCH_HUD), stretchHudWanted())
  // the Launch button says it while it waits
  if (!state || (state === 'building' && launchWaiting)) return null
  if (state === 'building') {
    return <span className="stretch-status" role="status" title="Fitting the HUD to stretched resolution from your game files. If you press Launch now, Rivals starts once it is ready">
      <LoaderCircle size={14} className="scan-status-spin" aria-hidden="true" /><span>Setting up stretch{FULL_NAME}</span></span>
  }
  return <>
    <span className="stretch-status is-warn" role="status" tabIndex={0} title={`${hud?.error?.replace(/\.$/, '')}. To play without it, keep the black bars under Advanced in Stretched resolution settings`}>
      <TriangleAlert size={14} aria-hidden="true" /><span>Stretch{FULL_NAME} setup failed</span></span>
    {retryable(hud?.error) && <button type="button" className="lo-text-btn stretch-retry" aria-label="Try again" disabled={gameRunning} title={gameRunning ? 'Close Marvel Rivals to try again' : 'Set it up again'}
      onClick={() => { void toggleBuiltin(STRETCH_HUD, true, alert) }}><RotateCcw size={13} aria-hidden="true" /> Try again</button>}
  </>
}
