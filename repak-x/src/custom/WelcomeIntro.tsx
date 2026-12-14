import { APP_NAME } from './edition'
// repakxtra: the welcome's first page: loadouts in one line and three short demos built from the app's real previews
import { ArrowRight } from 'lucide-react'
import Wordmark from './Wordmark'
import BetaNote from './BetaNote'
import './welcome.css'
import galacticGrape from './covers/welcome/galactic-grape.webp'
import momijiPhoenix from './covers/welcome/momiji-phoenix.webp'
import flareonPhoenix from './covers/welcome/flareon-phoenix.webp'

/** A loadout card in miniature, drawn like the Loadouts page's: its Three.js preview, the name and switch over a fade at its foot.
 *  Spans, so it also fits inside the flow's choice buttons. */
export function MiniCard({ name, src, className = '', children }: { name: string; src: string; className?: string; children?: React.ReactNode }) {
  return (
    <span className={`wi-card ${className}`}>
      <span className="wi-card-img"><img className="wi-shot" src={src} alt="" />{children}</span>
      <span className="wi-card-body"><b>{name}</b><i className="wi-switch" /></span>
    </span>
  )
}

const ROWS = [['DiamondSpearMesh', 'Mesh'], ['InvisibleTrailVFX', 'VFX'], ['MinecraftHudIcons', 'UI'], ['BlockySkinTexture', 'Texture']]

const COUNT = ['', 'One', 'Two', 'Three', 'Four', 'Five', 'Six', 'Seven', 'Eight']
/** The footer's promise, from the rail's real length (about half a minute a step), so another page never leaves it stale. */
export const stepsLine = (steps: number) => `${COUNT[steps] ?? steps} short steps, about ${(COUNT[Math.ceil(steps / 2)] ?? '').toLowerCase()} minutes`

if (import.meta.env.DEV) console.assert(stepsLine(4) === 'Four short steps, about two minutes' && stepsLine(6) === 'Six short steps, about three minutes', `stepsLine: ${stepsLine(4)} / ${stepsLine(6)}`)

export default function WelcomeIntro({ steps, onNext, onSkip }: { steps: number; onNext: () => void; onSkip: () => void }) {
  return (
    <div className="wi">
      <div className="wi-head">
        <h2 className="wi-title">Welcome to <Wordmark height={26} /></h2>
        <p className="wi-lede">Install mods, see how they look, and switch whole skins on and off.</p>
      </div>

      <div className="wi-demos">
        <figure className="wi-demo">
          <div className="wi-stage">
            <MiniCard name="Grape" src={galacticGrape} className="wi-reveal">
              <span className="wi-render"><span>Rendering</span></span>
            </MiniCard>
          </div>
          <figcaption><b>See it first</b><span>Every mod gets a picture, made on your PC.</span></figcaption>
        </figure>

        <figure className="wi-demo">
          <div className="wi-stage wi-set">
            <div className="wi-set-head"><b>Steve</b><i className="wi-switch" /></div>
            <ul>
              {ROWS.map(([name, type], i) => (
                <li key={name} style={{ '--i': i } as React.CSSProperties}><i className="wi-dot" /><span>{name}</span><small>{type}</small></li>
              ))}
            </ul>
          </div>
          <figcaption><b>One switch</b><span>Skin, effects, and icons turn on together.</span></figcaption>
        </figure>

        <figure className="wi-demo">
          <div className="wi-stage wi-swap">
            <MiniCard name="Momiji" src={momijiPhoenix} className="wi-a" />
            <MiniCard name="Flareon" src={flareonPhoenix} className="wi-b" />
          </div>
          <figcaption><b>Swap in a click</b><span>Switch between looks, or pin one to Ctrl+1.</span></figcaption>
        </figure>
      </div>

      <BetaNote className="wi-beta" />

      <div className="modal-footer fr-foot">
        <span className="wi-time">{stepsLine(steps)}</span>
        <button type="button" className="lo-text-btn" onClick={onSkip}>Set up later</button>
        <button type="button" className="btn-primary wi-next" onClick={onNext}>Set up {APP_NAME} <ArrowRight size={15} /></button>
      </div>
    </div>
  )
}
