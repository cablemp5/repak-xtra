// repakxtra: rim light for preview renders (xtra_previews.rs), applied only to previews made after a change; also the 3D outline
import { useEffect, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import Checkbox from '../components/ui/Checkbox'
import { LOOK_SWITCHES, setViewerOutline, viewerOutlineOn } from './viewerOutline'
import { setPref, useUiPref } from './uiPrefs'
import { PreviewSelector } from './PreviewEngine'

export function PreviewRimSetting() {
  const [on, setOn] = useState(false)
  const cardsOver = useUiPref('clean-loadouts')
  const [changed, setChanged] = useState(false)
  const [outline, setOutline] = useState(viewerOutlineOn)
  useEffect(() => {
    invoke<boolean>('preview_rim_get').then(setOn).catch(() => undefined)
    const sync = (e: Event) => { setOn(Boolean((e as CustomEvent<boolean>).detail)); setChanged(false) }
    window.addEventListener('repakxtra-preview-rim-changed', sync)
    return () => window.removeEventListener('repakxtra-preview-rim-changed', sync)
  }, [])
  const change = (next: boolean) => {
    setOn(next)
    invoke('preview_rim_set', { on: next }).then(() => setChanged(true)).catch(() => setOn(!next))
  }
  return (
    <div className="setting-section">
      <h3>Previews</h3>
      <div className="setting-group">
        <PreviewSelector />
        <div className="setting-item">
          <Checkbox checked={on} onChange={change}><span>Rim lighting</span></Checkbox>
          <p className="setting-subtext">A bright edge light along the model's right side, like the in-game model viewer. It applies to previews made from now on.</p>
          {changed && <p className="setting-subtext" role="status">Saved. Regenerate your previews to see the change.</p>}
        </div>
        <div className="setting-item">
          <Checkbox checked={cardsOver} onChange={(next: boolean) => setPref('clean-loadouts', next)}><span>Clean mode on Loadouts</span></Checkbox>
          <p className="setting-subtext">Loadout cards put their names on a fade at the bottom of the picture instead of under it.</p>
        </div>
        {LOOK_SWITCHES && <div className="setting-item">
          <Checkbox checked={outline} onChange={(next: boolean) => { setOutline(next); setViewerOutline(next) }}><span>Outline in 3D</span></Checkbox>
          <p className="setting-subtext">A thin black line around the model in Rotate in 3D, like the in-game lobby.</p>
        </div>}
      </div>
    </div>
  )
}
