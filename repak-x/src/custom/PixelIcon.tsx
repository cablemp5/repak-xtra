// repakxtra: built-in icons snap to the screen's pixel grid, since at 108% a 24-unit icon lands between pixels and blurs
import { useLayoutEffect, useRef, useState, type ReactNode } from 'react'

/** a drawing on an even n by n pixel grid: 2 px lines sit on whole pixels, k scales a Lucide shape */
type Draw = (n: number, k: number) => ReactNode

// all icons snap in one frame (read every position, then write), or a scroll forces a layout per icon
const icons = new Map<SVGSVGElement, [number, number]>()
let frame = 0
function snapAll() {
  frame = 0
  const d = window.devicePixelRatio || 1
  // the offset in effect is part of the rect, so take it off to get where the layout put the icon
  const moves = [...icons].map(([svg, [x, y]]) => {
    const r = svg.getBoundingClientRect(), left = r.left - x, top = r.top - y
    return [svg, Math.round(left * d) / d - left, Math.round(top * d) / d - top] as const
  })
  for (const [svg, x, y] of moves) {
    const was = icons.get(svg)
    if (!was || (was[0] === x && was[1] === y)) continue
    icons.set(svg, [x, y])
    svg.style.transform = `translate(${x}px, ${y}px)`
  }
}
const later = () => { if (!frame && icons.size) frame = requestAnimationFrame(snapAll) }
// snap again only on resize, zoom, a reveal's end and a settled scroll: each scrolled frame repainted the window
new ResizeObserver(later).observe(document.body)
for (const e of ['resize', 'transitionend', 'animationend']) window.addEventListener(e, later, { capture: true, passive: true })
let rest = 0
window.addEventListener('scroll', () => { clearTimeout(rest); rest = window.setTimeout(later, 120) }, { capture: true, passive: true })

function PixelIcon({ size, draw }: { size?: number | string; draw: Draw }) {
  const ref = useRef<SVGSVGElement>(null)
  const [dpr, setDpr] = useState(() => window.devicePixelRatio || 1)
  const n = Math.max(12, 2 * Math.round(((Number(size) || 16) * dpr) / 2))
  useLayoutEffect(() => {
    const svg = ref.current
    if (!svg) return
    svg.style.transform = ''
    icons.set(svg, [0, 0])
    later() // next frame, with every icon that mounts in this one
    // a zoom changes the pixel grid: redraw at the new size
    const zoom = () => { if ((window.devicePixelRatio || 1) !== dpr) setDpr(window.devicePixelRatio || 1) }
    window.addEventListener('resize', zoom)
    return () => { icons.delete(svg); window.removeEventListener('resize', zoom) }
  }, [dpr, n])
  return (
    <svg ref={ref} width={n / dpr} height={n / dpr} viewBox={`0 0 ${n} ${n}`} fill="none" stroke="currentColor" strokeWidth={2} strokeLinecap="round" strokeLinejoin="round" aria-hidden="true">
      {draw(n, n / 24)}
    </svg>
  )
}

/** A built-in's icon: its drawing at a size in CSS pixels. */
export type BuiltinIconComponent = (props: { size?: number | string }) => ReactNode
const pixelIcon = (draw: Draw): BuiltinIconComponent => ({ size }) => <PixelIcon size={size} draw={draw} />

/** Lucide's half shield, fitted to the grid's 1 px margin like the clapperboard */
export const ShieldHalfIcon = pixelIcon(n => {
  const s = (n - 2) / 20.2, o = n / 2 - 12 * s
  return <g transform={`translate(${o} ${1 - 1.9 * s}) scale(${s})`} strokeWidth={2 / s}>
    <path d="M20 13c0 5-3.5 7.5-7.66 8.95a1 1 0 0 1-.67-.01C7.5 20.5 4 18 4 13V6a1 1 0 0 1 1-1c2 0 4.5-1.2 6.24-2.72a1.17 1.17 0 0 1 1.52 0C14.51 3.81 17 5 19 5a1 1 0 0 1 1 1zM12 22V2" />
  </g>
})

/** Lucide's trophy, fitted the same way */
export const TrophyIcon = pixelIcon(n => {
  const s = (n - 2) / 22
  return <g transform={`translate(${n / 2 - 12 * s} ${n / 2 - 12 * s}) scale(${s})`} strokeWidth={2 / s}>
    <path d="M10 14.66v1.626a2 2 0 0 1-.976 1.696A5 5 0 0 0 7 21.978M14 14.66v1.626a2 2 0 0 0 .976 1.696A5 5 0 0 1 17 21.978M18 9h1.5a1 1 0 0 0 0-5H18M4 22h16M6 9a6 6 0 0 0 12 0V3a1 1 0 0 0-1-1H7a1 1 0 0 0-1 1zM6 9H4.5a1 1 0 0 1 0-5H6" />
  </g>
})

/** the clapper keeps Lucide's shape and size against the board; the board's corners sit on whole pixels */
export const ClapperboardIcon = pixelIcon(n => {
  const s = (n - 2) / 19.4 // the taller side of Lucide's drawing sets the scale
  const ox = (n - 19 * s) / 2 - 2 * s, oy = 1 - 1.6 * s
  const x = (v: number) => Math.round(ox + v * s), y = (v: number) => Math.round(oy + v * s)
  const [l, r, t, b] = [x(3), x(21), y(11), n - 1]
  const rad = Math.max(1, Math.round(2 * s))
  return <>
    <path d={`M${l} ${t}H${r}V${b - rad}a${rad} ${rad} 0 0 1-${rad} ${rad}H${l + rad}a${rad} ${rad} 0 0 1-${rad}-${rad}Z`} />
    <g transform={`translate(${ox} ${oy}) scale(${s})`} strokeWidth={2 / s}>
      <path d="M20.2 6 3 11l-.9-2.4c-.3-1.1.3-2.2 1.3-2.5l13.5-4c1.1-.3 2.2.3 2.5 1.3Z" />
      <path d="m6.2 5.3 3.1 3.9" />
      <path d="m12.4 3.4 3.1 4" />
    </g>
  </>
})
