import { useEffect, useRef, useState } from 'react'
import { ChevronLeft, ChevronRight, Pause, CircleHelp, FileArchive, FileMusic, Image, Layers, Play, RefreshCw, RotateCcw, Crosshair, X } from 'lucide-react'
import { useDialogFocus } from './dialogFocus'
import './guides.css'

const guides = {
  install: { title: 'Install a mod', icon: FileArchive, hint: 'You can drop a zipped download anywhere in the app.',
    steps: [
      ['Pick a file', 'library', 'Click Install in Library or drag a .zip, .rar, .7z, or .pak into the app. Leave the file zipped.'],
      ['Install', 'install', 'Check the mod name, then click “Install and save loadout” to save it with its own on/off switch.'],
      ['Loadouts', 'card', 'Open the loadout to see which outfit to equip, when known. Turn it on before launching Marvel Rivals.'],
    ] },
  preview: { title: 'See a preview', icon: Image, hint: 'Leave Generate preview on when installing a skin.',
    steps: [
      ['Preview', 'preview', 'Keep Generate preview checked. The silhouette stays until you install the mod.'],
      ['Loadouts', 'card', 'Choose Install and save loadout. Open Loadouts to see the picture when it’s ready.'],
      ['Missing images', 'generate', 'For older loadouts, click Generate all previews. Some mods, including sounds, have no picture.'],
    ] },
  smart: { title: 'Smart loadouts', icon: Layers, hint: 'Double-click a group to rename it.',
    steps: [
      ['New', 'menu', 'Open Loadouts, click New, then choose Smart loadouts. Only mods outside existing loadouts appear here.'],
      ['Pick groups', 'pick', 'Each group becomes one loadout. Untick any groups you want to leave in Library.'],
      ['Create', 'create', 'Keep Generate previews checked if you want pictures, then click Create. Switch each group on or off in Loadouts.'],
    ] },
  updater: { title: 'Mod Updater', icon: RefreshCw, hint: 'Repair effects that broke after a game update.',
    steps: [
      ['Select', 'select', 'Select a mod in the list. If it’s missing, open Advanced and choose its .utoc file.'],
      ['Update', 'update', 'Click Update at the bottom right. Check the number on the button before you start.'],
      ['Check results', 'report', 'Expand the result to see what changed. If the fix failed, check for a newer version from the author.'],
    ] },
  ko: { title: 'KO Editor', icon: Crosshair, hint: 'Choose a hero to edit their KO graphic.',
    steps: [
      ['Hero', 'hero', 'Search for a hero on the left. Select their name and wait for the KO graphic to load.'],
      ['Colors', 'color', 'Drag All colors to change the entire graphic, or edit one color at a time.'],
      ['Preview', 'scene', 'Switch from Grid to Scene to see the colors against a game background. Name your mod and click Install when you’re happy with it.'],
    ] },
  sounds: { title: 'Sound Editor', icon: FileMusic, hint: 'Drop an audio file on a sound to replace it.',
    steps: [
      ['Search', 'sound', 'Search for a sound, like Bodyshot hit. Click the play button to hear the original.'],
      ['Replace', 'upload', 'Click Built in to pick a preset, or Upload to choose your own audio file.'],
      ['Listen', 'listen', 'Play your replacement to check it. Name the mod and click Install to save all your sound changes.'],
    ] },
} as const
type Topic = keyof typeof guides

type GuideContext = { hasMods?: boolean; updaterHelp?: string }

function Demo({ topic, hasMods, updaterHelp }: { topic: Topic } & GuideContext) {
  const { steps } = guides[topic]
  const [frame, setFrame] = useState(0)
  const [playing, setPlaying] = useState(false)
  const last = frame === steps.length - 1
  const [stepName, image, instruction] = steps[frame] ?? steps[0]
  const start = topic === 'updater' ? updaterHelp ?? (hasMods === false ? 'Install a mod first. Mod Updater can repair certain effects and materials after a game update.' : undefined)
    : hasMods === false && topic === 'smart' ? 'Install mods first. Only mods outside a loadout can be grouped here.'
    : hasMods === false && topic === 'preview' ? 'Start by installing a skin. Leave Generate preview on to see it in Loadouts.'
    : hasMods && topic === 'install' ? 'To add another mod, drop the downloaded archive into the app. You can leave it zipped.'
    : undefined
  const playback = useRef<HTMLButtonElement>(null)
  function move(delta: number) {
    const next = frame + delta
    if (next === 0 || next === steps.length - 1) playback.current?.focus()
    setPlaying(false)
    setFrame(next)
  }
  const action = playing ? 'Pause' : last ? 'Replay' : 'Play'
  const Icon = playing ? Pause : last ? RotateCcw : Play
  useEffect(() => {
    if (!playing || last) return
    // oxlint-disable-next-line no-restricted-globals -- leave time to read each screenshot during playback
    const timer = setTimeout(() => {
      setFrame(frame + 1)
      if (frame + 2 === steps.length) setPlaying(false)
    }, 5500)
    return () => clearTimeout(timer)
  }, [playing, frame, last, steps.length])
  return (
    <div className="guide-demo">
      <div className="guide-caption">
        <h3>{guides[topic].title}</h3>
        <div className="guide-controls" role="group" aria-label="Guide playback">
          <button className="guide-skip" title="Previous screenshot" aria-label="Previous screenshot" disabled={frame === 0} onClick={() => move(-1)}><ChevronLeft size={16} /></button>
          <button ref={playback} className="lo-text-btn guide-replay" onClick={() => { if (last) setFrame(0); setPlaying(!playing) }}><Icon size={14} />{action}</button>
          <button className="guide-skip" title="Next screenshot" aria-label="Next screenshot" disabled={last} onClick={() => move(1)}><ChevronRight size={16} /></button>
        </div>
      </div>
      <p aria-live="polite">{frame === 0 && start ? start : instruction}</p>
      <div className="guide-stage">
        <span>Example</span>
        <img key={image} src={new URL(`./guides/${image}.webp`, import.meta.url).href} alt={`${guides[topic].title}, step ${frame + 1}: ${stepName}`} />
      </div>
    </div>
  )
}

export function ToolHint({ topic }: { topic: Topic }) {
  const key = 'repakxtra.hint.' + topic
  const [visible, show] = useState(() => !localStorage.getItem(key))
  useEffect(() => { if (visible) localStorage.setItem(key, '1') }, [visible, key])
  if (!visible) return null
  return <aside className="tool-hint">
    <button type="button" className="guide-more" aria-haspopup="dialog"
      onClick={() => window.dispatchEvent(new CustomEvent<Topic>('repakxtra-guides', { detail: topic }))}>
      <CircleHelp size={16} aria-hidden="true" /><span>{guides[topic].hint}</span><span>Open guide</span>
    </button>
    <button type="button" title="Dismiss hint" aria-label="Dismiss hint" onClick={() => show(false)}><X size={15} /></button>
  </aside>
}

export function GuidesButton() {
  return <button className="btn-settings" title="Guides" aria-label="Guides" onClick={() => window.dispatchEvent(new Event('repakxtra-guides'))}><CircleHelp size={19} /></button>
}

export function Guides(context: GuideContext) {
  const [open, show] = useState(false)
  const [topic, choose] = useState<Topic>('install')
  const close = () => show(false)
  const focus = useDialogFocus(open, close)
  useEffect(() => {
    const launch = (event: Event) => {
      choose(event instanceof CustomEvent && Object.keys(guides).includes(event.detail) ? event.detail : 'install')
      show(true)
    }
    window.addEventListener('repakxtra-guides', launch)
    return () => window.removeEventListener('repakxtra-guides', launch)
  }, [])
  if (!open) return null
  return <div className="modal-overlay" onClick={close}>
    <div className="modal-content guide-dialog" role="dialog" aria-modal="true" aria-labelledby="guide-heading" tabIndex={-1} ref={focus.ref} onKeyDown={focus.onKeyDown} onClick={e => e.stopPropagation()}>
      <button className="modal-close" onClick={close} title="Close Guides" aria-label="Close Guides">×</button>
      <div className="modal-body guide-body">
        <nav aria-label="Guides">
          <h2 id="guide-heading">Guides</h2>
          {(Object.keys(guides) as Topic[]).map(id => {
            const { title, icon: Icon } = guides[id]
            return <button key={id} className="guide-topic" aria-current={topic === id ? 'page' : undefined} onClick={() => choose(id)}><Icon size={16} />{title}</button>
          })}
        </nav>
        <Demo key={topic} topic={topic} {...context} />
      </div>
    </div>
  </div>
}
