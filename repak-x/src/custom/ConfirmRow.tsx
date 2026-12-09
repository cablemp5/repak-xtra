// repakxtra: the one confirm every ask uses. A raised card at the button that was pressed (the Small menu's surface, hairline,
// and shadow, a caret to the button): the question in bold, one line of what happens, then a plain Cancel and the action
// (red when it removes or deletes something). Same everywhere (Jakob's Law), next to the pointer (Fitts's Law), the red
// action the only thing that stands out (Von Restorff Effect), one edge around the whole question (Common Region).
// It paints in the top layer (popover="manual"), so no dialog, bar, or scroller clips it, yet it stays a DOM child of
// where it is rendered: a dialog's focus trap and aria-modal still hold. Cancel takes focus, Tab stays between the two
// buttons, Esc closes only the ask, and the card flips above or below to stay 8px inside the window.
import { useId, useLayoutEffect, useRef, useState } from 'react'

const GAP = 8
const EDGE = 8

// The control pressed or focused last: the one the card points at. A trigger its caller disables while it asks has lost
// focus by the time the card opens, and one whose pointer-down is cancelled never had it.
let last: HTMLElement | null = null
if (typeof document !== 'undefined') {
  const note = (el: EventTarget | null) => { if (el instanceof Element && !el.closest('.confirm-pop')) last = el.closest<HTMLElement>('button, a[href], [role="button"], [role="menuitem"], [tabindex], input, select, textarea') ?? last }
  document.addEventListener('pointerdown', e => note(e.target), true)
  document.addEventListener('focusin', e => note(e.target), true)
}

/** A string "Question? What happens." splits at the first question mark into the bold line and the one under it. */
function lines(text: React.ReactNode, why?: React.ReactNode): [React.ReactNode, React.ReactNode] {
  if (why !== undefined || typeof text !== 'string') return [text, why]
  const at = text.indexOf('? ')
  return at < 0 ? [text, undefined] : [text.slice(0, at + 1), text.slice(at + 2)]
}

function zoomOf(el: Element) {
  let zoom = 1
  for (let e: Element | null = el; e; e = e.parentElement) zoom *= Number(getComputedStyle(e).zoom) || 1
  return zoom
}

/** Below the button when the card fits there (or there is more room below), else above. The caret stays on the button. */
function place(card: HTMLElement, button: DOMRect) {
  // rects are window pixels, left and top are the page's own (a zoomed page). The size comes from the layout, never the
  // rect, which the open animation scales.
  const zoom = zoomOf(card)
  const width = card.offsetWidth * zoom
  const height = card.offsetHeight * zoom
  const below = innerHeight - button.bottom
  const side = below >= height + GAP + EDGE || below >= button.top ? 'bottom' : 'top'
  const left = Math.max(EDGE, Math.min(button.right - width, innerWidth - width - EDGE))
  const top = side === 'bottom' ? button.bottom + GAP : button.top - GAP - height
  card.style.left = `${left / zoom}px`
  card.style.top = `${Math.max(EDGE, Math.min(top, innerHeight - height - EDGE)) / zoom}px`
  card.dataset.side = side
  const caret = left + width - (button.left + button.width / 2) - 4 * zoom // the caret's right edge, from the card's right edge
  card.style.setProperty('--caret-r', `${Math.max(10, Math.min(width / zoom - 18, caret / zoom))}px`)
}

// danger={false}: an action that removes nothing (Settings' found mods folder) reads stronger than Cancel, without red.
// no: the plain button's words ("Keep editing" where Cancel would read as cancelling the edits)
// why: the line under the question, when `text` is not a string that holds both
// anchor: the button the card points at, when the control pressed last is not it (a card that opens after a search ends).
//   Otherwise it points at the control pressed last, else at the element it is rendered in.
export default function ConfirmRow({ text, why, yes, no = 'Cancel', onYes, onNo, busy = false, className = '', danger = true, buttonLabels, anchor }:
  { text: React.ReactNode; why?: React.ReactNode; yes: string; no?: string; onYes: () => void; onNo: () => void; busy?: boolean; className?: string; danger?: boolean;
    buttonLabels?: { cancel: string; confirm: string }; anchor?: React.RefObject<HTMLElement | null> }) {
  const card = useRef<HTMLDivElement>(null)
  const cancel = useRef<HTMLButtonElement>(null)
  const opener = useRef<HTMLElement | null>(null)
  const after = useRef<(() => void) | null>(null)
  const live = useRef({ busy, onNo, anchor })
  live.current = { busy, onNo, anchor }
  const [leaving, setLeaving] = useState(false)
  const id = useId()
  const [question, consequence] = lines(text, why)

  // closing plays the open recipe backwards, then tells the caller (nothing to wait for when motion is off)
  const close = (back: boolean) => {
    if (after.current) return
    const to = live.current.anchor?.current ?? opener.current
    after.current = () => {
      live.current.onNo()
      // the trigger may be disabled until the caller has answered onNo
      if (back) requestAnimationFrame(() => { if (to?.isConnected && !(to as HTMLButtonElement).disabled) to.focus({ preventScroll: true }) })
    }
    setLeaving(true)
  }
  const finish = () => { const done = after.current; after.current = null; done?.() }
  useLayoutEffect(() => {
    if (!leaving) return
    // no animation (motion off) settles at once, and a hidden card cancels its animation, so nothing strands the ask
    let waiting = true
    void Promise.allSettled(card.current?.getAnimations().map(a => a.finished) ?? []).then(() => { if (waiting) finish() })
    return () => { waiting = false }
  }, [leaving])

  useLayoutEffect(() => {
    const el = card.current
    if (!el) return
    const active = document.activeElement
    const from = last?.isConnected ? last : active instanceof HTMLElement && active !== document.body ? active : null
    if (from && !el.contains(from)) opener.current = from
    const target = () => live.current.anchor?.current ?? opener.current ?? el.parentElement
    let rect: DOMRect | undefined
    const put = () => {
      const to = target()
      if (to?.isConnected) rect = to.getBoundingClientRect()
      if (rect) place(el, rect)
    }
    if (!el.matches(':popover-open')) el.showPopover()
    put()
    cancel.current?.focus({ preventScroll: true })
    // a press anywhere else closes it, without taking focus back from what was pressed
    const outside = (e: PointerEvent) => {
      const t = e.target as Node
      if (live.current.busy || el.contains(t) || target()?.contains(t)) return
      close(false)
    }
    document.addEventListener('pointerdown', outside, true)
    addEventListener('resize', put)
    addEventListener('scroll', put, true)
    return () => {
      document.removeEventListener('pointerdown', outside, true)
      removeEventListener('resize', put)
      removeEventListener('scroll', put, true)
    }
  }, [])

  const keys = (e: React.KeyboardEvent<HTMLDivElement>) => {
    if (e.nativeEvent.isComposing) return
    if (e.key === 'Escape') {
      e.stopPropagation()
      e.preventDefault()
      if (!busy) close(true)
    } else if (e.key === 'Tab') {
      const both = [...e.currentTarget.querySelectorAll<HTMLButtonElement>('button:not(:disabled)')]
      if (!both.length) return
      e.preventDefault()
      const at = both.indexOf(document.activeElement as HTMLButtonElement)
      both[(at + (e.shiftKey ? -1 : 1) + both.length) % both.length]?.focus()
    }
  }
  return (
    // the installed React types do not know `popover` yet
    <div ref={card} {...{ popover: 'manual' }} role="alertdialog" aria-labelledby={`${id}q`} aria-describedby={consequence ? `${id}w` : undefined}
      className={`confirm-pop${leaving ? ' is-leaving' : ''} ${className}`.trim()} onKeyDown={keys}>
      <div className="confirm-text">
        <div className="confirm-q" id={`${id}q`}>{question}</div>
        {consequence && <div className="confirm-why" id={`${id}w`}>{consequence}</div>}
      </div>
      <div className="confirm-acts">
        <button ref={cancel} type="button" className="lo-text-btn" aria-label={buttonLabels?.cancel} disabled={busy} onClick={() => close(true)}>{no}</button>
        <button type="button" className={`lo-text-btn ${danger ? 'su-confirm-danger' : 'su-confirm-yes'}`} aria-label={buttonLabels?.confirm} disabled={busy} onClick={onYes}>{yes}</button>
      </div>
    </div>
  )
}
