import { useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import type { LoadoutProps } from './Loadouts'

/** Settings > Storage: the game's own cache, apart from the list of what this app keeps. */
export default function ShaderCache({ blocked, alert }: { blocked: boolean; alert: LoadoutProps['alert'] }) {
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
  return <div className="setting-section">
    <div className="xs-row is-head">
      <div className="xs-text">
        <h3>Shader cache</h3>
        <span className="setting-subtext">{blocked ? 'Close Marvel Rivals to clear its shader cache.' : 'Clearing it can fix flicker and crashes in the game. The next launch may stutter.'}</span>
      </div>
      <button type="button" className="action-btn" disabled={blocked || busy} onClick={() => void clear()}>{busy ? 'Clearing…' : 'Clear shader cache'}</button>
    </div>
  </div>
}
