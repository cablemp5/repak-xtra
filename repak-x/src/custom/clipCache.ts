// repakxtra: the animated pictures a hover restarts, kept as read so the same card starts again without its file
import { webpSeconds } from './emoteSound'

type Clip = { blob: Blob; seconds: number }
const LIMIT = 24 * 1024 * 1024
const kept = new Map<string, Clip>() // by URL, which changes with the preview's revision, the last used at the end

function keep(url: string, clip: Clip, clips = kept, limit = LIMIT) {
  clips.delete(url)
  if (clip.blob.size > limit) return
  clips.set(url, clip)
  let bytes = [...clips.values()].reduce((n, c) => n + c.blob.size, 0)
  for (const [k, c] of clips) {
    if (bytes <= limit) break
    bytes -= c.blob.size
    clips.delete(k)
  }
}

export async function clipOf(url: string, signal: AbortSignal): Promise<Clip> {
  let clip = kept.get(url)
  if (!clip) {
    const r = await fetch(url, { signal })
    if (!r.ok) throw new Error(`The preview could not be read (${r.status}).`)
    const buf = await r.arrayBuffer()
    clip = { blob: new Blob([buf], { type: 'image/webp' }), seconds: webpSeconds(buf) }
  }
  keep(url, clip)
  return clip
}

if (import.meta.env.DEV) {
  const clips = new Map<string, Clip>(), of = (size: number) => ({ blob: { size } as Blob, seconds: 1 }), a = of(4)
  keep('a', a, clips, 10); keep('b', of(4), clips, 10); keep('a', a, clips, 10); keep('c', of(4), clips, 10)
  console.assert([...clips.keys()].join() === 'a,c', 'clip cache: the least used goes first')
  keep('d', of(11), clips, 10)
  console.assert([...clips.keys()].join() === 'a,c', 'clip cache: one too large is not kept and empties nothing')
}
