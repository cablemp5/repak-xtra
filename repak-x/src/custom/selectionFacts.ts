// repakxtra: what the selection bar says about the checked mods, worked out in one pass over the Library
import { toTagArray } from '../utils/tags'

type Row = { path: string; enabled?: boolean; custom_tags?: unknown }
/** How many checked mods are on and off (shown or filtered out, built-ins too), and the tags any checked mod has. */
export function selectionFacts(mods: Row[], builtins: Row[], checked: ReadonlySet<string>) {
  let on = 0, off = 0
  const tags = new Set<string>()
  if (!checked.size) return { on, off, tags }
  for (const m of mods) {
    if (!checked.has(m.path)) continue
    if (m.enabled) on++; else off++
    for (const t of toTagArray(m.custom_tags)) tags.add(t)
  }
  for (const b of builtins) if (checked.has(b.path)) { if (b.enabled) on++; else off++ }
  return { on, off, tags }
}

if (import.meta.env.DEV) {
  const mods = [{ path: 'a', enabled: true, custom_tags: ['x', 'y'] }, { path: 'b', enabled: false, custom_tags: 'z' }, { path: 'c', enabled: true, custom_tags: ['w'] }, { path: 'd', enabled: false }]
  const some = selectionFacts(mods, [{ path: 'built', enabled: true, custom_tags: ['none'] }], new Set(['a', 'b', 'd', 'built', 'gone']))
  console.assert(some.on === 2 && some.off === 2 && [...some.tags].join() === 'x,y,z', 'selectionFacts: checked mods and built-ins, their tags once each')
  let read = 0
  const none = selectionFacts([{ get path() { read++; return 'a' } }], [], new Set())
  console.assert(!read && !none.on && !none.off && !none.tags.size, 'selectionFacts: nothing checked reads no mod')
}
