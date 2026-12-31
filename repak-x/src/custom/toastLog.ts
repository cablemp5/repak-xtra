// repakxtra: every problem toast also lands in the Logs drawer with its whole text; the toast keeps a short sentence
import { log } from '../utils/uiLog'

/** window event: open the Logs drawer on the entry whose id is `detail` (LogDrawer.tsx listens) */
export const SHOW_LOG = 'repakxtra:show-log'
export const showLog = (id: string) => window.dispatchEvent(new CustomEvent(SHOW_LOG, { detail: id }))

const SHORT = 120
const STEP = /^(?:Please )?(?:Add|Allow|Ask|Check|Choose|Close|Delete|Download|Free|Get|Install|Move|Open|Pick|Press|Put|Reinstall|Remove|Rename|Restart|Restore|Run|Save|Set|Start|Switch|Try|Turn|Unlock|Update|Use|Wait)\b/
/** A long description (usually a raw error) cut to its first sentence, or to SHORT characters, and what to do about it. Pure. */
export function shortText(text: string): string {
  const flat = text.replace(/\s+/g, ' ').trim()
  if (flat.length <= SHORT) return text
  const first = flat.match(/^.{20,}?[.!?](?=\s)/)?.[0]
  const step = first && flat.slice(first.length).split(/(?<=[.!?])\s+/).map(s => s.trim()).find(s => STEP.test(s) && s.length <= SHORT)
  const start = first && first.length <= SHORT ? first : `${flat.slice(0, SHORT - 1).trimEnd()}…`
  return [start, step, 'Details are in Logs.'].filter(Boolean).join(' ')
}

type Details = { label: string; onClick: () => void }
type ToastLike<A> = { color?: string; title?: string; description?: string; action?: A; isLoading?: boolean; icon?: unknown }
/** returns the short text and a Details action for a problem toast, or null for others; `dismiss` closes it when Details opens Logs */
export function logProblem<A>(t: ToastLike<A>, dismiss?: () => void): { description?: string; fullText?: string; action: A | Details; logId: string } | null {
  if ((t.color !== 'danger' && t.color !== 'warning') || t.isLoading || t.icon) return null // icon: the crash toast has its own Details
  const text = [t.title, t.description].filter(Boolean).join(': ')
  const logId = log(t.color === 'danger' ? 'error' : 'warn', 'Notice', text)
  return {
    description: typeof t.description === 'string' ? shortText(t.description) : t.description,
    fullText: t.description, // what the caller passed: the same problem again is matched on it (AlertHandler)
    action: t.action ?? { label: 'Details', onClick: () => { dismiss?.(); showLog(logId) } }, // the toast goes: it would cover the line
    logId,
  }
}

if (import.meta.env.DEV) {
  console.assert(shortText('Game folder not found.') === 'Game folder not found.', 'a short text stays')
  const long = `Could not read the mod file. ${'os error 32 '.repeat(30)}`
  console.assert(shortText(long) === 'Could not read the mod file. Details are in Logs.', 'a long one keeps its first sentence', shortText(long))
  const mods = Array.from({ length: 11 }, (_, i) => `Mod number ${i}`).join(', ')
  const cut = shortText(`These mods are in use by the game: ${mods}. Close Marvel Rivals, then try again. Nothing was changed.`)
  console.assert(/^These mods .*… Close Marvel Rivals, then try again\. Details are in Logs\.$/.test(cut), 'a long list never hides what to do', cut)
  for (const names of ['Solo', mods]) {
    const held = shortText(`The game has ${names} loaded. Press F7 in the game to unload its mods, or close the game. Nothing was changed.`)
    console.assert(held.includes('Press F7 in the game to unload its mods, or close the game.'), 'a mod the game holds always says what to do', held)
  }
  console.assert(logProblem({ color: 'success', title: 'x' }) === null && logProblem({ color: 'danger', title: 'x', isLoading: true }) === null, 'only problem toasts that finished')
  console.assert(shortText('x'.repeat(400)).length <= SHORT + 22 && shortText('x'.repeat(400)).endsWith('… Details are in Logs.'), 'no sentence: cut')
}
