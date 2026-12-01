// repakxtra: the mod details panel's ways on: the loadouts the mod is in (each opens its page) and the mods it clashes
// with (Check conflicts opens at its groups). Nothing is shown for a mod in none and clashing with none.
import { useClashesOf } from './conflicts'
import { nameKey, openLoadout, useLoadoutsHolding } from './loadoutStore'
import { showConflicts } from './showInLibrary'

export function ModLinks({ path }: { path: string }) {
  const held = useLoadoutsHolding(path)
  const clashes = useClashesOf(path)
  return <>
    {held.length > 0 && (
      <div className="detail-item ml-row">
        <span className="detail-label">{held.length === 1 ? 'Loadout:' : 'Loadouts:'}</span>
        <span className="detail-value">{held.map(l => <button key={l.id} type="button" className="su-link ml-name" title={`Open ${l.name}`} onClick={() => openLoadout(l.id)}>{l.name}</button>)}</span>
      </div>
    )}
    {clashes.length > 0 && (
      <div className="detail-item ml-row">
        <span className="detail-label">Conflicts with:</span>
        <span className="detail-value">
          {clashes.map(p => <span key={p} className="ml-name" title={p}>{nameKey(p)}</span>)}
          <button type="button" className="su-link" onClick={() => showConflicts(path)}>Check conflicts</button>
        </span>
      </div>
    )}
  </>
}
