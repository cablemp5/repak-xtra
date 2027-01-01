// repakxtra: the Mod Updater page. Loaded when it is first needed, then kept, so a run goes on while other pages show
import { useEffect, useState, useSyncExternalStore } from 'react'
import { UpdaterPanel } from '../laterScreens'
import { useView } from '../loadoutStore'
import { onHanded } from './handoff'
import { onRunChange, onUpdateActive, runLock, updateActive } from './prefs'

export default function VfxView({ gamePath }: { gamePath: string }) {
  const shown = useView() === 'updater'
  const [needed, setNeeded] = useState(shown)
  if (shown && !needed) setNeeded(true)
  useEffect(() => onHanded(() => setNeeded(true)), []) // the banner's Update runs here while another page shows
  const [running, setRunning] = useState(false)
  useEffect(() => { void runLock().then(l => setRunning(Boolean(l))); return onRunChange(l => setRunning(Boolean(l))) }, [])
  // another game folder starts the page over, so no mod of the last one can be updated against this one, after an update on its way ends
  const active = useSyncExternalStore(onUpdateActive, updateActive)
  const [folder, setFolder] = useState(gamePath)
  if (folder !== gamePath && !running && !active) setFolder(gamePath)
  return needed ? <section className="vf-page" aria-label="Mod Updater"><UpdaterPanel key={folder} /></section> : null
}
