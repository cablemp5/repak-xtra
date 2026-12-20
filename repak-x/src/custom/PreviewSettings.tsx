import Checkbox from '../components/ui/Checkbox'
import { setPref, useUiPref } from './uiPrefs'
import { PreviewSelector } from './PreviewEngine'

function Choice({ pref, label }: { pref: string; label: string }) {
  const on = useUiPref(pref)
  return <Checkbox checked={on} onChange={next => setPref(pref, next)}><span>{label}</span></Checkbox>
}

export function CardAppearance() {
  return <div className="setting-section" data-search="clean mode">
    <h3>Card appearance</h3>
    <div className="setting-group">
      <div className="setting-item">
        <p className="setting-hint">Show names over the artwork. Press N on a page to switch styles.</p>
        <Choice pref="clean-loadouts" label="Loadouts" />
      </div>
    </div>
  </div>
}

export function PreviewSettings() {
  return <div className="setting-section">
    <h3>Previews</h3>
    <div className="setting-group">
      <div className="setting-item">
        <Choice pref="automatic-previews" label="Generate previews for new loadouts automatically" />
      </div>
      <PreviewSelector />
    </div>
  </div>
}
