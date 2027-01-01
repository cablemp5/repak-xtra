import { useEffect, useState } from 'react'
import { ChevronRight, TriangleAlert } from 'lucide-react'
import { invoke } from '@tauri-apps/api/core'
import type { useAlert } from '../components/AlertHandler'
import CustomDropdown from '../components/CustomDropdown'
import Checkbox from '../components/ui/Checkbox'
import { STRETCH_HUD, STRETCH_VIEW, TryAgain, loadBuiltins, retryable, toggleBuiltin, useBuiltins } from './BuiltinMods'
import { BUILD } from './version'

// Display consent belongs to this copy, outside the shared settings store.
export const stretchKey = (build = BUILD) => `repakxtra-displayStretch.v1.${build || 'stable'}`
/** Set while the user keeps the black bars, so choosing 4:3 again keeps them. */
export const barsKey = (build = BUILD) => `${stretchKey(build)}.keepBars`
/** Set only once the user picks wider people. */
export const widerKey = (build = BUILD) => `${stretchKey(build)}.widerPeople`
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

const picked = (key: string) => { try { return localStorage.getItem(key) === '1' } catch { return false } }
/** Only 4:3 has black bars, and only the HUD mod takes them off. */
export const needsHud = (choice: Size | null, keepBars: boolean) => Boolean(choice && family(choice) === '4:3' && !keepBars)
/** Which built-in mods a choice needs. Wider people work at either shape. */
export const modsFor = (choice: Size | null, keepBars: boolean, wider: boolean): Record<string, boolean> =>
  ({ [STRETCH_HUD]: needsHud(choice, keepBars), [STRETCH_VIEW]: Boolean(choice) && wider })
export const stretchModsWanted = () => modsFor(stretchChoice(), picked(barsKey()), picked(widerKey()))
/** What launch_game takes out of the game itself: a mod whose files could not be moved reads as on again. */
export const stretchModsUnwanted = () => Object.entries(stretchModsWanted()).filter(([, on]) => !on).map(([id]) => id)

export const supportsStretch = () => /Windows/i.test(navigator.userAgent)

const CLOSE_FIRST = 'Close Rivals to change this'
const nameOf = (id: string) => id === STRETCH_HUD ? 'bigger HUD' : 'wider people mod'
const BARS = [{ value: 'keep', label: 'Keep them, normal HUD' }, { value: 'remove', label: 'Take them off, bigger HUD' }]

/** Settings > In-game > Stretched resolution. */
export default function StretchSetting({ gameRunning, alert }: { gameRunning: boolean; alert: ReturnType<typeof useAlert> }) {
  const { stretch, busy, building } = useBuiltins()
  const [choice, setChoice] = useState(() => stretchChoice())
  const [keepBars, setKeepBars] = useState(() => picked(barsKey()))
  const [wider, setWider] = useState(() => picked(widerKey()))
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

  const needed = modsFor(choice, keepBars, wider)
  function savePick(key: string, on: boolean, set: (on: boolean) => void, mod: string, modOn: boolean) {
    try {
      if (on) localStorage.setItem(key, '1')
      else localStorage.removeItem(key)
      set(on)
      setError('')
      void toggleBuiltin(mod, modOn, alert)
    } catch { setError('Couldn’t save this choice.') }
  }

  function save(next: Size | null) {
    try {
      if (next) localStorage.setItem(stretchKey(), next.join('x'))
      else localStorage.removeItem(stretchKey())
      setChoice(next)
      setError('')
      // while Rivals is open only Off can be picked, and the next check takes the mods out
      if (!gameRunning) for (const [id, on] of Object.entries(modsFor(next, keepBars, wider))) if (on !== needed[id]) void toggleBuiltin(id, on, alert)
      void invoke('cancel_stretch').catch(() => setError('Couldn’t cancel the current stretch. Close the app to restore your display.'))
    } catch { setError('Couldn’t save this resolution.') }
  }

  const active = choice ? family(choice) : 'Off'
  const partial = partialSupport(displays ?? [], active)
  const options = (modes ?? []).filter(size => family(size) === active)
  const idle = stretch.filter(b => needed[b.id] && b.on && !building.has(b.id))
  const broken = idle.find(b => b.error), stale = idle.find(b => !b.current)
  const making = stretch.filter(b => building.has(b.id)).map(b => `the ${nameOf(b.id)}`).join(' and ')
  const locked = gameRunning ? CLOSE_FIRST : undefined
  const pinned = choice && !auto.some(size => size.join('x') === choice.join('x')) ? choice.join(' × ') : ''
  const changed = [active === '4:3' && keepBars && 'Black bars kept', pinned, wider && 'Wider people'].filter(Boolean)
  const missing = choice && modes && !options.some(size => size.join('x') === choice.join('x'))
  const note = error || (!modes ? ''
    : !modes.length ? 'No connected display supports stretch right now. Turn on GPU scaling in your graphics software, then reopen Settings.'
    : missing ? `This resolution is unavailable. ${options.length ? 'Choose another under Advanced' : 'Choose another shape'} or turn stretch off.`
    : broken ? `The ${nameOf(broken.id)} isn’t ready. ${broken.error}`
    : stale ? `The ${nameOf(stale.id)} is waiting to rebuild for this game version. Close Rivals and it rebuilds by itself.`
    : gameRunning ? `${CLOSE_FIRST}.${choice ? ' You can still turn it off.' : ''}`
    : choice && partial ? 'Only some of your monitors support this shape.' : '')
  return <div className="setting-section">
    <h3>Stretched resolution <span className="exp-tag"><TriangleAlert size={12} aria-hidden="true" />Experimental</span></h3>
    <div className="setting-group"><div className="setting-item gm-stretch">
      <p className="setting-hint">Launching from here switches Rivals to Borderless. Your desktop stretches too, from Launch until you close the game.</p>
      <div className="segmented-control" role="group" aria-label="Stretched resolution on launch" style={{ maxWidth: '520px' }}>
        {['Off', '16:10', '4:3'].map(label => {
          const first = modes?.find(size => family(size) === label)
          return <button key={label} type="button" className={`segment-btn ${active === label ? 'active' : ''}`}
            aria-pressed={active === label} disabled={label !== 'Off' && (!first || gameRunning)} title={gameRunning && label !== 'Off' ? CLOSE_FIRST : undefined}
            onClick={() => { if (label !== active) save(first ?? null) }}>{label}</button>
        })}
      </div>
      {making && <p className="setting-hint" role="status"><span className="t-shimmer">Building {making} from your game files</span></p>}
      {note && <p className="setting-warn" role="status"><TriangleAlert size={14} aria-hidden="true" /><span>{note}{' '}{broken && note.endsWith(broken.error!) && retryable(broken.error) && <TryAgain b={broken} blocked={gameRunning} alert={alert} />}</span></p>}
      {choice && <div className={`ia sr-adv${open ? ' is-open' : ''}`}>
        <button type="button" className="ia-toggle" aria-expanded={open} onClick={() => setOpen(!open)}>
          <ChevronRight size={14} className="ia-caret" aria-hidden="true" />
          Advanced
          {!open && changed.length > 0 && <span className="ia-on">{changed.join(' · ')}</span>}
        </button>
        <div className="t-acc-panel" data-open={open} ref={el => { el?.toggleAttribute('inert', !open) }}>
          <div className="t-acc-panel-inner">
            {active === '4:3' && <div className="sr-row" title={locked}>
              <span>Black bars</span>
              <CustomDropdown ariaLabel="Black bars" options={BARS} value={keepBars ? 'keep' : 'remove'} disabled={gameRunning || busy.has(STRETCH_HUD)}
                onChange={value => { if ((value === 'keep') !== keepBars) savePick(barsKey(), !keepBars, setKeepBars, STRETCH_HUD, keepBars) }} />
            </div>}
            {options.length > 0 && <div className="sr-row" title={locked}>
              <span>Resolution</span>
              <CustomDropdown ariaLabel="Resolution" disabled={gameRunning}
                options={options.map(size => ({ value: size.join('x'), label: auto.includes(size) ? 'Automatic' : size.join(' × ') }))}
                value={choice.join('x')} placeholder="Choose a supported size"
                onChange={value => save(options.find(size => size.join('x') === value) ?? null)} />
            </div>}
            <div className="sr-row" title={locked}>
              <Checkbox checked={wider} isDisabled={gameRunning || busy.has(STRETCH_VIEW)} onChange={on => savePick(widerKey(), on, setWider, STRETCH_VIEW, on)}>
                <span>Make people wider, with less view at the sides<span className="exp-tag is-super"><TriangleAlert size={12} aria-hidden="true" />Super experimental</span></span>
              </Checkbox>
            </div>
          </div>
        </div>
      </div>}
    </div></div>
  </div>
}
