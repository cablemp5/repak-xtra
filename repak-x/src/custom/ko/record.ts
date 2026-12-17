// repakxtra: a KO prompt's Library clip as WebM: video, not an animated image, so cards start it on the shared beat (KO_BEAT)
import { type Scene, drawClear, duration, frameFor, frameKey } from './render'
import { encodeClip } from './encodeClip'

const FPS = 60

/** one play at full speed, then a rest; falls back to a realtime recorder, and null when this WebView can do neither */
export async function recordClip(scene: Scene, size: { w: number; h: number }, kills: number, colors: Map<string, string>): Promise<Blob | null> {
  const c = document.createElement('canvas'); c.width = size.w; c.height = size.h // even sizes for the encoder
  c.style.cssText = 'position:fixed;left:-10000px;top:0;pointer-events:none' // a stream is only drawn from a canvas in the page
  document.body.appendChild(c)
  // with alpha: the video keeps it, so the card shows its own background behind the prompt
  const ctx = c.getContext('2d', { willReadFrequently: true })! // every frame is read back for the encoder
  const frame = frameFor(scene.core, size), length = duration(scene) + 0.5
  let drawn = '', pixels: Uint8ClampedArray | undefined
  const read = (t: number) => {
    const key = frameKey(scene, t)
    if (key !== drawn || !pixels) { pixels = drawClear(ctx, scene, t, size, { kills, colors, frame }, true); drawn = key }
    return pixels
  }
  try {
    const clip = await encodeClip(ctx, size, length, read)
    if (clip) { c.remove(); return clip }
  } catch (e) { console.warn('KO clip: the frame-by-frame encoder failed, recording in real time instead:', e) }
  drawn = '' // the encoder's frames may never have reached the canvas
  const paint = (t: number) => {
    const key = frameKey(scene, t)
    if (key === drawn) return // the canvas still holds exactly this frame
    drawClear(ctx, scene, t, size, { kills, colors, frame })
    drawn = key
  }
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
