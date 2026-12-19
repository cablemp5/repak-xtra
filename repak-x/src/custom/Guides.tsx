import { useEffect, useState } from 'react'
import { Check, CircleHelp, FileArchive, FileMusic, Image, Layers, MousePointer2, Play, RefreshCw, RotateCcw, Crosshair, X } from 'lucide-react'
import { useDialogFocus } from './dialogFocus'
import example from './covers/welcome/esu-black.webp'
import './guides.css'

const guides = {
  install: { title: 'Install a mod', icon: FileArchive, hint: 'Drop the download anywhere in the app. You can leave it zipped.',
    steps: ['Drop the file', 'Install', 'Loadouts'], text: 'Drop a .zip, .rar, .7z or .pak into the app. Review the files and click Install and save loadout. In Loadouts, turn it on and click Launch.' },
  preview: { title: 'See a preview', icon: Image, hint: 'Leave Generate preview on when you install a skin.',
    steps: ['Generate preview', 'Install', 'Loadouts'], text: 'Keep Generate preview checked. The install card stays a silhouette. Open Loadouts to see the finished image. Audio mods have no picture.' },
  smart: { title: 'Smart loadouts', icon: Layers, hint: 'Untick groups you don’t want. You can review the files in Advanced.',
    steps: ['Smart loadouts', 'Pick groups', 'Create'], text: 'In Loadouts, open New and choose Smart loadouts. Select the groups to keep, then click Create. Use the switch on a loadout to turn the whole group on or off.' },
  updater: { title: 'Mod Updater', icon: RefreshCw, hint: 'Pick the mods that need a fix after a game update. Start with one.',
    steps: ['Select a mod', 'Update', 'Review results'], text: 'Select a mod, run the update and check its report. If it can’t be fixed, look for a new version from the author.' },
  ko: { title: 'KO Editor', icon: Crosshair, hint: 'Choose a hero, then edit the KO prompt. Preview your changes before installing.',
    steps: ['Choose a hero', 'Edit prompt', 'Install'], text: 'Pick a hero on the left and customize their KO prompt. Check the result in the center, then install it as a mod.' },
  sounds: { title: 'Sound Editor', icon: FileMusic, hint: 'Drop an audio file on a sound slot. Listen before installing.',
    steps: ['Find a sound', 'Drop audio', 'Install'], text: 'Find the sound you want to replace. Drop in your audio, listen to it, then install the filled slots together as one mod.' },

}
type Topic = keyof typeof guides

function Scene({ topic, frame }: { topic: Topic; frame: number }) {
  const last = frame === 2
  const avatar = <img src={example} alt="" />
  const switchOn = <i className="guide-switch" />
  const tick = <Check size={15} />
  const filename = 'ESU Black.zip'
  if (topic === 'install' && !frame) return <div className="guide-drop"><FileArchive />{filename}<b>Drop mods here</b></div>
  if (topic === 'preview' || topic === 'install') return last
    ? <div className="guide-card">{avatar}<b>ESU Black {switchOn}</b></div>
    : <div className="guide-mini"><img src={example} className="guide-shadow" alt="" />
      <div><small>New loadout</small><b>ESU Black</b><span className="guide-tick">{tick} Generate preview</span></div>
      {frame === 1 && <span>Install and save loadout</span>}</div>
  if (topic === 'smart') return <div className="guide-group">
    {['ESU Black', 'Galactic Grape'].map((name, index) => <div key={name}>{last ? switchOn : <i>{frame && index ? null : tick}</i>}{name}</div>).slice(0, last ? 1 : 2)}
    <b>{last ? '1 loadout created' : frame ? 'Create 1 loadout' : '2 of 2 picked'}</b>
  </div>
  if (topic === 'sounds') return <div className="guide-group"><b>Victory</b>
    {frame ? <div><Play size={15} /> Victory.wav <i className="guide-wave" /></div> : <div className="guide-drop"><FileMusic />Drop audio here</div>}
    {last && <b>{tick} Ready to install</b>}</div>
  if (topic === 'ko') return <div className="guide-mini">{avatar}<div><small>Iron Fist</small><b>KO prompt</b></div>
    <span className={frame ? 'guide-ko' : ''}>{last ? 'Install' : 'KO'}</span></div>
  if (topic === 'updater') return <div className="guide-group"><div><i>{tick}</i>Arc Lightning VFX</div>
    <b>{!frame ? '1 mod selected' : last ? '1 mod updated' : 'Update'}</b></div>
  return null
}

function Demo({ topic }: { topic: Topic }) {
  const { steps, text } = guides[topic]
  const [frame, setFrame] = useState(0)
  const [play, setPlay] = useState(document.documentElement.dataset.motion !== 'off' && !matchMedia('(prefers-reduced-motion: reduce)').matches)
  useEffect(() => {
    if (!play) return
    // oxlint-disable-next-line no-restricted-globals -- hold each demo frame long enough to read it
    const timer = setTimeout(() => frame < 2 ? setFrame(frame + 1) : setPlay(false), 1550)
    return () => clearTimeout(timer)
  }, [play, frame])
  return (
    <div className="guide-demo">
      <div className="guide-stage" aria-hidden="true">
        <div className="guide-frame" key={frame}>
          <Scene topic={topic} frame={frame} />
          {play && frame < 2 && <MousePointer2 className="guide-cursor" />}
        </div>
      </div>
      <div className="guide-steps">
        {steps.map((step, i) => <button key={step} aria-pressed={i === frame} onClick={() => { setPlay(false); setFrame(i) }}>{step}</button>)}
        <button className="guide-replay" aria-label="Replay demo" title="Replay demo" onClick={() => { setFrame(0); setPlay(true) }}><RotateCcw size={15} /></button>
      </div>
      <p>{text}</p>
    </div>
  )
}

export function ToolHint({ topic }: { topic: Topic }) {
  const key = 'repakxtra.hint.' + topic
  const [visible, show] = useState(() => !localStorage.getItem(key))
  const [expanded, expand] = useState(false)
  useEffect(() => { if (visible) localStorage.setItem(key, '1') }, [visible, key])
  if (!visible) return null
  return <aside className="tool-hint">
    <div><CircleHelp size={16} /><span>{guides[topic].hint}</span>
      <button className="guide-more" aria-expanded={expanded} onClick={() => expand(!expanded)}>{expanded ? 'Hide demo' : 'Show me'}</button>
      <button title="Dismiss hint" aria-label="Dismiss hint" onClick={() => show(false)}><X size={15} /></button>
    </div>
    {expanded && <Demo topic={topic} />}
  </aside>
}

export function GuidesButton() {
  return <button className="btn-settings" title="Guides" aria-label="Guides" onClick={() => window.dispatchEvent(new Event('repakxtra-guides'))}><CircleHelp size={19} /></button>
}

export function Guides() {
  const [open, show] = useState(false)
  const [topic, choose] = useState<Topic>('install')
  const close = () => show(false)
  const focus = useDialogFocus(open, close)
  useEffect(() => {
    const launch = () => { choose('install'); show(true) }
    window.addEventListener('repakxtra-guides', launch)
    return () => window.removeEventListener('repakxtra-guides', launch)
  }, [])
  if (!open) return null
  return <div className="modal-overlay" onClick={close}>
    <div className="modal-content guide-dialog" role="dialog" aria-modal="true" aria-labelledby="guide-heading" tabIndex={-1} ref={focus.ref} onKeyDown={focus.onKeyDown} onClick={e => e.stopPropagation()}>
      <div className="modal-header"><h2 id="guide-heading">Guides</h2><button className="modal-close" onClick={close} title="Close Guides" aria-label="Close Guides">×</button></div>
      <div className="modal-body guide-body">
        <nav aria-label="Guides">{(Object.keys(guides) as Topic[]).map(id => {
          const { title, icon: Icon } = guides[id]
          return <button key={id} className="guide-topic" aria-current={topic === id ? 'page' : undefined} onClick={() => choose(id)}><Icon size={16} />{title}</button>
        })}</nav>
        <Demo key={topic} topic={topic} />
      </div>
    </div>
  </div>
}
