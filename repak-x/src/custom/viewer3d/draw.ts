import { invoke } from '@tauri-apps/api/core'
import { encodeClip, GLOW } from '../ko/encodeClip'
import { frameReader } from '../ko/straight'
import { createViewer, disposePosterRenderer, preparePosterRenderer } from './scene'
import type { Crop } from './studio'

export { disposePosterRenderer, preparePosterRenderer }

const LONGEST = 10, BLEND = 3.5

// layers that all repeat within ten seconds loop by themselves, the others could need minutes, so their end blends into the start
export function effectLoop(rates: Set<number>) {
  const speeds = [...rates].map(Math.abs).filter(r => Number.isFinite(r) && r > 1e-6)
  if (!speeds.length) return null
  const slow = Math.min(...speeds)
  for (let n = 1; n / slow <= LONGEST + 1e-4; n++) {
    const seconds = n / slow
    if (speeds.every(r => Math.abs(r * seconds - Math.round(r * seconds)) < 1e-4)) return { seconds, blend: 0 }
  }
  return { seconds: LONGEST, blend: BLEND }
}

/** How much of the picture one loop earlier is in the frame at `t`, 0 to 1 */
export function blendAt(t: number, loop: { seconds: number; blend: number }) {
  const k = loop.blend ? Math.min(1, Math.max(0, (t - loop.seconds + loop.blend) / loop.blend)) : 0
  return k * k * (3 - 2 * k)
}

if (import.meta.env.DEV) {
  const loop = (...r: number[]) => effectLoop(new Set(r))
  console.assert(loop() === null && loop(0) === null, 'nothing moves: no clip')
  console.assert(loop(.5, .25)?.seconds === 4 && loop(.5, .25)?.blend === 0, 'layers that line up loop by themselves')
  console.assert(loop(-.1, .2)?.seconds === 10 && loop(.1)?.blend === 0, 'ten seconds is still a whole loop')
  console.assert([loop(.01, .035, .1), loop(.05), loop(.3, .7)].every((l, i) => l?.seconds === 10 && !!l.blend === i < 2), 'slow layers blend at ten seconds')
  const slow = loop(.01)!
  console.assert(blendAt(0, slow) === 0 && blendAt(6.5, slow) === 0 && blendAt(8.25, slow) === .5 && blendAt(10, slow) === 1, 'the end is the start')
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
    const loop = viewer.rates && effectLoop(viewer.rates), effectFrame = viewer.effectFrame
    if (!effectFrame || !loop) return savedPoster ? { camera, savedPoster } : { image, camera }
    const { seconds } = loop, count = Math.max(2, Math.round(seconds * 60))
    const onto = (to: CanvasRenderingContext2D, t: number) => {
      const { width, height } = to.canvas, k = blendAt(t, loop)
      to.clearRect(0, 0, width, height)
      to.globalAlpha = 1 - k
      if (k < 1) to.drawImage(effectFrame(t, width, height), 0, 0, width, height)
      if (k > 0) {
        to.globalAlpha = k
        to.globalCompositeOperation = 'lighter' // a true mix: painted over instead, soft edges would thicken
        to.drawImage(effectFrame(t - seconds, width, height), 0, 0, width, height)
        to.globalCompositeOperation = 'source-over'
      }
      to.globalAlpha = 1
    }
    // the saved still can show now: the generator publishes it while the effects record
    if (savedPoster) await send({ still: true })
    viewer.pause(true)
    const tFx = profile ? performance.now() : 0
    if (savedPoster && typeof VideoEncoder !== 'undefined') {
      canvas.width = GLOW.w
      canvas.height = GLOW.h
      ctx.imageSmoothingQuality = 'high'
      let clip: Blob | null = null
      const fast = document.createElement('canvas').getContext('2d'), reader = fast && await frameReader(GLOW).catch(() => null)
      if (reader) {
        fast.canvas.width = GLOW.w
        fast.canvas.height = GLOW.h
        fast.imageSmoothingQuality = 'high'
        fast.filter = BOOST
        clip = await encodeClip(null, GLOW, seconds, t => { onto(fast, t); return reader.read(fast.canvas) }).catch(() => null).finally(reader.end)
      }
      ctx.filter = BOOST
      try {
        clip ??= await encodeClip(ctx, GLOW, seconds, t => onto(ctx, t)).catch(() => null)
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
      onto(ctx, i * seconds / count)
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
