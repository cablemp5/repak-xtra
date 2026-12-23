import { failedSetups } from './StretchStatus'

if (import.meta.env.DEV) {
  const both = { hud: true, view: true }
  const names = (mods: Parameters<typeof failedSetups>[0], wanted: Record<string, boolean> = both) => failedSetups(mods, wanted).map(b => b.id).join()
  console.assert(names([]) === '' && names([{ id: 'hud', on: true }]) === '', 'a ready or missing mod says nothing')
  console.assert(names([{ id: 'hud', on: true, error: 'disk full' }, { id: 'view', on: true }]) === 'hud', 'a failed build stays visible, and only that one is tried again')
  console.assert(names([{ id: 'hud', on: false, error: 'disk full' }]) === '' && names([{ id: 'hud', on: true, error: 'in use' }], { hud: false, view: true }) === '', 'no setup warning once a mod is off or not needed')
}
