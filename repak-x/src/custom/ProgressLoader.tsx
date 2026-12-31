import './progressLoader.css'
import { ProgressBar } from './GlideFill'

export function ProgressLoader({ title, step, pct }: { title: string; step: string; pct?: number }) {
  return (
    <div className="pl" role="status">
      <strong>{title}</strong>
      {pct !== undefined && <ProgressBar className="pl-bar" label={title} tag="span" pct={pct} />}
      <span key={step} className="pl-step"><span className="t-shimmer">{step}</span></span>
    </div>
  )
}
