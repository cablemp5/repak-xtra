// repakxtra: while Settings has text, it shows every page and hides rows and sections whose words do not match
import { useLayoutEffect, useRef, type RefObject } from 'react'
import { Search, X } from 'lucide-react'

/** Whether every word of the query is in the text. Pure. */
export const matches = (text: string, query: string) => {
  const t = text.toLowerCase()
  return query.toLowerCase().split(/\s+/).filter(Boolean).every(w => t.includes(w))
}

/** a section whose title matches shows whole, else only its matching rows; a section without rows matches on its text */
export function useSettingsFilter(root: RefObject<HTMLElement | null>, query: string, onPages?: (pages: string[]) => void) {
  const report = useRef(onPages)
  report.current = onPages
  useLayoutEffect(() => {
    const el = root.current
    if (!el || !query.trim()) return
    const filter = () => {
      let shown = 0, page = ''
      const pages: string[] = []
      el.querySelectorAll<HTMLElement>('[data-page], .setting-section').forEach(section => {
        if (section.dataset.page) { page = section.dataset.page; return }
        const title = section.querySelector('h3')?.textContent ?? ''
        const rows = [...section.querySelectorAll<HTMLElement>('.setting-item, .xs-row')]
        const whole = matches(title, query)
        rows.forEach(r => { r.hidden = !whole && !matches(r.textContent ?? '', query) })
        section.hidden = !whole && (rows.length ? rows.every(r => r.hidden) : !matches(section.textContent ?? '', query))
        section.toggleAttribute('data-first-shown', !section.hidden && shown === 0) // no separator above the first one left
        if (!section.hidden) shown++
        if (!section.hidden && page && !pages.includes(page)) pages.push(page)
      })
      report.current?.(pages)
      const empty = el.querySelector<HTMLElement>('.settings-search-empty')
      if (empty) empty.hidden = shown > 0
    }
    filter()
    // rows a setting adds later are filtered too; the hidden flags are attribute changes, which this does not watch
    const watch = new MutationObserver(filter)
    watch.observe(el, { childList: true, subtree: true })
    return () => watch.disconnect()
  }, [root, query])
}

/** Escape clears the field first, then closes Settings; Enter opens the first page with a match */
export function SettingsSearch({ value, onChange, onEnter }: { value: string; onChange: (v: string) => void; onEnter?: () => void }) {
  return (
    <label className="lp-search settings-search">
      <Search aria-hidden="true" />
      <input type="search" value={value} placeholder="Search settings" aria-label="Search settings" spellCheck={false}
        onChange={e => onChange(e.target.value)}
        onKeyDown={e => { if (e.key === 'Escape' && value) { e.stopPropagation(); onChange('') } if (e.key === 'Enter' && value.trim()) onEnter?.() }} />
      {value && <button type="button" className="settings-search-clear" aria-label="Clear search" onClick={() => onChange('')}><X size={14} /></button>}
    </label>
  )
}

if (import.meta.env.DEV) {
  console.assert(matches('Hold to delete (2 s)', 'delete hold') && !matches('Hold to delete', 'delete mods') && matches('Anything', '  '), 'settings search words')
}
