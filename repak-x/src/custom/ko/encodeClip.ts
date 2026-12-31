import { type Frame, muxWebm } from './webm'

const FPS = 60
/** A turn of the event loop that a hidden or minimized window does not throttle (its timers wait up to a second). */
const yieldNow = () => new Promise<void>(r => { const c = new MessageChannel(); c.port1.onmessage = () => r(); c.port2.postMessage(0) })

const vp8 = (size: { w: number; h: number }): VideoEncoderConfig => ({ codec: 'vp8', width: size.w, height: size.h, framerate: FPS, bitrate: 4_000_000, alpha: 'discard' })
const support = new Map<string, Promise<boolean>>()
/** A moving glow's clip (viewer3d/draw.ts), which previews.tsx asks about while the kit still reads. */
export const GLOW = { w: 384, h: 544 }
/** Whether this WebView encodes the clip. The first answer takes about 1 s, so a caller can ask early, while it reads. */
export function encoderSupported(size: { w: number; h: number }): Promise<boolean> {
  const none = typeof VideoEncoder === 'undefined' || typeof VideoFrame === 'undefined'
  const key = `${size.w}x${size.h}`
  let p = support.get(key)
  if (!p) {
    p = none ? Promise.resolve(false) : VideoEncoder.isConfigSupported(vp8(size)).then(r => Boolean(r.supported), () => false)
    p.then(ok => { if (!ok) support.delete(key) }) // asked again next time, as before
    support.set(key, p)
  }
  return p
}

/** Read a pixel at a time: opacity is its top byte. */
function opacityInto(gray: Uint8Array, rgba: Uint8ClampedArray) {
  const pixels = new Uint32Array(rgba.buffer, rgba.byteOffset, rgba.length / 4)
  for (let p = 0; p < pixels.length; p++) gray[p] = pixels[p]! >>> 24
}

/** rendered offline so a busy window never drops frames; WebCodecs cannot keep alpha, so color and alpha are two VP8 streams */
export async function encodeClip(ctx: CanvasRenderingContext2D | null, size: { w: number; h: number }, length: number, paint: (t: number) => void | Uint8ClampedArray | Promise<Uint8ClampedArray>, dance = false, resume?: () => Promise<void>): Promise<Blob | null> {
  if (typeof VideoEncoder === 'undefined' || typeof VideoFrame === 'undefined') return null
  const config = vp8(size)
  if (!await encoderSupported(size)) return null
  const made: { color: EncodedVideoChunk[]; alpha: EncodedVideoChunk[] } = { color: [], alpha: [] }
  let failed: unknown = null, space: VideoColorSpaceInit | null = null
  const encoder = (into: EncodedVideoChunk[], bitrate: number) => {
    const e = new VideoEncoder({
      // the RGB to YUV conversion is the encoder's: its matrix and range go in the file, or players guess wrong
      output: (c, meta) => { if (into === made.color && meta?.decoderConfig?.colorSpace) space = meta.decoderConfig.colorSpace; into.push(c) },
      error: err => { failed = err },
    })
    e.configure({ ...config, bitrate, ...(dance ? { latencyMode: 'realtime' as const } : {}) })
    return e
  }
  const encoders: VideoEncoder[] = []
  try {
    const color = encoder(made.color, dance ? size.w * size.h * 11 : 4_000_000)
    encoders.push(color)
    const alpha = encoder(made.alpha, dance ? size.w * size.h * 7 : 1_000_000)
    encoders.push(alpha)
    const count = dance ? Math.max(1, Math.round(length * FPS)) : Math.ceil(length * FPS) + 1
    let start = performance.now(), poses = 0
    const reads: Promise<Uint8ClampedArray | null>[] = []
    const gray = new Uint8Array(size.w * size.h * 1.5).fill(128)
    for (let i = 0; i < count && !failed; i++) {
      if (ctx && resume) await resume()
      let painted: ReturnType<typeof paint> = undefined
      if (ctx) painted = paint(Math.min(i / FPS, length))
      else {
        await resume?.()
        while (reads.length < 4 && i + reads.length < count) {
          const next = paint(Math.min((i + reads.length) / FPS, length))
          if (!next) return null
          reads.push(Promise.resolve(next).catch(() => null))
        }
      }
      // straight (not premultiplied) color, so edges keep their color when the alpha is put back
      const rgba = ctx ? (painted instanceof Uint8ClampedArray ? painted : ctx.getImageData(0, 0, size.w, size.h).data) : await reads.shift()
      if (!rgba || rgba.length !== size.w * size.h * 4) return null
      // WebM uses the luma plane as opacity, including its full 0 to 255 range: written directly, as gray RGB an encoder may squeeze it
      opacityInto(gray, rgba)
      const timestamp = Math.round(i * 1e6 / FPS), key = i % FPS === 0 // both streams keyed on the same frames
      for (const [enc, data] of [[color, rgba], [alpha, gray]] as const) {
        if (enc.state !== 'configured') continue // failed: its error ends the loop
        const frame = new VideoFrame(data, { format: enc === alpha ? 'I420' : 'RGBX', codedWidth: size.w, codedHeight: size.h, timestamp })
        try { enc.encode(frame, { keyFrame: key }) } finally { frame.close() }
      }
      // backpressure, and a breath for the page: wait for the encoders, not the display clock
      while (!failed && color.encodeQueueSize + alpha.encodeQueueSize > 6) await yieldNow()
      // Allow a third pose on light frames, and give the grid a turn sooner under load.
      if (ctx && dance && (++poses === 3 || performance.now() - start >= 8)) {
        await new Promise(requestAnimationFrame)
        start = performance.now()
        poses = 0
      } else if (!dance && i % 10 === 9) await yieldNow()
    }
    await Promise.all([color.flush(), alpha.flush()])
    // Realtime encoders can skip a pose under load. Never cache a partial or misaligned dance.
    if (dance && (made.color.length !== count || made.color.some((c, i) => c.timestamp !== made.alpha[i]?.timestamp))) return null
  } finally {
    encoders.forEach(e => { if (e.state !== 'closed') e.close() })
  }
  if (failed) throw failed
  // a keyframe in one stream only would leave alpha referencing the cluster before: the realtime recorder then
  if (!made.color.length || made.color.length !== made.alpha.length || made.color.some((c, i) => c.type !== made.alpha[i]?.type)) return null
  const bytes = (c: EncodedVideoChunk) => { const b = new Uint8Array(c.byteLength); c.copyTo(b); return b }
  const frames: Frame[] = made.color.map((c, i) => ({ ms: Math.round(c.timestamp / 1000), key: c.type === 'key', color: bytes(c), alpha: bytes(made.alpha[i]!) }))
  return new Blob([muxWebm(frames, size.w, size.h, Math.round(length * 1000), space)], { type: 'video/webm' })
}

if (import.meta.env.DEV) {
  const gray = new Uint8Array(4).fill(128)
  opacityInto(gray, new Uint8ClampedArray([9, 9, 9, 9, 1, 2, 3, 0, 5, 6, 7, 255, 8, 8, 8, 200]).subarray(4))
  console.assert(gray.join() === '0,255,200,128', 'clip opacity is each pixel\'s fourth byte')
  console.assert(encoderSupported(GLOW) === encoderSupported({ ...GLOW }), 'a clip gets the answer asked for early, not a second question')
}
