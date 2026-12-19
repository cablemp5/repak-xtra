import { ArrowRight } from 'lucide-react'
import Wordmark from './Wordmark'
import './welcome.css'
import magik from './covers/welcome/pj-magik.webp'
import flames from './covers/welcome/flames.webp'
import unmasked from './covers/welcome/unmasked.webp'
import biohazard from './covers/welcome/biohazard.webp'
import rainbow from './covers/welcome/rainbow.webp'
import cosmic from './covers/welcome/kow-cosmic.webp'
import grape from './covers/welcome/galactic-grape.webp'
import phoenix from './covers/welcome/momiji-phoenix.webp'
import esu from './covers/welcome/esu-black.webp'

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

export function LoadoutExamples() {
  return <figure className="fr-examples" role="img" aria-label="Example loadouts">
    <div aria-hidden="true">
      <span>
        <MiniCard src={flames} name="Flames" />
        <MiniCard src={grape} name="Galactic Grape" />
        <MiniCard src={esu} name="ESU Black" />
      </span>
      <span>
        <MiniCard src={cosmic} name="Cosmic" />
        <MiniCard src={phoenix} name="Momiji" />
        <MiniCard src={biohazard} name="Biohazard" />
      </span>
      <span>
        <MiniCard src={unmasked} name="Unmasked" />
        <MiniCard src={magik} name="PJ Magik" />
        <MiniCard src={rainbow} name="Rainbow" />
      </span>
    </div>
  </figure>
}

export default function WelcomeIntro({ onNext, onSkip }: { onNext: () => void; onSkip: () => void }) {
  return (
    <div className="fr-cover">
      <div className="fr-art" aria-hidden="true">
        <img src={magik} alt="" />
        <img src={phoenix} alt="" />
        <img src={esu} alt="" />
      </div>
      <div className="fr-copy">
        <h2>Welcome to<Wordmark height={44} /></h2>
        <p>Install Marvel Rivals mods, preview your looks and switch between them.</p>
        <div className="fr-actions">
          <button type="button" className="btn-primary wi-next" onClick={onNext}>Continue <ArrowRight size={16} /></button>
          <button type="button" className="lo-text-btn" onClick={onSkip}>Set up later</button>
        </div>
      </div>
    </div>
  )
}
