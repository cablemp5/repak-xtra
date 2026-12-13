// repakxtra: an emote's sound plays over its animation preview, cut to the clip and looping with it, while sound effects are on
import { useSyncExternalStore } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { isSoundOn } from './sounds'

type Emotes = { anim: Record<string, string[]>; audio: Record<string, string[]> }
type Sound = { key: string; emote: string; folder?: string }
let emotes: Emotes = { anim: {}, audio: {} }
const listeners = new Set<() => void>()
const subscribe = (l: () => void) => { listeners.add(l); return () => { listeners.delete(l) } }
let folders: Record<string, string> = {}
export function setPreviewSounds(anim: Emotes['anim'] = {}, audio: Record<string, [string, string[]]> = {}) {
  decoded.clear()
  folders = Object.fromEntries(Object.entries(audio).map(([key, [folder]]) => [key, folder]))
  emotes = { anim, audio: Object.fromEntries(Object.entries(audio).map(([key, [, ids]]) => [key, ids])) }
  listeners.forEach(l => l())
}

/** Same emote: same item index, and the same hero or a universal emote (hero 9999) on either side. */
export const sameEmote = (a: string, b: string) => {
  const [ha, ia] = a.split('-'), [hb, ib] = b.split('-')
  return ia === ib && (ha === hb || ha === '9999' || hb === '9999')
}

/** Whether `key`'s preview is an emote animation (a dance that also ships its music reads as Audio by its files). */
export const isEmoteAnim = (key: string) => Boolean(emotes.anim[key]?.length)

/** The sound to play over `slideKey`'s animation: the first of `keys` (the loadout's mods) with a sound for its emote. */
export function emoteSoundFor(slideKey: string | undefined, keys: string[], e: Emotes = emotes): Sound | null {
  const shown = slideKey ? e.anim[slideKey] : undefined
  if (!shown?.length) return null
  for (const key of keys) {
    const emote = e.audio[key]?.find(s => shown.some(a => sameEmote(a, s)))
    if (emote) return { key, emote, folder: folders[key] }
  }
  return null
}

export const useEmoteSound = (slideKey: string | undefined, keys: string[]) => {
  useSyncExternalStore(subscribe, () => emotes)
  return emoteSoundFor(slideKey, keys)
}

/** An animated WebP's loop length in seconds: its frames' durations (ANMF chunks) added up; 0 when not animated. */
export function webpSeconds(buf: ArrayBuffer) {
  const v = new DataView(buf)
  let ms = 0
  for (let at = 12; at + 8 <= v.byteLength;) {
    const id = String.fromCharCode(v.getUint8(at), v.getUint8(at + 1), v.getUint8(at + 2), v.getUint8(at + 3))
    const size = v.getUint32(at + 4, true)
    if (id === 'ANMF' && at + 8 + 15 <= v.byteLength) ms += v.getUint8(at + 20) | (v.getUint8(at + 21) << 8) | (v.getUint8(at + 22) << 16)
    at += 8 + size + (size & 1)
  }
  return ms / 1000
}

let ctx: AudioContext | null = null
const decoded = new Map<string, Promise<AudioBuffer | null>>()
const soundBuffer = (s: Sound) => {
  const id = `${s.folder}/${s.key}/${s.emote}`
  if (!decoded.has(id)) {
    decoded.set(id, invoke<ArrayBuffer>('get_preview_audio', { key: s.key, emote: s.emote, folder: s.folder })
      .then(bytes => ctx!.decodeAudioData(bytes))
      .catch(() => { decoded.delete(id); return null }))
  }
  return decoded.get(id)!
}

/** exactly `seconds` long, cut or padded; the ends fade a few ms, since a mid-wave cut pops on every loop */
function fitted(b: AudioBuffer, seconds: number) {
  const out = ctx!.createBuffer(b.numberOfChannels, Math.max(1, Math.round(seconds * b.sampleRate)), b.sampleRate)
  const edge = Math.min(Math.round(b.sampleRate * FADE), Math.floor(out.length / 2))
  for (let c = 0; c < b.numberOfChannels; c++) {
    out.copyToChannel(b.getChannelData(c).subarray(0, out.length), c)
    const d = out.getChannelData(c)
    for (let i = 0; i < edge; i++) { d[i] *= i / edge; d[out.length - 1 - i] *= i / edge }
  }
  return out
}
const FADE = 0.01

let playing: { node: AudioBufferSourceNode; gain: GainNode } | null = null
let owner: object | undefined
let turn = 0 // a stop (or a newer play) while the sound is still loading cancels it
/** Plays the sound from its start, looping every `loopSeconds` with the clip (once, whole, without a length). */
export async function playEmoteSound(sound: Sound, loopSeconds: number, introSeconds: number, card: object, restart?: () => void | Promise<void>) {
  stopEmoteSound()
  if (!isSoundOn() || document.hidden || !document.hasFocus()) return // a hover preview plays only in the focused app
  owner = card
  const mine = turn
  ctx ??= new AudioContext()
  ctx.resume().catch(() => undefined) // refused before the first click in the app: then it stays silent
  const b = await soundBuffer(sound)
  if (!b || mine !== turn) return
  if (restart) {
    // A new audio device can take several display frames to begin advancing.
    const start = ctx.currentTime, deadline = performance.now() + 2500
    while (mine === turn && ctx.currentTime <= start && performance.now() < deadline && !document.hidden && document.hasFocus()) {
      await new Promise(requestAnimationFrame)
    }
    if (mine !== turn || ctx.currentTime <= start || !isSoundOn() || document.hidden || !document.hasFocus()) return
    await restart()
    if (mine !== turn || !isSoundOn() || document.hidden || !document.hasFocus()) return
  }
  const node = ctx.createBufferSource()
  node.buffer = loopSeconds > 0 ? fitted(b, introSeconds + loopSeconds) : b
  node.loopStart = introSeconds
  node.loopEnd = introSeconds + loopSeconds // at 0, Web Audio ignores loopStart and replays the intro each loop
  node.loop = loopSeconds > 0
  const gain = ctx.createGain()
  // 60%: a hover preview, quieter than the game. Ramped in and out: a sound that starts or stops at full level clicks
  gain.gain.setValueAtTime(0, ctx.currentTime)
  gain.gain.linearRampToValueAtTime(0.6, ctx.currentTime + FADE)
  node.connect(gain).connect(ctx.destination)
  node.start()
  playing = { node, gain }
}
export function stopEmoteSound(card?: object) {
  if (card && card !== owner) return
  owner = undefined
  turn++
  if (playing && ctx) {
    const { node, gain } = playing, t = ctx.currentTime
    gain.gain.cancelScheduledValues(t)
    gain.gain.setValueAtTime(gain.gain.value, t)
    gain.gain.linearRampToValueAtTime(0, t + FADE * 3)
    try { node.stop(t + FADE * 3) } catch { /* already ended */ }
  }
  playing = null
}

if (import.meta.env.DEV) {
  const e: Emotes = { anim: { Dance: ['1029-212'], Uni: ['9999-297'] }, audio: { Sfx: ['1029-212'], Other: ['1026-205'], BpSfx: ['1026-297'] } }
  console.assert(emoteSoundFor('Dance', ['Other', 'Sfx'], e)?.key === 'Sfx', 'the loadout mod with the same emote')
  console.assert(emoteSoundFor('Uni', ['BpSfx'], e)?.emote === '1026-297', 'a universal emote matches any hero')
  console.assert(emoteSoundFor('Dance', ['Other'], e) === null && emoteSoundFor(undefined, ['Sfx'], e) === null, 'no match, no sound')
  // RIFF....WEBP, then two ANMF frames of 66 ms and 1000 ms (duration at payload bytes 12-14)
  const anmf = (ms: number) => [65, 78, 77, 70, 16, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, ms & 255, (ms >> 8) & 255, 0, 0]
  const webp = new Uint8Array([82, 73, 70, 70, 0, 0, 0, 0, 87, 69, 66, 80, ...anmf(66), ...anmf(1000)])
  console.assert(Math.abs(webpSeconds(webp.buffer) - 1.066) < 1e-9, 'webpSeconds adds the frames')
}
