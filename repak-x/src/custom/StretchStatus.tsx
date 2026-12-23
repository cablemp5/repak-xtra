// repakxtra: the stretched resolution mods rebuild by themselves after a game update, so the header says so beside Launch, and says when one failed
import { LoaderCircle, RotateCcw, TriangleAlert } from 'lucide-react'
import type { useAlert } from '../components/AlertHandler'
import { STRETCH_HUD, retryable, toggleBuiltin, useBuiltins, type Builtin } from './BuiltinMods'
import { stretchModsWanted } from './StretchSetting'

/** The stretched resolution mods that failed. While no setting needs one, an error only means its files are still to be taken out. Pure. */
export const failedSetups = <T extends Pick<Builtin, 'id' | 'on' | 'error'>>(mods: T[], wanted: Record<string, boolean>) =>
  mods.filter(b => wanted[b.id] && b.on && b.error)

const WITHOUT = (id: string) => id === STRETCH_HUD ? 'keep the black bars' : 'turn wider people off'

/** Hidden in a narrow header, which leaves "stretch". */
const FULL_NAME = <span className="stretch-full">ed resolution</span>

export default function StretchStatus({ launchWaiting, gameRunning, alert }: { launchWaiting: boolean; gameRunning: boolean; alert: ReturnType<typeof useAlert> }) {
  const { stretch, building } = useBuiltins()
  if (stretch.some(b => building.has(b.id))) {
    // the Launch button says it while it waits
    return launchWaiting ? null : <span className="stretch-status" role="status" title="Fitting Rivals to stretched resolution from your game files. If you press Launch now, Rivals starts once it is ready">
      <LoaderCircle size={14} className="scan-status-spin" aria-hidden="true" /><span>Setting up stretch{FULL_NAME}</span></span>
  }
  const failed = failedSetups(stretch, stretchModsWanted())
  if (!failed.length) return null
  const retries = failed.filter(b => retryable(b.error))
  return <>
    <span className="stretch-status is-warn" role="status" tabIndex={0} title={`${failed.map(b => b.error?.replace(/\.$/, '')).filter((e, i, all) => all.indexOf(e) === i).join('. ')}. To play without it, ${failed.map(b => WITHOUT(b.id)).join(' and ')} under Advanced in Stretched resolution settings`}>
      <TriangleAlert size={14} aria-hidden="true" /><span>Stretch{FULL_NAME} setup failed</span></span>
    {retries.length > 0 && <button type="button" className="lo-text-btn stretch-retry" aria-label="Try again" disabled={gameRunning} title={gameRunning ? 'Close Marvel Rivals to try again' : 'Set it up again'}
      onClick={() => { for (const b of retries) void toggleBuiltin(b.id, true, alert) }}><RotateCcw size={13} aria-hidden="true" /> Try again</button>}
  </>
}
