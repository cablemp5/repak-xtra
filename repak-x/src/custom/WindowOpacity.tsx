// repakxtra: Settings > Window opacity (step buttons) and its hotkeys: every window follows the value at once
import { useEffect, useState } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { Layers } from 'lucide-react'
import { isTyping } from './hotkeys'
import { cue } from './sounds'
import { APP_NAME } from './edition'

export const MIN_OPACITY = 50

/** next opacity for a hotkey, or null when the key is not one; `back` is the see-through value Ctrl+Shift+O returns to */
export const opacityKey = (key: string, now: number, back: number) =>
  key === 'ArrowUp' ? Math.min(100, now + 5)
    : key === 'ArrowDown' ? Math.max(MIN_OPACITY, now - 5)
      : key.toLowerCase() === 'o' ? (now < 100 ? 100 : back)
        : null
if (import.meta.env.DEV) {
  console.assert(opacityKey('ArrowUp', 100, 80) === 100 && opacityKey('ArrowDown', 50, 80) === 50 && opacityKey('ArrowDown', 75, 80) === 70, 'steps of 5 stay within 50 to 100')
  console.assert(opacityKey('O', 70, 70) === 100 && opacityKey('o', 100, 70) === 70 && opacityKey('a', 70, 70) === null, 'O flips between solid and the last see-through value')
}

// a focused slider, switch, or button has no text to select, so the keys still work there
const NOT_TEXT = /^(range|checkbox|radio|button|submit|reset|color|file|image)$/
const inText = (t: EventTarget | null) => isTyping(t) && !(t instanceof HTMLInputElement && NOT_TEXT.test(t.type))

/** The one place the opacity lives while the app runs: the hotkeys and the Settings buttons both go through it, so their saves
 *  run one at a time and the last one written is always the newest. App registers `save` through useOpacityKeys. */
const ctl = {
  now: 100, back: 80, pending: false, saving: 0, chain: Promise.resolve() as Promise<unknown>,
  save: null as null | ((percent: number) => Promise<void>), subs: new Set<() => void>(), idle: new Set<() => void>(),
}
const notify = () => ctl.subs.forEach(f => f())
const enqueueSave = () => {
  ctl.saving++
  ctl.chain = ctl.chain.then(() => ctl.save?.(ctl.now)).catch(() => {}).finally(() => { ctl.saving--; notify(); if (!ctl.saving) ctl.idle.forEach(f => f()) })
}
const setNow = (percent: number) => {
  ctl.now = percent
  if (percent < 100) ctl.back = percent
  void invoke('xtra_window_opacity', { percent }).catch(() => {})
  notify()
}

/** Ctrl+Shift+Up, Down, and O work over any dialog: the window follows each press and the value saves on key up */
export function useOpacityKeys(value: number, save: (percent: number) => Promise<void>) {
  ctl.save = save
  const [, tick] = useState(0)
  useEffect(() => {
    const f = () => tick(n => n + 1) // the last save finished: re-read the saved value below
    ctl.idle.add(f)
    return () => { ctl.idle.delete(f) }
  }, [])
  useEffect(() => {
    if (ctl.pending || ctl.saving) return
    ctl.now = value // Reset to defaults or a restore changes it from outside
    if (value < 100) ctl.back = value
  })
  useEffect(() => {
    const down = (e: KeyboardEvent) => {
      if (!e.ctrlKey || !e.shiftKey || e.altKey || e.metaKey || e.isComposing || inText(e.target)) return
      const next = opacityKey(e.key, ctl.now, ctl.back)
      if (next === null) return
      e.preventDefault()
      e.stopImmediatePropagation() // menus add their own window arrow-key listeners when they open
      if (next === ctl.now || (e.repeat && e.key.toLowerCase() === 'o')) return // a held O flips once
      ctl.pending = true
      cue('select')
      setNow(next)
    }
    const flush = () => {
      if (!ctl.pending) return
      ctl.pending = false
      enqueueSave()
    }
    window.addEventListener('keydown', down, true)
    window.addEventListener('keyup', flush, true)
    window.addEventListener('blur', flush) // a key held while the window loses focus never sends its key up
    return () => { window.removeEventListener('keydown', down, true); window.removeEventListener('keyup', flush, true); window.removeEventListener('blur', flush) }
  }, [])
}

const STEPS = Array.from({ length: (100 - MIN_OPACITY) / 5 + 1 }, (_, i) => MIN_OPACITY + i * 5)

/** `value` is the saved percent. While a save is running the section shows the last pick, so a slower earlier save never flashes back */
export function WindowOpacitySection({ value }: { value: number }) {
  const [, tick] = useState(0)
  useEffect(() => {
    const f = () => tick(n => n + 1)
    ctl.subs.add(f)
    return () => { ctl.subs.delete(f) }
  }, [])
  const shown = ctl.pending || ctl.saving ? ctl.now : value
  const pick = (percent: number) => {
    if (percent === shown) return
    setNow(percent)
    enqueueSave()
  }
  return (
    <div className="setting-section">
      <h3 className="setting-icon-label"><Layers size={18} aria-hidden="true" />Window opacity</h3>
      <div className="setting-group">
        <div className="setting-item">
          <div className="mod-state-filter ui-scale opacity-steps" role="group" aria-label="Window opacity">
            {STEPS.map(p => (
              <button key={p} type="button" aria-pressed={shown === p} onClick={() => pick(p)}>{p === 100 ? 'Solid' : `${p}%`}</button>
            ))}
          </div>
          <p className="setting-subtext">Makes every {APP_NAME} window see-through, so what is behind it shows. Solid is 100%.</p>
        </div>
      </div>
    </div>
  )
}
