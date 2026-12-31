// repakxtra: the Library's search box keeps the text being typed to itself, so a keystroke renders this box and not the whole app
import { type MutableRefObject, useEffect, useRef, useState } from 'react'
import { Search, X } from 'lucide-react'
import { useDebouncedCallback } from '../hooks/useDebounce'

/** query: the search in effect. onSearch: the text once typing rests. A new `cleared` empties the box from outside. */
export function LibrarySearch({ inputRef, query, cleared, onSearch }: { inputRef: MutableRefObject<HTMLInputElement | null>; query: string; cleared: number; onSearch: (text: string) => void }) {
  const [text, setText] = useState(query)
  const later = useDebouncedCallback(onSearch, 300)
  const clear = () => { setText(''); later(''); onSearch('') } // later(''): what was typed a moment ago never comes back
  const seen = useRef(cleared)
  useEffect(() => { if (seen.current !== cleared) { seen.current = cleared; clear() } }, [cleared]) // eslint-disable-line react-hooks/exhaustive-deps
  return (
    <div className="search-wrapper" data-tour="search-bar">
      <Search size={24} className="search-icon-large" />
      <input ref={el => { inputRef.current = el }} type="text" placeholder="Search mods" aria-label="Search installed mods" className="main-search-input"
        value={text} onChange={e => { setText(e.target.value); later(e.target.value) }} />
      {text && (
        <button type="button" className="clear-search-btn" aria-label="Clear search" onClick={() => { clear(); inputRef.current?.focus() }}>
          <X size={20} />
        </button>
      )}
    </div>
  )
}
