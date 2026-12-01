// repakxtra: the red Conflict badge of a Library row. Pointing at it, or reaching it with Tab, tints the rows of the
// mods it clashes with (conflicts.ts, the pairs the background check already found: nothing is scanned here). Rows that
// are not on screen change nothing. A click opens Check conflicts at its groups.
import { useEffect, useState } from 'react'
import { pointClash } from './conflicts'
import { showConflicts } from './showInLibrary'
import { useUiPref } from './uiPrefs'

export function ConflictBadge({ path }: { path: string }) {
  const [hover, setHover] = useState(false)
  const [focus, setFocus] = useState(false)
  // Settings or Shift+C hides the badge under the pointer: no mouseleave or blur comes then
  const shown = useUiPref('conflicts')
  useEffect(() => { if (!shown) { setHover(false); setFocus(false) } }, [shown])
  // an effect, so a row that scrolls away or loses its badge takes its highlight along
  useEffect(() => (hover || focus ? pointClash(path) : undefined), [hover, focus, path])
  return (
    <button type="button" className="mod-type-badge conflict-badge" title="Conflicts with another enabled mod. Click to see which"
      onClick={e => { e.stopPropagation(); showConflicts(path) }}
      onMouseEnter={() => setHover(true)} onMouseLeave={() => setHover(false)}
      onFocus={e => setFocus(e.currentTarget.matches(':focus-visible'))} onBlur={() => setFocus(false)}>Conflict</button>
  )
}
