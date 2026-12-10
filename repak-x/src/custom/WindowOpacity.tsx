// repakxtra: Settings > Interface > Window opacity. Every window follows the slider while it moves (xtra_window_opacity,
// nothing written), and the value is saved with the other settings once it is let go (onCommit).
import { useEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { Layers } from 'lucide-react'

export const MIN_OPACITY = 50

export function WindowOpacitySection({ value, onCommit }: { value: number; onCommit: (percent: number) => void }) {
  const [shown, setShown] = useState(value)
  useEffect(() => setShown(value), [value])
  const move = (percent: number) => {
    setShown(percent)
    void invoke('xtra_window_opacity', { percent }).catch(() => {})
  }
  const commit = () => { if (shown !== value) onCommit(shown) }
  // Escape can close Settings while the slider is still held: the value the window shows is saved then too
  const latest = useRef({ shown, value, onCommit })
  latest.current = { shown, value, onCommit }
  useEffect(() => () => { const l = latest.current; if (l.shown !== l.value) l.onCommit(l.shown) }, [])
  return (
    <div className="setting-section">
      <h3 className="setting-icon-label"><Layers size={18} aria-hidden="true" />Window opacity</h3>
      <div className="setting-group">
        <div className="setting-item">
          <div className="opacity-row">
            <input type="range" min={MIN_OPACITY} max={100} step={5} value={shown} aria-label="Window opacity" aria-valuetext={`${shown}%`}
              style={{ '--fill': `${(shown - MIN_OPACITY) * 2}%` } as React.CSSProperties}
              onChange={e => move(Number(e.target.value))} onPointerUp={commit} onKeyUp={commit} />
            <span className="opacity-value">{shown}%</span>
          </div>
          <p className="setting-subtext">Makes every repakxtra window see-through, so what is behind it shows. 100% is solid.</p>
        </div>
      </div>
    </div>
  )
}
