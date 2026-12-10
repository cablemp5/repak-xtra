// repakxtra: the page turn of Skiper UI's Carousel_005, in CSS (theme.css .cr-slide) instead of Swiper
import { useLayoutEffect, useRef, useState, type ReactNode } from 'react'

type Leaving = { slide: string | number; node: ReactNode; dir: 1 | -1 }

/** the parent is position relative with overflow hidden, sized without the slide, since the leaving slide is laid over it */
export function CarouselSlide({ slide, dir, children }: { slide: string | number; dir: 1 | -1; children: ReactNode }) {
  const [current, setCurrent] = useState(slide)
  const [leaving, setLeaving] = useState<Leaving | null>(null)
  const lastNode = useRef(children)
  useLayoutEffect(() => { lastNode.current = children })
  // set while rendering, so the slide on screen keeps its element (and its loaded picture) as it turns into the leaving one
  if (slide !== current) {
    setCurrent(slide)
    setLeaving(document.documentElement.dataset.motion === 'off' ? null : { slide: current, node: lastNode.current, dir })
  }
  const way = leaving?.dir === -1 ? 'is-prev' : 'is-next'
  return <>
    {leaving && leaving.slide !== slide && (
      <span key={leaving.slide} className={`cr-slide is-out ${way}`} aria-hidden="true"
        onAnimationEnd={e => { if (e.target === e.currentTarget && !e.pseudoElement) setLeaving(null) }}>{leaving.node}</span>
    )}
    <span key={slide} className={`cr-slide${leaving ? ` is-in ${way}` : ''}`}>{children}</span>
  </>
}
