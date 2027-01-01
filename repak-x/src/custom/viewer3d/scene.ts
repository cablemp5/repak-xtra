// repakxtra: the Rotate in 3D scene for one preview kit export; files come over IPC as bytes, so no new CSP source is needed
import * as THREE from 'three/webgpu'
import { uniform, lights, vec3, vec4, uv, smoothstep, length, float } from 'three/tsl'
import { GLTFLoader } from 'three/examples/jsm/loaders/GLTFLoader.js'
import { OrbitControls } from 'three/examples/jsm/controls/OrbitControls.js'
import { invoke } from '@tauri-apps/api/core'
import { fabricGlow, recipeOf, toonMaterial, fxGlow, proceduralEye, jellyGalaxyMaterial, isGalaxy, isJellyGalaxy, FX_TEXTURES, fxColor, isFire, fireMaterial, outlineShell, isRimSlot, rimSlotMaterial, SHOW_RIM, type Mat, type Kit, type ShowRim } from './toon'
import { studioLights, portrait, posed, fittedLegs, danceCrop, dancePlayer, type Crop } from './studio'
import { lobbyPhysics, type PhysicsData } from './physics'
import { flameSheet, isCrystal, isFoxTail, isFlipbook, isHairCard, isEyeShadow, isEyeGlint, crystalMaterial, foxTailMaterial, flipbookMaterial, asHairCard, eyeShadowMaterial, eyeGlintMaterial, furShells } from './special'
import { postChain, type RimBand } from './post'
import { gpuDevice } from './gpuWarm'
import { pictureStore } from './pictures'
import { viewerLook, LOOK_SWITCHES, OUTLINE_EVENT } from '../viewerOutline'
import { rest } from '../idlePause'

type Track = { b: string; m: number; q: number; qo: number; t: number; to: number; rq: number[]; rt: number[] }
type Idle = { v: number; anim?: string; frames?: number; seconds?: number; bin?: string; tracks?: Track[]; none?: string }
type Prop = { glb: string; bone: string; t?: number[]; q?: number[]; idle?: string | null }
/** cosmic: a part draws the game's galaxy material, which the viewer only approximates (the window says so). */
export type Viewer = { rates?: Set<number>; effectFrame?: (seconds: number, width?: number, height?: number) => HTMLCanvasElement; paint?: (dt: number) => HTMLCanvasElement; dance?: ReturnType<typeof dancePlayer>; dispose: () => void; reset: () => void; cosmic: boolean; pause: (paused: boolean) => void; hold: (held: boolean) => void; lost: Promise<void>; mesh?: string }
/** pause draws nothing; hold freezes the idle while turning; lost resolves on device loss or disposal */

const FPS = 60
/** one lobby rig light in three's units: intensity Unreal's / PI, linear color, a quaternion whose +X is where it shines */
type RigLight = {
  name?: string; kind: 'directional' | 'spot' | 'hemisphere'; color: number[]; intensity: number; castShadow?: boolean
  quaternion?: number[]; position?: number[]; range?: number; outerConeAngle?: number; innerConeAngle?: number
  specularScale?: number; sourceAngle?: number; softSourceAngle?: number; groundColor?: number[]
}
// Black Panther's default rig, used when the export has no rig.json
const RIG: RigLight[] = [
  { name: 'Main_Light', kind: 'directional', color: [1, 1, 1], intensity: 1.5915494, castShadow: true, quaternion: [0.2140097, -0.4846465, 0.13927144, -0.8366128], sourceAngle: 0.5357 },
  { name: 'Rim_Light_02', kind: 'directional', color: [0.13013649, 0.82278585, 0.8962694], intensity: 3.1830988, castShadow: true, quaternion: [0.14521325, -0.9025729, -0.1546556, 0.3746423], sourceAngle: 0.5 },
  { name: 'Fill_Light', kind: 'spot', color: [1, 1, 1], intensity: 3.1830988, castShadow: false, quaternion: [-0.71785927, -0.12873343, 0.27938402, -0.62454015], position: [-1.6799382, 2.418698, 1.9985989], range: 20, innerConeAngle: 0, outerConeAngle: 60 },
  { name: 'Rim_Light_01', kind: 'directional', color: [1, 0.7304609, 0.30946895], intensity: 3.1830988, castShadow: true, quaternion: [0.013449855, 0.43816805, 0.26260704, -0.85957277], sourceAngle: 0.5357, specularScale: 0.5 },
]
// start view: the game's Hero Profile camera angle, from 4.3 m instead of 3 m so the whole model and its feet fit
const START_TURN = -Math.atan2(0.454, 3.315)
const START = { position: [4.3 * Math.sin(START_TURN), 1.25, 4.3 * Math.cos(START_TURN)], target: [0, 0.95, 0], hfov: 60 }
// Slots the game draws only in effects or as shells around the body (the kit's still render hides them too)
const HIDE = /armou?r|shell|lod|rim/i

const viewerBytes = (key: string, file: string) => invoke<ArrayBuffer>('get_viewer_file', { key, file })

/** the texture for one role: effect textures under /VFX/ never stand in, since a noise map listed first made a face draw black and white */
const pick = (t: Record<string, string>, keys: string[], byParam: RegExp, byName: RegExp) => {
  // A cleared input must not be restored by an inherited alias or a filename guess.
  if (keys.some(k => t[k] === null)) return undefined
  const ok = ([, v]: [string, string]) => !/\/VFX\//i.test(v)
  // a glitter's flicker map is no glow map: picked as one, it drew bright stars at full strength
  const rows = Object.entries(t).filter(r => r[1] && ok(r) && !/flicker/i.test(r[0]))
  return keys.map(k => t[k]).find(v => v && ok(['', v]))
    ?? rows.find(([k]) => byParam.test(k))?.[1] ?? rows.find(([, v]) => byName.test(v.split('/').pop() ?? ''))?.[1]
}

type PosterPool = {
  host: HTMLDivElement
  renderer: InstanceType<typeof THREE.WebGPURenderer>
  scene: InstanceType<typeof THREE.Scene>
  camera: InstanceType<typeof THREE.PerspectiveCamera>
  post: ReturnType<typeof postChain> | null
  postKey: string | null
  rimOn: ReturnType<typeof uniform>
  bands: (RimBand & { to: InstanceType<typeof THREE.Vector3> })[]
  lost: boolean
  busy: boolean
  disposeAfter: boolean
  onLost: (() => void) | null
}

const POSTER_WIDTH = 1280
const POSTER_HEIGHT = 1810
const POSTER_IDLE_MS = 15_000
let posterPool: PosterPool | null = null
// oxlint-disable-next-line no-restricted-globals -- the type of the idle timer below
let posterIdleTimer: ReturnType<typeof setTimeout> | null = null

function clearPosterIdleTimer() {
  if (posterIdleTimer !== null) {
    clearTimeout(posterIdleTimer)
    posterIdleTimer = null
  }
}

function clearScene(scene: InstanceType<typeof THREE.Scene>) {
  scene.matrixWorldAutoUpdate = true
  // lights' shadow maps too: on the shared GPU device nothing frees them with the renderer
  scene.traverse((o: { geometry?: { dispose: () => void }; isLight?: boolean; shadow?: { dispose?: () => void }; dispose?: () => void }) => {
    o.geometry?.dispose()
    if (o.isLight) {
      o.shadow?.dispose?.()
      o.dispose?.()
    }
  })
  scene.clear()
  scene.environment = null
  scene.background = null
  scene.overrideMaterial = null
  scene.fog = null
}

function destroyPosterPool(pool: PosterPool) {
  clearPosterIdleTimer()
  if (posterPool === pool) posterPool = null
  pool.onLost = null
  clearScene(pool.scene)
  pool.post?.dispose()
  pool.post = null
  pool.postKey = null
  pool.bands = []
  if (pool.renderer.initialized) pool.renderer.dispose()
  else pool.renderer.init().then(() => pool.renderer.dispose(), () => undefined)
  pool.renderer.domElement.remove()
  pool.host.remove()
}

function schedulePosterIdleDispose() {
  clearPosterIdleTimer()
  // oxlint-disable-next-line no-restricted-globals -- a real delay: an idle poster renderer is freed after a while
  posterIdleTimer = setTimeout(() => {
    posterIdleTimer = null
    if (posterPool && !posterPool.busy) destroyPosterPool(posterPool)
  }, POSTER_IDLE_MS)
}

/** Disposes the shared offscreen poster WebGPURenderer, post-processing chain, and hidden host div. */
export function disposePosterRenderer() {
  clearPosterIdleTimer()
  if (!posterPool) return
  if (posterPool.busy) {
    posterPool.disposeAfter = true
    return
  }
  destroyPosterPool(posterPool)
}

function installPreviewBufferNamer(renderer: InstanceType<typeof THREE.WebGPURenderer>) {
  // Three names unnamed WGSL buffers by global ID, forcing identical skinning shaders to recompile.
  if (!renderer.backend.isWebGPUBackend) return
  renderer.debug.onNodeBuilderCreated = (builder: {
    getUniformFromNode: (node: object, type: string, stage: string, name?: string | null) => unknown
  }) => {
    const uniformFromNode = builder.getUniformFromNode.bind(builder)
    const names = new Map<object, string>()
    builder.getUniformFromNode = (node, type, stage, name) => {
      if (type === 'buffer' && !name) {
        if (!names.has(node)) names.set(node, 'previewBuffer' + names.size)
        name = names.get(node)
      }
      return uniformFromNode(node, type, stage, name)
    }
  }
}

let posterMaking: Promise<void> | null = null
/** Builds the poster renderer and its no-rim post chain while the reader still mounts, so the first draw skips both. */
export function preparePosterRenderer() {
  if (posterPool || posterMaking) return
  posterMaking = acquirePosterPool().then(async pool => {
    try {
      pool.renderer.setPixelRatio(1)
      pool.renderer.setSize(POSTER_WIDTH, POSTER_HEIGHT, false) // the bloom sizes its kernels from it, as a draw's resize() does
      pool.post = postChain(pool.renderer, pool.scene, pool.camera, SHOW_RIM, pool.rimOn, pool.bands, true, false)
      pool.postKey = 'norim'
      await pool.post.compile()
      pool.post.render()
    } finally {
      pool.busy = false
      if (pool.lost || pool.disposeAfter) destroyPosterPool(pool)
      else schedulePosterIdleDispose()
    }
  }).catch(() => undefined).finally(() => { posterMaking = null })
}

async function acquirePosterPool(): Promise<PosterPool> {
  await posterMaking // a pool being prepared is waited for, never made twice
  clearPosterIdleTimer()
  if (posterPool && posterPool.lost) destroyPosterPool(posterPool)
  if (posterPool) {
    const pool = posterPool
    pool.busy = true
    pool.disposeAfter = false
    clearScene(pool.scene)
    pool.renderer.setClearColor(0x000000, 0)
    pool.camera.position.set(0, 0, 0)
    pool.camera.rotation.set(0, 0, 0)
    pool.camera.quaternion.identity()
    pool.camera.up.set(0, 1, 0)
    pool.camera.fov = 36
    pool.camera.aspect = 1
    pool.camera.near = 0.05
    pool.camera.far = 100
    pool.camera.zoom = 1
    pool.camera.updateProjectionMatrix()
    pool.camera.updateMatrixWorld(true)
    return pool
  }
  const host = document.createElement('div')
  host.style.cssText = `position:fixed;left:-2000px;top:0;width:${POSTER_WIDTH}px;height:${POSTER_HEIGHT}px;pointer-events:none`
  document.body.append(host)
  const renderer = new THREE.WebGPURenderer({ alpha: true, powerPreference: 'high-performance', device: await gpuDevice() } as never)
  renderer.outputColorSpace = THREE.SRGBColorSpace
  renderer.toneMapping = THREE.NoToneMapping // the post chain tone maps
  renderer.setClearColor(0x000000, 0)
  renderer.shadowMap.enabled = true
  renderer.shadowMap.type = THREE.PCFShadowMap
  renderer.setPixelRatio(1)
  renderer.domElement.className = 'v3d-canvas'
  host.appendChild(renderer.domElement)
  try {
    await renderer.init()
  } catch (e) {
    if (renderer.initialized) renderer.dispose()
    renderer.domElement.remove()
    host.remove()
    throw e
  }
  installPreviewBufferNamer(renderer)
  const pool: PosterPool = {
    host,
    renderer,
    scene: new THREE.Scene(),
    camera: new THREE.PerspectiveCamera(36, 1, 0.05, 100),
    post: null,
    postKey: null,
    rimOn: uniform(0),
    bands: [],
    lost: false,
    busy: true,
    disposeAfter: false,
    onLost: null,
  }
  void (renderer.backend as { device?: { lost?: Promise<unknown> } }).device?.lost?.then(() => {
    pool.lost = true
    pool.onLost?.()
    if (posterPool === pool && !pool.busy) destroyPosterPool(pool)
  })
  posterPool = pool
  return pool
}

/** builds the viewer in host, resolving once the first frame is drawn; still stops the idle for reduced motion */
export async function createViewer(host: HTMLElement | null, key: string, still: boolean, live: () => boolean = () => true,
  onStep: (done: number, text: string) => void = () => {}, preview?: { poster?: (canvas: HTMLCanvasElement, crop?: Crop) => void; rim?: boolean; scale?: number; pooled?: boolean; offline?: { width: number; height: number; read: typeof viewerBytes; backend: (value: unknown) => void } }): Promise<Viewer> {
  const offline = preview?.offline
  const pool = !offline && preview?.pooled ? await acquirePosterPool() : null
  const targetHost = pool ? pool.host : host
  const bytes = offline?.read ?? viewerBytes
  const readJson = async <T,>(id: string, file: string): Promise<T> => JSON.parse(new TextDecoder().decode(await bytes(id, file))) as T
  const owned: { dispose?: () => void; close?: () => void }[] = [] // GPU textures, materials, bitmaps: freed on dispose
  const renderer = pool ? pool.renderer : new THREE.WebGPURenderer({ ...(offline ? { canvas: new OffscreenCanvas(1, 1) } : {}), alpha: true, powerPreference: 'high-performance', device: await gpuDevice() } as never)
  if (pool) {
    renderer.setPixelRatio(preview?.scale ?? 1)
  } else {
    renderer.outputColorSpace = THREE.SRGBColorSpace
    renderer.toneMapping = THREE.NoToneMapping // the post chain tone maps
    renderer.setClearColor(0x000000, 0)
    renderer.shadowMap.enabled = true
    renderer.shadowMap.type = THREE.PCFShadowMap
    renderer.setPixelRatio(preview ? (preview.scale ?? 1) : Math.min(window.devicePixelRatio || 1, 1.5)) // the 4x MSAA targets grow with it: 2 doubled the memory of two live views for little sharper edges
    renderer.domElement.className = 'v3d-canvas'
    host?.appendChild(renderer.domElement)
  }
  const scene = pool ? pool.scene : new THREE.Scene()
  const camera = pool ? pool.camera : new THREE.PerspectiveCamera(36, 1, 0.05, 100)
  const look = preview ? { outline: false, sound: false, rim: !!preview.rim } : viewerLook()
  const kit: Kit = { studio: !!preview, owned, ramps: new Map(), outline: uniform(look.outline ? 1 : 0), outlineDist: uniform(4.3), rim: SHOW_RIM, shells: [] }
  const rimOn = pool ? pool.rimOn : uniform(look.rim ? 1 : 0)
  rimOn.value = look.rim ? 1 : 0
  const bands: (RimBand & { to: InstanceType<typeof THREE.Vector3> })[] = [] // the rig's rim lights (post.ts showRim)
  let post: ReturnType<typeof postChain> | null = null
  // the Look switches: the outline, and the rim light (the show rim band and the rig's Rim_Light_* lights)
  const onOutline = () => {
    const l = viewerLook()
    kit.outline.value = l.outline ? 1 : 0
    kit.shells.forEach(s => { s.visible = l.outline })
    rimOn.value = l.rim ? 1 : 0
    if (l.sound && !soundOn) lastCue = -1 // switched on mid-loop: the next cue plays, not one already passed
    soundOn = l.sound
    schedule()
  }
  const controls = new OrbitControls(camera, (offline || pool) ? undefined : renderer.domElement)
  controls.enabled = !preview
  let disposed = false, paused = false, held = false, raf = 0, last = 0, onScreen = true, mixer: InstanceType<typeof THREE.AnimationMixer> | null = null
  // lobby idle sound cues play when the idle's clock passes them, through one AudioContext made on first use
  let soundOn = look.sound, lastCue = -1, idleAction: { time: number } | null = null, audio: AudioContext | null = null
  let cues: { t: number; file: string }[] = []
  const clips = new Map<string, Promise<AudioBuffer | null>>()
  const playCue = (file: string) => {
    audio ??= new AudioContext()
    const ctx = audio
    if (!clips.has(file)) clips.set(file, bytes(key, file).then(b => ctx.decodeAudioData(b)).catch(() => null))
    void clips.get(file)!.then(buf => {
      if (!buf || disposed || ctx.state === 'closed') return
      const src = ctx.createBufferSource()
      src.buffer = buf
      const half = ctx.createGain() // half the cue's own level: at full it drowned the app's own sounds
      half.gain.value = 0.5
      src.connect(half).connect(ctx.destination)
      src.start()
    })
  }
  const soundTick = () => {
    if (!idleAction || !cues.length) return
    const t = idleAction.time
    if (soundOn && lastCue >= 0) for (const c of cues) if (lastCue <= t ? lastCue < c.t && c.t <= t : c.t > lastCue || c.t <= t) playCue(c.file)
    lastCue = t
  }
  const mixers: InstanceType<typeof THREE.AnimationMixer>[] = []
  const clock = new THREE.Clock()
  const io = (offline || pool) ? null : new IntersectionObserver(([e]) => { onScreen = !!e?.isIntersecting; schedule() })
  const ro = (offline || pool) ? null : new ResizeObserver(() => { resize(); schedule() })
  const onVisible = () => { clock.getDelta(); schedule() }
  let unrest: (() => void) | undefined
  let tick: (now: number) => void = () => {} // set once the model is in
  // raf clears before tick runs; a frame asked for while the model loads would keep raf set and freeze the view
  const schedule = () => { if (!offline && !pool && !raf && !disposed) raf = requestAnimationFrame(now => { raf = 0; tick(now) }) }
  const resize = () => {
    const w = offline?.width ?? Math.max(1, targetHost!.clientWidth)
    const h = offline?.height ?? (preview ? Math.round(w * 905 / 640) : Math.max(1, targetHost!.clientHeight))
    renderer.setSize(w, h, false)
    camera.aspect = w / h
    // the game viewer's "centered" fov: 60 degrees across, narrower windows keep the 16:9 height
    camera.fov = preview ? 360 / Math.PI * Math.atan(18 / 85) : (360 / Math.PI) * Math.atan(Math.tan((START.hfov * Math.PI) / 360) / Math.max(camera.aspect, 16 / 9))
    camera.updateProjectionMatrix()
    post?.resize()
  }

  let finish: (() => void) | undefined
  const dispose = () => {
    if (disposed) return
    disposed = true
    if (pool) pool.onLost = null
    finish?.() // release the card's listener even if the shared device outlives the grid
    if (raf) cancelAnimationFrame(raf)
    io?.disconnect(); ro?.disconnect()
    if (!offline && !pool) document.removeEventListener('visibilitychange', onVisible)
    unrest?.()
    if (!preview) window.removeEventListener(OUTLINE_EVENT, onOutline)
    if (!offline && !pool) controls.dispose()
    mixers.forEach(m => m.stopAllAction())
    clearScene(scene)
    owned.forEach(x => { x.dispose?.(); x.close?.() })
    void audio?.close().catch(() => undefined)
    if (pool) {
      if (!pool.lost && renderer.initialized) {
        const size = renderer.getSize(new THREE.Vector2())
        if (size.x !== POSTER_WIDTH || size.y !== POSTER_HEIGHT) {
          renderer.setSize(POSTER_WIDTH, POSTER_HEIGHT, false)
          pool.post?.resize()
        }
      }
      pool.busy = false
      if (pool.lost || pool.disposeAfter || !renderer.initialized) destroyPosterPool(pool)
      else schedulePosterIdleDispose()
    } else {
      post?.dispose()
      if (renderer.initialized) renderer.dispose()
      else renderer.init().then(() => renderer.dispose(), () => undefined) // closed mid-start: free the GPU device once it exists
      if (!offline) renderer.domElement.remove()
    }
  }

  try {
    onStep(0, 'Reading the model')
    if (!pool) {
      await renderer.init()
      if (offline) {
        if (!renderer.backend.isWebGPUBackend) throw new Error('Offline WebGPU unavailable')
        offline.backend(renderer.backend)
      }
      if (preview?.poster) installPreviewBufferNamer(renderer)
    }
    const model = await readJson<{ glb: string; mesh?: string; target?: string; dance?: number; hide?: string[]; camera?: Crop; effects?: boolean }>(key, 'model.json')
    if (preview?.poster && model.effects && !model.dance) {
      kit.effectClock = uniform(0)
      kit.rates = new Set()
      kit.drift = new Set()
    }
    const dancing = Boolean(preview && model.dance)
    kit.dancing = dancing
    let dance: ReturnType<typeof dancePlayer> | undefined, crop: Crop | undefined
    // the small files are read beside the model and used in their own order below
    const early = <T,>(file: string, none: T): Promise<T> => dancing ? Promise.resolve(none) : readJson<T>(key, file).catch(() => none)
    const showRim = early<Partial<ShowRim>>('showrim.json', {}), idleRead = early<Idle | null>('idle.json', null)
    const soundsRead = early<{ t: number; file: string }[]>('sounds.json', []), propsRead = early<Prop[]>('props.json', [])
    const physicsRead = early<PhysicsData>('physics.json', {}), rigRead = early<RigLight[]>('rig.json', RIG)
    const idleBin = idleRead.then(i => i?.tracks && i.bin ? bytes(key, i.bin) : null)
    const readProp = (p: Prop) => {
      const dir = p.idle?.replace(/\/idle\.json$/, '')
      const glb = bytes(key, p.glb), idle = dir ? readJson<Idle>(key, p.idle!).catch(() => null) : Promise.resolve(null)
      const bin = idle.then(i => i?.tracks && i.bin ? bytes(key, `${dir}/${i.bin}`) : null)
      glb.catch(() => undefined); bin.catch(() => undefined)
      return { glb, idle, bin }
    }
    const PROP = /^props\/[\w.-]+\.glb$/i
    const propFiles = propsRead.then(props => props.slice(0, 4).map(p => PROP.test(p.glb) ? readProp(p) : null)) // four at a time at most: a lobby has one or two
    idleBin.catch(() => undefined); propFiles.catch(() => undefined) // a failed read is reported where its part is put on
    const [texMap, gltf] = await Promise.all([
      dancing ? {} as Record<string, string> : readJson<Record<string, string>>(key, 'textures.json').catch(() => ({} as Record<string, string>)),
      bytes(key, model.glb).then(parseGlb),
    ])
    const check = () => { if (disposed || !live()) throw new Error('closed') }
    check()
    const root = gltf.scene
    scene.add(root)
    const pictures = pictureStore(async (file, wanted) => {
      const png = new Blob([await viewerBytes(key, file)], { type: 'image/png' })
      return wanted() ? createImageBitmap(png, { colorSpaceConversion: 'none', premultiplyAlpha: 'none' }) : null
    }, live)
    owned.push(pictures)
    const textures = new Map<string, Promise<unknown | null>>()
    let asked = 0, loaded = 0 // textures, for the loader's step
    const counted = () => onStep(0.1 + 0.6 * (++loaded / Math.max(asked, 1)), `Loading textures (${loaded} of ${asked})`)
    const tex = (path: string | undefined, color: boolean, normal = false, channel = 0) => {
      if (!path) return Promise.resolve(null)
      const file = texMap[path.split('.')[0] ?? '']
      if (!file) return Promise.resolve(null)
      const id = `${file}|${color}|${normal}|${channel}`
      if (!textures.has(id)) {
        asked++
        textures.set(id, pictures.get(file).then(image => { const t = textureOf(image, color, normal, channel); owned.push(t); return t }).catch(e => { if (!disposed && live()) console.warn('[viewer3d] texture', file, e); return null }).finally(counted))
      }
      return textures.get(id)!
    }
    const materials = new Map<string, Promise<Mat | null>>()
    const matOf = (name: string) => {
      if (!materials.has(name)) materials.set(name, readJson<Mat>(key, `Materials/${name}.json`).catch(() => null))
      return materials.get(name)!
    }
    if (!dancing) kit.rim = { ...SHOW_RIM, ...await showRim } // the skin's own, else Black Panther's
    if (dancing) {
      const gray = new THREE.MeshStandardNodeMaterial({ color: new THREE.Color(.32, .32, .34), roughness: .67 })

      owned.push(gray)
      root.traverse((mesh: InstanceType<typeof THREE.Mesh>) => {
        if (!mesh.isMesh) return
        const old = mesh.material
        mesh.frustumCulled = false
        mesh.visible = !HIDE.test(old.name) && old.name !== 'None' && !/MI_Punches/.test(old.name) && !model.hide?.includes(old.name)
        old.dispose()
        mesh.material = gray
      })
    } else await dress(root, matOf, tex, kit)
    check()
    onStep(0.75, 'Setting up the stage')
    const bones = boneMap(root)
    const pose = preview && portrait(bones)
    const refPose = new Map([...bones].map(([n, b]) => [n, b.quaternion.clone()])) // before the idle moves them: a pose driver may read its source from it
    const idle = await idleRead
    if (dancing) {
      if (model.dance !== 1 && model.dance !== 2) throw new Error('Invalid dance length')
      const clips = await Promise.all(Array.from({ length: model.dance }, async (_, i) => {
        const info = await readJson<Idle>(key, i + '/idle.json')
        if (!info.tracks?.length || !info.frames || info.frames < 2 || !info.seconds || info.seconds <= 0) throw new Error('Missing dance frames')
        const clip = clipOf(info, await bytes(key, i + '/idle.bin'), bones)
        if (!clip.tracks.length) throw new Error('No matching animation bones')
        return { clip, frames: info.frames }
      }))
      // Untracked bones still follow their parents. Only their local transforms stay fixed.
      const animated = new Set<string>()
      for (const { clip } of clips) for (const track of clip.tracks) animated.add(track.name.split('.')[0])
      for (const bone of bones.values()) if (!animated.has(bone.name)) {
        bone.updateMatrix()
        bone.matrixAutoUpdate = false
      }
      const player = new THREE.AnimationMixer(root)
      mixers.push(player)
      if (!clips[0]) throw new Error('Missing dance intro')
      player.clipAction(clips[0].clip).play()
      player.update(0)
      crop = model.camera ?? await danceCrop(root, player, clips, (pose?.()[3] ?? 0) + Math.PI / 12, check)
      dance = dancePlayer(player, clips)
    } else if (idle?.tracks && idle.bin) {
      mixer = new THREE.AnimationMixer(root)
      mixers.push(mixer)
      idleAction = mixer.clipAction(clipOf(idle, (await idleBin)!, bones, preview ? fittedLegs(bones, idle.tracks) : undefined)).play()
      cues = await soundsRead
    }
    // the lobby weapon (Punisher's gun): its own glb hung at the body bone's socket, playing its own idle in step
    for (const [i, p] of (await propsRead).entries()) {
      const bone = bones.get(THREE.PropertyBinding.sanitizeNodeName(p.bone).toLowerCase())
      if (!bone || !PROP.test(p.glb)) continue
      try {
        const files = (await propFiles)[i] ?? readProp(p)
        const g = await parseGlb(await files.glb)
        const proot = g.scene
        await dress(proot, matOf, tex, kit)
        if (p.t?.length === 3) proot.position.fromArray(p.t)
        if (p.q?.length === 4) proot.quaternion.fromArray(p.q).normalize()
        bone.add(proot)
        const pi = await files.idle
        if (pi?.tracks && pi.bin) {
          const m = new THREE.AnimationMixer(proot)
          mixers.push(m)
          m.clipAction(clipOf(pi, (await files.bin)!, boneMap(proot))).play()
        }
      } catch (e) { console.warn('[viewer3d] lobby weapon left out', e) } // never fatal: the body still shows
    }
    mixers.forEach(m => m.update(0))
    // the lobby physics and pose drivers (hair, skirt, cape, ornaments), run after the idle each frame
    const physics = mixer ? lobbyPhysics(root, await physicsRead, bones, refPose) : null
    check()

    // the rig turns with the camera: fixed to the model, the rim lights washed the hero's back. shortcut: stage lights are not exported
    const rigData = await rigRead
    const rigGroup = new THREE.Group()
    scene.add(rigGroup)
    const skin = /\/Characters\/(\d+)\/(\d+)\//.exec(model.target ?? model.mesh ?? '')
    const sky: RigLight[] = skin && skin[2] !== skin[1] + '001' ? [{ name: 'sky', kind: 'hemisphere', color: [1, 1, 1], groundColor: [0.1458, 0.139, 0.142], intensity: 0.4775 }] : []
    const rig = [...(Array.isArray(rigData) && rigData.length ? rigData : RIG), ...sky].map(l => {
      // a rim light also draws its band on the edges facing it (post.ts showRim). Stills and clips keep the studio lamps in its place
      if (l.kind === 'directional' && /rim/i.test(l.name ?? '')) {
        const to = new THREE.Vector3(-1, 0, 0).applyQuaternion(new THREE.Quaternion().fromArray(l.quaternion ?? [0, 0, 0, 1])).normalize()
        // color capped at full strength and scaled 0.75: the game's bands read at about 0.6 of the light's color on screen
        bands.push({ to, dir: uniform(to.clone()), color: l.color.map(c => c * Math.min(l.intensity, 1) * 0.75) })
        if (preview) return null
      }
      const color = new THREE.Color().setRGB(l.color[0], l.color[1], l.color[2], THREE.LinearSRGBColorSpace)
      if (l.kind === 'hemisphere') {
        const g = l.groundColor ?? [0, 0, 0]
        const sky = new THREE.HemisphereLight(color, new THREE.Color().setRGB(g[0], g[1], g[2], THREE.LinearSRGBColorSpace), l.intensity)
        scene.add(sky)
        return sky
      }
      const outer = l.outerConeAngle ?? 44
      const penumbra = outer > 0 && l.innerConeAngle !== undefined ? Math.min(1, Math.max(0, 1 - l.innerConeAngle / outer)) : 0
      const light = l.kind === 'spot'
        ? new THREE.SpotLight(color, l.intensity, l.range ?? 10, (outer * Math.PI) / 180, penumbra, 2)
        : new THREE.DirectionalLight(color, l.intensity)
      if (l.quaternion?.length === 4) light.quaternion.fromArray(l.quaternion)
      if (l.position?.length === 3) light.position.fromArray(l.position)
      light.add(light.target)
      light.target.position.set(1, 0, 0) // Unreal lights shine along their local +X
      light.userData.specularScale = l.specularScale ?? 1
      light.userData.intensity = l.intensity
      if (!dancing && l.castShadow && l.kind === 'directional') shadowed(light, l.sourceAngle, l.softSourceAngle) // a spot's shadow is not drawn
      rigGroup.add(light)
      return light
    })
    crop ??= pose?.(root)
    const fit = frame(root, camera, controls)
    if (preview && !crop) {
      // Without a head and pelvis, frame the upper body from the posed mesh bounds.
      const height = (fit.y - fit.floor) * 1.36
      const span = Math.max(height * 1.035, fit.width * .8 * 905 / 640)
      crop = [fit.x, fit.y * 2 - fit.floor + height * .035 - span * .535, fit.z, 0, span * 85 / 36 + fit.depth / 2]
    }
    if (preview) studioLights(scene, rig, crop?.[3] ?? 0, dancing)
    kit.outlineDist.value = fit.dist
    if (preview) for (const light of rig) if (light?.castShadow) {
      light.shadow.normalBias = .006
      light.shadow.bias = -.0003
      light.shadow.radius += 3
    }
    const lit = lights(rig.filter(Boolean))
    root.traverse((o: InstanceType<typeof THREE.Mesh>) => {
      if (!o.isMesh || o.userData.outline || o.userData.rimShell) return
      const mats = Array.isArray(o.material) ? o.material : [o.material]
      const solid = (m: { visible: boolean; userData: { fire?: boolean } }) => m.visible && !m.userData.fire
      mats.forEach((m: { lightsNode: unknown }) => { m.lightsNode = lit })
      o.castShadow = o.receiveShadow = !dancing && mats.some(solid) // the rig shadows the model too (its fires cast none)
      if (!preview && o.userData.outlineFrom) outlineShell(kit, o, o.userData.outlineFrom)
    })
    if (!preview) window.addEventListener(OUTLINE_EVENT, onOutline)
    // the stage is one soft shadow that only darkens the floor, so no lit ring shows. shortcut: a blob the footprint's width, not the outline
    const r = Math.max(0.5, fit.radius * 1.15)
    const disc = new THREE.CircleGeometry(r, 64)
    disc.rotateX(-Math.PI / 2)
    const d = length(uv().sub(0.5)).mul(2) // 0 at the center, 1 at the edge
    const shadowMat = new THREE.MeshBasicNodeMaterial({ transparent: true, depthWrite: false })
    shadowMat.colorNode = vec4(0, 0, 0, float(1).sub(smoothstep(0, 1, d)).pow(2).mul(0.6))
    const blob = new THREE.Mesh(disc, shadowMat)
    blob.position.set(0, fit.floor + 0.0005, 0)
    blob.renderOrder = -1
    if (!preview) scene.add(blob)
    owned.push(disc, shadowMat)
    const up = new THREE.Vector3(0, 1, 0)
    const follow = () => {
      const turn = Math.atan2(camera.position.x, camera.position.z) - START_TURN // none at the start view
      rigGroup.rotation.y = turn
      for (const b of (pool ? pool.bands : bands)) (b.dir as unknown as { value: InstanceType<typeof THREE.Vector3> }).value.copy(b.to).applyAxisAngle(up, turn)
    }
    // left drag turns, middle (or right) drag moves the model in the frame, the wheel zooms
    controls.enablePan = true
    controls.screenSpacePanning = true
    controls.mouseButtons = { LEFT: THREE.MOUSE.ROTATE, MIDDLE: THREE.MOUSE.PAN, RIGHT: THREE.MOUSE.PAN }
    if (!offline && !pool) {
      renderer.domElement.addEventListener('mousedown', (e: MouseEvent) => { if (e.button === 1) e.preventDefault() }) // no autoscroll
      renderer.domElement.addEventListener('contextmenu', (e: MouseEvent) => e.preventDefault())
      renderer.domElement.addEventListener('dblclick', () => { fit.reset(); schedule() })
    }
    controls.enableDamping = true
    controls.dampingFactor = 0.25
    controls.minPolarAngle = 0 // straight above to straight below
    controls.maxPolarAngle = Math.PI
    if (!offline && !pool) controls.addEventListener('change', () => schedule())
    if (host && !preview?.poster) { io?.observe(host); ro?.observe(host) }
    if (!offline && !pool) { document.addEventListener('visibilitychange', onVisible); unrest = rest.subscribe(onVisible) }
    resize() // first: the bloom sizes its kernels from the real canvas
    if (crop) {
      const [x, y, z, angle, distance] = crop
      controls.minDistance = .1
      controls.maxDistance = 60
      controls.maxTargetRadius = 100
      controls.target.set(x, y, z)
      camera.position.set(x + Math.sin(angle) * distance, y, z + Math.cos(angle) * distance)
      controls.update()
      camera.updateMatrixWorld(true)
    }
    const activeBands = look.rim || (!preview && LOOK_SWITCHES) ? bands : []
    if (pool) {
      const postKey = dancing
        ? 'dance'
        : !look.rim
          ? 'norim'
          : 'rim:' + kit.rim.color.join(',') + '|' + activeBands.map(b => b.color.join(',')).join(';')
      if (pool.post && pool.postKey === postKey) {
        post = pool.post
        for (let i = 0; i < activeBands.length; i++) {
          pool.bands[i].to.copy(activeBands[i].to)
          ;(pool.bands[i].dir as unknown as { value: InstanceType<typeof THREE.Vector3> }).value.copy(activeBands[i].to)
        }
        post.resize()
      } else {
        pool.post?.dispose()
        pool.bands = activeBands
        pool.post = postChain(renderer, scene, camera, kit.rim, rimOn, pool.bands, true, dancing)
        pool.postKey = postKey
        post = pool.post
      }
    } else {
      post = postChain(renderer, scene, camera, kit.rim, rimOn, activeBands, !!preview, dancing)
    }
    follow()
    onStep(0.85, 'Drawing the first frame')
    await new Promise(f => setTimeout(f, 0)) // the step paints before the first frame's shaders are built
    await post.compile()
    check()
    post.render()
    preview?.poster?.(renderer.domElement, crop)
    // the loader stays until the GPU has drawn the frame; its shaders and textures take a second or two
    await (renderer.backend as { device?: { queue: { onSubmittedWorkDone: () => Promise<void> } } }).device?.queue.onSubmittedWorkDone()
    check()
    onStep(1, 'Drawing the first frame')

    let facing = controls.getAzimuthalAngle()
    const scale = preview?.scale ?? 1
    let quality = 0, sampleStart = 0, samples = 0, restored = 0, fps = FPS
    const card = dance && host?.closest('.lo-media')
    function adapt(now: number) {
      const focused = card?.matches(':hover, :focus-within')
      if (!focused && now - sampleStart < 1500) { samples++; return }
      // Sample display callbacks even when skipping draws, so recovering to 60 Hz is possible.
      const hz = samples * 1000 / (now - sampleStart)
      const sustained = sampleStart > 0 && now - sampleStart <= 2000
      restored = sustained && hz >= 58 ? restored + 1 : 0
      const next = focused ? 0 : !sustained ? quality : restored >= 5 ? Math.max(0, quality - 1)
        : hz < 54 && !quality ? 1 : hz < 45 && quality === 1 ? 2 : quality
      sampleStart = now
      samples = 0
      if (quality === next) return
      restored = 0
      quality = next
      fps = quality === 2 ? 30 : FPS
      const ratio = quality ? scale * .75 : scale
      // Resizing clears the canvas. Draw this frame even if it falls between capped ticks.
      if (renderer.getPixelRatio() !== ratio) { renderer.setPixelRatio(ratio); resize(); last = 0 }
    }
    tick = (now: number) => {
      raf = 0
      if (disposed || paused || !onScreen || document.hidden) return
      const playing = !still && !held && mixers.length > 0
      const moving = controls.update()
      if (dance) adapt(now)
      if (playing && now - last < 1000 / fps - 2 && !moving) { schedule(); return }
      last = last && now - last < 2000 / fps && !moving ? last + 1000 / fps : now
      const dt = clock.getDelta()
      // how far the view turned about the model: its hair and cloth lag behind, as when the hero is turned in the game
      const at = controls.getAzimuthalAngle(), turned = Math.atan2(Math.sin(at - facing), Math.cos(at - facing))
      facing = at
      if (playing) {
        if (dance) dance.update(dt)
        else { const step = Math.min(dt, .1); mixers.forEach(m => m.update(step)); physics?.update(step, turned); soundTick() }
      }
      follow()
      post!.render()
      if (moving || (playing && !rest.resting())) schedule()
    }
    schedule()
    const pause = (p: boolean) => { paused = p; if (!p) { sampleStart = samples = 0; clock.getDelta(); schedule() } }
    const hold = (h: boolean) => { held = h; clock.getDelta(); schedule() }
    const lost = new Promise<void>(resolve => {
      finish = resolve
      if (pool) pool.onLost = finish
      else void (renderer.backend as { device?: { lost?: Promise<unknown> } }).device?.lost?.then(finish)
    })
    // Three redraws the scene pass and skinned meshes once per display frame. Offline encoding draws several frames per display frame.
    const nextFrame = () => {
      const frame = renderer._nodes?.nodeFrame
      if (!frame?.update) throw new Error('Offline animation unavailable')
      frame.update()
      renderer.info.frame = frame.frameId
    }
    const paint = dance && preview?.poster ? (dt: number) => {
      check()
      nextFrame()
      dance.update(dt)
      post!.render()
      return renderer.domElement
    } : undefined
    const timer = kit.effectClock
    // a drifting galaxy alone is no reason for a clip, but a clip that shows one has to loop it too
    if (kit.rates && [...kit.rates].some(Boolean)) for (const r of kit.drift ?? []) kit.rates.add(r)
    let effectSized = false
    const effectFrame = kit.rates?.size && timer ? (seconds: number, width = 384, height = 543) => {
      check()
      if (!effectSized) {
        effectSized = true
        // only the effects move and they cast no shadow, so the first frame's shadow holds for the whole clip
        if (!movingShadow(root)) for (const light of rig) if (light?.castShadow) { light.shadow.autoUpdate = false; light.shadow.needsUpdate = true }
        scene.updateMatrixWorld()
        scene.matrixWorldAutoUpdate = false // nothing but the effects' clock moves in a clip
        ro?.disconnect()
        renderer.setSize(width, height, false)
        camera.aspect = width / height
        camera.updateProjectionMatrix()
        post!.resize()
      }
      nextFrame()
      timer.value = seconds
      post!.render()
      return renderer.domElement
    } : undefined
    return { effectFrame, rates: kit.rates, paint, dance, dispose, reset: () => { fit.reset(); schedule() }, cosmic: Boolean(kit.cosmic), pause, hold, lost, mesh: model.mesh }
  } catch (e) {
    dispose()
    throw e
  }

}

/** whether an effect sits in a mesh that casts a shadow: three draws every part of such a mesh into the shadow */
const movingShadow = (root: InstanceType<typeof THREE.Object3D>) => {
  let moves = false
  root.traverse((o: InstanceType<typeof THREE.Mesh>) => { moves ||= o.isMesh && o.castShadow && [o.material].flat().some(m => m.visible && m.userData.fire) })
  return moves
}
if (import.meta.env.DEV) {
  const mat = (fire: boolean, visible = true) => Object.assign(new THREE.MeshBasicMaterial(), { visible, userData: { fire } })
  const moving = (casts: boolean, ...m: ReturnType<typeof mat>[]) => { const g = new THREE.Group(), o = new THREE.Mesh(new THREE.BufferGeometry(), m); o.castShadow = casts; g.add(o); return movingShadow(g) }
  console.assert(!moving(true, mat(false)) && !moving(false, mat(true)) && !moving(true, mat(false), mat(true, false)), 'a still body and its loose flames keep one shadow for the clip')
  console.assert(moving(true, mat(false), mat(true)), 'a flame inside a solid mesh has its shadow drawn every frame')
}

/** shadow map settings matching the game's lobby light: 2048 px, an 8 m box, PCF radius from Unreal's source angle */
function shadowed(light: InstanceType<typeof THREE.DirectionalLight>, sourceAngle = 0, softSourceAngle = 0) {
  light.castShadow = true
  light.shadow.mapSize.set(2048, 2048)
  light.shadow.bias = -0.001
  light.shadow.normalBias = 0
  light.shadow.radius = Math.min(8, Math.max(0.5, (((sourceAngle > 0 ? sourceAngle : 0.5357) + softSourceAngle) / 0.5357) * 1.5))
  if ((light as { isDirectionalLight?: boolean }).isDirectionalLight) Object.assign(light.shadow.camera, { left: -8, right: 8, top: 8, bottom: -8, near: -8, far: 40 })
}

function parseGlb(buf: ArrayBuffer): Promise<{ scene: InstanceType<typeof THREE.Group> }> {
  return new Promise((resolve, reject) => new GLTFLoader()
    // its own pictures are not decoded: every slot is drawn from the export's texture files
    .register(() => ({ name: 'no-pictures', loadTexture: () => Promise.resolve(null) }) as never)
    .parse(buf, '', resolve, reject))
}

/** Bones by lowercase name (glTF node names, sanitized as three's bindings name them). */
function boneMap(root: InstanceType<typeof THREE.Object3D>) {
  const map = new Map<string, InstanceType<typeof THREE.Bone>>()
  root.traverse((o: InstanceType<typeof THREE.Bone>) => { if (o.isBone && !map.has(o.name.toLowerCase())) map.set(o.name.toLowerCase(), o) })
  return map
}

/** a BC5 normal map (red and green only) is marked rebuildBlue, or every normal points sideways */
function textureOf(image: ImageBitmap, color: boolean, normal: boolean, channel: number) {
  const t = new THREE.Texture(image)
  if (normal && blueEmpty(image)) t.userData.rebuildBlue = true
  t.flipY = false // glTF UVs
  t.colorSpace = color ? THREE.SRGBColorSpace : THREE.NoColorSpace
  t.wrapS = t.wrapT = THREE.RepeatWrapping
  t.anisotropy = 4
  t.channel = channel // the UV set it reads: 1 for a hair master's ShadowColor(UV1)
  t.needsUpdate = true
  return t
}

let blueCtx: OffscreenCanvasRenderingContext2D | null | undefined

/** Blue channel nearly empty on a 32 px sample: a two-channel (BC5) normal map. */
function blueEmpty(bmp: ImageBitmap) {
  if (blueCtx === undefined) {
    blueCtx = new OffscreenCanvas(32, 32).getContext('2d', { willReadFrequently: true })
  }
  const g = blueCtx
  if (!g) return false
  g.clearRect(0, 0, 32, 32)
  g.drawImage(bmp, 0, 0, 32, 32)
  const d = g.getImageData(0, 0, 32, 32).data
  let b = 0
  for (let i = 2; i < d.length; i += 4) b += d[i] ?? 0
  return b / (d.length / 4) < 24
}

/** each slot gets its master material's recipe; effect shells, translucent glows and M_Hide are hidden, masked slots cut by alpha */
async function dress(root: InstanceType<typeof THREE.Object3D>, matOf: (name: string) => Promise<Mat | null>,
  tex: (path: string | undefined, color: boolean, normal?: boolean, channel?: number) => Promise<unknown | null>, kit: Kit) {
  const meshes: InstanceType<typeof THREE.Mesh>[] = []
  let heated = false
  const lenses: InstanceType<typeof THREE.MeshStandardNodeMaterial>[] = []
  // Repeated sections of a flame share a material only within this model.
  const flames = new Map<string, ReturnType<typeof flameSheet>>()
  const fxClock = kit.effectClock ?? (kit.studio && !kit.dancing ? float(0) : undefined) // a still stops its effects at 0, so the same files draw the same picture
  root.traverse((o: InstanceType<typeof THREE.Mesh>) => { if (o.isMesh) meshes.push(o) })
  // all meshes load at once (one after another was a fifth slower); allSettled, so a failed mesh does not leave the others unfreed
  const done = await Promise.allSettled(meshes.map(async mesh => {
    mesh.frustumCulled = false // skinned bounds lag the idle: never cull a limb out
    const slots = Array.isArray(mesh.material) ? mesh.material : [mesh.material]
    const made = await Promise.all(slots.map(async (old: { name: string; dispose: () => void }) => {
      const name = old?.name ?? ''
      old?.dispose()
      const m: Mat = (name ? await matOf(name) : null) ?? {}
      if (isRimSlot(name)) { // the game's rim shell: marks the show rim light, draws nothing
        const shell = rimSlotMaterial()
        kit.owned.push(shell)
        mesh.userData.rimShell = true
        return shell
      }
      const gone = name === 'M_Hide' || m.Parent === 'M_Hide' || HIDE.test(name)
      const own = <T extends { dispose?: () => void }>(x: T) => { kit.owned.push(x); return x }
      const t0 = m.Textures ?? {}
      if (!gone) { // the masters with a look of their own (special.ts), then the game's translucent rest stays hidden
        const layers = ['FireTEX_UV', 'Mask', '（BLACK）FireTEX02', 'Mask_TEX02']
        if (layers.every(k => t0[k])) {
          const [noise, mask, tile, edge] = await Promise.all(layers.map(k => tex(t0[k], false) as never))
          if (noise && mask && tile && edge) {
            if (!flames.has(name)) flames.set(name, own(flameSheet(m, noise, mask, tile, edge, !!kit.studio, kit.effectClock, kit.rates)))
            return flames.get(name)!
          }
        }
        const seq = isFire(m) ? await tex(t0.SequencesTex, false) as never : null
        if (isEyeShadow(m)) return own(eyeShadowMaterial(m))
        if (isEyeGlint(m)) return own(eyeGlintMaterial(m, await tex(t0.HighlightMask, false) as never))
        if (seq && isFoxTail(m)) return own(foxTailMaterial(m, seq, fxClock, kit.rates))
        // a body master's own fire (Devil Dinosaur's burning tube), then every other flipbook: the lobby flames and wisps
        if (seq && m.Vectors?.FireColor01 && t0.CloudTex) return own(fireMaterial(m, seq, null, await tex(t0.CloudTex, false) as never, fxClock, kit.rates))
        // strips the game widens toward the camera look like sheets of light at mesh width, so translucent ones skip the flipbook except fox tails
        if (seq && isFlipbook(m) && (!/Translucent|Additive/.test(m.BlendMode ?? '') || /FoxTail/i.test(m.Parent ?? ''))) return own(flipbookMaterial(m, seq, t0.Mask ? await tex(t0.Mask, false) as never : null, mesh.geometry.hasAttribute('color'), fxClock, kit.rates))
      }
      const hairCard = !gone && isHairCard(m, name)
      const hidden = gone || (!hairCard && (Boolean(m.Parameters?.IsTranslucent) || /Translucent|Additive/.test(m.BlendMode ?? '')))
      if (hidden) {
        const none = new THREE.MeshBasicMaterial({ visible: false })
        kit.owned.push(none)
        return none
      }
      const t = m.Textures ?? {}
      const base = pick(t, ['BaseColor', 'PM_Diffuse', 'DiffuseTex', 'Diffuse', 'BaseTex', 'Albedo'], /Base.?Color|Diffuse|Albedo/i, /_D(_\w+)?$/)
      const [baseMap, normal, orm, emissive, spec, cube, cubeMask, rimMask, shadow, opacity, shift] = await Promise.all([
        tex(base, true), tex(pick(t, ['Normal', 'PM_Normals'], /Normal/i, /_N$/), false, true), tex(pick(t, ['ORM', 'MRO'], /ORM|MRA/i, /_ORM$/), false),
        tex(pick(t, ['Emissive', 'PM_Emissive'], /Emissive/i, /_E$/), true), tex(t.SpecularTexture ?? t.PM_SpecularMasks, !!t.SpecularTexture && !fabricGlow(m)), tex(t.CubeMap_Tex, true),
        tex(t.CubeMap_Mask, true), tex(t.RimLightMask, false), tex(t['ShadowColor(UV1)'] ?? t.ShadowColor, true, false, 1),
        tex(t.OpacityMask ?? t.OpacityTexture, false), tex(t.SpecularShift, false, false, 2),
      ]) as never[]
      // BaseTint multiplies the base color: a gray one at full strength, a colored one at half (the kit's values)
      const bt = m.Vectors?.BaseTint
      const neutral = bt ? Math.max(bt.R, bt.G, bt.B) - Math.min(bt.R, bt.G, bt.B) < 0.02 : true
      const k = neutral ? 1 : 0.5, part = (v: number) => 1 - k + k * v
      // the game's fur master (shells the mesh already carries): the body recipe with no cut-out, not hair cards
      const fur = Boolean(t.Pattern_Map && /fluff/i.test(m.Parent ?? '')) || /^M_\d+_Fur$/i.test(m.Parent ?? '') && m.Scalars?.FurLength !== undefined
      const recipe = hairCard ? 'hair' : fur ? 'body' : recipeOf(m)
      const fx = Object.fromEntries(await Promise.all(FX_TEXTURES.filter(k => t[k]).map(async k => [k, await tex(t[k], fxColor(k, t[k]!))])))
      if (m.Parent === 'M_1017001_Body_FX') {
        for (const layer of ['0-Tex', '2-Tex_01', '2-Tex_02']) fx[layer] = await tex(t[layer], false)
        heated = Boolean(fx['0-Tex'] && fx['2-Tex_01'] && fx['2-Tex_02']) || heated
      }
      const maps = { base: baseMap, normal, orm, emissive, spec, cube, cubeMask, rimMask, shadow, opacity, shift, fx }
      const tint = bt ? [part(bt.R), part(bt.G), part(bt.B)] : [1, 1, 1]
      const mat = toonMaterial(kit, m, recipe, maps, tint, /Masked/.test(m.BlendMode ?? '') && !fur)
      if (fur && !Array.isArray(mesh.material)) furShells(kit, mesh, m, () => toonMaterial(kit, m, recipe, maps, tint, false), await tex(t.Pattern_Map, false) as never, await tex(t.LDTG_Map, false) as never)
      if (isCrystal(m)) { // White Fox's cosmic tails
        mat.dispose()
        kit.cosmic = kit.cosmic || Boolean(fx.GalaxyTex1)
        return own(crystalMaterial(m, { diffuse: await tex(t.DiffuseTex, true) as never, normal: await tex(t.CrystalNormal ?? t.BaseNormal ?? t.NormalMap ?? t.Normal, false, true) as never,
          cube: await tex(t.CubeMap ?? t.ReflectTex, false) as never, base: fx.BaseTex, dia: fx.DiaColorTex, rimLine: await tex(t.RimLine, false) as never }, fx, /Masked/.test(m.BlendMode ?? ''), fxClock, kit.drift))
      }
      if (hairCard) return own(asHairCard(mat, baseMap, opacity))
      if (recipe === 'eye') proceduralEye(mat, m, fx)
      if (name === 'MI_1026001_Eyes' && !baseMap) lenses.push(mat)
      const glow = fxGlow(m, fx, kit.effectClock ?? (kit.studio ? float(0) : undefined), kit.rates)
      if (isGalaxy(m) && (fx.GalaxyTex1 || fx.GalaxyTex2 || fx.StarTex1 || fx.StarTex2 || fx.StarTex3 || fx.StarTex4)) kit.cosmic = true
      if (isJellyGalaxy(m)) { // the game's jelly galaxy: its own unlit recipe in place of the toon one
        const jelly = jellyGalaxyMaterial(m, baseMap, fx, opacity, /Masked/.test(m.BlendMode ?? ''), fxClock, kit.drift)
        kit.owned.push(jelly)
        if (!Array.isArray(mesh.material)) mesh.userData.outlineFrom = jelly
        return jelly
      }
      if (glow) mat.emissiveNode = mat.emissiveNode ? mat.emissiveNode.add(glow) : glow
      kit.owned.push(mat)
      if (!Array.isArray(mesh.material) && recipe !== 'eye') mesh.userData.outlineFrom = mat
      return mat
    }))
    mesh.material = Array.isArray(mesh.material) ? made : made[0]
    mesh.renderOrder = Math.max(0, ...made.map((x: { userData?: { order?: number } }) => x.userData?.order ?? 0)) // eye glints over eyes, hair cards last
  }))
  const failed = done.find(d => d.status === 'rejected')
  if (failed) throw (failed as PromiseRejectedResult).reason
  // The heated suit lights its blank eye lenses. Other skins reuse the same slot.
  if (heated) kit.rates?.add(.2).add(.3)
  if (heated) for (const lens of lenses) lens.emissiveNode = vec3(4, 1.95, .52)
}

/** the idle as a clip: non-root bones move from the idle's rest pose on this mesh's rest, so a borrowed idle keeps this mesh's bone spacing */
function clipOf(idle: Idle, bin: ArrayBuffer, bones: Map<string, InstanceType<typeof THREE.Bone>>, legs?: number) {
  const frames = Math.max(2, idle.frames ?? 2), seconds = Math.max(0.1, idle.seconds ?? 1)
  const times = Float32Array.from({ length: frames }, (_, i) => (i * seconds) / (frames - 1))
  const tracks: unknown[] = []
  for (const t of idle.tracks ?? []) {
    const bone = bones.get(THREE.PropertyBinding.sanitizeNodeName(t.b).toLowerCase())
    if (!bone) continue
    if (t.q > 0) {
      const raw = new Int16Array(bin, t.qo, t.q * 4)
      const v = new Float32Array(raw.length)
      for (let i = 0; i < raw.length; i += 4) {
        const x = raw[i] / 32767, y = raw[i + 1] / 32767, z = raw[i + 2] / 32767, w = raw[i + 3] / 32767
        const n = Math.hypot(x, y, z, w) || 1
        v[i] = x / n; v[i + 1] = y / n; v[i + 2] = z / n; v[i + 3] = w / n
      }
      tracks.push(new THREE.QuaternionKeyframeTrack(`${bone.name}.quaternion`, t.q === 1 ? [0] : times, v))
    }
    if (t.t > 0) {
      const v = new Float32Array(bin, t.to, t.t * 3)
      const absolute = /^(root|pelvis|ik_)/i.test(t.b)
      if (legs !== undefined && !absolute) continue
      if (!absolute && t.rt?.length !== 3) continue
      const keys = legs !== undefined && /^pelvis$/i.test(t.b) && bone.parent?.name.toLowerCase() === 'root'
        ? v.map(x => x * legs)
        : absolute ? v : v.map((x, i) => bone.position.getComponent(i % 3) + x - t.rt[i % 3])
      tracks.push(new THREE.VectorKeyframeTrack(`${bone.name}.position`, t.t === 1 ? [0] : times, keys))
    }
  }
  return new THREE.AnimationClip('idle', seconds, tracks)
}

/** A skinned mesh's bounds in the pose it is in, as computeBoundingBox measures them. */
function posedBox(mesh: InstanceType<typeof THREE.Mesh>) {
  const box = new THREE.Box3(), v = new THREE.Vector3(), point = posed(mesh)
  for (let i = 0; i < mesh.geometry.attributes.position.count; i++) box.expandByPoint(point(i, v))
  return box
}

/** measures the first pose and puts the camera at the game viewer's start (START); returns the framing and reset */
function frame(root: InstanceType<typeof THREE.Object3D>, camera: InstanceType<typeof THREE.PerspectiveCamera>, controls: { target: { set: (x: number, y: number, z: number) => void }; update: () => void }) {
  root.updateMatrixWorld(true)
  const box = new THREE.Box3()
  root.traverse((o: { isMesh?: boolean; isSkinnedMesh?: boolean; boundingBox: unknown; material: unknown; userData: { layerOf?: unknown } }) => {
    if (!o.isMesh || o.userData.layerOf) return // a fur layer lies where its mesh does
    const mats = Array.isArray(o.material) ? o.material : [o.material]
    const seen = mats.some((m: { visible: boolean }) => m.visible)
    if (o.isSkinnedMesh) o.boundingBox = seen ? posedBox(o) : null // skinned bounds are cached from the bind pose: measure this pose
    if (seen) box.expandByObject(o)
  })
  if (box.isEmpty()) box.setFromObject(root)
  const size = box.getSize(new THREE.Vector3()), c = box.getCenter(new THREE.Vector3())
  // the same start view for every hero, so models compare one to one; a bigger model backs the view off by its size
  const k = Math.max(1, size.y / 2.1, Math.max(size.x, size.z) / 2.4)
  // the limits first, wide enough for the start view, so reset is exactly START
  ;(controls as unknown as { minDistance: number; maxDistance: number }).minDistance = Math.min(Math.max(size.x, size.y, size.z) * 0.6, 2.5)
  ;(controls as unknown as { minDistance: number; maxDistance: number }).maxDistance = Math.max(Math.max(size.x, size.y, size.z) * 4, 6)
  // panning moves the view's center at most this far from the model's, so it never leaves the frame
  ;(controls as unknown as { cursor: { copy: (v: unknown) => void }; maxTargetRadius: number }).cursor.copy(c)
  ;(controls as unknown as { maxTargetRadius: number }).maxTargetRadius = Math.max(Math.max(size.x, size.y, size.z) * 0.4, Math.hypot(c.x - START.target[0] * k, c.y - START.target[1] * k, c.z - START.target[2] * k))
  const reset = () => {
    camera.position.set(START.position[0] * k, START.position[1] * k, START.position[2] * k)
    controls.target.set(START.target[0] * k, START.target[1] * k, START.target[2] * k)
    controls.update()
  }
  reset()
  const dist = Math.hypot(START.position[0] - START.target[0], START.position[1] - START.target[1], START.position[2] - START.target[2]) * k
  return { x: c.x, y: c.y, z: c.z, floor: box.min.y, width: size.x, depth: size.z, radius: Math.max(size.x, size.z, size.y * 0.5) / 2, dist, reset }
}
