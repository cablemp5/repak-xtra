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
/** The draw a pipeline was made for: a dance's export warms only dance pipelines, so stills never hold it up. */
export type Draw = 'still' | 'dance'
type Recipe = { kind: Kind; draw: Draw }

const STORE = 'preview-pipelines-4'
const PATH = '/pipelines'
const KEEP = 80 // per kind of draw
const CHUNK = 4 // an idle warm-up compiles this many at a time, so a scroll or a click never waits behind all of them

const codes = new Map<string, string>() // code hash -> WGSL
const recipes = new Map<string, Recipe>() // descriptor JSON (modules as code hashes), oldest first
let recording: Draw | null = null // set from a draw's first stage until savePipelines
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

/** Ends a draw's recording and saves the newest recipes of each kind of draw for the next launch. */
export async function savePipelines() {
  recording = null
  await load()
  const list = (['still', 'dance'] as const).flatMap(draw => [...recipes].filter(([, r]) => r.draw === draw).slice(-KEEP))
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
    if (!known || !recording) return
    recipes.delete(json)
    recipes.set(json, { kind, draw: recording })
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
  forget()
  void device.lost.then(() => { sharedDevice = null })
  return device
})().catch(() => { sharedDevice = null; return undefined })

const forget = () => { made.clear(); held.length = 0 }
let drops = 0
/** Lets the pipelines kept ready go, and ends the warm-ups under way: the next draw or warm-up makes them again. */
export const dropWarm = () => { drops++; forget() }

/** Whether a warm-up may go on: nothing was let go since it began, and the device is still the one in use. */
const wanted = (since: number, device: Device) => since === drops && raw === device
const keep = (pipeline: object, since: number, device: Device) => { if (wanted(since, device)) held.push(pipeline) }

/** The coming draw's pipelines are recorded as `draw`'s until savePipelines. */
export const recordDraw = (draw: Draw) => { recording = draw }

/** Recipes not made yet, newest first, of `only` that kind of draw when given. */
const due = (only?: Draw) => [...recipes].reverse().filter(([json, r]) => !made.has(json) && (!only || r.draw === only))

/** Makes recorded pipelines not made yet, newest first: all at once, or with `busy` CHUNK at a time until it says true. */
export async function warmPipelines(only?: Draw, busy?: () => boolean) {
  const since = drops
  await Promise.all([load(), gpuDevice()])
  const device = raw
  if (!device || !wanted(since, device)) return
  const modules = new Map<string, object>()
  const todo = due(only), step = busy ? CHUNK : todo.length
  for (let i = 0; i < todo.length; i += step) {
    if (busy?.() || !wanted(since, device)) return
    device.pushErrorScope('validation')
    let chunk: Promise<void>[]
    try {
      chunk = todo.slice(i, i + step).flatMap(([json, r]) => {
        if (made.has(json)) return [] // another warm-up made it meanwhile
        made.add(json)
        const d = rebuild(device, json, modules)
        return d ? [(r.kind === 'render' ? device.createRenderPipelineAsync(d) : device.createComputePipelineAsync(d)).then(p => keep(p, since, device), () => undefined)] : []
      })
    } finally {
      void device.popErrorScope().catch(() => undefined)
    }
    if (busy) await Promise.all(chunk)
  }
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
  const before = { raw, recording, recipes: [...recipes], codes: [...codes], held: [...held], made: [...made] }
  record(fake)
  fake.createRenderPipeline({ label: 'other', vertex: { module: fake.createShaderModule({ code: '@vertex fn o() {}' }), entryPoint: 'o' } })
  console.assert(recipes.size === before.recipes.length, 'gpuWarm: a pipeline made outside a preview draw is not recorded')
  recordDraw('still')
  fake.createRenderPipeline({ label: 'still', vertex: { module: fake.createShaderModule({ code: '@vertex fn s() {}' }), entryPoint: 's' } })
  recordDraw('dance')
  const vertex = { module: fake.createShaderModule({ code: '@vertex fn v() {}' }), entryPoint: 'v' }
  const layout = fake.createPipelineLayout({ bindGroupLayouts: [fake.createBindGroupLayout({ entries: [{ binding: 0, visibility: 1, buffer: {} }] })] })
  fake.createRenderPipeline({ label: 'mesh', layout, vertex, primitive: { topology: 'triangle-list' } })
  const json = [...recipes.keys()].pop() ?? ''
  console.assert(due('dance').every(([, r]) => r.draw === 'dance') && due('dance').some(([k]) => k === json) && due().length > due('dance').length, 'gpuWarm: a dance warms only dance pipelines, an idle warm-up all')
  const again = rebuild(raw!, json, new Map())
  console.assert(JSON.stringify(again) === JSON.stringify({ layout, vertex, primitive: { topology: 'triangle-list' } }), 'gpuWarm: a recorded pipeline is made again with the same shader, layout, and state, without its label')
  codes.delete(JSON.parse(json).vertex.module.$code)
  console.assert(rebuild(raw!, json, new Map()) === null, 'gpuWarm: a recipe whose shader was not kept is skipped')
  const since = drops, device = raw!, had = held.length
  keep({}, since, device)
  console.assert(held.length === had + 1, 'gpuWarm: a finished pipeline is kept')
  dropWarm()
  keep({}, since, device)
  console.assert(held.length === 0 && !wanted(since, device), 'gpuWarm: a pipeline that finishes after the game started is not kept')
  record({ ...fake } as Device)
  keep({}, drops, device)
  console.assert(held.length === 0, 'gpuWarm: nor one of a device that is gone')
  held.push(...before.held); before.made.forEach(m => made.add(m))
  raw = before.raw
  recording = before.recording
  recipes.clear(); before.recipes.forEach(([k, v]) => recipes.set(k, v))
  codes.clear(); before.codes.forEach(([k, v]) => codes.set(k, v))
}
