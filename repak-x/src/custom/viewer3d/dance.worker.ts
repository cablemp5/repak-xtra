import { encodeClip } from '../ko/encodeClip'
import { createViewer } from './scene'

type Job = { jobId: number; key: string; w: number; h: number; map: Uint8Array }
type Buffer = { mapAsync(mode: number): Promise<void>; getMappedRange(): ArrayBuffer; unmap(): void; destroy(): void }
type Backend = {
  context: { getCurrentTexture(): { width: number; height: number; format: string } }
  device: {
    createBuffer(options: object): Buffer
    createCommandEncoder(): { copyTextureToBuffer(source: object, target: object, size: object): void; finish(): unknown }
    queue: { submit(commands: unknown[]): void }
  }
}
const gpu = globalThis as typeof globalThis & { GPUBufferUsage: { COPY_DST: number; MAP_READ: number }; GPUMapMode: { READ: number } }

type ReadbackSlot = { buffer: Buffer; out: Uint8ClampedArray }
type ReadbackRing = { slots: ReadbackSlot[]; bytesPerRow: number; next: number; destroy(): void }

function makeRing(device: Backend['device'], w: number, h: number, count = 5): ReadbackRing {
  const bytesPerRow = Math.ceil(w / 64) * 256
  const slots: ReadbackSlot[] = Array.from({ length: count }, () => ({
    buffer: device.createBuffer({ size: bytesPerRow * h, usage: gpu.GPUBufferUsage.COPY_DST | gpu.GPUBufferUsage.MAP_READ }),
    out: new Uint8ClampedArray(w * h * 4),
  }))
  return {
    slots,
    bytesPerRow,
    next: 0,
    destroy() {
      for (const s of slots) s.buffer.destroy()
    },
  }
}

async function pixels({ context, device }: Backend, { w, h, map }: Job, ring: ReadbackRing) {
  const texture = context.getCurrentTexture()
  if (texture.width !== w || texture.height !== h || !['bgra8unorm', 'rgba8unorm'].includes(texture.format)) {
    throw new Error('Unsupported canvas format')
  }
  const slot = ring.slots[ring.next++ % ring.slots.length]!
  const { buffer, out } = slot
  const bytesPerRow = ring.bytesPerRow
  const command = device.createCommandEncoder()
  command.copyTextureToBuffer({ texture }, { buffer, bytesPerRow }, { width: w, height: h })
  device.queue.submit([command.finish()])
  await buffer.mapAsync(gpu.GPUMapMode.READ)
  try {
    const raw = new Uint8Array(buffer.getMappedRange())
    const red = texture.format === 'bgra8unorm' ? 2 : 0
    for (let y = 0; y < h; y++) {
      for (let x = 0, i = y * bytesPerRow, j = y * w * 4; x < w; x++, i += 4, j += 4) {
        const alpha = out[j + 3] = raw[i + 3] ?? 0
        if (!alpha) {
          out[j] = out[j + 1] = out[j + 2] = 0
          continue
        }
        const row = alpha * 256
        out[j] = map[row + (raw[i + red] ?? 0)] ?? 0
        out[j + 1] = map[row + (raw[i + 1] ?? 0)] ?? 0
        out[j + 2] = map[row + (raw[i + 2 - red] ?? 0)] ?? 0
      }
    }
    return out
  } finally { buffer.unmap() }
}

const reads = new Map<string, (bytes?: ArrayBuffer) => void>()
let activeJobId = 0
let cancelled = false
let resume: (() => void) | undefined
let ready = Promise.resolve()

function clearReads() {
  for (const resolve of reads.values()) resolve(undefined)
  reads.clear()
}

function resetPause() {
  const prev = resume
  resume = undefined
  ready = Promise.resolve()
  prev?.()
}

async function record(job: Job) {
  const { jobId, key, w, h } = job
  activeJobId = jobId
  cancelled = false
  clearReads()
  resetPause()
  let view: Awaited<ReturnType<typeof createViewer>> | undefined
  let ring: ReadbackRing | undefined
  try {
    let backend: Backend
    // one request per file: a second read of a pending file would replace the first one's reply
    const asked = new Map<string, Promise<ArrayBuffer>>()
    const read = (_key: string, file: string) => {
      const existing = asked.get(file)
      if (existing) return existing.then(bytes => bytes.slice(0))
      const result = new Promise<ArrayBuffer>((resolve, reject) => {
        if (cancelled || activeJobId !== jobId) { reject(new Error('Dance cancelled')); return }
        reads.set(file, bytes => bytes ? resolve(bytes) : reject(new Error('Missing dance file')))
        postMessage({ jobId, file })
      })
      asked.set(file, result)
      return result
    }
    view = await createViewer(null, key, true, undefined, undefined, {
      scale: 1, poster: () => {}, offline: { width: w, height: h, read, backend: value => { backend = value as Backend } },
    })
    const { dance, paint } = view
    if (!dance || !paint || cancelled) return null
    ring = makeRing(backend!.device, w, h)
    let last = 0, frames = 0, lost = false
    void view.lost.then(() => { lost = true })
    const part = (start: number, seconds: number) => encodeClip(null, { w, h }, seconds, t => {
      if (lost || cancelled) throw new Error(lost ? 'Dance device lost' : 'Dance cancelled')
      paint(start + t - last)
      last = start + t
      if (++frames % 120 === 0) postMessage({ jobId, progress: frames })
      return pixels(backend, job, ring!)
    }, true, () => ready)
    const { intro, loop } = dance
    const lead = intro ? await part(0, intro) : undefined
    if (lead === null || cancelled) return null
    const body = await part(intro, loop)
    return body && !lost && !cancelled ? { intro, loop, lead, body } : null
  } finally {
    ring?.destroy()
    view?.dispose()
    if (activeJobId === jobId) {
      activeJobId = 0
      clearReads()
      resetPause()
    }
  }
}

self.onmessage = ({ data }) => {
  if (!data) return
  if ('cancel' in data) {
    if (data.jobId === undefined || data.jobId === activeJobId) {
      cancelled = true
      clearReads()
      resetPause()
    }
  } else if ('paused' in data) {
    if (data.jobId !== activeJobId) return
    if (data.paused) {
      if (!resume) ready = new Promise(resolve => { resume = resolve })
    } else {
      resetPause()
    }
  } else if ('file' in data) {
    if (data.jobId !== activeJobId) return
    reads.get(data.file)?.(data.bytes)
    reads.delete(data.file)
  } else if ('key' in data) {
    const job = data as Job
    void record(job).then(
      result => postMessage({ jobId: job.jobId, result }),
      () => postMessage({ jobId: job.jobId, result: null }),
    )
  }
}
