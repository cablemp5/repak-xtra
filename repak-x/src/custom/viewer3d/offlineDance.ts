import { invoke } from '@tauri-apps/api/core'
import type { Recording } from './danceCache'

let resumeAt = 0
window.addEventListener('scroll', () => { resumeAt = performance.now() + 160 }, { capture: true, passive: true })

export async function waitForScroll(active: () => boolean) {
  while (active() && performance.now() < resumeAt) {
    await new Promise(requestAnimationFrame)
  }
}

type RampDevice = {
  queue: { writeTexture(target: object, pixels: Uint8Array, layout: object, size: object): void }
  destroy(): void
}
type RampGpu = {
  requestAdapter(options: object): Promise<{ requestDevice(): Promise<RampDevice> } | null>
  getPreferredCanvasFormat(): string
}
type RampContext = { configure(options: object): void; getCurrentTexture(): unknown; unconfigure(): void }

// Use this WebView's conversion to straight RGB, including rounding at partially transparent edges.
async function calibrate() {
  const { gpu, usage } = { gpu: (navigator as Navigator & { gpu: RampGpu }).gpu,
    usage: (globalThis as typeof globalThis & { GPUTextureUsage: { RENDER_ATTACHMENT: number; COPY_DST: number; COPY_SRC: number } }).GPUTextureUsage }
  const adapter = await gpu.requestAdapter({ powerPreference: 'high-performance', featureLevel: 'compatibility' })
  if (!adapter) throw new Error('No WebGPU adapter')
  const surface = () => {
    const c = document.createElement('canvas')
    c.width = c.height = 256
    return c
  }
  const source = surface(), context = source.getContext('webgpu') as unknown as RampContext
  const device = await adapter.requestDevice()
  try {
    context.configure({ device, format: gpu.getPreferredCanvasFormat(), alphaMode: 'premultiplied',
      usage: usage.RENDER_ATTACHMENT | usage.COPY_DST | usage.COPY_SRC })
    const pixels = new Uint8Array(256 * 256 * 4)
    for (let i = 0; i < 65536; i++) {
      const a = i >> 8
      pixels[4 * i] = pixels[4 * i + 1] = pixels[4 * i + 2] = Math.min(i % 256, a)
      pixels[4 * i + 3] = a
    }
    device.queue.writeTexture({ texture: context.getCurrentTexture() }, pixels, { bytesPerRow: 1024 }, { width: 256, height: 256 })
    const ctx = surface().getContext('2d', { willReadFrequently: true })!
    ctx.drawImage(source, 0, 0)
    const raw = ctx.getImageData(0, 0, 256, 256).data
    const map = Uint8Array.from({ length: 65536 }, (_, i) => raw[4 * i] ?? 0)
    if (map[65535] !== 255 || map[255 * 256 + 127] !== 127 || (map[64 * 256 + 32] ?? 0) < 127) throw new Error('Invalid alpha ramp')
    return map
  } finally {
    context?.unconfigure()
    device.destroy()
  }
}

const WORKER_IDLE_MS = 20_000
let sharedWorker: Worker | null = null
let idleTimer = 0
let nextJobId = 0

function dropWorker() {
  clearTimeout(idleTimer)
  idleTimer = 0
  if (sharedWorker) {
    sharedWorker.onerror = sharedWorker.onmessageerror = sharedWorker.onmessage = null
    sharedWorker.terminate()
    sharedWorker = null
  }
}

function getWorker() {
  clearTimeout(idleTimer)
  idleTimer = 0
  return sharedWorker ??= new Worker(new URL('./dance.worker.ts', import.meta.url), { type: 'module' })
}

function scheduleIdleDrop() {
  clearTimeout(idleTimer)
  // oxlint-disable-next-line no-restricted-properties -- a real delay: an idle worker is dropped to free its memory
  idleTimer = window.setTimeout(dropWorker, WORKER_IDLE_MS)
}

let ramp: Promise<Uint8Array> | undefined
export async function recordOffline(key: string, w: number, h: number, active: () => boolean) {
  if (!/^(?:(?:three|blender):)?dance2?:[^:]+$/.test(key)) return null
  const map = await (ramp ??= calibrate().catch(error => { ramp = undefined; throw error }))
  if (!active()) return null
  const worker = getWorker()
  const jobId = ++nextJobId
  let timer = 0
  let clean = false
  try {
    return await new Promise<Recording | null>((resolve, reject) => {
      let settled = false
      let paused = false, progress = performance.now()
      const finish = (value: Recording | null, keepWorker: boolean) => {
        if (settled) return
        settled = true
        clean = keepWorker
        resolve(value)
      }
      const fail = (err: Error) => {
        if (settled) return
        settled = true
        reject(err)
      }
      timer = window.setInterval(() => {
        if (!active()) { finish(null, false); return }
        const next = performance.now() < resumeAt
        if (next !== paused) { paused = next; worker.postMessage({ jobId, paused }) }
        if (paused) progress = performance.now()
        if (performance.now() - progress > 30000) fail(new Error('Dance recorder stalled'))
      }, 50)
      worker.onerror = worker.onmessageerror = () => fail(new Error('Dance worker unavailable'))
      worker.onmessage = ({ data }) => {
        if (!data || data.jobId !== jobId) return
        progress = performance.now()
        if ('result' in data) { finish(active() ? data.result : null, true); return }
        if ('progress' in data) return
        const file = data.file
        if (typeof file !== 'string' || !/^(?:model\.(?:json|glb)|physics\.json|[01]\/idle\.(?:json|bin))$/.test(file)) {
          fail(new Error('Unexpected dance file'))
          return
        }
        void invoke<ArrayBuffer>('get_viewer_file', { key, file }).then(bytes => {
          if (settled) return
          if (active()) worker.postMessage({ jobId, file, bytes }, [bytes])
          else finish(null, false)
        }, () => {
          if (!settled) worker.postMessage({ jobId, file })
        }).catch(err => fail(err instanceof Error ? err : new Error(String(err))))
      }
      worker.postMessage({ jobId, key, w, h, map })
    })
  } finally {
    clearInterval(timer)
    if (clean && sharedWorker === worker) {
      worker.onmessage = null
      worker.onerror = worker.onmessageerror = dropWorker
      scheduleIdleDrop()
    } else if (sharedWorker === worker) {
      dropWorker()
    }
  }
}
