import { useEffect, useState } from 'react'
import { ChevronRight, TriangleAlert } from 'lucide-react'
import { invoke } from '@tauri-apps/api/core'
import type { useAlert } from '../components/AlertHandler'
import CustomDropdown from '../components/CustomDropdown'
import { STRETCH_HUD, loadBuiltins, toggleBuiltin, useBuiltins } from './BuiltinMods'
import { BUILD } from './version'

// Display consent belongs to this copy, outside the shared settings store.
export const stretchKey = (build = BUILD) => `repakxtra-displayStretch.v1.${build || 'stable'}`
/** Set while the user keeps the black bars, so choosing 4:3 again keeps them. */
export const barsKey = (build = BUILD) => `${stretchKey(build)}.keepBars`
type Size = [number, number]
const auto: Size[] = [[16, 10], [4, 3]]

function family([w, h]: Size) {
  return w * 5 === h * 8 ? '16:10' : w * 3 === h * 4 ? '4:3' : null
}

export function stretchChoice(store?: Pick<Storage, 'getItem'>): Size | null {
  try {
    const raw = (store ?? localStorage).getItem(stretchKey())
    const ratio = auto.find(size => size.join('x') === raw)
    if (ratio) return ratio
    if (!raw || !/^\d{3,5}x\d{3,5}$/.test(raw)) return null
    const [w = 0, h = 0] = raw.split('x').map(Number)
    return w >= 800 && h >= 600 && family([w, h]) ? [w, h] : null
  } catch { return null }
}

// Explicit sizes must be safe on every possible game monitor. Auto resolves at Launch.
export function choices(displays: Size[][]) {
  const ratios = auto.filter(ratio => displays.some(modes => modes.some(size => family(size) === family(ratio))))
  const common = (displays[0] ?? []).filter(size =>
    displays.every(modes => modes.some(mode => mode.join('x') === size.join('x'))))
  return [...ratios, ...common]
}

export function partialSupport(displays: Size[][], ratio: string | null) {
  const count = displays.filter(modes => modes.some(size => family(size) === ratio)).length
  return count > 0 && count < displays.length
}

const keepsBars = () => { try { return localStorage.getItem(barsKey()) === '1' } catch { return false } }
/** Only 4:3 has black bars, and only the HUD mod takes them off. */
export const needsHud = (choice: Size | null, keepBars: boolean) => Boolean(choice && family(choice) === '4:3' && !keepBars)
export const stretchHudWanted = () => needsHud(stretchChoice(), keepsBars())

export const supportsStretch = () => /Windows/i.test(navigator.userAgent)

const CLOSE_FIRST = 'Close Rivals to change this'
const BARS = [{ value: 'keep', label: 'Keep them, normal HUD' }, { value: 'remove', label: 'Take them off, bigger HUD' }]

export default function StretchSetting({ gameRunning, alert }: { gameRunning: boolean; alert: ReturnType<typeof useAlert> }) {
  const { hud, busy, building } = useBuiltins()
  const [choice, setChoice] = useState(() => stretchChoice())
  const [keepBars, setKeepBars] = useState(keepsBars)
  const [displays, setDisplays] = useState<Size[][] | null>(null)
  const modes = displays && choices(displays)
  const [error, setError] = useState('')
  const [open, setOpen] = useState(false)
  useEffect(() => {
    let live = true
    invoke<Size[][]>('stretch_modes').then(values => { if (live) setDisplays(values ?? []) })
      .catch(() => { if (live) { setDisplays([]); setError('Windows couldn’t check your displays.') } })
    void loadBuiltins()
    return () => { live = false }
  }, [])

  function saveBars(keep: boolean) {
    try {
      if (keep) localStorage.setItem(barsKey(), '1')
      else localStorage.removeItem(barsKey())
      setKeepBars(keep)
      setError('')
      void toggleBuiltin(STRETCH_HUD, !keep, alert)
    } catch { setError('Couldn’t save your black bars choice.') }
  }

  function save(next: Size | null) {
    try {
      if (next) localStorage.setItem(stretchKey(), next.join('x'))
      else localStorage.removeItem(stretchKey())
      setChoice(next)
      setError('')
      const hudNow = needsHud(next, keepBars)
      // while Rivals is open only Off can be picked, and the next check takes the HUD out
      if (hudNow !== needsHud(choice, keepBars) && !gameRunning) void toggleBuiltin(STRETCH_HUD, hudNow, alert)
      void invoke('cancel_stretch').catch(() => setError('Couldn’t cancel the current stretch. Close the app to restore your display.'))
    } catch { setError('Couldn’t save this resolution.') }
  }

  const active = choice ? family(choice) : 'Off'
  const partial = partialSupport(displays ?? [], active)
  const options = (modes ?? []).filter(size => family(size) === active)
  const bars = active === '4:3'
  const hudIdle = needsHud(choice, keepBars) && hud?.on && !building.has(STRETCH_HUD)
  const pinned = choice && !auto.some(size => size.join('x') === choice.join('x')) ? choice.join(' × ') : ''
  const missing = choice && modes && !options.some(size => size.join('x') === choice.join('x'))
  const note = error || (!modes ? ''
    : !modes.length ? 'No connected display supports stretch right now. Turn on GPU scaling in your graphics software, then reopen Settings.'
    : missing ? `This resolution is unavailable. ${options.length ? 'Choose another under Advanced' : 'Choose another shape'} or turn stretch off.`
    : hudIdle && hud.error ? `The HUD isn’t ready. ${hud.error}`
    : hudIdle && !hud.current ? 'The bigger HUD is waiting to rebuild for this game version. Close Rivals and it rebuilds by itself.'
    : gameRunning ? `${CLOSE_FIRST}.${choice ? ' You can still turn it off.' : ''}`
    : choice && partial ? 'Only some of your monitors support this shape.' : '')
  return <div className="setting-section">
    <h3>Stretched resolution{' '}<span className="exp-tag"><TriangleAlert size={12} aria-hidden="true" />Experimental</span></h3>
    <div className="setting-group">
      <p className="setting-hint">Launching from here switches Rivals to Borderless. Your desktop stretches too, from Launch until you close the game.</p>
      <div className="segmented-control" role="group" aria-label="Stretched resolution on launch" style={{ maxWidth: '520px' }}>
        {['Off', '16:10', '4:3'].map(label => {
          const first = modes?.find(size => family(size) === label)
          return <button key={label} type="button" className={`segment-btn ${active === label ? 'active' : ''}`}
            aria-pressed={active === label} disabled={label !== 'Off' && (!first || gameRunning)} title={gameRunning && label !== 'Off' ? CLOSE_FIRST : undefined}
            onClick={() => { if (label !== active) save(first ?? null) }}>{label}</button>
        })}
      </div>
      {note && <p className="setting-warn" role="status"><TriangleAlert size={14} aria-hidden="true" /><span>{note}</span></p>}
      <div className="t-acc-panel sr-bars" data-open={bars} ref={el => { el?.toggleAttribute('inert', !bars) }}>
        <div className="t-acc-panel-inner">
          <div className="sr-row" title={gameRunning ? CLOSE_FIRST : undefined}>
            <span>Black bars</span>
            <CustomDropdown ariaLabel="Black bars" options={BARS} value={keepBars ? 'keep' : 'remove'} disabled={gameRunning || busy.has(STRETCH_HUD)}
              onChange={value => { if ((value === 'keep') !== keepBars) saveBars(value === 'keep') }} />
          </div>
        </div>
      </div>
      {choice && options.length > 0 && <div className={`ia sr-adv${open ? ' is-open' : ''}`}>
        <button type="button" className="ia-toggle" aria-expanded={open} onClick={() => setOpen(!open)}>
          <ChevronRight size={14} className="ia-caret" aria-hidden="true" />
          Advanced
          {!open && pinned && <span className="ia-on">{pinned}</span>}
        </button>
        <div className="t-acc-panel" data-open={open} ref={el => { el?.toggleAttribute('inert', !open) }}>
          <div className="t-acc-panel-inner">
            <div className="sr-row" title={gameRunning ? CLOSE_FIRST : undefined}>
              <span>Resolution</span>
              <CustomDropdown ariaLabel="Resolution" disabled={gameRunning}
                options={options.map(size => ({ value: size.join('x'), label: auto.includes(size) ? 'Automatic' : size.join(' × ') }))}
                value={choice.join('x')} placeholder="Choose a supported size"
                onChange={value => save(options.find(size => size.join('x') === value) ?? null)} />
            </div>
          </div>
        </div>
      </div>}
    </div>
  </div>
}
