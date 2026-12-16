// The GPU process forgets its compiled shaders at close: recent draws' pipelines are kept and made again before the next draw.
type Desc = Record<string, unknown>
type Device = {
  createShaderModule: (d: { code: string }) => object
  createBindGroupLayout: (d: Desc) => object
  createPipelineLayout: (d: { bindGroupLayouts: object[] }) => object
  createRenderPipeline: (d: Desc) => object
  createRenderPipelineAsync: (d: Desc) => Promise<object>
  createComputePipeline: (d: Desc) => object
  createComputePipelineAsync: (d: Desc) => Promise<object>
  pushErrorScope: (filter: string) => void
  popErrorScope: () => Promise<unknown>
  lost: Promise<unknown>
}
type Kind = 'render' | 'compute'
/** The kind of draw a pipeline was made for: a warm-up makes only that kind's, the others' compiles would hold up the GPU */
export type Draw = 'still' | 'dance'
type Recipe = { kind: Kind; draw: Draw }

const STORE = 'preview-pipelines-2'
const PATH = '/pipelines'
const KEEP = 80 // per kind of draw: about two skin draws

const codes = new Map<string, string>() // code hash -> WGSL
const recipes = new Map<string, Recipe>() // descriptor JSON (modules as code hashes), oldest first
let drawing: Draw = 'still'
let loaded: Promise<void> | null = null
let raw: Device | null = null
const made = new Set<string>()
const held: object[] = [] // live pipelines keep the device's own pipeline cache warm

const hash = (s: string) => {
  let h = 0x811c9dc5
  for (let i = 0; i < s.length; i++) h = Math.imul(h ^ s.charCodeAt(i), 0x01000193)
  return (h >>> 0).toString(36) + s.length.toString(36)
}

function load() {
  return loaded ??= (async () => {
    const saved = await (await caches.open(STORE)).match(PATH)
    if (!saved) return
    const store = await saved.json() as { codes: Record<string, string>; recipes: [string, Recipe][] }
    for (const [h, code] of Object.entries(store.codes)) if (!codes.has(h)) codes.set(h, code)
    const fresh = [...recipes]
    recipes.clear()
    for (const [json, r] of [...store.recipes, ...fresh]) { recipes.delete(json); recipes.set(json, r) }
  })().catch(() => undefined)
}

/** The newest KEEP recipes of each kind of draw, oldest first. */
const kept = () => {
  const count = new Map<Draw, number>()
  return [...recipes].reverse().filter(([, r]) => { const n = (count.get(r.draw) ?? 0) + 1; count.set(r.draw, n); return n <= KEEP }).reverse()
}

/** Saves the recipes of recent draws for the next launch. */
export async function savePipelines() {
  await load()
  const list = kept()
  const used = new Set(list.flatMap(([json]) => [...json.matchAll(/"\$code":"(\w+)"/g)].map(m => m[1]!)))
  await (await caches.open(STORE)).put(PATH, new Response(JSON.stringify({ codes: Object.fromEntries([...codes].filter(([h]) => used.has(h))), recipes: list })))
}

function record(device: Device) {
  const self = device as unknown as Record<string, unknown>
  const own = Object.fromEntries((['createShaderModule', 'createBindGroupLayout', 'createPipelineLayout', 'createRenderPipeline',
    'createRenderPipelineAsync', 'createComputePipeline', 'createComputePipelineAsync', 'pushErrorScope', 'popErrorScope'] as const)
    .map(k => [k, (device[k] as (...a: unknown[]) => unknown).bind(device)])) as unknown as Device
  raw = { ...own, lost: device.lost }
  const codeOf = new WeakMap<object, string>(), groupOf = new WeakMap<object, Desc>(), layoutOf = new WeakMap<object, (Desc | undefined)[]>()
  self.createShaderModule = (d: { code: string }) => {
    const m = own.createShaderModule(d), h = hash(d.code)
    codes.set(h, d.code)
    codeOf.set(m, h)
    return m
  }
  self.createBindGroupLayout = (d: Desc) => {
    const l = own.createBindGroupLayout(d)
    groupOf.set(l, JSON.parse(JSON.stringify(d)) as Desc)
    return l
  }
  self.createPipelineLayout = (d: { bindGroupLayouts: object[] }) => {
    const l = own.createPipelineLayout(d)
    layoutOf.set(l, d.bindGroupLayouts.map(g => groupOf.get(g)))
    return l
  }
  const note = (kind: Kind, d: Desc) => {
    let known = true
    const json = JSON.stringify(d, (k, v: unknown) => {
      if (k === 'label') return undefined
      if (k === 'module') return codeOf.has(v as object) ? { $code: codeOf.get(v as object) } : (known = false)
      if (k === 'layout' && v !== 'auto') {
        const groups = layoutOf.get(v as object)
        return groups?.every(Boolean) ? { $layout: groups } : (known = false)
      }
      return v
    })
    if (!known) return
    recipes.delete(json)
    recipes.set(json, { kind, draw: drawing })
    if (recipes.size > KEEP * 4) recipes.delete(recipes.keys().next().value!)
  }
  for (const [name, kind] of [['createRenderPipeline', 'render'], ['createRenderPipelineAsync', 'render'],
    ['createComputePipeline', 'compute'], ['createComputePipelineAsync', 'compute']] as const) {
    self[name] = (d: Desc) => {
      note(kind, d)
      return (own[name] as (d: Desc) => unknown)(d)
    }
  }
}

let sharedDevice: Promise<Device | undefined> | null = null
/** one GPU device for every view: a view compiling its own shaders stalled the GPU process 2 to 3 s; the driver keeps what it compiled */
export const gpuDevice = () => sharedDevice ??= (async () => {
  type Adapter = { features: Set<string>; requestDevice: (d: unknown) => Promise<Device> }
  const gpu = (navigator as unknown as { gpu?: { requestAdapter: (o: unknown) => Promise<Adapter | null> } }).gpu
  const adapter = await gpu?.requestAdapter({ powerPreference: 'high-performance', featureLevel: 'compatibility' })
  if (!adapter) return undefined
  const device = await adapter.requestDevice({ requiredFeatures: [...adapter.features] }) // as three asks for its own
  record(device)
  made.clear()
  held.length = 0
  void device.lost.then(() => { sharedDevice = null })
  return device
})().catch(() => { sharedDevice = null; return undefined })

/** Makes `draw`'s recorded pipelines not made yet, newest first, unawaited, and files the next ones made under `draw`. */
export async function warmPipelines(draw: Draw) {
  drawing = draw
  await Promise.all([load(), gpuDevice()])
  const device = raw
  if (!device) return
  const modules = new Map<string, object>()
  device.pushErrorScope('validation')
  for (const [json, { kind, draw: was }] of [...recipes].reverse()) {
    if (was !== draw || made.has(json)) continue
    made.add(json)
    const d = rebuild(device, json, modules)
    if (d) void (kind === 'render' ? device.createRenderPipelineAsync(d) : device.createComputePipelineAsync(d)).then(p => { held.push(p) }, () => undefined)
  }
  void device.popErrorScope().catch(() => undefined)
}

/** A recorded descriptor with its shader modules and layouts made again, null when a shader's code was not kept. */
function rebuild(device: Device, json: string, modules: Map<string, object>): Desc | null {
  let missing = false
  const d = JSON.parse(json, (_k, v: { $code?: string; $layout?: Desc[] }) => {
    if (v?.$code) {
      const code = codes.get(v.$code)
      if (!code) { missing = true; return v }
      if (!modules.has(v.$code)) modules.set(v.$code, device.createShaderModule({ code }))
      return modules.get(v.$code)
    }
    if (v?.$layout) return device.createPipelineLayout({ bindGroupLayouts: v.$layout.map(g => device.createBindGroupLayout(g)) })
    return v
  }) as Desc
  return missing ? null : d
}

if (import.meta.env.DEV) {
  const fake = {
    createShaderModule: (d: { code: string }) => ({ code: d.code }), createBindGroupLayout: (d: Desc) => ({ group: d }),
    createPipelineLayout: (d: { bindGroupLayouts: object[] }) => ({ groups: d.bindGroupLayouts }), createRenderPipeline: (d: Desc) => d,
    createRenderPipelineAsync: async (d: Desc) => d, createComputePipeline: (d: Desc) => d, createComputePipelineAsync: async (d: Desc) => d,
    pushErrorScope: () => undefined, popErrorScope: async () => null,
  } as unknown as Device
  const keep = { raw, recipes: [...recipes], codes: [...codes] }
  record(fake)
  const vertex = { module: fake.createShaderModule({ code: '@vertex fn v() {}' }), entryPoint: 'v' }
  const layout = fake.createPipelineLayout({ bindGroupLayouts: [fake.createBindGroupLayout({ entries: [{ binding: 0, visibility: 1, buffer: {} }] })] })
  fake.createRenderPipeline({ label: 'mesh', layout, vertex, primitive: { topology: 'triangle-list' } })
  const json = [...recipes.keys()].pop() ?? ''
  const again = rebuild(raw!, json, new Map())
  console.assert(JSON.stringify(again) === JSON.stringify({ layout, vertex, primitive: { topology: 'triangle-list' } }), 'gpuWarm: a recorded pipeline is made again with the same shader, layout, and state, without its label')
  codes.delete(JSON.parse(json).vertex.module.$code)
  console.assert(rebuild(raw!, json, new Map()) === null, 'gpuWarm: a recipe whose shader was not kept is skipped')
  raw = keep.raw
  recipes.clear(); keep.recipes.forEach(([k, v]) => recipes.set(k, v))
  codes.clear(); keep.codes.forEach(([k, v]) => codes.set(k, v))
}
