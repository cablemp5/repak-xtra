// repakxtra: a KO prompt's Library clip as WebM: video, not an animated image, so cards start it on the shared beat (KO_BEAT)
import { type Scene, drawClear, duration, frameFor, frameKey } from './render'
import { encodeClip } from './encodeClip'
import type { Asset } from './model'
import type { ClipInit } from './clipWorker'

const FPS = 60

type Pool = { draw: (t: number) => Promise<Uint8ClampedArray>; end: () => void }
/** Workers that draw the frames side by side, or null when this WebView cannot (no OffscreenCanvas, a worker or its font failing) */
export async function workers(scene: Scene, asset: Asset, size: { w: number; h: number }, kills: number, colors: Map<string, string>): Promise<Pool | null> {
  if (typeof Worker === 'undefined' || typeof OffscreenCanvas === 'undefined') return null
  const all: Worker[] = []
  const end = () => all.forEach(w => w.terminate())
  try {
    const init: ClipInit = { asset, materials: [...scene.materials], images: [...scene.images] as [string, ImageBitmap][], size, kills, colors: [...colors] }
    const n = Math.max(2, Math.min(4, (navigator.hardwareConcurrency || 4) - 1))
    const ready = await Promise.all(Array.from({ length: n }, () => new Promise<Worker>((ok, no) => {
      const w = new Worker(new URL('./clipWorker.ts', import.meta.url), { type: 'module' })
      all.push(w)
      w.onmessage = e => (e.data.ready ? ok(w) : no(new Error(e.data.error)))
      w.onerror = e => no(new Error(e.message || 'The KO clip worker did not start.'))
      w.postMessage({ init })
    })))
    const idle = [...ready], waiting: (() => void)[] = [], pending = new Map<number, [(d: Uint8ClampedArray) => void, (e: Error) => void]>()
    let next = 0
    for (const w of ready) {
      w.onmessage = e => {
        const p = pending.get(e.data.id)
        pending.delete(e.data.id); idle.push(w); waiting.shift()?.()
        if (e.data.error) p?.[1](new Error(e.data.error)); else p?.[0](e.data.data)
      }
      w.onerror = e => { const err = new Error(e.message || 'A KO clip worker failed.'); pending.forEach(p => p[1](err)); pending.clear() }
    }
    const draw = async (t: number) => {
      while (!idle.length) await new Promise<void>(r => waiting.push(r))
      const w = idle.shift()!, id = ++next
      return new Promise<Uint8ClampedArray>((ok, no) => { pending.set(id, [ok, no]); w.postMessage({ id, t }) })
    }
    return { draw, end }
  } catch (e) {
    console.warn('KO clip: no drawing workers, the page draws it:', e)
    end()
    return null
  }
}

/** one play at full speed, then a rest; falls back to a realtime recorder, and null when this WebView can do neither.
 * With the widget's asset the frames are drawn by workers, the page drawing them when those cannot. */
export async function recordClip(scene: Scene, size: { w: number; h: number }, kills: number, colors: Map<string, string>, asset?: Asset): Promise<Blob | null> {
  const pool = asset ? await workers(scene, asset, size, kills, colors) : null
  if (pool) {
    try {
      let key = '', last: Promise<Uint8ClampedArray> | null = null
      // a frame like the one before is the same pixels: drawn once, as the page's paint skips it below
      const length = duration(scene) + 0.5
      const clip = await encodeClip(null, size, length, at => {
        const t = Math.min(at, length), k = frameKey(scene, t)
        if (k !== key || !last) { key = k; last = pool.draw(t) }
        return last
      })
      if (clip) return clip
    } catch (e) { console.warn('KO clip: the drawing workers failed, the page draws it:', e) } finally { pool.end() }
  }
  const c = document.createElement('canvas'); c.width = size.w; c.height = size.h // even sizes for the encoder
  c.style.cssText = 'position:fixed;left:-10000px;top:0;pointer-events:none' // a stream is only drawn from a canvas in the page
  document.body.appendChild(c)
  // with alpha: the video keeps it, so the card shows its own background behind the prompt
  const ctx = c.getContext('2d', { willReadFrequently: true })! // every frame is read back for the encoder
  const frame = frameFor(scene.core, size), length = duration(scene) + 0.5
  let drawn = ''
  const paint = (t: number) => {
    const key = frameKey(scene, t)
    if (key === drawn) return // the canvas still holds exactly this frame
    drawClear(ctx, scene, t, size, { kills, colors, frame })
    drawn = key
  }
  try {
    const clip = await encodeClip(ctx, size, length, paint)
    if (clip) { c.remove(); return clip }
  } catch (e) { console.warn('KO clip: the frame-by-frame encoder failed, recording in real time instead:', e) }
  const type = typeof MediaRecorder === 'undefined' ? undefined : ['video/webm;codecs=vp9', 'video/webm;codecs=vp8', 'video/webm'].find(t => MediaRecorder.isTypeSupported(t))
  if (!type) { c.remove(); return null }
  const stream = c.captureStream(60)
  let raf = 0, timer = 0
  try {
    paint(0)
    const rec = new MediaRecorder(stream, { mimeType: type, videoBitsPerSecond: 4_000_000 })
    const parts: Blob[] = []
    rec.ondataavailable = e => { if (e.data.size) parts.push(e.data) }
    await new Promise<void>((resolve, reject) => {
      rec.onstop = () => resolve()
      rec.onerror = () => reject(new Error('The KO preview could not be recorded.'))
      rec.start()
      const start = performance.now()
      // Paint on the display clock. A background timer still finishes a minimized window's recording.
      const tick = () => {
        cancelAnimationFrame(raf); clearTimeout(timer)
        if (rec.state !== 'recording') return
        const t = (performance.now() - start) / 1000
        try { paint(Math.min(t, length)) } catch (e) { rec.stop(); reject(e); return }
        if (t >= length) { rec.stop(); return }
        raf = requestAnimationFrame(tick)
        timer = window.setTimeout(tick, 100)
      }
      raf = requestAnimationFrame(tick)
      timer = window.setTimeout(tick, 100)
    })
    const blob = new Blob(parts, { type: 'video/webm' })
    return blob.size > 1000 ? blob : null
  } finally {
    cancelAnimationFrame(raf); clearTimeout(timer)
    stream.getTracks().forEach(t => t.stop())
    c.remove()
  }
}
