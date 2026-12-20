// repakxtra: data-compact when a row's parts would not fit, measured in the full state so it cannot flip between two

const SLACK = 8 // px of room past the fit before the full row comes back

export const fitGrid = (row: HTMLElement | null) => {
  if (!row) return
  let frame = 0
  const fit = () => {
    frame = 0
    const was = row.hasAttribute('data-compact')
    row.removeAttribute('data-compact')
    row.style.width = 'min-content'
    const need = row.offsetWidth - (row.querySelector<HTMLElement>('.version')?.offsetWidth ?? 0)
    row.style.width = ''
    row.toggleAttribute('data-compact', need > row.offsetWidth - (was ? SLACK : 0))
  }
  // the window's width, and the parts' own (a button shown or hidden, Launch's words, a count, the font)
  const ro = new ResizeObserver(() => { if (!frame) frame = requestAnimationFrame(fit) })
  // These display: contents wrappers have no box. Reading computed styles here forces layout mid-mount.
  const watch = (el: Element) => el.matches('.lo-head-main, .lo-title-row') ? [...el.children].forEach(watch) : ro.observe(el)
  ro.observe(row)
  for (const el of row.children) watch(el)
  return () => { ro.disconnect(); cancelAnimationFrame(frame) }
}

// Measure intrinsic widths only when the content changes. Resizing just picks a layout.
export function fitHeader(row: HTMLElement | null) {
  if (!row) return
  let widths: number[] = [], mode = 0
  const layout = (next: number) => {
    row.toggleAttribute('data-compact', next > 0)
  }
  const fit = () => {
    const width = row.offsetWidth
    if (!width) return
    const measure = !widths.length
    if (measure) {
      row.setAttribute('data-measuring', '')
      row.style.width = 'max-content'
      layout(0)
      widths.push(row.offsetWidth - (row.querySelector<HTMLElement>('.version')?.offsetWidth ?? 0))
      row.style.width = ''
    }
    let next = 0
    while (next < widths.length && width < widths[next]! + (mode > next ? SLACK : 0)) next++
    if (measure || next !== mode) layout(next)
    mode = next
    if (measure) row.removeAttribute('data-measuring')
  }
  const refresh = () => { widths = []; fit() }
  const sizes = new ResizeObserver(fit)
  sizes.observe(row, { box: 'border-box' })
  const changes = new MutationObserver(refresh)
  changes.observe(row, { subtree: true, childList: true, characterData: true, attributes: true,
    attributeFilter: ['class', 'hidden', 'data-launch', 'aria-selected'] })
  changes.observe(document.documentElement, { attributes: true })
  const breaks = [matchMedia('(max-width: 860px)'), matchMedia('(max-width: 1100px)')]
  for (const point of breaks) point.addEventListener('change', refresh)
  document.fonts.addEventListener('loadingdone', refresh)
  fit()
  return () => {
    sizes.disconnect()
    changes.disconnect()
    for (const point of breaks) point.removeEventListener('change', refresh)
    document.fonts.removeEventListener('loadingdone', refresh)
  }
}
