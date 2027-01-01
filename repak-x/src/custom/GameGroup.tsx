import { useEffect, useRef } from 'react'
import Checkbox from '../components/ui/Checkbox'
import type { LoadoutProps } from './Loadouts'
import { BLOCKED, BuiltinStatus, PartlyBuilt, TryAgain, builtinAbout, loadBuiltins, retryable, switchedOn, toggleBuiltin, useBuiltinStatus, useBuiltins, useFlash, useRevealed, type Builtin } from './BuiltinMods'
import { inSettings } from './builtinHome'

type RowProps = { b: Builtin; busy: boolean; building: boolean; blocked: boolean; alert: LoadoutProps['alert']; revealed: boolean }

function GameRow({ b, busy, building, blocked, alert, revealed }: RowProps) {
  const row = useRef<HTMLDivElement>(null)
  const { name, what } = builtinAbout(b.id)!
  const { text, warn, slow } = useBuiltinStatus(b, busy, building)
  useFlash(row, revealed, 'center')
  const on = switchedOn(b)
  const toggle = () => { if (!busy && !blocked) void toggleBuiltin(b.id, !on, alert) }
  // working, or off: what it does. Anything else: where it stands
  const plain = !building && !slow && !warn && (!b.on || b.current)
  return (
    <div ref={row} className="setting-item gm-row" title={blocked ? BLOCKED : undefined}>
      <Checkbox checked={on} isDisabled={blocked} disabled={busy || blocked} onChange={toggle}><span>{name}<PartlyBuilt b={b} /></span></Checkbox>
      {plain ? <p className="setting-subtext" title={text}>{what.replace(/\.?$/, '.')}</p>
        : <div className="setting-subtext gm-state"><BuiltinStatus text={text} warn={warn} building={building} />
          {warn && !building && retryable(b.error) && <TryAgain b={b} blocked={blocked} alert={alert} />}</div>}
    </div>
  )
}

/** Settings > In-game > Game tweaks: the built-in mods as checkboxes. */
export default function GameGroup({ blocked, alert }: { blocked: boolean; alert: LoadoutProps['alert'] }) {
  const { list: all, busy, building } = useBuiltins()
  const list = all.filter(b => inSettings(b.id))
  const revealed = useRevealed(list)
  useEffect(() => { void loadBuiltins() }, [])
  if (!list.length) return null
  return (
    <div className="setting-section" data-search="built-in mods">
      <h3>Game tweaks</h3>
      <div className="setting-group">
        {list.map(b => <GameRow key={b.id} b={b} busy={busy.has(b.id)} building={building.has(b.id)} blocked={blocked} alert={alert} revealed={revealed === b.id} />)}
      </div>
    </div>
  )
}
