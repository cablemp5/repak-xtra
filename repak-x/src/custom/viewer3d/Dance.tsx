import { useEffect, useRef, type MutableRefObject } from 'react'
import { isIdle } from '../idlePause'
import { useCardZoom } from '../cardZoom'
import { cachedDance, cachePath, danceWidth, playRecording, queueDance, type Recording } from './danceCache'
import type { Viewer } from './scene'

export const dances = new Map<string, string>() // poster URL to the tracks it was drawn from
// Prefetch only cached clips for the two adjacent slides. Never create another live renderer on hover.
const nearbyClips = new Map<string, Promise<Recording | null>>()
export function warmDance(src: string, box: HTMLElement) {
  const key = dances.get(src)
  if (!key || !('caches' in globalThis)) return
  const width = danceWidth(box)
  if (width > 320) return
  const path = cachePath(src, key, width)
  if (nearbyClips.has(path)) return
  if (nearbyClips.size >= 2) nearbyClips.delete(nearbyClips.keys().next().value!)
  const read = cachedDance(path).catch(() => null)
  nearbyClips.set(path, read)
  const forget = () => { if (nearbyClips.get(path) === read) nearbyClips.delete(path) }
  void read.then(hit => { if (!hit) forget() })
  // oxlint-disable-next-line no-restricted-globals -- a real delay: a nearby clip stays cached only briefly
  setTimeout(forget, 5000)
}
export type Player = { src: string; intro: number; loop: number; restart: () => void | Promise<void> }

export function Dance({ src, player, ready, onStop }: { src: string; player?: MutableRefObject<Player | null>; ready?: () => void; onStop?: () => void }) {
  const zoom = useCardZoom()
  const box = useRef<HTMLSpanElement>(null)
  const stop = useRef(onStop)
  stop.current = onStop

  useEffect(() => {
    const host = box.current!, key = dances.get(src)
    if (!key) return
    const card = host.closest('.lo-media')
    let visible = false, nearby = true, disposed = false, loading = false, failed = false
    let live: Viewer | undefined, video: ReturnType<typeof playRecording> | undefined
    let current: Player | undefined, version = 0, skipCache = false
    let record: (() => void) | undefined
    const active = () => !disposed && visible && !isIdle() && !host.closest('.cr-slide.is-out')
    const release = () => {
      version++
      loading = false
      if (player && current && player.current === current) {
        player.current = null
        stop.current?.()
      }
      record = undefined
      current = undefined
      video?.dispose()
      video = undefined
      live?.dispose()
      live = undefined
      host.removeAttribute('data-playing')
    }
    const connect = (dance: Omit<Player, 'src'>) => {
      current = { ...dance, src }
      if (player) player.current = current
      if (active()) ready?.()
    }
    function startVideo(recording: Recording, previous?: Viewer) {
      const candidate = playRecording(host, recording, () => {
        if (candidate !== video) return
        skipCache = true
        release()
        sync()
      }, previous?.dance?.position(), () => {
        if (candidate !== video) return
        if (previous) {
          live = undefined
          previous.dispose()
        }
        connect(candidate.dance)
      })
      video = candidate
      candidate.pause(!active())
    }
    async function load(mine: number, key: string) {
      const valid = () => !disposed && mine === version && !host.closest('.cr-slide.is-out')
      const width = danceWidth(host)
      const path = cachePath(src, key, width)
      const canRecord = !skipCache && width <= 320 && 'caches' in globalThis
      const hit = canRecord ? await (nearbyClips.get(path) ?? cachedDance(path).catch(() => null)) : null
      if (!valid()) return
      if (hit) { startVideo(hit); return }
      const { createViewer } = await import('./scene')
      if (!valid()) return
      const scale = Math.min(devicePixelRatio, 1.5) * Math.min(1, host.getBoundingClientRect().width / Math.max(1, host.clientWidth))
      const v = await createViewer(host, key, false, valid, undefined, { scale })
      if (!valid()) { v.dispose(); return }
      live = v
      if (!v.dance) throw new Error('Missing dance tracks')
      host.dataset.playing = ''
      v.pause(!active())
      connect(v.dance)
      void v.lost.then(() => { if (live === v) { failed = true; release() } })
      if (!canRecord) return
      const wanted = () => valid() && active() && live === v
      const begin = () => {
        record = undefined
        void queueDance(path, async needed => {
          const { recordDance } = await import('./danceRecord')
          return recordDance(key, width, needed)
        }, wanted).then(clip => {
          if (!clip || !wanted()) return
          // Leave a playing hover song alone until the pointer exits.
          record = () => {
            if (!wanted() || card?.matches(':hover')) return
            record = undefined
            startVideo(clip, v)
          }
          record()
        }).catch(error => { if (wanted()) console.warn('Keeping live dance playback', error) })
          .finally(() => { if (valid() && live === v && !video && !active()) record = begin })
      }
      if (wanted()) begin()
      else record = begin
    }
    function sync() {
      if (disposed || failed || !key) return
      if (!visible && !nearby) { release(); return }
      if (video || live) {
        video?.pause(!active())
        live?.pause(!active())
        if (active()) record?.()
        return
      }
      if (!active() || loading) return
      loading = true
      const mine = ++version
      void load(mine, key).catch(error => {
        if (mine !== version) return
        failed = true
        release()
        console.warn('Showing the saved dance poster', error)
      }).finally(() => { if (mine === version) loading = false })
    }
    const observer = new IntersectionObserver(([entry]) => {
      visible = Boolean(entry?.isIntersecting)
      sync()
    })
    const retention = new IntersectionObserver(([entry]) => {
      nearby = Boolean(entry?.isIntersecting)
      if (!nearby && !visible) release()
    }, { rootMargin: '100%' })
    // A new slide starts translated outside the clip. Its card is already visible.
    const viewport = host.closest('.lo-card-image') ?? host
    retention.observe(viewport)
    observer.observe(viewport)
    const leave = () => { if (active()) record?.() }
    card?.addEventListener('mouseleave', leave)
    window.addEventListener('focus', sync)
    window.addEventListener('blur', sync)
    document.addEventListener('visibilitychange', sync)
    return () => {
      disposed = true
      observer.disconnect()
      retention.disconnect()
      card?.removeEventListener('mouseleave', leave)
      window.removeEventListener('focus', sync)
      window.removeEventListener('blur', sync)
      document.removeEventListener('visibilitychange', sync)
      release()
    }
  }, [src, player, ready, zoom])
  return <span className="lo-clip-box dance-host" ref={box}>
    <img src={src} className="is-loaded" alt="Animated preview" crossOrigin="anonymous" />
  </span>
}
