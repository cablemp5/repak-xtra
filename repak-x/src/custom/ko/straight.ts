// repakxtra: a clip's frames read back from the graphics card without the page waiting for each, several under way at once
import { gpuDevice } from '../viewer3d/gpuWarm'

type Buf = { mapAsync: (mode: number) => Promise<void>; getMappedRange: () => ArrayBuffer; unmap: () => void; destroy: () => void }
type Pass = { setPipeline: (p: object) => void; setBindGroup: (i: number, g: object) => void; dispatchWorkgroups: (x: number, y: number) => void; end: () => void }
type Gpu = {
  queue: { copyExternalImageToTexture: (from: object, to: object, size: number[]) => void; writeBuffer: (b: Buf, at: number, d: BufferSource) => void; submit: (c: object[]) => void }
  createBuffer: (d: object) => Buf
  createTexture: (d: object) => { createView: () => object; destroy: () => void }
  createBindGroup: (d: object) => object
  pushErrorScope: (of: string) => void
  popErrorScope: () => Promise<{ message: string } | null>
  createCommandEncoder: () => { beginComputePass: () => Pass; copyBufferToBuffer: (a: Buf, x: number, b: Buf, y: number, n: number) => void; finish: () => object }
}

/** A read that takes longer than this counts as failed, so the caller reads its frames the slower way. */
const DEADLINE = 10_000

/** a canvas as it is */
const PLAIN = `
@group(0) @binding(0) var canvas: texture_2d<f32>;
@group(0) @binding(1) var<storage, read_write> to: array<u32>;
@compute @workgroup_size(8, 8) fn main(@builtin(global_invocation_id) p: vec3u) {
  let size = textureDimensions(canvas);
  if (p.x < size.x && p.y < size.y) { to[p.y * size.x + p.x] = pack4x8unorm(textureLoad(canvas, p.xy, 0)); }
}`

/** drawClear's sum over its two grounds (render.ts) */
const CLEAR = `
@group(0) @binding(0) var onBlack: texture_2d<f32>;
@group(0) @binding(1) var onWhite: texture_2d<f32>;
@group(0) @binding(2) var<storage, read_write> to: array<u32>;
@group(0) @binding(3) var<storage, read> straight: array<u32>;
fn at(a: i32, v: i32) -> u32 {
  let i = (u32(a) << 8u) | u32(v);
  return (straight[i >> 2u] >> ((i & 3u) * 8u)) & 255u;
}
@compute @workgroup_size(8, 8) fn main(@builtin(global_invocation_id) p: vec3u) {
  let size = textureDimensions(onBlack);
  if (p.x >= size.x || p.y >= size.y) { return; }
  let b = vec3i(round(textureLoad(onBlack, p.xy, 0).rgb * 255));
  let d = vec3i(round(textureLoad(onWhite, p.xy, 0).rgb * 255)) - b;
  let a = 255 - min(d.x, min(d.y, d.z));
  var c = 0u;
  if (a > 0) { c = at(a, b.x) | (at(a, b.y) << 8u) | (at(a, b.z) << 16u) | (u32(min(a, 255)) << 24u); }
  to[p.y * size.x + p.x] = c;
}`

/** Reads a canvas of `size` as getImageData would. With `straight`, straightOf's table, two opaque ones, the same picture on black and on white, as one clear picture. null: no WebGPU here. */
export async function frameReader(size: { w: number; h: number }, straight?: Uint8ClampedArray) {
  const device = await gpuDevice(), gpu = device as unknown as Gpu | undefined
  if (!device || !gpu) return null
  const pipeline = await device.createComputePipelineAsync({ layout: 'auto', compute: { module: device.createShaderModule({ code: straight ? CLEAR : PLAIN }), entryPoint: 'main' } }) as { getBindGroupLayout: (i: number) => object }
  const { w, h } = size, bytes = w * h * 4
  // WebGPU's own numbers: buffers MAP_READ 1, COPY_SRC 4, COPY_DST 8, STORAGE 128. Textures COPY_DST 2, TEXTURE_BINDING 4, RENDER_ATTACHMENT 16
  const from = (straight ? [0, 1] : [0]).map(() => gpu.createTexture({ size: [w, h], format: 'rgba8unorm', usage: 2 | 4 | 16 }))
  const to = gpu.createBuffer({ size: bytes, usage: 128 | 4 }), table = straight && gpu.createBuffer({ size: straight.byteLength, usage: 128 | 8 })
  if (table) gpu.queue.writeBuffer(table, 0, straight as BufferSource)
  const group = gpu.createBindGroup({ layout: pipeline.getBindGroupLayout(0), entries: [...from.map(t => t.createView()), { buffer: to }, ...(table ? [{ buffer: table }] : [])].map((resource, binding) => ({ binding, resource })) })
  const free: Buf[] = [], all: Buf[] = []
  const read = async (...canvases: HTMLCanvasElement[]) => {
    let out = free.pop(), refused: ReturnType<Gpu['popErrorScope']>
    if (!out) { out = gpu.createBuffer({ size: bytes, usage: 1 | 8 }); all.push(out) }
    gpu.pushErrorScope('validation') // a refused copy does not throw, it would give an empty picture
    try {
      from.forEach((texture, i) => gpu.queue.copyExternalImageToTexture({ source: canvases[i]! }, { texture }, [w, h]))
      const commands = gpu.createCommandEncoder(), pass = commands.beginComputePass()
      pass.setPipeline(pipeline); pass.setBindGroup(0, group); pass.dispatchWorkgroups(Math.ceil(w / 8), Math.ceil(h / 8)); pass.end()
      commands.copyBufferToBuffer(to, 0, out, 0, bytes)
      gpu.queue.submit([commands.finish()])
    } finally { refused = gpu.popErrorScope() }
    let answered = () => {}
    const late = new Promise<never>((_, fail) => {
      // oxlint-disable-next-line no-restricted-globals -- a real deadline: a lost graphics card may never answer
      const timer = setTimeout(() => fail(new Error('the graphics card did not answer')), DEADLINE)
      answered = () => clearTimeout(timer)
    })
    const [wrong] = await Promise.race([Promise.all([refused, out.mapAsync(1)]), late]).finally(() => answered())
    if (wrong) throw new Error(wrong.message)
    const pixels = new Uint8ClampedArray(out.getMappedRange().slice(0))
    out.unmap(); free.push(out)
    return pixels
  }
  return { read, end: () => { for (const x of [...from, to, table, ...all]) x?.destroy() } }
}
