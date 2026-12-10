// repakxtra: data-compact when a row's parts would not fit, measured in the full state so it cannot flip between two

const SLACK = 8 // px of room past the fit before the full row comes back

/** a ref callback; `size` is the width the full row needs: max-content for a header, min-content for a grid */
const fitRow = (size: 'max-content' | 'min-content') => (row: HTMLElement | null) => {
  if (!row) return
  let frame = 0
  const fit = () => {
    frame = 0
    const was = row.hasAttribute('data-compact')
    row.removeAttribute('data-compact')
    row.style.width = size
    const need = row.offsetWidth - (row.querySelector<HTMLElement>('.version')?.offsetWidth ?? 0)
    row.style.width = ''
    row.toggleAttribute('data-compact', need > row.offsetWidth - (was ? SLACK : 0))
  }
  // the window's width, and the parts' own (a button shown or hidden, Launch's words, a count, the font)
  const ro = new ResizeObserver(() => { if (!frame) frame = requestAnimationFrame(fit) })
  const watch = (el: Element) => getComputedStyle(el).display === 'contents' ? [...el.children].forEach(watch) : ro.observe(el) // a display: contents box never resizes, its parts do
  ro.observe(row)
  for (const el of row.children) watch(el)
  return () => { ro.disconnect(); cancelAnimationFrame(frame) }
}

export const fitHeader = fitRow('max-content')
export const fitGrid = fitRow('min-content')
