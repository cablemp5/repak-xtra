import { useState } from 'react'

// Late reports can arrive out of order. A new operation mounts a fresh fill.
export function glide(shown: number, pct: number) {
  return Number.isFinite(pct) ? Math.min(100, Math.max(shown, pct)) : shown
}

type Fill = { pct: number; tag?: 'i' | 'span' }

function usePeak(pct: number) {
  const [peak, setPeak] = useState(() => glide(0, pct))
  const shown = glide(peak, pct)
  if (shown !== peak) setPeak(shown)
  return shown
}

function Fill({ pct, tag: Tag = 'i' }: Fill) {
  return <Tag style={{ width: `${pct}%`, transition: 'width 100ms linear' }} />
}

export function GlideFill({ pct, tag }: Fill) {
  return <Fill pct={usePeak(pct)} tag={tag} />
}

export function ProgressBar({ label, className, pct, tag, text, max = 100 }: Partial<Fill> & { label: string; className: string; text?: string; max?: number }) {
  const shown = usePeak(pct ?? 0)
  return <div className={className} role="progressbar" aria-label={label} aria-valuemin={0} aria-valuemax={max}
    aria-valuenow={pct === undefined ? undefined : Math.round(shown * max / 100)} aria-valuetext={text}>
    <Fill pct={shown} tag={tag} />
  </div>
}

if (import.meta.env.DEV) {
  console.assert(glide(20, 20) === 20, 'a silent stage holds at the last report')
  console.assert(glide(40, 10) === 40 && glide(40, 70) === 70, 'late reports never move progress back')
  console.assert(glide(0, -1) === 0 && glide(80, NaN) === 80 && glide(80, 110) === 100, 'bounded progress')
}
