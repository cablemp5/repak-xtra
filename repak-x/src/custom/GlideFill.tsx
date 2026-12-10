// repakxtra: a loading bar's fill that eases to the real progress, never steps back, and keeps moving during a step that reports nothing
import { useEffect, useLayoutEffect, useRef } from 'react'

const TICK = 100

/** one tick on: catches up to pct, and with no count creeps toward next, taking about secs */
export function glide(shown: number, pct: number, next: number | undefined, secs: number) {
  if (shown < pct) return shown + Math.max((pct - shown) * 0.35, Math.min(0.2, pct - shown)) // catch up with the work
  const cap = next === undefined ? pct : pct + (next - pct) * 0.9
  return cap > shown ? shown + (cap - shown) * (1 - Math.exp(-TICK / 1000 / (secs / 2))) : shown
}

export function GlideFill({ pct, next, secs = 8, tag: Tag = 'i' }: { pct: number; next?: number; secs?: number; tag?: 'i' | 'span' }) {
  const el = useRef<HTMLElement>(null)
  const now = useRef({ pct, next, secs })
  const shown = useRef(pct), peak = useRef(pct)
  useEffect(() => { now.current = { pct, next, secs } })
  useLayoutEffect(() => { // before the first paint: the fill never shows empty first
    const draw = () => {
      const still = document.documentElement.dataset.motion === 'off'
      const { next, secs } = now.current
      peak.current = Math.max(peak.current, now.current.pct) // the furthest the work itself has reported
      shown.current = still ? peak.current : glide(shown.current, peak.current, next, secs)
      if (el.current) el.current.style.width = `${Math.min(100, Math.max(0, shown.current))}%`
    }
    draw()
    const id = setInterval(draw, TICK)
    return () => clearInterval(id)
  }, [])
  // no width in render: React would put the real one back each time; linear, since the easing would restart every tick
  return <Tag ref={el as never} style={{ transition: `width ${TICK}ms linear` }} />
}

if (import.meta.env.DEV) {
  let at = 0
  for (let i = 0; i < 600; i++) at = glide(at, 20, 40, 8) // a minute into a silent step: most of the way, never at its end
  console.assert(at > 35 && at < 38.01, 'glide: creeps toward the step end, never reaching it', at)
  console.assert(glide(at, 10, undefined, 8) === at, 'glide: never steps back', at)
  let up = 0
  for (let i = 0; i < 30; i++) up = glide(up, 60, undefined, 8)
  console.assert(Math.abs(up - 60) < 0.01, 'glide: reaches the real progress', up)
}
