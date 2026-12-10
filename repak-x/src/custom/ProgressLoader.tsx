// repakxtra: the KO prompt editor's loader, shared by Rotate in 3D and Merge sounds; without pct the bar creeps
import './progressLoader.css'
import { GlideFill } from './GlideFill'

export function ProgressLoader({ title, step, pct, next }: { title: string; step: string; pct?: number; next?: number }) {
  return (
    <div className="pl" role="status">
      <strong>{title}</strong>
      <div className="pl-bar" role="progressbar" aria-label={title} aria-valuemin={0} aria-valuemax={100} aria-valuenow={pct === undefined ? undefined : Math.round(pct)}>
        {pct === undefined ? <span className="is-creep" /> : <GlideFill tag="span" pct={pct} next={next} />}
      </div>
      <span key={step} className="pl-step"><span className="t-shimmer">{step}</span></span>
    </div>
  )
}
