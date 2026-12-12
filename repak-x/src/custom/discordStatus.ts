// The one line under the app's name on a Discord profile. Counts only: mod names can be anything.
import { invoke } from '@tauri-apps/api/core'
import { detectHeroesWithData } from '../utils/heroes'
import { heroOfName } from './heroFilter'
import { plural } from './modName'
import { watchView, type Mod } from './loadoutStore'
import type { SkinDetails } from './loadoutSkins'

type Hero = { id: string; name: string }

function libraryLine(mods: Mod[], details: Record<string, SkinDetails>, roster: Hero[]) {
  let live = 0
  const heroes = new Set<string>()
  for (const m of mods) {
    if (m.enabled === false) continue
    live++
    const d = details[m.path]
    const hero = heroOfName(d?.character_name)
    if (hero) heroes.add(hero)
    if (d?.mod_type?.startsWith('Multiple Heroes') && Array.isArray(d.files)) {
      for (const name of detectHeroesWithData(d.files, roster)) heroes.add(heroOfName(name))
    }
  }
  return `${plural(live, 'mod')} live${heroes.size ? ` across ${heroes.size} ${heroes.size === 1 ? 'hero' : 'heroes'}` : ''}`
}

let library = '0 mods live', inGame = false, ko = false, busy: string | null = null, sent = ''

export const statusLine = () => busy
  ?? (ko ? 'Building a KO screen' : inGame ? 'Game running' : library)

const send = (again = false) => {
  const line = statusLine()
  if (line === sent && !again) return
  sent = line
  invoke('discord_set_status', { line }).catch(console.warn)
}

export const discordLibrary = (mods: Mod[], details: Record<string, SkinDetails>, roster: Hero[]) => {
  library = libraryLine(mods, details, roster)
  send()
}
export const discordGame = (running: boolean) => { inGame = running; send() }
watchView(v => { if ((v === 'ko') !== ko) { ko = v === 'ko'; if (sent) send() } })
/** an install or update in progress ("Installing 3 mods"), null when it ends */
export const discordBusy = (text: string | null) => { busy = text; send() }
/** after connecting, Discord has nothing yet */
export const discordResend = () => send(true)

if (import.meta.env.DEV) {
  const roster = [{ id: '1011', name: 'Bruce Banner' }, { id: '1031', name: 'Luna Snow' }]
  const details = {
    off: { character_name: 'Thor' }, skin: { character_name: 'Hulk - Maestro' },
    both: { mod_type: 'Multiple Heroes (2)', files: ['Hero/1011/a', 'Hero/1031/b'] },
  }
  const off = { path: 'off', enabled: false }, skin = { path: 'skin' }, both = { path: 'both', enabled: true }
  console.assert(libraryLine([off], details, roster) === '0 mods live', 'disabled mods add no heroes')
  console.assert(libraryLine([off, skin], details, roster) === '1 mod live across 1 hero', 'one enabled mod')
  console.assert(libraryLine([off, both, skin], details, roster) === '2 mods live across 2 heroes', 'a skin and a multi-hero mod share a hero')
  console.assert(libraryLine([], details, roster) === '0 mods live', 'an empty library clears hero counts')
  const savedKo = ko
  ko = false
  inGame = true
  console.assert(statusLine() === 'Game running', 'the game can be in the menu')
  busy = 'Installing 3 mods'
  console.assert(statusLine() === busy, 'install status takes priority')
  busy = null
  inGame = false
  ko = savedKo
}
