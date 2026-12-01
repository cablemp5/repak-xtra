// repakxtra: the In <loadout> tag on a Library row and a Conflicts row (Settings > On each mod, on by default), the VFX Updater's tag:
// the first loadout that turns the mod on, +N for the rest (the tooltip names them). A click opens that loadout's page.
import { openLoadout, useLoadoutsHolding } from './loadoutStore'
import { useUiPref } from './uiPrefs'

/** `except`: the loadout whose section the row is in (librarySections.tsx), which its heading names already. `onOpen`: runs before the loadout opens, so a screen over it (Conflicts) can close. */
export function LoadoutTag({ path, onOpen, except }: { path: string; onOpen?: () => void; except?: string }) {
  const on = useUiPref('loadout-tag')
  const held = useLoadoutsHolding(path).filter(l => l.id !== except)
  if (!on || !held.length) return null
  const [first, ...rest] = held
  return (
    <button type="button" className="mod-type-badge loadout-badge" onClick={e => { e.stopPropagation(); onOpen?.(); openLoadout(first.id) }}
      title={`In ${first.name}${rest.length ? `. Also in ${rest.map(l => l.name).join(', ')}` : ''}. Click to open it`}>
      <i>In</i><span>{first.name}</span>{rest.length > 0 && <b>+{rest.length}</b>}
    </button>
  )
}
