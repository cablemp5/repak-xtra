import { failedNext, NEVER_TOUCH, type VfxReport } from './pipeline'

/** The copy itself is damaged: no other try helps, a fresh one does */
const damaged = (e: string) => /install the mod again/i.test(e) && !/try again/i.test(e)
type Failure = Pick<VfxReport, 'status' | 'error' | 'strictOnly' | 'next' | 'never' | 'turnedOff' | 'offError'>
/** Not the mod's fault (no internet, a file in use, a stop): it still needs its update, and is never called a fail */
export const canRetry = (r: Failure) => r.status === 'cancelled' || (!damaged(r.error ?? '') && ((r.status === 'refused' && !r.never) || (r.status === 'failed' && failedNext(r) === 'again')))

/** Why an update did not go in. `help`: its author is the way on. */
export function failText(r: Failure): { text: string; help: boolean } {
  const e = r.error ?? '', cant = (text: string) => ({ text, help: true }), can = (text: string) => ({ text, help: false })
  if (r.turnedOff) return cant("This mod can't be updated. It is off now, so it can't crash the game.")
  if (r.offError || /^Could not turn it off/.test(e)) return can('A mod that may crash your game could not be turned off. Close anything using the mod files, then try again.')
  if (r.status === 'cancelled') return can('Cancelled.')
  if (damaged(e)) return can('Install this mod again from where you got it.')
  if (r.status === 'refused' && (!r.never || e === NEVER_TOUCH)) return can(e)
  const next = r.status === 'failed' ? failedNext(r) : 'page'
  if (next === 'page') return cant("This mod can't be updated.")
  if (next === 'best') return can("Part of this mod can't be rebuilt. You can still update the rest.")
  if (/internet/i.test(e)) return can('No internet. Try again when you are back online.')
  if (/Close what uses/.test(e)) return can("Something is using the game's files. Close it, then try again.")
  return can('The update stopped before the end. Try again.')
}

if (import.meta.env.DEV) {
  const fail = (error: string, more: Partial<VfxReport> = {}) => { const t = failText({ status: 'failed', error, ...more }); return `${t.text}${t.help ? ' (help)' : ''}` }
  console.assert(fail('Not updated: none of its materials or blueprints could be rebuilt.') === "This mod can't be updated. (help)", 'no other try helps')
  console.assert(fail('Stopped on an unexpected problem: x.') === 'The update stopped before the end. Try again.' && fail('Not updated: x. Check the internet connection, then try again.') === 'No internet. Try again when you are back online.', 'another try may pass')
  console.assert(/may crash your game/.test(fail('Could not turn it off: in use')), 'one still on that may crash the game says so')
  console.assert(fail('The game is running.', { status: 'refused' }) === 'The game is running.' && fail(NEVER_TOUCH, { status: 'refused', never: true }) === NEVER_TOUCH && fail('no .ucas', { status: 'refused', never: true }).endsWith('(help)'), 'a refusal says what is in the way')
  console.assert(fail('Not updated: x crashes the game. Install the mod again from where you got it.') === 'Install this mod again from where you got it.', 'a damaged copy is installed again')
  const retry = (error: string, more: Partial<VfxReport> = {}) => canRetry({ status: 'failed', error, ...more })
  console.assert(retry('Not updated: x. Check the internet connection, then try again.') && retry('Stopped on an unexpected problem: x.') && retry('Could not turn it off: in use') && retry('The game is running.', { status: 'refused' }) && retry('', { status: 'cancelled' }), "what is not the mod's fault is never a fail")
  console.assert(!retry('Not updated: none of its materials or blueprints could be rebuilt.') && !retry('x', { strictOnly: true }) && !retry('no .ucas', { status: 'refused', never: true }) && !retry('Not updated: split. Export the update instead, or install the mod again from where you got it', { status: 'refused' }), 'the rest is')
}
