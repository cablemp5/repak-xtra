// the Mod Updater's plain sentences, kept pure so a check can read their wording
import type { Progress } from './handoff'

export const plural = (n: number, word: string, many = `${word}s`) => `${n.toLocaleString()} ${n === 1 ? word : many}`

export const needHead = (n: number) => `${plural(n, 'mod')} ${n === 1 ? 'needs' : 'need'} an update`
/** The game's last update as a short month and day */
export const patchDay = (updated: number) => new Date(updated * 1000).toLocaleDateString('en-US', { month: 'short', day: 'numeric' })
/** `updated`: when the game last updated (seconds), 0 when not known. `turnsOff`: some can only be turned off. */
export const needLine = (n: number, updated: number, turnsOff: boolean) =>
  `${n === 1 ? 'It' : 'They'} may crash the game${updated ? ` after the ${patchDay(updated)} patch` : ''}.${
    !turnsOff ? '' : n === 1 ? ' If it cannot be repaired, it is turned off.' : ' Any that cannot be repaired are turned off.'}`

export const WAITS = "The game's new files are not out yet. They usually arrive within a day."
export const PARTLY = 'Some mod files were left out.'

export function omittedText({ left, ownGame, animations }: { left: number; ownGame: number; animations: number }): string {
  return [
    left && `Left out ${plural(left, 'Niagara file')} made for an older game build. The game uses its own effects for those files for now.`,
    ownGame && `Could not carry ${plural(ownGame, 'Niagara file')}. The game uses its own effects for those files.`,
    animations && `Left out ${plural(animations, 'Animation Blueprint')} made for an older game build. The game uses its own for those files.`,
  ].filter(Boolean).join(' ')
}

/** What became of `n` mods that can't be updated, and the one thing to do about them. */
export function cantText(n: number, off = 0, risky = 0): string {
  const one = n === 1
  return [
    off === n ? (one ? 'It would crash your game, so it was turned off.' : 'They would crash your game, so they were turned off.')
      : off ? 'Mods that would crash your game were turned off. The rest were left as they are.'
        : one ? 'It was left as it is.' : 'They were left as they are.',
    risky && `${risky === n ? (one ? 'It' : 'They') : risky} may crash your game.`,
    'Get a new version from the mod author.',
  ].filter(Boolean).join(' ')
}

type Said = { tone: 'run' | 'ok' | 'need'; head: string; sub: string }
/** What the banner and the page say about a run. The number counts mods, never steps. */
export function progressText(p: Progress): Said {
  const { total, fixed = 0, partial = 0, waiting = 0, failed = 0, off = 0, risky = 0, retry = 0 } = p
  const waits = waiting && `${waiting === total ? (waiting === 1 ? 'It waits' : 'They wait') : `${waiting} ${waiting === 1 ? 'waits' : 'wait'}`} for the game's new files.`
  const left = partial && PARTLY
  const updated = partial
    ? (total === 1 ? 'Your mod is partially updated' : [fixed > partial && `${plural(fixed - partial, 'mod')} updated`, `${fixed > partial ? partial : plural(partial, 'mod')} partially updated`].filter(Boolean).join(', '))
    : total === 1 ? 'Your mod is updated' : `${plural(fixed, 'mod')} updated`
  switch (p.phase) {
    case 'game': return { tone: 'run', head: 'Waiting for the game to close', sub: 'The update starts by itself after that.' }
    case 'running': return { tone: 'run', head: total === 1 ? 'Updating your mod' : `Updating ${p.at} of ${total}`, sub: p.name ?? '' }
    case 'done': return {
      tone: 'ok', sub: [left, waits].filter(Boolean).join(' ') || 'You are ready to play.',
      head: fixed ? updated : waiting ? 'No mods were changed' : total === 1 ? 'Your mod is up to date' : `All ${total} mods are up to date`,
    }
    case 'failed': return {
      tone: 'need',
      head: failed ? (fixed ? `${updated}, ${failed} can't be updated` : `${total === 1 ? 'Your mod' : plural(failed, 'mod')} can't be updated`)
        : `${fixed ? `${updated}, ${retry}` : total === 1 ? 'Your mod' : plural(retry, 'mod')} still ${retry === 1 ? 'needs' : 'need'} an update`,
      sub: [failed && cantText(failed, off, risky), failed && retry && `${retry} still ${retry === 1 ? 'needs' : 'need'} an update.`, !failed && retry && p.why, left, waits].filter(Boolean).join(' '),
    }
    case 'blocked': return { tone: 'need', head: 'The update did not start', sub: p.why ?? '' }
    default: return { tone: 'run', head: 'Getting ready', sub: p.why ?? `${plural(total, 'mod')} to update` }
  }
}

if (import.meta.env.DEV) {
  const say = (p: Partial<Progress>) => { const t = progressText({ phase: 'done', total: 5, ...p }); return `${t.head} | ${t.sub}` }
  const is = (got: string, want: string) => console.assert(got === want, 'updater text', got)
  is(needHead(1), '1 mod needs an update')
  is(needHead(5), '5 mods need an update')
  const day = new Date(2026, 11, 19, 12).getTime() / 1000
  is(needLine(5, day, false), 'They may crash the game after the Dec 19 patch.')
  is(needLine(1, 0, true), 'It may crash the game. If it cannot be repaired, it is turned off.')
  is(say({ phase: 'running', at: 3, name: 'Lime' }), 'Updating 3 of 5 | Lime')
  is(say({ fixed: 5 }), '5 mods updated | You are ready to play.')
  is(say({ fixed: 2, total: 2, partial: 1 }), '1 mod updated, 1 partially updated | Some mod files were left out.')
  is(say({ fixed: 1, total: 2, partial: 1, waiting: 1 }), "1 mod partially updated | Some mod files were left out. 1 waits for the game's new files.")
  is(say({ fixed: 1, total: 1 }), 'Your mod is updated | You are ready to play.')
  is(say({ fixed: 1, total: 1, partial: 1 }), 'Your mod is partially updated | Some mod files were left out.')
  is(omittedText({ left: 0, ownGame: 0, animations: 2 }), 'Left out 2 Animation Blueprints made for an older game build. The game uses its own for those files.')
  is(say({}), 'All 5 mods are up to date | You are ready to play.')
  is(say({ total: 2, waiting: 2 }), "No mods were changed | They wait for the game's new files.")
  const fails = (p: Partial<Progress>) => say({ phase: 'failed', ...p })
  is(fails({ failed: 2, fixed: 3 }), "3 mods updated, 2 can't be updated | They were left as they are. Get a new version from the mod author.")
  is(fails({ failed: 1, total: 1 }), "Your mod can't be updated | It was left as it is. Get a new version from the mod author.")
  is(fails({ failed: 2, fixed: 3, off: 1, risky: 1 }), "3 mods updated, 2 can't be updated | Mods that would crash your game were turned off. The rest were left as they are. 1 may crash your game. Get a new version from the mod author.")
  is(fails({ failed: 1, fixed: 4, off: 1 }), "4 mods updated, 1 can't be updated | It would crash your game, so it was turned off. Get a new version from the mod author.")
  is(fails({ retry: 2, fixed: 3, why: 'No internet.' }), '3 mods updated, 2 still need an update | No internet.')
  is(fails({ retry: 1, total: 1, why: 'No internet.' }), 'Your mod still needs an update | No internet.')
  is(fails({ failed: 1, retry: 1, fixed: 2, waiting: 1, why: 'No internet.' }), "2 mods updated, 1 can't be updated | It was left as it is. Get a new version from the mod author. 1 still needs an update. 1 waits for the game's new files.")
}
