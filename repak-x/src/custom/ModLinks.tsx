// repakxtra: the loadouts a mod is in and the mods it clashes with; nothing shows for a mod in neither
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
