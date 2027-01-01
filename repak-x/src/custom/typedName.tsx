import { useLayoutEffect, useState, type ReactNode, type RefObject } from 'react'
import { createPortal } from 'react-dom'
import { TriangleAlert } from 'lucide-react'
import { placeTip } from './HoverTip'

/** xtra_bundle.rs refuses the same names with the same sentence. */
export const BAD_NAME = 'Use a name without < > : " / \\ | ? *, with no dot or space at the end, and not one Windows keeps for itself, such as CON.'

/** Pure: what is wrong with a typed mod or folder name, null when nothing is. An empty field is the caller's. */
export const nameProblem = (typed: string) => {
  const name = typed.trim()
  return /[<>:"/\\|?*]|\.$|^(con|prn|aux|nul|com[1-9]|lpt[1-9])(\.|$)/i.test(name) || [...name].some(c => c < ' ') ? BAD_NAME : null
}

/** The sentence under a field with room for it. */
export const NameWarning = ({ children }: { children: ReactNode }) =>
  <p className="setting-warn" role="alert"><TriangleAlert size={16} aria-hidden="true" /><span>{children}</span></p>

/** The sentence over a list whose rows have no room for it, beside the field being typed in. */
export function NameBubble({ field, typed }: { field: RefObject<HTMLInputElement>; typed: string }) {
  const problem = nameProblem(typed)
  const [tip, setTip] = useState<HTMLDivElement | null>(null)
  const [pos, setPos] = useState<{ left: number; top: number } | null>(null)
  useLayoutEffect(() => {
    if (!tip) return
    const place = () => { if (field.current) setPos(placeTip(field.current.getBoundingClientRect(), { width: tip.offsetWidth, height: tip.offsetHeight }, { width: innerWidth, height: innerHeight }, 'bottom')) }
    place()
    // The list can reflow after the window resizes without changing the field's size.
    const observer = new ResizeObserver(place)
    const list = field.current?.closest('.mod-list-grid, ul')
    if (list) observer.observe(list)
    addEventListener('scroll', place, true)
    addEventListener('resize', place)
    return () => { observer.disconnect(); removeEventListener('scroll', place, true); removeEventListener('resize', place) }
  }, [tip, field])
  return problem && createPortal(
    <div ref={setTip} role="alert" className="global-tooltip visible" style={pos ?? { left: 0, top: 0, visibility: 'hidden' }}>{problem}</div>, document.body)
}

if (import.meta.env.DEV) {
  console.assert(['..\\A', '../A', 'C:A', 'a?b', 'Skin.', '..', 'CON', 'com1.v2', 'a\nb'].every(nameProblem), 'names Windows or the folder refuses')
  console.assert(!['', 'Skin ', '!Skin.v2_9999999_P', 'Console', 'Ünï 名', "Skin's & co, [v2]"].some(nameProblem), 'ordinary names pass')
}
