// repakxtra: pauses looping video and CSS loops in the background, one-time animations finish, animated WebP shows a still
const videos = new Set<HTMLVideoElement>()
const loops = new Set<Animation>()
/** Object URLs of animated previews (previews.tsx, loadoutBits.tsx add theirs) */
export const animatedUrls = new Set<string>()
const stills = new Map<HTMLImageElement, { src: string; still: string }>()

// repakxtra: a blob picture is checked once by its file header for animation: an animated WebP, APNG or GIF
const sniffed = new Map<string, Promise<boolean>>()
export const animatedBytes = (h: Uint8Array) => {
  const text = String.fromCharCode(...h)
  return text.startsWith('GIF8') || (text.slice(8, 16) === 'WEBPVP8X' && (h[20] & 0x02) !== 0) || (h[0] === 0x89 && text.slice(1, 4) === 'PNG' && text.includes('acTL'))
}
const isAnimated = (src: string) => {
  if (animatedUrls.has(src)) return Promise.resolve(true)
  if (!src.startsWith('blob:')) return Promise.resolve(false) // a remote picture would taint the canvas
  let p = sniffed.get(src)
  if (!p) {
    // only the head: a blob: URL honors Range, so a big preview is not copied whole at the moment focus leaves
    p = fetch(src, { headers: { Range: 'bytes=0-4095' } }).then(r => r.arrayBuffer()).then(b => animatedBytes(new Uint8Array(b.slice(0, 4096))), () => false)
    sniffed.set(src, p)
  }
  return p
}

async function freeze(img: HTMLImageElement) {
  const src = img.src
  if (stills.get(img)?.still === src) return // its own still loading (the load listener): nothing to read
  // a file picture (asset protocol) drawn without crossorigin would taint the canvas: it keeps playing instead
  if (!img.complete || !img.naturalWidth || (!src.startsWith('blob:') && !img.crossOrigin) || !(await isAnimated(src)) || !isIdle() || img.src !== src) return
  const c = document.createElement('canvas')
  c.width = img.naturalWidth
  c.height = img.naturalHeight
  c.getContext('2d')?.drawImage(img, 0, 0) // the frame showing now
  c.toBlob(b => {
    if (!b || !isIdle() || img.src !== src) return // focus came back first, or the preview changed
    const still = URL.createObjectURL(b)
    stills.set(img, { src, still })
    img.src = still
  })
}

function thaw() {
  // Only where the still is still showing: a preview that changed meanwhile keeps its new picture
  stills.forEach(({ src, still }, img) => { if (img.src === still) img.src = src; URL.revokeObjectURL(still); sniffed.delete(still) })
  stills.clear()
}

export const isIdle = () => document.hidden || !document.hasFocus()

/** Whether live 3D and KO views rest: only while the game runs and another window has focus, since they draw with the game's graphics card */
export function restStore(idle: () => boolean) {
  const told = new Set<() => void>()
  let game = false, resting = false
  const check = () => {
    if (resting === (game && idle())) return
    resting = !resting
    told.forEach(f => f())
  }
  return {
    check,
    resting: () => resting,
    game: (running: boolean) => { game = running; check() },
    subscribe: (f: () => void) => { told.add(f); return () => { told.delete(f) } },
  }
}
export const rest = restStore(isIdle)

/** shortcut: a loadout's own GIF or WebP cover has no still and keeps playing; add one if a grid shows the drop */
export const coverStills = new Map<string, string>()
const held = new Map<HTMLImageElement, string>() // a cover showing its still, and the animated URL it goes back to
/** The animated covers under `root` show their stills from now (called again as a scroll goes on, for new cards). */
export function holdCovers(root: HTMLElement) {
  for (const img of root.querySelectorAll<HTMLImageElement>('.lo-card-image img')) {
    const still = coverStills.get(img.src)
    if (still) { held.set(img, img.src); img.src = still }
  }
  // clips in view keep playing through a scroll: stopping them saved no frame; one that scrolls out stops at rest
}
/** The held covers play again, where their still is what still shows (a preview that changed keeps its new picture). */
export function releaseCovers() {
  held.forEach((src, img) => { if (img.isConnected && img.src === coverStills.get(src)) img.src = src })
  held.clear()
}

// Decorative loops only (keyframe names), so a spinner, shimmer, or progress bar never freezes mid-task
const DECOR = /^(rainbow-scroll|heartbeat|dropzone-|aurora-text-flow|wi-)/

function update() {
  rest.check()
  if (isIdle()) {
    document.querySelectorAll('video').forEach(v => { if (v.loop && !v.paused && !v.closest('.dance-host')) { v.pause(); videos.add(v) } })
    document.querySelectorAll('img').forEach(img => void freeze(img))
    document.getAnimations().forEach(a => {
      // Not one under the pointer: pause() and play() pin a CSS animation's state, so a hover animation would not end with the hover
      const target = a.effect instanceof KeyframeEffect ? a.effect.target : null
      if (a instanceof CSSAnimation && DECOR.test(a.animationName) && a.playState === 'running'
        && a.effect?.getComputedTiming().iterations === Infinity && !target?.matches(':hover')) { a.pause(); loops.add(a) }
    })
  } else {
    // one scrolled out of view while focus was away waits for the view instead (inView)
    videos.forEach(v => { if (!v.isConnected) return; if (isOut(v)) away.add(v); else v.play().catch(() => undefined) })
    loops.forEach(a => { if (a.playState === 'paused') a.play() })
    thaw()
    videos.clear()
    loops.clear()
  }
}

window.addEventListener('blur', update)
window.addEventListener('focus', update)
document.addEventListener('visibilitychange', update)
// a preview that loads or mounts while focus is away is caught as it lands: load and play do not bubble
document.addEventListener('load', e => { if (isIdle() && e.target instanceof HTMLImageElement) void freeze(e.target) }, true)
// a looping video plays only while in view: off-screen covers kept decoders and layers redrawing, and a scroll spent its frames sorting them
const away = new WeakSet<HTMLVideoElement>() // paused for being out of view: plays again when it comes into view
// the observer watches a video's parent, since a card's clip is never rendered and has no box of its own
const outside = new WeakSet<Element>() // parents out of view as of the observer's last report
const watched = new WeakSet<Element>()
const isOut = (v: HTMLVideoElement) => outside.has(v.parentElement ?? v)
const seen = new Set<HTMLVideoElement>()
// nothing starts or stops during a scroll, only once it rests: each play or pause restyled the video and repainted
let settling = 0
const settle = () => {
  settling = 0
  for (const v of seen) {
    if (!v.isConnected) { seen.delete(v); continue }
    if (isOut(v)) {
      if (!v.paused) { away.add(v); v.pause() }
      // out of view the clip returns to its first frame, which is the still the card shows, so it resumes without a jump
      const c = canvasOf(v)
      if (c && !c.classList.contains('is-away')) {
        c.classList.add('is-away'); c.classList.remove('is-drawn')
        c.getContext('2d')?.clearRect(0, 0, c.width, c.height)
        v.currentTime = 0
      }
    } else {
      canvasOf(v)?.classList.remove('is-away')
      // into view while the window is in the background: it plays when focus returns (update)
      if (away.delete(v)) { if (isIdle()) videos.add(v); else v.play().catch(() => undefined) }
    }
  }
}
const settleIn = (ms: number) => { clearTimeout(settling); settling = window.setTimeout(settle, ms) }
const inView = new IntersectionObserver(entries => {
  for (const e of entries) {
    if (e.isIntersecting) outside.delete(e.target); else outside.add(e.target)
  }
  if (!settling) settleIn(0) // no scroll going (a card mounted, the window resized): now
}, { rootMargin: '200px' })
window.addEventListener('scroll', () => settleIn(150), { capture: true, passive: true })

// a card's clip draws onto a canvas, since a page video cost a scroll its frames; repaint only when a new video frame lands
const targetCache = new WeakMap<HTMLVideoElement, { c: HTMLCanvasElement; g: CanvasRenderingContext2D }>()
const lastPaintedTime = new WeakMap<HTMLVideoElement, number>()
const targetOf = (v: HTMLVideoElement) => {
  const hit = targetCache.get(v)
  if (hit && hit.c.isConnected && hit.c === v.previousElementSibling) return hit
  const c = v.previousElementSibling instanceof HTMLCanvasElement ? v.previousElementSibling : null
  const g = c?.getContext('2d') ?? null
  if (!c || !g) return null
  const entry = { c, g }
  targetCache.set(v, entry)
  return entry
}
const canvasOf = (v: HTMLVideoElement) => targetOf(v)?.c ?? (v.previousElementSibling instanceof HTMLCanvasElement ? v.previousElementSibling : null)
const paint = (v: HTMLVideoElement) => {
  const t = targetOf(v)
  if (!t || v.readyState < 2) return
  const { c, g } = t
  if (c.width !== v.videoWidth || c.height !== v.videoHeight) { c.width = v.videoWidth; c.height = v.videoHeight }
  g.globalCompositeOperation = 'copy' // a video with transparency: the frame before must not show through
  g.drawImage(v, 0, 0)
  lastPaintedTime.set(v, v.currentTime)
  if (!c.classList.contains('is-drawn')) c.classList.add('is-drawn') // from now its still is hidden (theme.css)
}
const clips = new Set<HTMLVideoElement>() // fallback RAF set when requestVideoFrameCallback is unavailable
const vfcActive = new WeakSet<HTMLVideoElement>()
let drawing = 0
const draw = () => {
  drawing = 0
  let any = false
  for (const v of clips) {
    if (!v.isConnected) { clips.delete(v); continue }
    if (v.paused) continue // out of view, or the window is in the background (settle, update)
    any = true
    if (lastPaintedTime.get(v) !== v.currentTime) paint(v)
  }
  if (any) drawing = requestAnimationFrame(draw) // ends with the last clip that plays
}
const follow = (v: HTMLVideoElement) => {
  const rvfc = (v as HTMLVideoElement & { requestVideoFrameCallback?: (cb: () => void) => number }).requestVideoFrameCallback
  if (typeof rvfc === 'function') {
    if (vfcActive.has(v)) return
    vfcActive.add(v)
    const tick = () => {
      if (!v.isConnected || v.paused) { vfcActive.delete(v); return }
      paint(v)
      rvfc.call(v, tick)
    }
    rvfc.call(v, tick)
    return
  }
  clips.add(v)
  if (!drawing) drawing = requestAnimationFrame(draw)
}
// a clip that is not playing still shows where it stands: its first frame once loaded, the frame a seek lands on
for (const type of ['loadeddata', 'seeked']) document.addEventListener(type, e => {
  if (e.target instanceof HTMLVideoElement && e.target.dataset.poster !== undefined) paint(e.target)
}, true)

document.addEventListener('play', e => {
  const v = e.target
  if (!(v instanceof HTMLVideoElement)) return
  if (v.dataset.poster !== undefined) follow(v)
  if (!v.loop || v.closest('.dance-host')) return
  if (!seen.has(v)) {
    seen.add(v)
    const box = v.parentElement ?? v
    if (watched.has(box)) { if (!settling) settleIn(0) } // a new video in a watched parent: its place is known
    else { watched.add(box); inView.observe(box) } // its first report says where it is
  }
  if (isIdle()) { v.pause(); videos.add(v) }
}, true)

if (import.meta.env.DEV) {
  const b = (s: string, at20 = 0) => { const a = new Uint8Array(32); [...s].forEach((c, i) => { a[i] = c.charCodeAt(0) }); a[20] = at20; return a }
  const png = (chunk: string) => { const a = b(`_PNG____${chunk}`); a[0] = 0x89; return a }
  console.assert(animatedBytes(b('GIF89a')) && animatedBytes(b('RIFF____WEBPVP8X', 0x02)) && !animatedBytes(b('RIFF____WEBPVP8X', 0x10))
    && !animatedBytes(b('RIFF____WEBPVP8 ')) && animatedBytes(png('acTL')) && !animatedBytes(png('IHDR')), 'animated picture sniffing')
  let away = true, told = 0
  const r = restStore(() => away), stop = r.subscribe(() => { told++ })
  const at = (running: boolean, idle: boolean) => { away = idle; r.game(running); return r.resting() }
  console.assert(!at(false, true) && at(true, true) && !at(true, false) && at(true, true) && !at(false, true) && told === 4, 'live views rest only while the game runs and the window is not in use')
  stop(); at(true, true)
  console.assert(told === 4, 'a closed view is not told')
}
