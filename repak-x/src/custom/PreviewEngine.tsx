import { useEffect, useRef, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { Info } from 'lucide-react'
import { SiBlender } from 'react-icons/si'
import { ThreeLogo } from './icons/ThreeLogo'
import { checkPc, type KitStatus } from './previewKit'
import { previewChoice, setPref, usePreviewChoice } from './uiPrefs'

const openBlender = () => window.dispatchEvent(new CustomEvent('repakxtra-open-setup', { detail: 'blender' }))
const installed = (kit: KitStatus | null) => Boolean(kit?.version && kit.blender)
const select = (blender: boolean) => setPref('blender-previews', blender)

export function BlenderLink({ selected }: { selected: boolean }) {
  return <button type="button" className="su-link" onClick={openBlender}>{selected ? 'Manage Blender' : 'Set up Blender'}</button>
}

// A check can finish after the user closed Settings or picked a different renderer.
export function useBlenderCheck(onDone?: () => void, onPass?: () => void) {
  const [checking, setChecking] = useState(false)
  const [error, setError] = useState('')
  const request = useRef(0)
  useEffect(() => () => { request.current++ }, [])
  const choose = async () => {
    const mine = ++request.current, before = previewChoice()
    setChecking(true)
    setError('')
    try {
      const kit = await invoke<KitStatus>('preview_kit_status')
      if (mine !== request.current || before !== previewChoice()) return
      if (!installed(kit)) {
        if (onDone) setError('Blender or the preview kit is missing. Reopen setup to check both.')
        else openBlender()
        return
      }
      const result = await checkPc()
      if (mine !== request.current || before !== previewChoice()) return
      if (result?.ok) { select(true); onPass?.(); onDone?.() }
      else setError(result?.problems[0] || 'Blender did not finish its check.')
    } catch (e) {
      if (mine === request.current) setError(String(e))
    } finally {
      if (mine === request.current) setChecking(false)
    }
  }
  return { checking, error, choose, clearError: () => setError('') }
}

export function PreviewWarning({ children }: { children: React.ReactNode }) {
  return <p role="alert" className="setting-warn">
    <Info size={16} aria-hidden="true" /><span style={{ minWidth: 0, overflowWrap: 'anywhere' }}>{children}</span>
  </p>
}

export function PreviewNotice() {
  const choice = usePreviewChoice()
  const { checking, error, choose } = useBlenderCheck()
  if (choice !== 'auto') return null
  return <div className="beta-note preview-change">
    <Info size={20} aria-hidden="true" />
    <div>
      <strong>We switched you to Three.js for faster, more accurate previews on supported skins.</strong>
      <div>Your loadouts are unchanged, and each Blender preview stays visible until you generate a Three.js version.</div>
      {error && <PreviewWarning>{error} <BlenderLink selected /></PreviewWarning>}
      <div className="su-actions">
        <button type="button" className="btn-primary su-main" onClick={() => select(false)}>Got it</button>
        <button type="button" className="su-link" disabled={checking} onClick={choose}>{checking ? 'Checking Blender…' : 'Switch back to Blender'}</button>
      </div>
    </div>
  </div>
}

export function RendererOptions({ blender, checking, ready, choose, onThree }: {
  blender: boolean; checking: boolean; ready: boolean; choose: () => void; onThree?: () => void
}) {
  return (
    <div className="segmented-control" role="group" aria-label="Preview renderer">
      <button type="button" className={`segment-btn${!blender ? ' active' : ''}`} aria-pressed={!blender}
        disabled={checking} onClick={() => { onThree?.(); select(false) }}>
        <ThreeLogo /> Three.js (recommended)
      </button>
      <button type="button" className={`segment-btn${blender ? ' active' : ''}`} aria-pressed={blender}
        disabled={checking} onClick={blender && ready ? undefined : choose}>
        <SiBlender aria-hidden="true" size={16} /> Blender
      </button>
    </div>
  )
}

export function PreviewSelector() {
  const blender = usePreviewChoice() === '1'
  const { checking, error, choose, clearError } = useBlenderCheck()
  const [kit, setKit] = useState<KitStatus | null>()
  useEffect(() => {
    let request = 0
    const refresh = () => {
      const mine = ++request
      invoke<KitStatus>('preview_kit_status').then(value => {
        if (request === mine) setKit(value)
      }).catch(() => { if (request === mine) setKit(null) })
    }
    refresh()
    window.addEventListener('preview-kit-changed', refresh)
    window.addEventListener('focus', refresh)
    return () => {
      request++
      window.removeEventListener('preview-kit-changed', refresh)
      window.removeEventListener('focus', refresh)
    }
  }, [])
  const ready = installed(kit ?? null)
  return <div className="setting-item preview-choice">
    <h4>Preview renderer</h4>
    <p className="setting-hint">Choose which previews to create and show first. Both versions are kept.</p>
    <div className="segmented-control" role="group" aria-label="Preview renderer" style={{ maxWidth: '520px' }}>
      <button type="button" className={`segment-btn${!blender ? ' active' : ''}`} aria-pressed={!blender}
        disabled={checking} onClick={() => { clearError(); select(false) }}>
        <ThreeLogo /> Three.js
      </button>
      <button type="button" className={`segment-btn${blender ? ' active' : ''}`} aria-pressed={blender}
        disabled={checking} onClick={blender && ready ? undefined : choose}>
        <SiBlender aria-hidden="true" size={16} /> Blender
      </button>
    </div>
    <p className="setting-subtext" role="status">
      {checking || kit === undefined ? 'Checking Blender…' : <>
        {kit === null ? 'Couldn’t check Blender.' : ready ? 'Blender and the preview kit are installed.'
          : kit.blender ? 'Blender detected. The preview kit is missing.'
          : kit.version ? 'Preview kit detected. Blender is missing.' : 'Three.js is built in.'}
        {' '}<BlenderLink selected={ready} />
      </>}
    </p>
    {error && <p role="alert" className="setting-warn">{error}</p>}
  </div>
}
