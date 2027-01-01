import { defaultPref, prefOn, setPref } from './uiPrefs'

if (import.meta.env.DEV) {
  const KEY = 'repakxtra.show.update-new-mods'
  const profile = (saved: Record<string, string>) => { localStorage.clear(); for (const [k, v] of Object.entries(saved)) localStorage.setItem(k, v) }
  const on = () => prefOn('update-new-mods')
  profile({})
  console.assert(on() && defaultPref(KEY) === '1', 'a new profile updates new mods after installing')
  profile({ 'repakxtra.defaults.v2': '1', 'repakxtra.onboarded2': '1', 'repakxtra.show.quick-organize': '0', 'repakxtra.show.auto-update': '0', 'repakxtra.show.vfx-updater': '0' })
  console.assert(on(), 'a profile from before the setting existed has it on, whatever else it switched off')
  setPref('update-new-mods', false)
  console.assert(!on() && localStorage.getItem(KEY) === '0', 'a player who switched it off keeps it off')
  localStorage.clear()
}
