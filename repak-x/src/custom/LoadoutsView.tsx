import { useEffect, useState } from 'react'
import type { LoadoutProps } from './Loadouts'
import { LoadoutsHome } from './laterScreens'
import { openLoadout, setView, useView } from './loadoutStore'
import { usePreviewFailureToast } from './previews'
import { useUiPref } from './uiPrefs'
import { VfxDot } from './vfx/VfxNotice'

/** the Library tab keeps search, filters and scroll, and Show all is the deliberate reset; Home lands on the cards */
export function ViewTabs({ mods }: Pick<LoadoutProps, 'mods'>) {
  const view = useView()
  const ko = useUiPref('ko-tab')
  const sounds = useUiPref('sounds-tab')
  const updater = useUiPref('vfx-updater') // hidden, its page still opens from a notice or a mod's menu
  useEffect(() => { if (view === 'nexus' || (!ko && view === 'ko') || (!sounds && view === 'sounds')) setView('library') }, [ko, sounds, view]) // a view another edition saved
  return (
    <div className="view-tabs" role="tablist" aria-label="View" data-tour="view-tabs">
      <button type="button" role="tab" aria-selected={view === 'home'} onClick={() => { openLoadout(null); setView('home') }} title="Loadouts and new mods" data-hotkey="L">Loadouts</button>
      <button type="button" role="tab" aria-selected={view === 'library'} onClick={() => setView('library')}
        title="Every mod, with filters and folders" data-hotkey="L">Library</button>
      {updater && <button type="button" role="tab" aria-selected={view === 'updater'} onClick={() => setView('updater')} title="Rebuild mods the last game update broke"
        data-hotkey="Ctrl+M" data-tour="vfx-updater-btn">Mod Updater<VfxDot mods={mods} /></button>}
      {ko && <button type="button" role="tab" aria-selected={view === 'ko'} onClick={() => setView('ko')} title="Recolor a hero's KO prompt">KO Editor</button>}
      {sounds && <button type="button" role="tab" aria-selected={view === 'sounds'} onClick={() => setView('sounds')} title="Replace hit, kill, announcer, and other game sounds">Sound Editor</button>}
    </div>
  )
}

/** mounted on first visit and then kept hidden: remounting made each switch rebuild every card and its picture */
export default function LoadoutsView(p: LoadoutProps) {
  const home = useView() === 'home'
  const [seen, setSeen] = useState(home)
  if (home && !seen) setSeen(true)
  // here, not in Home: a launch into the Library must still resume the saved queue, redraw older looks, and toast failures
  usePreviewFailureToast(p.alert)
  if (!seen) return null
  return <div style={{ display: home ? 'contents' : 'none' }}><LoadoutsHome {...p} /></div>
}
