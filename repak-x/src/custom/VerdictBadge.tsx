// repakxtra: a mod's verdict badge: Needs VFX update opens the VFX Updater with that mod ticked; a partial update reads Partly updated
import type { Verdict } from './brokenMods'
import { useMade, verdictLabel } from './brokenMods'
import { fixInUpdater } from './vfx/handoff'
import { openWhy } from './WhyNotWorking'

/** In the badge's place while an update works on the mod, or an automatic one waits for the checks or the game. */
export const UpdatingBadge = () => <span className="mod-type-badge broken-badge is-waiting" title="This mod is being updated. While the game is open, the update waits for it to close.">Updating</span>

export function VerdictBadge({ path, verdict }: { path: string; verdict: Verdict }) {
  const made = useMade(path)
  const cls = `mod-type-badge broken-badge is-${verdict.kind}`
  // Safety unknown: what it means in plain words first, the check's own finding after
  const why = verdict.kind === 'unknown' ? `We checked this mod but couldn't tell if it's safe with this game version. If the game crashes, turn it off first.

${verdict.reason}` : verdict.reason
  if (verdict.kind !== 'vfx') return <button type="button" className={`${cls} is-action`} title={`${why} Click for what to do.`} onClick={e => { e.stopPropagation(); openWhy(path) }}>{verdictLabel(verdict.kind)}</button>
  // a mod waiting for the game's new mappings still opens the VFX Updater, which says why
  const label = verdict.usmapWait ? 'Waiting for mappings' : made?.partial ? 'Partly updated' : verdictLabel(verdict.kind)
  return (
    <button type="button" className={`${cls} is-action${verdict.usmapWait ? ' is-waiting' : ''}`} title={`${verdict.reason} Click to open it in the Mod Updater.`}
      onClick={e => { e.stopPropagation(); fixInUpdater([path], false) }}>
      {label}
    </button>
  )
}
