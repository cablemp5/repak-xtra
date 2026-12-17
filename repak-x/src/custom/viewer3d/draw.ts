import { invoke } from '@tauri-apps/api/core'
import { encodeClip } from '../ko/encodeClip'
import { createViewer, disposePosterRenderer, preparePosterRenderer } from './scene'
import type { Crop } from './studio'

export { disposePosterRenderer, preparePosterRenderer }

// a layer repeats after a whole number of tiles or flipbooks, so search multiples of the slowest one (float32 slack)
export function effectPeriod(rates: Set<number>) {
  const speeds = [...rates].map(Math.abs).filter(r => Number.isFinite(r) && r > 1e-6)
  if (!speeds.length) return 0
  const slow = Math.min(...speeds)
  let best = 1 / slow, error = Infinity
  for (let n = 1; n <= Math.max(1, Math.floor(120 * slow + 1e-5)); n++) {
    const seconds = n / slow
    const gap = Math.max(...speeds.map(r => Math.abs(r * seconds - Math.round(r * seconds))))
    if (gap < error) { error = gap; best = seconds }
    if (gap < 1e-4) break
  }
  return best
}

const yieldNow = () => new Promise<void>(resolve => {
  const c = new MessageChannel()
  c.port1.onmessage = () => resolve()
  c.port2.postMessage(0)
})

const canvasPngBytes = (canvas: HTMLCanvasElement) => new Promise<Uint8Array<ArrayBuffer>>((resolve, reject) => {
  canvas.toBlob(blob => {
    if (!blob) { reject(new Error('Failed to encode preview PNG')); return }
    void blob.arrayBuffer().then(buf => resolve(new Uint8Array(buf)), reject)
  }, 'image/png')
})

const BOOST = 'contrast(1.05) saturate(1.1)'
const BLANK_W = 32, BLANK_H = 45
let blankCheckCtx: OffscreenCanvasRenderingContext2D | CanvasRenderingContext2D | null | undefined

function getBlankCheckCtx() {
  if (blankCheckCtx !== undefined) return blankCheckCtx
  if (typeof OffscreenCanvas !== 'undefined') {
    blankCheckCtx = new OffscreenCanvas(BLANK_W, BLANK_H).getContext('2d', { willReadFrequently: true })
  } else {
    const c = document.createElement('canvas')
    c.width = BLANK_W
    c.height = BLANK_H
    blankCheckCtx = c.getContext('2d', { willReadFrequently: true })
  }
  return blankCheckCtx
}

function hasVisibleAlpha(data: Uint8ClampedArray, threshold: number) {
  for (let i = 3; i < data.length; i += 4) if (data[i]! > threshold) return true
  return false
}

function isBlankPoster(canvas: HTMLCanvasElement, ctx: CanvasRenderingContext2D) {
  const probe = getBlankCheckCtx()
  if (probe) {
    probe.clearRect(0, 0, BLANK_W, BLANK_H)
    probe.drawImage(canvas, 0, 0, BLANK_W, BLANK_H)
    if (hasVisibleAlpha(probe.getImageData(0, 0, BLANK_W, BLANK_H).data, 8)) return false
  }
  return !hasVisibleAlpha(ctx.getImageData(0, 0, canvas.width, canvas.height).data, 32)
}

let posterQueue: Promise<unknown> = Promise.resolve()

/** Draw offscreen at twice the saved resolution. Read the canvas in the same frame it was rendered. */
export function drawPoster(key: string, rim: boolean, send: (batch: unknown) => Promise<void>, saving?: (png: Uint8Array<ArrayBuffer>) => void) {
  const run = posterQueue.catch(() => undefined).then(() => drawPosterSerial(key, rim, send, saving))
  posterQueue = run
  return run
}

async function drawPosterSerial(key: string, rim: boolean, send: (batch: unknown) => Promise<void>, saving?: (png: Uint8Array<ArrayBuffer>) => void) {
  const canvas = document.createElement('canvas')
  canvas.width = 640
  canvas.height = 905
  const ctx = canvas.getContext('2d', { willReadFrequently: true })
  let camera: Crop | undefined
  const profile = typeof localStorage !== 'undefined' && localStorage.getItem('repakxtra.profile') === '1'
  const tStart = profile ? performance.now() : 0
  if (!ctx) throw new Error('Preview canvas unavailable')
  const viewer = await createViewer(null, key, true, undefined, undefined, {
    rim, pooled: true, poster: (frame, crop) => {
      camera = crop
      ctx.imageSmoothingQuality = 'high'
      ctx.drawImage(frame, 0, 0, canvas.width, canvas.height)
    },
  })
  const tLoaded = profile ? performance.now() : 0
  if (profile) console.debug(`[profile] drawPoster load+render=${(tLoaded - tStart).toFixed(1)}ms key=${key}`)
  try {
    if (isBlankPoster(canvas, ctx)) throw new Error('The graphics device returned a blank preview')
    const drawKey = key.startsWith('draw:') ? key.slice(5) : ''
    let savedPoster = false
    let image: string | undefined
    if (/^draw-[a-f0-9]{32}$/.test(drawKey)) {
      const posterBytes = await canvasPngBytes(canvas)
      saving?.(posterBytes)
      await invoke('save_preview_draw_bytes', posterBytes, { headers: { key: drawKey, name: 'poster.png' } })
      savedPoster = true
    } else {
      image = canvas.toDataURL('image/png').split(',')[1]
    }
    const seconds = viewer.rates && effectPeriod(viewer.rates)
    if (!viewer.effectFrame || !seconds) return savedPoster ? { camera, savedPoster } : { image, camera }
    const count = Math.max(2, Math.round(seconds * 60))
    if (count > 7200) throw new Error('Material cycle exceeds the two-minute recording limit')
    // the saved still can show now: the generator publishes it while the effects record
    if (savedPoster) await send({ still: true })
    viewer.pause(true)
    const tFx = profile ? performance.now() : 0
    if (savedPoster && typeof VideoEncoder !== 'undefined') {
      const fxW = 384, fxH = 544
      canvas.width = fxW
      canvas.height = fxH
      ctx.imageSmoothingQuality = 'high'
      const effectFrame = viewer.effectFrame
      let clip: Blob | null = null
      ctx.filter = BOOST
      try {
        clip = await encodeClip(ctx, { w: fxW, h: fxH }, seconds, t => {
          ctx.clearRect(0, 0, fxW, fxH)
          ctx.drawImage(effectFrame(t, fxW, fxH), 0, 0, fxW, fxH)
        }, false).catch(() => null)
      } finally {
        ctx.filter = 'none'
      }
      if (clip && clip.size > 0) {
        const webmBytes = new Uint8Array(await clip.arrayBuffer())
        await invoke('save_preview_draw_bytes', webmBytes, { headers: { key: drawKey, name: 'effects.webm' } })
        if (profile) console.debug(`[profile] drawPoster effects-webm(${count})=${(performance.now() - tFx).toFixed(1)}ms size=${webmBytes.byteLength} key=${key}`)
        return { camera, savedPoster, hasEffects: true }
      }
    }
    canvas.width = 384
    canvas.height = 543
    ctx.imageSmoothingQuality = 'high'
    const frames: string[] = []
    for (let i = 0; i < count; i++) {
      ctx.clearRect(0, 0, canvas.width, canvas.height)
      ctx.drawImage(viewer.effectFrame(i * seconds / count, canvas.width, canvas.height), 0, 0, canvas.width, canvas.height)
      const frame = canvas.toDataURL('image/webp', .94).split(',')[1]
      if (!frame) throw new Error('Missing effect frame')
      frames.push(frame)
      if (frames.length === 12 || i + 1 === count) {
        await send([count, i + 1 - frames.length, ...frames])
        frames.length = 0
      }
      if (i % 3 === 2) await yieldNow()
    }
    if (profile) console.debug(`[profile] drawPoster effects-webp(${count})=${(performance.now() - tFx).toFixed(1)}ms key=${key}`)
    return savedPoster ? { camera, savedPoster, count } : { image, camera, count }
  } finally { viewer.dispose() }
}
