import { useEffect, useState } from 'react'
import { ChevronRight, TriangleAlert } from 'lucide-react'
import { invoke } from '@tauri-apps/api/core'
import type { useAlert } from '../components/AlertHandler'
import CustomDropdown from '../components/CustomDropdown'
import Checkbox from '../components/ui/Checkbox'
import { STRETCH_HUD, loadBuiltins, toggleBuiltin, useBuiltins } from './BuiltinMods'
import { BUILD } from './version'

// Display consent belongs to this copy, outside the shared settings store.
export const stretchKey = (build = BUILD) => `repakxtra-displayStretch.v1.${build || 'stable'}`
/** Set once the user turns Larger HUD off, so choosing a ratio again leaves it off. */
export const hudKey = (build = BUILD) => `${stretchKey(build)}.hudOff`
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

// Explicit sizes must be safe on every possible game monitor. Auto resolves after launch.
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

/** Larger HUD follows stretch on and off, unless the user turned it off. Null leaves it as it is. */
export function hudFollows(was: boolean, now: boolean, declined: boolean): boolean | null {
  return was === now ? null : now && !declined ? true : now ? null : false
}

export const supportsStretch = () => /Windows/i.test(navigator.userAgent)

export default function StretchSetting({ alert }: { alert: ReturnType<typeof useAlert> }) {
  const { hud, busy, building } = useBuiltins()
  const [choice, setChoice] = useState(() => stretchChoice())
  const [displays, setDisplays] = useState<Size[][] | null>(null)
  const modes = displays && choices(displays)
  const [error, setError] = useState('')
  const [open, setOpen] = useState(false)
  const [fullscreen, setFullscreen] = useState(false)
  useEffect(() => {
    let live = true
    invoke<Size[][]>('stretch_modes').then(values => { if (live) setDisplays(values ?? []) })
      .catch(() => { if (live) { setDisplays([]); setError('Windows couldn’t check your displays.') } })
    void loadBuiltins()
    // the mode is changed inside the game, so coming back from it checks again
    const check = () => { invoke<boolean>('stretch_fullscreen').then(on => { if (live) setFullscreen(on === true) }).catch(() => { /* unknown never warns */ }) }
    check()
    window.addEventListener('focus', check)
    return () => { live = false; window.removeEventListener('focus', check) }
  }, [])

  function setHud(on: boolean) {
    try {
      if (on) localStorage.removeItem(hudKey())
      else localStorage.setItem(hudKey(), '1')
    } catch { /* the switch still works, only the preference is lost */ }
    void toggleBuiltin(STRETCH_HUD, on, alert)
  }

  function save(next: Size | null) {
    try {
      if (next) localStorage.setItem(stretchKey(), next.join('x'))
      else localStorage.removeItem(stretchKey())
      setChoice(next)
      setError('')
      const follow = hudFollows(Boolean(choice), Boolean(next), localStorage.getItem(hudKey()) === '1')
      if (follow !== null && (follow || hud?.on || busy.has(STRETCH_HUD))) void toggleBuiltin(STRETCH_HUD, follow, alert)
      void invoke('cancel_stretch').catch(() => setError('Couldn’t cancel the current stretch. Close the app to restore your display.'))
    } catch { setError('Couldn’t save this resolution.') }
  }

  const active = choice ? family(choice) : 'Off'
  const partial = partialSupport(displays ?? [], active)
  const options = (modes ?? []).filter(size => family(size) === active)
  const hudBuilding = building.has(STRETCH_HUD)
  const hudOn = Boolean(hud?.on) || hudBuilding
  const hudError = hud?.on && !hudBuilding ? hud.error : ''
  const hudText = hudBuilding ? 'Building from your game files. Launch waits for it.'
    : hud?.on && !hud.current ? 'Waiting to rebuild for this game version. Close Rivals and it rebuilds by itself.'
    : active === '4:3' ? 'Removes the black bars and makes the HUD about 20% bigger.'
    : 'Makes the HUD about 11% bigger.'
  const changed = choice ? [!auto.some(size => size.join('x') === choice.join('x')) && choice.join(' × '), !hudOn && 'Larger HUD off'].filter(Boolean) : []
  const missing = choice && modes && !options.some(size => size.join('x') === choice.join('x'))
  const note = error || (!modes ? ''
    : !modes.length ? 'No connected display supports stretch right now. Turn on GPU scaling in your graphics software, then reopen Settings.'
    : missing ? 'This resolution is unavailable. Choose another under Advanced or turn stretch off.'
    : choice && hudError ? `Larger HUD isn’t ready. ${hudError}`
    : choice && partial ? 'Only some of your monitors support this shape.' : '')
  return <div className="setting-section">
    <h3>Stretched resolution{' '}<span className="exp-tag"><TriangleAlert size={12} aria-hidden="true" />Experimental</span></h3>
    <div className="setting-group">
      <p className="setting-hint">Set Rivals to Borderless. Your desktop stretches too while you play.</p>
      <div className="segmented-control" role="group" aria-label="Stretched resolution on launch" style={{ maxWidth: '520px' }}>
        {['Off', '16:10', '4:3'].map(label => {
          const first = modes?.find(size => family(size) === label)
          return <button key={label} type="button" className={`segment-btn ${active === label ? 'active' : ''}`}
            aria-pressed={active === label} disabled={label !== 'Off' && !first}
            onClick={() => { if (label !== active) save(first ?? null) }}>{label}</button>
        })}
      </div>
      <p className="setting-hint" role="status" hidden={!note}>{note}</p>
      {choice && fullscreen && <p className="setting-warn" role="status"><TriangleAlert size={14} aria-hidden="true" />Rivals is set to Fullscreen, which can’t stretch. Switch it to Borderless in the game’s display settings.</p>}
      {choice && <div className={`ia sr-adv${open ? ' is-open' : ''}`}>
        <button type="button" className="ia-toggle" aria-expanded={open} onClick={() => setOpen(!open)}>
          <ChevronRight size={14} className="ia-caret" aria-hidden="true" />
          Advanced
          {!open && changed.length > 0 && <span className="ia-on">{changed.join(' · ')}</span>}
        </button>
        <div className="t-acc-panel" data-open={open} ref={el => { el?.toggleAttribute('inert', !open) }}>
          <div className="t-acc-panel-inner">
            <div className="setting-item">
              <Checkbox checked={hudOn} disabled={busy.has(STRETCH_HUD)} onChange={setHud}><span>Larger HUD</span></Checkbox>
              <p className="setting-subtext" role="status">{hudText}</p>
            </div>
            {options.length > 0 && <div className="sr-size">
              <span>Resolution</span>
              <CustomDropdown ariaLabel="Resolution"
                options={options.map(size => ({ value: size.join('x'), label: auto.includes(size) ? 'Automatic' : size.join(' × ') }))}
                value={choice.join('x')} placeholder="Choose a supported size"
                onChange={value => save(options.find(size => size.join('x') === value) ?? null)} />
            </div>}
            <p className="setting-hint">If black bars stay, change scaling in your graphics software to Full panel (AMD), <span style={{ whiteSpace: 'nowrap' }}>Full-screen</span> (NVIDIA), or Stretched (Intel).</p>
          </div>
        </div>
      </div>}
    </div>
  </div>
}
