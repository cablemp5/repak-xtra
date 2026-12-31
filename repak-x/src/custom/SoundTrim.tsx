// repakxtra: the Sound Editor's Adjust: an upload's waveform with a start and an end, and its volume
import { useEffect, useLayoutEffect, useMemo, useRef, useState } from 'react'
import type React from 'react'
import { invoke } from '@tauri-apps/api/core'
import { AudioLines, RotateCcw, Undo2 } from 'lucide-react'

/** The part of an upload that plays, in seconds, and its volume in dB. The saved WAV stays the whole upload. */
export type Edit = { start: number; end: number; db: number }
type Edge = 'start' | 'end'

const SHORTEST = 0.1 // less than this is a click, not a sound
const QUIETEST = -24, LOUDEST = 12
const clamp = (v: number, lo: number, hi: number) => Math.max(lo, Math.min(hi, v))
const r2 = (v: number) => Math.round(v * 100) / 100
const sec = (v: number) => `${v.toFixed(2)} s`
const dbText = (v: number) => `${v > 0 ? '+' : v < 0 ? '\u2212' : ''}${Math.abs(v).toFixed(1)} dB`
const isTrimmed = (e: Edit, whole: number) => e.start > 0.004 || e.end < whole - 0.004
const isChanged = (e: Edit, whole: number) => isTrimmed(e, whole) || e.db !== 0
/** What a closed card says about its trim and volume. */
export const editNote = (e: Edit | undefined, whole = 0) => e ? [isTrimmed(e, whole) && `${sec(e.end - e.start)} of ${sec(whole)}`, e.db !== 0 && dbText(e.db)].filter(Boolean).join(', ') : ''

function moveEdge(e: Edit, edge: Edge, to: number, whole: number): Edit {
  const v = to > whole - 0.005 ? whole : Math.max(0, r2(to)) // the last hundredth is the file's own end, which is rarely a round number
  return edge === 'start' ? { ...e, start: clamp(v, 0, Math.max(0, e.end - SHORTEST)) } : { ...e, end: clamp(v, Math.min(whole, e.start + SHORTEST), whole) }
}
/** The kept part moved along the file, its length unchanged. */
function slideTo(e: Edit, start: number, whole: number): Edit {
  const long = e.end - e.start, from = clamp(r2(start), 0, whole - long)
  return { ...e, start: from, end: Math.min(whole, from + long) }
}
/** A saved edit inside its file: the file on disk can be changed by hand. */
function fit(e: Edit, whole: number): Edit {
  const end = clamp(e.end, Math.min(whole, SHORTEST), whole)
  return { start: clamp(e.start, 0, Math.max(0, end - SHORTEST)), end, db: clamp(e.db, QUIETEST, LOUDEST) }
}
/** 0 dB sits in the middle of the slider, -24 at its left end and +12 at its right. */
const toSlider = (db: number) => db < 0 ? db * 2 : db * 4
const fromSlider = (v: number) => Math.round((v < 0 ? v / 2 : v / 4) * 2) / 2 || 0

const SLICES = 1200
type Slice = { loud: number; mid: number }
/** The loudest point and the middle sample in each of SLICES slices of a 16-bit WAV, 0 to 1. The app saves the plain 44-byte header. */
function slicesOf(wav: ArrayBuffer): Slice[] {
  if (wav.byteLength < 46) throw new Error('no sound')
  const pcm = new Int16Array(wav, 44, (wav.byteLength - 44) >> 1), step = pcm.length / SLICES
  return Array.from({ length: SLICES }, (_, i) => {
    let p = 0
    const mid = Math.abs(pcm[Math.floor((i + 0.5) * step)] ?? 0) / 32768
    for (let j = Math.floor(i * step), to = Math.max(j + 1, Math.floor((i + 1) * step)); j < to; j++) p = Math.max(p, Math.abs(pcm[j] ?? 0))
    return { loud: p / 32768, mid }
  })
}

const STEP = 10 / 3, THICK = 5 / 3
/** One line's height per STEP, 0 to 1 against the tallest. Loudest points alone draw a fading sound as a smooth cone, so the sample in the middle roughens each line, down to half its height at most. */
function lineHeights(slices: Slice[], n: number): number[] {
  const all = Array.from({ length: n }, (_, b) => {
    let p = 0
    for (let i = Math.floor(b * slices.length / n), to = Math.max(i + 1, Math.floor((b + 1) * slices.length / n)); i < to; i++) p = Math.max(p, slices[i]?.loud ?? 0)
    return Math.sqrt(p * Math.max(p / 4, slices[Math.floor((b + 0.5) * slices.length / n)]?.mid ?? 0))
  })
  const most = Math.max(...all) || 1
  return all.map(v => v / most)
}
/** Thin upright lines that grow and shrink with the volume. `from` and `to` are the kept part and `mark` the original's end, 0 to 1. */
function waveLines(heights: number[], width: number, height: number, db: number, from: number, to: number, mark: number) {
  const size = 0.72 * 10 ** (db / 50)
  let kept = '', cut = ''
  heights.forEach((v, b) => {
    const x = b * STEP + THICK / 2, a = from * width, z = to * width
    if (Math.min(Math.abs(x - a), Math.abs(x - z)) < 5 || Math.abs(x - mark * width) < 4) return // clear of the handles' pills and the original's line
    const tall = Math.max(THICK, Math.min(1, v * size) * (height - 8)), line = `M${x.toFixed(2)} ${((height - tall) / 2).toFixed(2)}v${tall.toFixed(2)}`
    if (x >= a && x <= z) kept += line; else cut += line
  })
  return { kept, cut }
}

if (import.meta.env?.DEV) {
  const e = { start: 0, end: 2.404, db: 0 }
  const file = new Uint8Array(44 + 2400 * 2 + 1).fill(255, 0, 44) // an odd last byte is no sample
  new DataView(file.buffer).setInt16(44 + 1201 * 2, -16384, true)
  const read = slicesOf(file.buffer)
  console.assert(read.length === SLICES && read[600]?.loud === 0.5 && read[600].mid === 0.5 && read.filter(s => s.loud).length === 1, 'the waveform reads the samples and never the header')
  console.assert([44, 45].every(n => { try { slicesOf(new ArrayBuffer(n)); return false } catch { return true } }), 'a file with no samples has no waveform')
  console.assert(lineHeights([{ loud: 1, mid: 1 }, { loud: 1, mid: 0 }, { loud: 0, mid: 0 }], 3).join() === '1,0.5,0', 'a line drops to half its loudest point at most, and silence stays flat')
  console.assert(!isChanged(moveEdge(moveEdge(e, 'end', 1, 2.404), 'end', 2.4, 2.404), 2.404), 'an end dragged back to the end is no trim')
  console.assert(moveEdge(e, 'start', 9, 2.404).start < e.end && moveEdge({ ...e, start: 1 }, 'end', 0, 2.404).end > 1, 'an edge never passes the other')
  const slid = slideTo({ start: 0.5, end: 1.5, db: 0 }, 9, 2.404)
  console.assert(slid.end === 2.404 && Math.abs(slid.end - slid.start - 1) < 1e-9, 'the kept part stops at the end with its length')
  const odd = fit({ start: 20, end: 25, db: 99 }, 2)
  console.assert(odd.start < odd.end && odd.end === 2 && odd.db === LOUDEST && fit({ start: 0.5, end: 1.5, db: 4 }, 2).start === 0.5, 'an edit past the file is pulled back into it')
  console.assert([-24, -0.5, 0, 0.5, 12].every(v => fromSlider(toSlider(v)) === v), 'every volume has its own place on the slider')
  console.assert(editNote({ start: 0.5, end: 1.75, db: 4 }, 2.4) === '1.25 s of 2.40 s, +4.0 dB' && editNote({ start: 0, end: 1, db: 4 }, 1) === '+4.0 dB' && editNote(undefined, 1) === '', 'a closed card says what was changed')
}

export default function SoundTrim({ slot, label, whole, inGame, saved, head, held, onSave, onPlay }: {
  slot: string
  label: string
  /** The upload's whole length in seconds. */
  whole: number
  saved?: Edit
  /** The length of the in-game sound it stands in for. */
  inGame: number
  /** The playhead's element while this sound plays. */
  head?: React.Ref<HTMLSpanElement>
  held: boolean
  onSave: (edit: Edit | null) => void
  onPlay: () => void
  /** The volume that makes this part as loud as the in-game sound, or null when it could not be told. Left out when the in-game sound cannot be read. */
}) {
  const [slices, setSlices] = useState<Slice[] | null>(null)
  const [failed, setFailed] = useState(!whole)
  useEffect(() => {
    let here = true
    invoke<ArrayBuffer>('sounds_source', { slot }).then(w => { if (here) setSlices(slicesOf(w)) }).catch(() => { if (here) setFailed(true) })
    return () => { here = false }
  }, [slot]) // its key changes with the sound

  const [edit, setEdit] = useState<Edit>(saved ? fit(saved, whole) : { start: 0, end: whole, db: 0 })
  const now = useRef(edit) // pointer moves arrive faster than renders
  const [matching, setMatching] = useState(false)
  const [matchError, setMatchError] = useState('')
  const active = useRef(false)
  useEffect(() => {
    active.current = !held
    return () => { active.current = false }
  }, [held])
  const unsaved = useRef(false)
  const [before, setBefore] = useState<Edit | null>(null) // what Reset trim and volume took away, for its Undo
  const revert = useRef<HTMLButtonElement>(null)
  useEffect(() => {
    if (!before) return
    // oxlint-disable-next-line no-restricted-globals -- how long Undo is offered, as on the app's toasts
    const t = setTimeout(() => {
      const on = document.activeElement
      if (on && on === revert.current) on.parentElement?.querySelector('input')?.focus({ preventScroll: true }) // the button goes, the keyboard focus stays in the card
      setBefore(null)
    }, 10000)
    return () => clearTimeout(t)
  }, [before])
  const change = (next: Edit) => {
    const was = now.current
    if (next.start === was.start && next.end === was.end && next.db === was.db) return
    now.current = next
    setMatchError('')
    unsaved.current = true
    setEdit(next)
    setBefore(null)
  }
  /** Saved when a drag or a key ends, not on every step of it. */
  const save = () => {
    if (!unsaved.current) return
    unsaved.current = false
    onSave(isChanged(now.current, whole) ? now.current : null)
  }

  const area = useRef<HTMLDivElement>(null)
  const [{ width, height }, setSize] = useState({ width: 0, height: 0 })
  useLayoutEffect(() => {
    const el = area.current
    if (!el) return
    const measure = () => setSize({ width: el.clientWidth, height: el.clientHeight })
    measure()
    const watch = new ResizeObserver(measure)
    watch.observe(el)
    return () => watch.disconnect()
  }, [])
  const { start, end, db } = edit, from = whole ? start / whole : 0, to = whole ? end / whole : 1
  // where the original would stop if both started together: a line or, past the end of the file, words
  const ends = start + inGame, past = ends > whole + 0.005, mark = past ? 2 : ends / whole
  const heights = useMemo(() => slices && width ? lineHeights(slices, Math.max(1, Math.floor(width / STEP))) : null, [slices, width]) // the sound's own: a trim or volume move only draws them again
  const lines = useMemo(() => heights && waveLines(heights, width, height, db, from, to, mark), [heights, width, height, db, from, to, mark])

  const drag = useRef<((seconds: number) => Edit) | null>(null)
  const [moving, setMoving] = useState<Edge | 'part' | null>(null)
  const secondsAt = (e: React.PointerEvent) => {
    const r = area.current!.getBoundingClientRect()
    return clamp((e.clientX - r.left) / r.width, 0, 1) * whole
  }
  const press = (e: React.PointerEvent<HTMLDivElement>) => {
    if (e.button || failed || held) return
    e.preventDefault()
    e.currentTarget.setPointerCapture(e.pointerId) // a press let go outside the waveform never clicks the card
    const at = secondsAt(e), was = now.current
    let on = (e.target as HTMLElement).closest<HTMLElement>('[data-edge]')?.dataset.edge as Edge | undefined
    if (!on && at > was.start && at < was.end) {
      if (!isTrimmed(was, whole)) return
      drag.current = s => slideTo(now.current, was.start + s - at, whole)
      setMoving('part')
    } else {
      const off = on ? was[on] - at : 0 // a handle taken beside its line does not jump to the pointer
      const edge = on ??= at <= was.start ? 'start' : 'end'
      drag.current = s => moveEdge(now.current, edge, s + off, whole)
      if (!off) change(drag.current(at))
      area.current?.querySelector<HTMLElement>(`[data-edge="${edge}"]`)?.focus({ preventScroll: true })
      setMoving(edge)
    }
  }
  const edgeKey = (e: React.KeyboardEvent<HTMLElement>, edge: Edge) => {
    if (e.key === ' ') { e.preventDefault(); e.stopPropagation(); if (!held && !failed && !e.repeat) onPlay(); return }
    const step = { ArrowRight: 1, ArrowUp: 1, ArrowLeft: -1, ArrowDown: -1 }[e.key]
    const to = step ? now.current[edge] + step * (e.shiftKey ? 0.1 : 0.01) : { Home: 0, End: whole }[e.key]
    if (to === undefined || held || failed) return
    e.preventDefault()
    e.stopPropagation()
    change(moveEdge(now.current, edge, to, whole))
  }
  const setDb = (v: number) => change({ ...now.current, db: clamp(v, QUIETEST, LOUDEST) })
  const volumeKey = (e: React.KeyboardEvent) => {
    const step = { ArrowRight: 0.5, ArrowUp: 0.5, ArrowLeft: -0.5, ArrowDown: -0.5, PageUp: 3, PageDown: -3 }[e.key]
    const to = step ? now.current.db + step * (e.shiftKey ? 6 : 1) : { Home: QUIETEST, End: LOUDEST }[e.key]
    if (to === undefined) return
    e.preventDefault()
    e.stopPropagation()
    setDb(to)
  }
  const snap = useRef(false) // a press on the middle mark is exactly 0 dB, dragging away from it moves on as usual
  const pressVolume = (e: React.PointerEvent<HTMLInputElement>) => {
    const r = e.currentTarget.getBoundingClientRect(), off = (e.clientX - r.left) / r.width - 0.5
    snap.current = Math.abs(off) < 0.035 && Math.abs(off - toSlider(now.current.db) / 96) > 0.035
  }
  const slideVolume = (v: number) => {
    if (snap.current && Math.abs(v) <= 8) v = 0
    else snap.current = false
    setDb(fromSlider(v))
  }

  const match = async () => {
    const measured = now.current
    setMatching(true)
    setMatchError('')
    try {
      const { db: to, short } = await invoke<{ db: number; short: boolean }>('sounds_match', { slot, edit: measured })
      if (!active.current || measured !== now.current) return
      setDb(to)
      save()
      if (short) setMatchError(`This is as ${to > 0 ? 'loud' : 'quiet'} as it goes. The original is still ${to > 0 ? 'louder' : 'quieter'}.`) // after setDb, which clears it
    } catch (e) {
      if (active.current && measured === now.current) setMatchError(String(e))
    } finally {
      setMatching(false)
    }
  }
  const edited = isChanged(edit, whole), undo = !edited && before
  const reset = () => {
    const was = now.current
    change(undo || { start: 0, end: whole, db: 0 })
    if (!undo) setBefore(was)
    save()
  }
  const level = toSlider(db) / 96 * 100
  const edge = (which: Edge) => {
    const first = which === 'start', x = (first ? from : to) * width
    // the time stands over its handle, and never past the ends of the waveform
    const time = clamp(x, 14, width - 14) - x + (first ? 14 : 4)
    return <div className={`snd-edge${moving === which ? ' is-held' : ''}`} data-edge={which} role="slider" tabIndex={0} style={{ left: x }} onKeyDown={e => edgeKey(e, which)}
      aria-label={`${first ? 'Start' : 'End'} of ${label}`} aria-valuemin={0} aria-valuemax={r2(whole)} aria-valuenow={r2(edit[which])} aria-valuetext={sec(edit[which])} aria-disabled={held}>
      <span className="snd-edge-time" style={{ left: time }}>{sec(edit[which])}</span>
    </div>
  }
  const half = past ? 94 : 40, middle = clamp(mark * width, half, width - half) // half the width of its words
  const near = [from, to].map((at, i) => Math.abs(clamp(at * width, 14, width - 14) - middle) < half + 26 && (i ? 'end' : 'start')).filter(Boolean).join(' ')
  return (
    <div className="snd-trim-in" onPointerUp={save} onPointerCancel={save} onKeyUp={save} onBlur={e => { if (!e.currentTarget.contains(e.relatedTarget)) save() }}>
      <div className="snd-wave" onPointerDown={press} onPointerMove={e => { if (drag.current) change(drag.current(secondsAt(e))) }}
        onLostPointerCapture={() => { drag.current = null; setMoving(null); save() }}>
        <div ref={area} className={`snd-area${isTrimmed(edit, whole) ? ' can-slide' : ''}${moving === 'part' ? ' is-sliding' : ''}`}>
          {failed ? <p className="snd-wave-none">The waveform could not be read. Upload the file again.</p> : width > 0 && <>
            <div className="snd-kept" style={{ left: `${from * 100}%`, right: `${100 - to * 100}%` }}>{head && <span ref={head} className="snd-head" aria-hidden />}</div>
            <svg aria-hidden><path className="is-cut" d={lines?.cut} /><path d={lines?.kept} /></svg>
            {!past && <span className="snd-original" style={{ left: mark * width }} aria-hidden />}
            <span className="snd-original-text" data-near={near} style={{ left: middle }}>{past ? `Original ends ${sec(ends - whole)} past your file` : 'Original ends'}</span>
            {edge('start')}{edge('end')}
          </>}
        </div>
      </div>
      <div className="snd-volume">
        <span aria-hidden>Volume</span>
        <span className="snd-range">
          <span className="snd-track" aria-hidden><i style={{ left: `${50 + Math.min(0, level)}%`, width: `${Math.abs(level)}%` }} /></span>
          <input type="range" min={-48} max={48} step={1} value={toSlider(db)} disabled={failed || held} aria-label={`Volume of ${label}`} aria-valuetext={dbText(db)} title="Press the middle for 0 dB"
            onPointerDown={pressVolume} onChange={e => slideVolume(Number(e.target.value))} onKeyDown={volumeKey} />
        </span>
        <span className="snd-db" aria-hidden>{dbText(db)}</span>
        <button type="button" className="snd-revert snd-match" onClick={() => void match()} disabled={held || failed || matching}
          title="Match the volume of this trim to the in-game sound">
          <AudioLines size={14} aria-hidden />{matching ? 'Matching…' : 'Match original'}
        </button>
        <button ref={revert} type="button" className={`snd-revert${edited || undo ? '' : ' is-off'}`} disabled={failed || held} onClick={reset} title={undo ? 'Bring back your trim and volume' : 'Use the whole file at its own volume'}>
          {undo ? <Undo2 size={14} aria-hidden /> : <RotateCcw size={14} aria-hidden />}{undo ? 'Undo' : 'Reset trim and volume'}
        </button>
      </div>
      {matchError && <p role="alert">{matchError}</p>}
    </div>
  )
}
