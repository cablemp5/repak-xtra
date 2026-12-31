import { useEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import Switch from '../components/ui/Switch'
import type { LoadoutProps } from './Loadouts'
import { BLOCKED, BuiltinStatus, PartlyBuilt, TryAgain, builtinAbout, loadBuiltins, retryable, switchedOn, toggleBuiltin, useBuiltinStatus, useBuiltins, useFlash, useRevealed, type Builtin } from './BuiltinMods'
import { inSettings } from './builtinHome'
import StretchSetting, { supportsStretch } from './StretchSetting'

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
    <div ref={row} className={`xs-row gm-row${blocked ? ' is-locked' : ''}`} title={blocked ? BLOCKED : undefined}
      onClick={e => { if (!(e.target as Element).closest('button, .repakx-switch')) toggle() }}>
      <div className="xs-text">
        <span className="xs-label">{name}<PartlyBuilt b={b} /></span>
        {plain ? <span className="setting-subtext" title={text}>{what}</span> : <BuiltinStatus text={text} warn={warn} building={building} />}
      </div>
      <div className="gm-side">
        {warn && !building && retryable(b.error) && <TryAgain b={b} blocked={blocked} alert={alert} />}
        <Switch size="sm" checked={on} isDisabled={blocked} disabled={busy || blocked} onChange={toggle} aria-label={name} title={blocked ? BLOCKED : on ? 'Turn off' : 'Turn on'} />
      </div>
    </div>
  )
}

function ShaderCache({ blocked, alert }: Pick<RowProps, 'blocked' | 'alert'>) {
  const [busy, setBusy] = useState(false)
  const clear = async () => {
    setBusy(true)
    try {
      const description = await invoke<string>('xtra_clear_shader_cache')
      alert.showAlert({ color: 'success', title: 'Shader cache', description, duration: 8000, keep: true })
    } catch (e) {
      alert.warning('Could not clear the shader cache', String(e))
    } finally {
      setBusy(false)
    }
  }
  return <div className="xs-row gm-row gm-cache">
    <div className="xs-text">
      <span className="xs-label">Shader cache</span>
      <span className="setting-subtext">{blocked ? 'Close Marvel Rivals to clear its shader cache.' : 'Can fix flicker and crashes. The next launch may stutter.'}</span>
    </div>
    <div className="gm-side">
      <button type="button" className="action-btn" disabled={blocked || busy} onClick={() => void clear()}>{busy ? 'Clearing…' : 'Clear shader cache'}</button>
    </div>
  </div>
}

/** Settings > General > Game: the built-in mods as switches, and stretched resolution with its own options. */
export default function GameGroup({ blocked, alert }: { blocked: boolean; alert: LoadoutProps['alert'] }) {
  const { list: all, busy, building } = useBuiltins()
  const list = all.filter(b => inSettings(b.id))
  const revealed = useRevealed(list)
  useEffect(() => { void loadBuiltins() }, [])
  if (!list.length && !supportsStretch()) return null
  return (
    <div className="setting-section" data-search="built-in mods">
      <h3>Game</h3>
      <div className="setting-group gm-group">
        {list.map(b => <GameRow key={b.id} b={b} busy={busy.has(b.id)} building={building.has(b.id)} blocked={blocked} alert={alert} revealed={revealed === b.id} />)}
        {supportsStretch() && <ShaderCache blocked={blocked} alert={alert} />}
        {supportsStretch() && <StretchSetting gameRunning={blocked} alert={alert} />}
      </div>
    </div>
  )
}
