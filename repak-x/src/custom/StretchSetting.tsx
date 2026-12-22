import { useEffect, useState } from 'react'
import { TriangleAlert } from 'lucide-react'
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
  useEffect(() => {
    let live = true
    invoke<Size[][]>('stretch_modes').then(values => { if (live) setDisplays(values ?? []) })
      .catch(() => { if (live) { setDisplays([]); setError('Windows couldn’t check your displays.') } })
    void loadBuiltins()
    return () => { live = false }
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
  const hudText = hudBuilding ? 'Building from your game files. Wait for it before you launch Rivals.'
    : hud?.on && hud.error ? hud.error
    : hud?.on && !hud.current ? 'Waiting to rebuild for this game version. Close Rivals and it rebuilds by itself.'
    : active === '4:3' ? 'Removes the black bars and makes the HUD about 20% bigger. Menus get narrower to fit.'
    : 'Makes the HUD about 11% bigger. Menus get narrower to fit. 16:10 has no black bars either way.'
  const missing = choice && modes && !options.some(size => size.join('x') === choice.join('x'))
  return <div className="setting-section">
    <h3>Stretched resolution{' '}<span className="exp-tag"><TriangleAlert size={12} aria-hidden="true" />Experimental</span></h3>
    <div className="setting-group">
      <p className="setting-hint">Use Borderless in Rivals. Stretch also affects the desktop on that monitor until you exit Rivals or quit repakxtra.</p>
      <div className="segmented-control" role="group" aria-label="Stretched resolution on launch" style={{ maxWidth: '520px' }}>
        {['Off', '16:10', '4:3'].map(label => {
          const first = modes?.find(size => family(size) === label)
          return <button key={label} type="button" className={`segment-btn ${active === label ? 'active' : ''}`}
            aria-pressed={active === label} disabled={label !== 'Off' && !first}
            onClick={() => { if (label !== active) save(first ?? null) }}>{label}</button>
        })}
      </div>
      <p className="setting-hint" role="status">{error || (!modes ? 'Checking connected displays…'
        : !modes.length ? 'No connected display supports stretch right now. Turn on GPU scaling in your graphics software, then reopen Settings.'
        : missing ? 'This choice is unavailable. Choose another size or turn stretch off.'
        : choice ? `${partial ? 'Only some monitors support this ratio. ' : ''}${active === '4:3' && !hud?.on && !hudBuilding ? 'Rivals shows black bars without Larger HUD. ' : ''}Confirm within 15 seconds to keep this size for the session.`
        : '16:10 stretches less. 4:3 stretches more and needs Larger HUD to remove black bars.')}</p>
      {choice && <p className="setting-hint">Still see black bars? Set scaling to Full panel in AMD Software, Full-screen in NVIDIA Control Panel, or Stretched in Intel’s graphics app.</p>}
      {choice && options.length > 0 && <div style={{ width: 'fit-content' }}>
        <CustomDropdown className="hud-choice" ariaLabel="Game monitor resolution"
          options={options.map(size => ({ value: size.join('x'), label: auto.includes(size) ? 'Auto · Game monitor' : size.join(' × ') }))}
          value={choice.join('x')} placeholder="Choose a supported size"
          onChange={value => save(options.find(size => size.join('x') === value) ?? null)} />
      </div>}
      {choice && <div className="setting-item">
        <Checkbox checked={Boolean(hud?.on) || hudBuilding} disabled={busy.has(STRETCH_HUD)} onChange={setHud}><span>Larger HUD</span></Checkbox>
        <p className="setting-subtext" role="status">{hudText}</p>
      </div>}
    </div>
  </div>
}
