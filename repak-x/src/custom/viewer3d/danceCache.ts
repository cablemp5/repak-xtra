export type Recording = { intro: number; loop: number; lead?: Blob; body: Blob }

const STORE = 'dance-webm-1'
const LIMIT = 384 * 1024 * 1024
type Visible = () => boolean
const pending = new Map<string, { result: Promise<Recording | null>; cards: Visible[] }>()
let idle = Promise.resolve()

export function danceWidth(box: HTMLElement) {
  const { width, height } = box.getBoundingClientRect()
  const pixels = Math.min(width, height * 640 / 905) * devicePixelRatio
  return pixels <= 224 ? 224 : 320
}

export function cachePath(src: string, key: string, width: number) {
  const name = key.replace(/^((?:three:|blender:)?)dance2?:/, '$1')
  return '/dance/' + encodeURIComponent(name) + '?look=3&w=' + width + '&source=' + encodeURIComponent(key) + '&poster=' + encodeURIComponent(src)
}

export async function cachedDance(path: string): Promise<Recording | null> {
  const cache = await caches.open(STORE)
  const item = await cache.match(path)
  if (!item) return null
  const data = await item.blob()
  const intro = Number(item.headers.get('intro')), loop = Number(item.headers.get('loop'))
  const offset = Number(item.headers.get('offset'))
  if (!(intro >= 0 && loop > 0 && Number.isFinite(intro + loop) && Number.isInteger(offset) &&
    offset >= 0 && offset < data.size && (intro > 0) === (offset > 0))) return null
  return { intro, loop, lead: offset ? data.slice(0, offset, 'video/webm') : undefined, body: data.slice(offset, data.size, 'video/webm') }
}

let sizeMap: Map<string, number> | null = null

async function hydrateSizes(cache: Cache) {
  if (sizeMap) return sizeMap
  const map = new Map<string, number>()
  for (const request of await cache.keys()) {
    const bytes = Number((await cache.match(request))?.headers.get('bytes'))
    if (bytes > 0) map.set(request.url, bytes)
  }
  sizeMap = map
  return map
}

async function keep(path: string, recording: Recording) {
  const { lead, body, intro, loop } = recording
  const data = lead ? new Blob([lead, body]) : body
  if (data.size > LIMIT) return
  const cache = await caches.open(STORE)
  const sizes = await hydrateSizes(cache)
  const current = new URL(path, location.href)
  await cache.put(path, new Response(data, { headers: {
    intro: String(intro), loop: String(loop), offset: String(lead?.size ?? 0), bytes: String(data.size),
  } }))
  // Move/insert at the end so iteration order stays oldest -> newest.
  sizes.delete(current.href)
  sizes.set(current.href, data.size)
  let size = 0
  for (const [href, bytes] of [...sizes.entries()].reverse()) {
    const url = new URL(href)
    const old = url.pathname === current.pathname && ['look', 'source', 'poster'].some(k => url.searchParams.get(k) !== current.searchParams.get(k))
    if (old || !(bytes > 0) || size + bytes > LIMIT) {
      await cache.delete(href)
      sizes.delete(href)
    } else size += bytes
  }
}

export function queueDance(path: string, make: (active: Visible) => Promise<Recording | null>, visible: Visible) {
  const existing = pending.get(path)
  if (existing) {
    existing.cards.push(visible)
    return existing.result
  }
  const cards = [visible]
  const active = () => cards.some(wanted => wanted())
  const result = idle.then(async () => {
    if (!active()) return null
    const hit = await cachedDance(path)
    if (hit) return hit
    const recording = await make(active)
    if (recording) await keep(path, recording)
    return recording
  }).finally(() => pending.delete(path))
  pending.set(path, { result, cards })
  idle = result.then(() => undefined, () => undefined)
  return result
}

export function playRecording(host: HTMLElement, recording: Recording, failed: () => void, elapsed = 0, started?: () => void) {
  let disposed = false, paused = true, turn = 0
  const videos: HTMLVideoElement[] = []
  function video(blob: Blob, loop: boolean) {
    const v = document.createElement('video')
    v.muted = true
    v.playsInline = true
    v.loop = loop
    v.preload = 'auto'
    v.className = 'v3d-canvas'
    v.style.visibility = 'hidden'
    v.onerror = () => { if (!disposed) failed() }
    v.src = URL.createObjectURL(blob)
    host.append(v)
    videos.push(v)
    return v
  }
  function dropVideo(v: HTMLVideoElement) {
    v.onended = v.onerror = null
    v.pause()
    URL.revokeObjectURL(v.src)
    v.removeAttribute('src')
    v.load()
    v.remove()
    const i = videos.indexOf(v)
    if (i >= 0) videos.splice(i, 1)
  }
  const body = video(recording.body, true)
  let lead: HTMLVideoElement | undefined
  const attachLead = () => {
    if (!recording.lead) return undefined
    const v = video(recording.lead, false)
    v.onended = () => {
      if (active !== v || !v.ended) return
      active = body
      body.currentTime = 0
      void show()
      // Detach finished intro video to free its decoder; recreated on demand in restart().
      dropVideo(v)
      if (lead === v) lead = undefined
    }
    return v
  }
  if (recording.lead && elapsed < recording.intro) lead = attachLead()
  let active = lead ?? body
  if (elapsed) active.currentTime = active === lead ? elapsed : (elapsed - recording.intro) % recording.loop
  const show = async () => {
    const mine = ++turn, current = active
    if (disposed || paused) return
    try {
      await current.play()
      if (mine !== turn) return
      for (const v of videos) v.style.visibility = v === current ? 'visible' : 'hidden'
      host.dataset.playing = ''
      started?.()
      started = undefined
    } catch {
      if (!disposed && mine === turn) failed()
    }
  }
  const restart = () => {
    if (disposed || paused) return
    if (recording.lead && !lead) lead = attachLead()
    // A slide that just started is already at the beginning. Avoid flushing its decoder twice.
    const first = lead ?? body
    if (active === first && !active.paused && active.currentTime < .08) return
    if (active !== first) active.pause()
    active = first
    active.currentTime = 0
    return show()
  }
  return {
    dance: { intro: recording.intro, loop: recording.loop, restart },
    pause(value: boolean) {
      if (value === paused) return
      paused = value
      if (paused) { turn++; active.pause() }
      else void show()
    },
    dispose() {
      disposed = true
      started = undefined
      turn++
      for (const v of [...videos]) dropVideo(v)
      lead = undefined
      host.removeAttribute('data-playing')
    },
  }
}
