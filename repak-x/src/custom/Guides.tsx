import { useEffect, useRef, useState } from 'react'
import { Maximize2, FileArchive, FileMusic, Image, Layers, CircleArrowUp, Crosshair } from 'lucide-react'
import { useDialogFocus } from './dialogFocus'
import CustomDropdown from '../components/CustomDropdown'
import './guides.css'

const guides = {
  install: { title: 'Install a mod', icon: FileArchive,
    steps: [
      ['Pick a file', 'library', 'Click Install in Library or drag a .zip, .rar, .7z, or .pak into the app. Leave the file zipped.'],
      ['Install', 'install', 'Check the mod name, then click “Install and save loadout” to save it with its own on/off switch.'],
      ['Loadouts', 'card', 'Open the loadout to see which outfit to equip, when known. Turn it on before launching Marvel Rivals.'],
    ] },
  preview: { title: 'See a preview', icon: Image,
    steps: [
      ['Preview', 'preview', 'Keep Generate preview checked. The silhouette stays until you install the mod.'],
      ['Loadouts', 'card', 'Choose Install and save loadout. Open Loadouts to see the picture when it’s ready.'],
      ['Missing images', 'generate', 'For older loadouts, click Generate all previews. Some mods, including sounds, have no picture.'],
    ] },
  smart: { title: 'Smart loadouts', icon: Layers,
    steps: [
      ['New', 'menu', 'Open Loadouts, click New, then choose Smart loadouts. Only mods outside existing loadouts appear here.'],
      ['Pick groups', 'pick', 'Each group becomes one loadout. Untick any groups you want to leave in Library.'],
      ['Create', 'create', 'Keep Generate previews checked if you want pictures, then click Create. Switch each group on or off in Loadouts.'],
    ] },
  updater: { title: 'Mod Updater', icon: CircleArrowUp,
    steps: [
      ['Update', 'select', 'After a game patch, Loadouts tells you when mods need an update. Click Update. If the game is open, it starts once you close it.'],
      ['Wait', 'update', 'Keep using the app while your mods update. A green check means they’re ready to play.'],
      ['If one fails', 'report', 'It is left as it is. Click See which, then get a new version from the mod author.'],
    ] },
  ko: { title: 'KO Editor', icon: Crosshair,
    steps: [
      ['Hero', 'hero', 'Search for a hero on the left. Select their name and wait for the KO graphic to load.'],
      ['Colors', 'color', 'Drag All colors to change the entire graphic, or edit one color at a time.'],
      ['Preview', 'scene', 'Switch from Grid to Scene to see the colors against a game background. Name your mod and click Install when you’re happy with it.'],
    ] },
  sounds: { title: 'Sound Editor', icon: FileMusic,
    steps: [
      ['Search', 'sound', 'Search for a sound, like Bodyshot hit. Click the play button to hear the original.'],
      ['Replace', 'upload', 'Click Swap sound to upload your own audio file or pick a built-in sound. Click Adjust to trim your file or change its volume.'],
      ['Listen', 'listen', 'Play your replacement to check it. Name the mod and click Install to save all your sound changes.'],
    ] },
} as const
type Topic = keyof typeof guides

type GuideContext = { hasMods?: boolean }
const topicOf = (event: Event): Topic => event instanceof CustomEvent && Object.keys(guides).includes(event.detail) ? event.detail : 'install'

const topics = (Object.keys(guides) as Topic[]).map(value => {
  const { title, icon: Icon } = guides[value]
  return { value, label: title, glyph: <Icon size={16} /> }
})

const headings: Record<Topic, string> = {
  install: 'From download to loadout',
  preview: 'Get a preview for your mod',
  smart: 'Build loadouts from your library',
  updater: 'Update a mod',
  ko: 'Design a KO graphic',
  sounds: 'Change an in-game sound',
}

function Demo({ topic, hasMods, large, enlarge }: GuideContext & { topic: Topic; large: number | null; enlarge: (step: number | null) => void }) {
  const { steps } = guides[topic]
  const closeUp = useRef<HTMLButtonElement>(null)
  const opener = useRef<HTMLButtonElement | null>(null)
  useEffect(() => {
    if (large !== null) closeUp.current?.focus()
    else opener.current?.focus()
  }, [large])
  const start = hasMods === false && topic === 'updater' ? 'Install a mod first. Mod Updater can repair certain effects and materials after a game update.'
    : hasMods === false && topic === 'smart' ? 'Install mods first. Only mods outside a loadout can be grouped here.'
    : hasMods === false && topic === 'preview' ? 'Start by installing a skin. Leave Generate preview on to see it in Loadouts.'
    : hasMods && topic === 'install' ? 'To add another mod, drop the downloaded archive into the app. You can leave it zipped.'
    : undefined
  return <section className="guide-demo">
    <h3>{headings[topic]}</h3>
    <ol>
      {steps.map(([name, image, instruction], i) =>
        <li key={image} className={large === i ? 'guide-zoomed' : undefined} hidden={large !== null && large !== i}>
          <button className="guide-stage" ref={large === i ? closeUp : undefined}
            aria-label={large === i ? 'Back to guide' : `Enlarge screenshot for ${name}`}
            onClick={e => {
              if (large === null) opener.current = e.currentTarget
              enlarge(large === null ? i : null)
            }}>
            <img src={new URL(`./guides/${image}.webp`, import.meta.url).href} alt={name} />
            {large === i ? <span>Back to guide</span> : <Maximize2 size={16} />}
          </button>
          <h4><span>{i + 1}</span>{name}</h4>
          <p>{i === 0 && start ? start : instruction}</p>
        </li>)}
    </ol>
  </section>
}

/** `asked`: the event that opened it first. */
export default function Guides({ asked, ...context }: GuideContext & { asked: Event }) {
  const [large, enlarge] = useState<number | null>(null)
  const [open, show] = useState(true)
  const [topic, choose] = useState<Topic>(() => topicOf(asked))
  const close = () => show(false)
  const focus = useDialogFocus(open, close)
  useEffect(() => {
    const launch = (event: Event) => {
      choose(topicOf(event))
      enlarge(null)
      show(true)
    }
    window.addEventListener('repakxtra-guides', launch)
    return () => window.removeEventListener('repakxtra-guides', launch)
  }, [])
  if (!open) return null
  return <div className="modal-overlay" onClick={close}>
    <div className="modal-content guide-dialog" role="dialog" aria-modal="true" aria-labelledby="guide-heading" tabIndex={-1} ref={focus.ref} onKeyDown={e => {
      if (large !== null && e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); enlarge(null); return }
      focus.onKeyDown(e)
    }} onClick={e => e.stopPropagation()}>
      <button className="modal-close" onClick={close} title="Close Guides" aria-label="Close Guides">×</button>
      <div className="modal-body guide-body">
        <div className="modal-header guide-head">
          <h2 id="guide-heading">Guides</h2>
          <CustomDropdown ariaLabel="Guide topic" options={topics} value={topic} onChange={id => { enlarge(null); choose(id as Topic) }} />
        </div>
        <Demo key={topic} topic={topic} large={large} enlarge={enlarge} {...context} />
      </div>
    </div>
  </div>
}
