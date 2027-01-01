// repakxtra: a mod's load priority from 1 to 7 by stepper, Unranked below 1, and Special as its own switch for the leading !
import NumberInput from '../components/ui/NumberInput'

/** A leading ! in the file name: Special. */
export const isSpecial = (path: string) => (path.split(/[\\/]/).pop() ?? '').startsWith('!')

const BANG = "Adds a ! to the start of the file name. Turn it on only when the mod's author says the name must start with !. Two mods have a known order only when both have it or neither does."
const TIP = 'Higher numbers load on top, among mods that all have Special (!) or all do not.'

/** `onChange(priority, special)`: special is undefined when only the number changes (set_mod_priority keeps the !). */
export function PriorityControl({ path, priority = 0, disabled, onChange }: {
  path: string; priority?: number; disabled?: boolean; onChange: (priority: number, special?: boolean) => void
}) {
  const special = isSpecial(path)
  return (
    <span className="prio" role="group" aria-label={`${special ? 'Special (!), ' : ''}${priority ? `priority ${priority}` : 'Unranked'}`} title={TIP}>
      <NumberInput value={priority} min={0} max={Math.max(7, priority)} placeholder="–" disabled={disabled} onChange={v => onChange(Math.min(v, 7))} />
      <button type="button" className={`prio-special${special ? ' is-on' : ''}`} aria-pressed={special} aria-label="Special (!)" disabled={disabled}
        title={special ? `Special (!) is on. ${BANG}` : `Special (!) is off. ${BANG}`}
        onClick={e => { e.stopPropagation(); onChange(priority, !special) }}>!</button>
    </span>
  )
}
