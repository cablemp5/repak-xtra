import { encodeClip } from '../ko/encodeClip'
import type { Recording } from './danceCache'
import { createViewer } from './scene'
import { recordOffline, waitForScroll } from './offlineDance'

export async function recordDance(key: string, w: number, active: () => boolean): Promise<Recording | null> {
  if (!active() || !globalThis.VideoEncoder || !globalThis.VideoFrame) return null
  const h = 2 * Math.round(w * 905 / 1280)
  await waitForScroll(active)
  if (!active()) return null
  if ('OffscreenCanvas' in globalThis && 'gpu' in navigator) {
    const result = await recordOffline(key, w, h, active).catch(() => null)
    if (result || !active()) return result
  }
  const canvas = document.createElement('canvas')
  canvas.width = w
  canvas.height = h
  const ctx = canvas.getContext('2d', { willReadFrequently: true })
  if (!ctx) return null
  const host = document.createElement('div')
  host.style.cssText = `position:fixed;left:-2000px;top:0;width:${w}px;height:${h}px;pointer-events:none`
  document.body.append(host)
  try {
    const view = await createViewer(host, key, true, active, undefined, { scale: 1, poster: () => {} })
    try {
      view.pause(true)
      const { dance, paint } = view
      if (!dance || !paint) return null
      const { intro, loop } = dance
      let last = 0
      const part = (start: number, length: number) => encodeClip(ctx, { w, h }, length, t => {
        if (!active()) throw new Error('Recording cancelled')
        ctx.clearRect(0, 0, w, h)
        ctx.drawImage(paint(start + t - last), 0, 0, w, h)
        last = start + t
      }, true, () => waitForScroll(active))
      const lead = intro ? await part(0, intro) : undefined
      if (lead === null) return null
      const body = await part(intro, loop)
      return body && active() ? { intro, loop, lead, body } : null
    } finally { view.dispose() }
  } finally { host.remove() }
}
