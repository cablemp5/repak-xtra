// The one line under the app's name on a Discord profile. Counts only: mod names can be anything.
import { invoke } from '@tauri-apps/api/core'
import { plural } from './modName'
import { watchView } from './loadoutStore'

let live = 0, heroes = 0, inGame = false, ko = false, busy: string | null = null, sent = ''

export const statusLine = () => busy
  ?? (ko ? 'Building a KO screen'
  : inGame ? `In a match with ${plural(live, 'mod')} live`
  : `${plural(live, 'mod')} live${heroes ? ` across ${heroes} ${heroes === 1 ? 'hero' : 'heroes'}` : ''}`)

const send = (again = false) => {
  const line = statusLine()
  if (line === sent && !again) return
  sent = line
  invoke('discord_set_status', { line }).catch(console.warn)
}

/** the enabled mods and, once details load, how many heroes the library covers */
export const discordLibrary = (mods: { enabled?: boolean }[], heroCount = heroes) => {
  live = mods.filter(m => m.enabled !== false).length
  heroes = heroCount
  send()
}
export const discordGame = (running: boolean) => { inGame = running; send() }
watchView(v => { if ((v === 'ko') !== ko) { ko = v === 'ko'; if (sent) send() } })
/** an install or update in progress ("Installing 3 mods"), null when it ends */
export const discordBusy = (text: string | null) => { busy = text; send() }
/** after connecting, Discord has nothing yet */
export const discordResend = () => send(true)

console.assert((() => {
  const saved = [live, heroes, inGame, ko, busy] as const
  live = 118; heroes = 24; inGame = false; ko = false; busy = null
  const ok = statusLine() === '118 mods live across 24 heroes' && ((heroes = 1), statusLine() === '118 mods live across 1 hero')
    && ((heroes = 0), statusLine() === '118 mods live') && ((inGame = true), statusLine() === 'In a match with 118 mods live')
    && ((busy = 'Installing 3 mods'), statusLine() === 'Installing 3 mods');
  [live, heroes, inGame, ko, busy] = saved
  return ok
})(), 'discordStatus lines')
