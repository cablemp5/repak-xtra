// repakxtra: card-sized preview copies made in a worker, since on the page they blocked scrolling for 0.9 s; also the fallback when a worker cannot start
import { type Frame, muxWebm } from './ko/webm'

/** a WebP copy width px wide with boost drawn in; null when there is nothing to gain (a still within a quarter of the width, no boost) */
export async function smallCopy(blob: Blob, width: number, animated: boolean, boost = ''): Promise<Blob | null> {
  const bmp = await createImageBitmap(blob)
  try {
    if (!animated && !boost && bmp.width <= width * 1.25) return null
    const small = await createImageBitmap(bmp, { resizeWidth: Math.min(width, bmp.width), resizeQuality: 'high' })
    const canvas = new OffscreenCanvas(small.width, small.height)
    const ctx = canvas.getContext('2d')!
    if (boost) ctx.filter = boost
    ctx.drawImage(small, 0, 0)
    small.close()
    return await canvas.convertToBlob({ type: 'image/webp', quality: 0.92 })
  } finally { bmp.close() }
}

/** I420 in BT.601 video range, what players assume for untagged VP8; RGBX made the encoder darken the darks */
export function toI420(rgba: Uint8ClampedArray, w: number, h: number, out: Uint8Array) {
  // integer weights (x 65536): a clip is 240 frames of 226,000 pixels, in floats it took 3 s
  const u = w * h, v = u + (w >> 1) * (h >> 1), half = w >> 1
  for (let i = 0, p = 0; i < u; i++, p += 4) out[i] = (16 * 65536 + 16829 * rgba[p] + 33039 * rgba[p + 1] + 6416 * rgba[p + 2] + 32768) >> 16
  for (let y = 0; y < h; y += 2) {
    const a = y * w * 4, c = a + w * 4
    for (let x = 0; x < w; x += 2) {
      const p = a + x * 4, q = c + x * 4
      const r = rgba[p] + rgba[p + 4] + rgba[q] + rgba[q + 4], g = rgba[p + 1] + rgba[p + 5] + rgba[q + 1] + rgba[q + 5], b = rgba[p + 2] + rgba[p + 6] + rgba[q + 2] + rgba[q + 6]
      const i = (y >> 1) * half + (x >> 1)
      // the 2x2 sums carry a factor of 4: the weights are a quarter of the 65536 scale
      out[u + i] = (128 * 65536 - 2428 * r - 4768 * g + 7196 * b + 32768) >> 16
      out[v + i] = (128 * 65536 + 7196 * r - 6026 * g - 1170 * b + 32768) >> 16
    }
  }
}
const BT601: VideoColorSpaceInit = { matrix: 'smpte170m', primaries: 'smpte170m', transfer: 'smpte170m', fullRange: false }

/** Keep ordinary cards at 30 fps under grid load. Three.js material loops use their native 60 fps. */
export const CLIP_FPS = 30
export async function smallClip(blob: Blob, width: number, boost = '', effects = false): Promise<Blob | null> {
  const fps = effects ? 60 : CLIP_FPS
  if (typeof ImageDecoder === 'undefined' || typeof VideoEncoder === 'undefined') return null
  const decoder = new ImageDecoder({ data: await blob.arrayBuffer(), type: 'image/webp' })
  const made: { color: EncodedVideoChunk[]; alpha: EncodedVideoChunk[] } = { color: [], alpha: [] }
  const encoders: VideoEncoder[] = []
  let failed: unknown = null
  try {
    await decoder.completed
    await decoder.tracks.ready // the frame count is known only once both have settled
    const count = decoder.tracks.selectedTrack?.frameCount ?? 0
    if (count < 2) return null
    let w = 0, h = 0, ctx: OffscreenCanvasRenderingContext2D | null = null, us = 0, lastKey = -1e9, luma = new Uint8Array(0), yuv = luma
    let due = 0, kept = 0 // when the next frame is kept (its start, microseconds), and how many were
    for (let i = 0; i < count && !failed; i++) {
      const { image } = await decoder.decode({ frameIndex: i })
      if (!ctx) {
        w = Math.min(width, image.displayWidth) & ~1 // even sizes for the encoder
        h = Math.round(image.displayHeight * w / image.displayWidth) & ~1
        const config: VideoEncoderConfig = { codec: 'vp8', width: w, height: h, alpha: 'discard', framerate: fps }
        if (!(await VideoEncoder.isConfigSupported(config).catch(() => null))?.supported) { image.close(); return null }
        for (const [into, bitrate] of [[made.color, 1_500_000], [made.alpha, 400_000]] as const) {
          const e = new VideoEncoder({ output: c => into.push(c), error: err => { failed = err } })
          e.configure({ ...config, bitrate })
          encoders.push(e)
        }
        ctx = new OffscreenCanvas(w, h).getContext('2d', { willReadFrequently: true })!
        if (boost) ctx.filter = boost
        luma = new Uint8Array(w * h * 3 / 2).fill(128)
        yuv = new Uint8Array(w * h * 3 / 2)
      }
      const length = image.duration ?? 41_667
      // WebP timestamps round to milliseconds. Accept both 16 and 17 ms frames at 60 fps.
      if (us < due - 1000) { image.close(); us += length; continue }
      due = us + 1e6 / fps
      kept++
      ctx.clearRect(0, 0, w, h)
      ctx.drawImage(image, 0, 0, w, h)
      image.close()
      // straight (not premultiplied) color, so edges keep their color when the alpha is put back
      const rgba = ctx.getImageData(0, 0, w, h).data
      // alpha goes in as the luma plane: gray RGB got squeezed into video range, so clear pixels came back 6% black
      for (let p = 0, y = 0; p < rgba.length; p += 4) luma[y++] = rgba[p + 3]
      toI420(rgba, w, h, yuv)
      const key = us - lastKey >= 1e6 // both streams keyed on the same frames, one a second
      if (key) lastKey = us
      encoders.forEach((enc, n) => {
        if (enc.state !== 'configured') return // failed: its error ends the loop
        const frame = new VideoFrame(n ? luma : yuv, { format: 'I420', codedWidth: w, codedHeight: h, timestamp: us, colorSpace: n ? undefined : BT601 })
        try { enc.encode(frame, { keyFrame: key }) } finally { frame.close() }
      })
      us += length
      while (!failed && encoders[0].encodeQueueSize + encoders[1].encodeQueueSize > 6) await new Promise(r => setTimeout(r, 1))
    }
    if (failed) return null
    await Promise.all(encoders.map(e => e.flush()))
    if (failed || made.color.length !== kept || made.alpha.length !== kept || made.color.some((c, i) => c.type !== made.alpha[i].type)) return null
    const bytes = (c: EncodedVideoChunk) => { const b = new Uint8Array(c.byteLength); c.copyTo(b); return b }
    const frames: Frame[] = made.color.map((c, i) => ({ ms: Math.round(c.timestamp / 1000), key: c.type === 'key', color: bytes(c), alpha: bytes(made.alpha[i]) }))
    return new Blob([muxWebm(frames, w, h, Math.round(us / 1000))], { type: 'video/webm' })
  } finally {
    encoders.forEach(e => { if (e.state !== 'closed') e.close() })
    decoder.close()
  }
}

type Ask = { id: number; blob: Blob; width: number; animated: boolean; boost: string; clip?: boolean; effects?: boolean }
const run = (a: Ask) => (a.clip ? smallClip(a.blob, a.width, a.boost, a.effects) : smallCopy(a.blob, a.width, a.animated, a.boost))
if (typeof document === 'undefined') { // in the worker
  self.onmessage = (e: MessageEvent<Ask>) => {
    run(e.data).then(copy => self.postMessage({ id: e.data.id, copy }), () => self.postMessage({ id: e.data.id, failed: true }))
  }
}

type Slot = {
  worker: Worker | null | undefined
  waiting: Map<number, { ask: Ask; done: (copy: Blob | null) => void; fail: (e: unknown) => void }>
  idle?: number
}
const stillSlot: Slot = { worker: undefined, waiting: new Map() }
const clipSlot: Slot = { worker: undefined, waiting: new Map() }
let asked = 0

const IDLE_MS = 30_000
/** An unused worker gives its memory back: the next copy starts another. One that is gone or still busy stays as it is. */
function rest(slot: Slot) {
  if (!slot.worker || slot.waiting.size) return
  slot.worker.terminate()
  slot.worker = undefined
}

function away(job: Omit<Ask, 'id'>): Promise<Blob | null> {
  const slot = job.clip ? clipSlot : stillSlot
  clearTimeout(slot.idle)
  if (slot.worker === undefined) {
    try {
      slot.worker = new Worker(new URL('./thumbWorker.ts', import.meta.url), { type: 'module' })
      slot.worker.onmessage = (e: MessageEvent<{ id: number; copy?: Blob | null; failed?: boolean }>) => {
        const w = slot.waiting.get(e.data.id)
        if (!w) return
        slot.waiting.delete(e.data.id)
        clearTimeout(slot.idle)
        // oxlint-disable-next-line no-restricted-properties -- a real delay: idle time has no event
        slot.idle = window.setTimeout(rest, IDLE_MS, slot)
        if (e.data.failed) w.fail(new Error('no copy'))
        else w.done(e.data.copy ?? null)
      }
      slot.worker.onerror = () => {
        slot.worker = null
        for (const w of slot.waiting.values()) run(w.ask).then(w.done, w.fail)
        slot.waiting.clear()
      }
    } catch { slot.worker = null }
  }
  const ask = { ...job, id: ++asked }
  if (!slot.worker) return run(ask)
  return new Promise((done, fail) => { slot.waiting.set(ask.id, { ask, done, fail }); slot.worker!.postMessage(ask) })
}
/** smallCopy off the page's thread. A worker that cannot start or dies hands what it was asked back to the page. */
export const smallCopyAway = (blob: Blob, width: number, animated: boolean, boost = '') => away({ blob, width, animated, boost })
/** smallClip off the page's thread, the same way. */
export const smallClipAway = (blob: Blob, width: number, boost = '', effects = false) => away({ blob, width, animated: true, boost, clip: true, effects })

if (import.meta.env.DEV && typeof document !== 'undefined') {
  let ended = 0
  const worker = { terminate: () => { ended++ } } as unknown as Worker
  const slot: Slot = { worker, waiting: new Map([[1, { ask: { id: 1, blob: new Blob(), width: 1, animated: false, boost: '' }, done: () => undefined, fail: () => undefined }]]) }
  rest(slot)
  console.assert(ended === 0 && slot.worker === worker, 'thumbWorker: a worker with a copy to make is never ended')
  slot.waiting.clear()
  rest(slot)
  console.assert(ended === 1 && slot.worker === undefined, 'thumbWorker: an idle worker ends, and the next copy starts another')
  slot.worker = null
  rest(slot)
  console.assert(ended === 1 && slot.worker === null, 'thumbWorker: one that could not start is not tried again')
}
