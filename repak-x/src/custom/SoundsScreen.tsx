// repakxtra: the Sounds tab: drop audio on a slot or a folder, then Install builds one pak from the filled slots
import { useCallback, useEffect, useId, useLayoutEffect, useMemo, useRef, useState } from 'react'
import type React from 'react'
import { createPortal } from 'react-dom'
import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import { open as pick } from '@tauri-apps/plugin-dialog'
import { ArrowLeftRight, Check, Download, FolderOpen, Lock, Play, Search, SlidersHorizontal, Square, Undo2, Upload, Volume2, X } from 'lucide-react'
import { getHeroImageById, useHeroImages } from '../utils/heroImages'
import data from '../data/sound_slots.json'
import { oldNames } from './heroAliases'
import type { LoadoutProps } from './Loadouts'
import { useView } from './loadoutStore'
import { modalOpen } from './dialogFocus'
import { cue } from './sounds'
import { Num } from './motion'
import { useMenuKeys } from './menuKeys'
import { PRESETS, renderPreset, type Preset } from './soundPresets'
import SoundTrim, { editNote, type Edit } from './SoundTrim'
import { openPreviewSetup } from './previews'
import ConfirmRow from './ConfirmRow'
import { savedItem } from './storageCarryOver'

const SHOW_ADD_FOLDER = false // a folder still fills slots by name when dropped anywhere on the tab

type Slot = { id: string; group: string; name: string; /** the words said, where one slot is one line */ line?: string; /** the in-game sound's length */ seconds: number; sounds: number[] }
type State = { names: Record<string, string>; edits: Record<string, Edit>; /** each saved sound's whole length */ seconds: Record<string, number>; can_play_original: boolean }
/** `now` is the sound that took its place, none when the in-game one did. */
type Reverted = { slot: Slot; name: string; wav: Blob; edit?: Edit; now?: string }
const GROUPS = data.groups
const SLOTS = data.slots as Slot[]
const groupOf = (s: Slot) => GROUPS.find(g => g.id === s.group)
/** The slot that swaps this line together with others. It plays while the line has no sound of its own. */
const wholeOf = (s: Slot) => SLOTS.find(o => o.sounds.length > s.sounds.length && s.sounds.every(id => o.sounds.includes(id)))
const heroOf = (s: Slot) => groupOf(s)?.heroId ?? /^ult-(\d+)-/.exec(s.id)?.[1]
/** Names groups had before: files named after those still find their slots. Both ids say who hears the line backwards, kept because saved sounds use them. */
const OLD_GROUPS: Record<string, string[]> = {
  'ult-team': ['Ult lines: enemies', 'Enemy ult voice lines', 'Enemy Ultimate', 'Ally Ultimate (Yours)'],
  'ult-enemy': ['Ult lines: your team', 'Ally ult voice lines'],
}
const RAIL = [
  { label: 'Gameplay', groups: GROUPS.filter(g => !g.heroId && !g.id.startsWith('ult-')) },
  { label: 'Heroes', groups: GROUPS.filter(g => g.heroId) },
  { label: 'Voice Lines', groups: GROUPS.filter(g => g.id.startsWith('ult-')) },
]
const words = (t: string) => t.toLowerCase().replace(/[^\p{L}\p{N}]+/gu, ' ').trim()
function matchesSound(s: Slot, q: string, saved?: string) {
  const group = groupOf(s)?.name ?? ''
  return [s.name, ...oldNames(s.name)].some(n => (' ' + words(`${group} ${n} ${s.line ?? ''}`)).includes(' ' + q))
    || Boolean(saved && words(saved).includes(q))
}
const MAX_SECONDS = 30
const AUDIO = ['wav', 'mp3', 'ogg', 'flac', 'm4a']
const EMPTY_STATE: State = { names: {}, edits: {}, seconds: {}, can_play_original: false }
/** The app's own sounds are leveled already: only an upload has a trim and a volume. */
const isBuiltIn = (name: string) => PRESETS.some(p => p.name === name)
/** Keep the saved WAV, not its source path. An upload may have moved. */
export async function revertSounds(slots: Slot[], newest: Record<string, number>, cut: number) {
  const { names, edits } = await invoke<State>('sounds_state')
  const removed: Reverted[] = [], failed: string[] = []
  for (const slot of slots) {
    const name = names[slot.id]
    if (!name) continue
    try {
      const wav = new Blob([await invoke<ArrayBuffer>('sounds_source', { slot: slot.id })])
      await invoke('sounds_clear', { slot: slot.id })
      // An already empty slot keeps its earlier Undo. A newer pick can also arrive while the WAV is read.
      newest[slot.id] = Math.max(cut, newest[slot.id] ?? 0)
      removed.push({ slot, name, wav, edit: edits[slot.id] })
    } catch (e) { failed.push(`${slot.name}: ${String(e)}`) }
  }
  return { removed, failed }
}

/** Saves a sound into its slot. An upload it takes the place of is read first, for Undo. */
export async function storeSound(slot: Slot, name: string, wav: Uint8Array, edit: Edit | undefined, keepOld: boolean) {
  const saved = keepOld ? await invoke<[string, Edit | null] | null>('sounds_saved', { slot: slot.id }) : null
  const old: Reverted | null = saved && !isBuiltIn(saved[0]) ? { slot, name: saved[0], edit: saved[1] ?? undefined, now: name, wav: new Blob([await invoke<ArrayBuffer>('sounds_source', { slot: slot.id })]) } : null
  const seconds = await invoke<number | null>('sounds_set', wav, { headers: { slot: slot.id, name: encodeURIComponent(name), edit: edit ? encodeURIComponent(JSON.stringify(edit)) : '' } })
  return { old, seconds }
}
/** The state with one slot's sound just saved: the same as reading it again. */
export function withSound(st: State, slot: string, name: string, edit: Edit | undefined, seconds: number | null): State {
  const set = <T,>(all: Record<string, T>, v: T | null | undefined) => { const { [slot]: _, ...rest } = all; return v == null ? rest : { ...rest, [slot]: v } }
  return { ...st, names: set(st.names, name), edits: set(st.edits, edit), seconds: set(st.seconds, seconds) }
}

/** A newer choice can arrive before a restore starts or while the save is queued. */
export async function restoreSounds(removed: Reverted[], eligible: (slot: Slot) => boolean, save: (item: Reverted) => Promise<boolean>) {
  const retry: Reverted[] = []
  let kept = 0
  for (const item of removed) {
    if (!eligible(item.slot)) { kept++; continue }
    if (await save(item)) continue
    if (eligible(item.slot)) retry.push(item)
    else kept++
  }
  return { retry, kept }
}

const PREVIEW_KIT_HELP = 'The sound decoder is missing. Reinstall the app or install the optional kit in Setup.'

const norm = (s: string) => s.toLowerCase().replace(/\.[a-z0-9]+$/, '').replace(/[^a-z0-9]/g, '')
const fileName = (p: string) => p.split(/[\\/]/).pop() ?? p
/** the slot a file's name stands for: its group and name, or its name alone when only one slot has it */
const slotFor = (path: string) => {
  const n = norm(fileName(path))
  const called = (names: (s: Slot) => string[]) => {
    const full = SLOTS.find(s => names(s).some(x => [GROUPS.find(g => g.id === s.group)?.name, ...OLD_GROUPS[s.group] ?? []].some(g => g && norm(`${g} ${x}`) === n)))
    const plain = SLOTS.filter(s => names(s).some(x => norm(x) === n))
    return full ?? (plain.length === 1 ? plain[0] : undefined)
  }
  return called(s => [s.name]) ?? called(s => s.id === 'streak-1' ? ['First KO'] : oldNames(s.name)) // a slot of that name, then a hero's old one ("Hulk" is a slot too)
}

if (import.meta.env?.DEV) {
  const heroes = RAIL.find(section => section.label === 'Heroes')!.groups
  const dash = slotFor('Black Panther Dash.wav')!
  console.assert(heroes[0]?.id === dash.group && heroOf(dash) === '1026' && RAIL.filter(section => section.groups.some(g => g.id === dash.group)).length === 1, 'Black Panther appears once, in Heroes, with the right portrait')
  console.assert(matchesSound(dash, 'black panther dash') && matchesSound(dash, words('chime.wav'), 'Double_Chime.wav') && !matchesSound(dash, 'chime'), 'search includes the group, slot and saved file')
  const aiming = slotFor('Deadpool Gun ultimate, you and enemies.wav')!
  console.assert(heroOf(aiming) === '1057' && matchesSound(aiming, words('What are you AIMING at?')), 'a line is found by its words')
  console.assert(wholeOf(aiming)?.id === 'ult-1057-team' && SLOTS.filter(wholeOf).length === 8, 'a single line knows the slot for all four, and only those eight have one')
  console.assert(SLOTS.filter(s => groupOf(s)?.heroId).every(s => slotFor(`${groupOf(s)?.name} ${s.name}.wav`) === s), "a file named after a hero's slot fills that slot")
  console.assert(!matchesSound(SLOTS.find(s => s.id === 'overtime')!, 'over time'), 'overtime and over time are different sounds')
  const yours = GROUPS.find(g => g.id === 'ult-team')?.name
  const id = (name: string) => slotFor(`C:\\x\\${yours} ${name}.wav`)?.id
  console.assert(id('Hulk') === 'ult-1011-hero-hulk-team' && id('Bruce Banner') === 'ult-1011-banner-team', "a hero's form keeps its own slot")
  const hulk = (group: string) => slotFor(`${group} Hulk.wav`)?.id
  console.assert(['Ult lines enemies', 'Enemy ult voice lines', 'Enemy Ultimate', 'Ally Ultimate (Yours)'].every(g => hulk(g) === 'ult-1011-hero-hulk-team'), 'old names of the line you and enemies hear')
  console.assert(['Ult lines your team', 'Ally ult voice lines', 'Ally Ultimate'].every(g => hulk(g) === 'ult-1011-hero-hulk-enemy'), 'and names of the line teammates hear')
  console.assert(Boolean(id('Jeff the Landshark')) && id('Jeff the Landshark') === id('Jeff The Land Shark') && id('Punisher') === id('The Punisher'), 'and an old name finds its hero')
}

/** Audio as a 16-bit WAV at its own rate (48 kHz here), at most two channels. `frames` past its end are silent. */
export function encodeWav(out: Pick<AudioBuffer, 'numberOfChannels' | 'length' | 'sampleRate' | 'getChannelData'>, frames = out.length): Uint8Array {
  const ch = Math.min(2, out.numberOfChannels), rate = out.sampleRate
  const planes = Array.from({ length: ch }, (_, c) => out.getChannelData(c))
  const wav = new DataView(new ArrayBuffer(44 + frames * ch * 2))
  const text = (o: number, s: string) => [...s].forEach((c, i) => wav.setUint8(o + i, c.charCodeAt(0)))
  text(0, 'RIFF'); wav.setUint32(4, 36 + frames * ch * 2, true); text(8, 'WAVEfmt ')
  wav.setUint32(16, 16, true); wav.setUint16(20, 1, true); wav.setUint16(22, ch, true); wav.setUint32(24, rate, true)
  wav.setUint32(28, rate * ch * 2, true); wav.setUint16(32, ch * 2, true); wav.setUint16(34, 16, true)
  text(36, 'data'); wav.setUint32(40, frames * ch * 2, true)
  for (let i = 0, o = 44, end = Math.min(frames, out.length); i < end; i++) for (let c = 0; c < ch; c++, o += 2) wav.setInt16(o, Math.max(-1, Math.min(1, planes[c][i])) * 32767, true)
  return new Uint8Array(wav.buffer)
}

/** Any audio file the WebView can decode, as a 48 kHz 16-bit WAV of at most MAX_SECONDS (mono stays mono). */
async function toWav(bytes: ArrayBuffer): Promise<{ wav: Uint8Array; cut: boolean }> {
  const ctx = new AudioContext({ sampleRate: 48000 }) // decoded at 48 kHz, so the render below resamples nothing
  const buf = await ctx.decodeAudioData(bytes).finally(() => void ctx.close())
  const ch = Math.min(2, buf.numberOfChannels)
  const cut = buf.duration > MAX_SECONDS
  const frames = Math.max(1, Math.ceil(Math.min(buf.duration, MAX_SECONDS) * 48000))
  if (buf.numberOfChannels <= 2 && buf.sampleRate === 48000) return { wav: encodeWav(buf, frames), cut } // a render would give these same samples back
  const off = new OfflineAudioContext(ch, frames, 48000)
  const src = off.createBufferSource()
  src.buffer = buf
  src.connect(off.destination)
  src.start()
  return { wav: encodeWav(await off.startRendering()), cut }
}

/** The play under way: which `${slot}:yours` or `${slot}:game` it is, and whether its audio has started. */
export type Playing = { key: string; started: boolean }
/** the next play for a click: a click on the one loading or playing stops it, and a click on another starts that one */
export function nextPlay(now: Playing | null, e: { t: 'click' | 'started'; key: string } | { t: 'ended' }): Playing | null {
  if (e.t === 'ended') return null
  if (e.t === 'started') return now?.key === e.key ? { key: e.key, started: true } : now
  return now?.key === e.key ? null : { key: e.key, started: false }
}
/** Show Stop from the click, including while the clip loads. */
export const iconPhase = (now: Playing | null, key: string): 'rest' | 'load' | 'stop' => now?.key !== key ? 'rest' : now.started ? 'stop' : 'load'
if (import.meta.env?.DEV) {
  const a = 'head-hit:yours', b = 'head-hit:game'
  const clicked = nextPlay(null, { t: 'click', key: a })
  console.assert(iconPhase(null, a) === 'rest' && iconPhase(clicked, a) === 'load' && iconPhase(clicked, b) === 'rest', 'a click shows Stop (the load phase) on that icon only')
  const on = nextPlay(clicked, { t: 'started', key: a })
  console.assert(iconPhase(on, a) === 'stop', 'Stop once the audio starts')
  console.assert(nextPlay(on, { t: 'click', key: a }) === null && nextPlay(clicked, { t: 'click', key: a }) === null, 'a click on the loading or playing one stops it')
  const other = nextPlay(clicked, { t: 'click', key: b })
  console.assert(iconPhase(other, b) === 'load' && iconPhase(other, a) === 'rest', 'another slot takes over')
  console.assert(nextPlay(other, { t: 'started', key: a }) === other, 'a replaced play starting late changes nothing')
  console.assert(nextPlay(on, { t: 'ended' }) === null, 'back to rest when it ends')
}

function Listen({ label, title, phase, yours, disabled, onClick }: {
  label: string; title: string; phase: ReturnType<typeof iconPhase>; yours?: boolean; disabled: boolean; onClick: () => void
}) {
  const action = `${phase === 'rest' ? 'Play' : 'Stop'} ${title}`
  return <button type="button" className={`snd-listen t-icon-swap${yours ? ' is-yours' : ''}`} data-state={phase === 'rest' ? 'a' : 'b'}
    onClick={onClick} disabled={disabled} aria-busy={phase === 'load'} aria-label={action} title={action}>
    {/* transitions.dev: Icon swap. Play becomes Stop from the click on */}
    <span className="snd-listen-glyph"><Play size={12} className="t-icon" data-icon="a" aria-hidden /><Square size={10} className="t-icon" data-icon="b" aria-hidden /></span>
    <span className={`snd-listen-text${phase === 'load' ? ' t-shimmer' : ''}`}>{label}</span>
  </button>
}

/** where a menu of height h goes beside its button: below, else above, else the larger room, cut to fit */
export function menuPlace(b: { top: number; bottom: number }, room: { top: number; bottom: number }, h: number): { top: number; height: number } {
  const lo = room.top + 8, hi = room.bottom - 8
  const under = Math.max(b.bottom + 6, lo), over = Math.min(b.top - 6, hi) // the button itself can be outside: a window made smaller
  const below = hi - under, above = over - lo
  const height = Math.max(0, Math.min(h, h <= below ? below : Math.max(above, below)))
  return { top: h <= below || (h > above && below >= above) ? under : over - height, height }
}
if (import.meta.env?.DEV) {
  const room = { top: 32, bottom: 764 }, at = (top: number, h = 420) => menuPlace({ top, bottom: top + 32 }, room, h)
  console.assert(at(100).top === 138 && at(100).height === 420, 'under its button while it fits')
  console.assert(at(700).top === 274 && at(700).height === 420, 'else over it')
  console.assert([60, 100, 340, 380, 420, 700, 730].every(t => { const p = at(t); return p.top >= 40 && p.top + p.height <= 756 && (p.top >= t + 38 || p.top + p.height <= t - 6) }), 'never under the title bar, the log bar, or its button')
  console.assert(at(400).top === 40 && at(400).height === 354 && at(340).top === 378 && at(340).height === 378, 'fits neither way: the larger side, cut')
  console.assert([-60, 10, 780, 2000].every(t => { const p = at(t); return p.height > 0 && p.top >= 40 && p.top + p.height <= 756 }), 'a button scrolled or resized out of the room leaves it in the room')
}

const presetKey = (p: Preset) => `preset:${p.id}`

/** a slot's Swap sound menu sits in a portal so the scrolling list never clips it */
function SwapMenu({ anchor, current, playing, onUpload, onPick, onHear, onClose }: { anchor: HTMLElement; current?: string; playing: Playing | null; onUpload: () => void; onPick: (p: Preset) => void; onHear: (p: Preset) => void; onClose: () => void }) {
  const menu = useRef<HTMLDivElement>(null)
  const [pos, setPos] = useState<{ top: number; right: number; height: number } | null>(null)
  useLayoutEffect(() => {
    const place = () => {
      const r = anchor.getBoundingClientRect(), room = { top: document.querySelector('.titlebar')?.getBoundingClientRect().bottom ?? 0, bottom: document.querySelector('.log-drawer')?.getBoundingClientRect().top ?? innerHeight }
      const el = menu.current!
      el.style.maxHeight = '' // its own height, before the cut
      const to = menuPlace(r, room, el.offsetHeight)
      el.style.maxHeight = `${to.height}px`
      setPos({ ...to, right: innerWidth - r.right })
    }
    place()
    window.addEventListener('resize', place)
    return () => window.removeEventListener('resize', place)
  }, [anchor])
  const close = useCallback(() => { onClose(); anchor.focus({ preventScroll: true }) }, [anchor, onClose])
  useEffect(() => {
    const away = (e: PointerEvent) => { if (!menu.current?.contains(e.target as Node) && !anchor.contains(e.target as Node)) onClose() }
    const esc = (e: KeyboardEvent) => { if (e.key === 'Escape') { e.stopPropagation(); close() } }
    window.addEventListener('pointerdown', away)
    window.addEventListener('keydown', esc, true)
    return () => { window.removeEventListener('pointerdown', away); window.removeEventListener('keydown', esc, true) }
  }, [anchor, onClose, close])
  const keys = useMenuKeys(menu, close, undefined, { item: '.xtra-item, .snd-upload', row: '.snd-preset-row', clicked: true })
  useEffect(() => { menu.current?.querySelector<HTMLElement>('.xtra-item[aria-checked="true"]')?.focus({ preventScroll: true }) }, []) // after useMenuKeys put it on the first
  const onKeyDown = (e: React.KeyboardEvent<HTMLElement>) => {
    const t = e.target as HTMLElement, row = t.closest('.snd-preset-row'), play = row?.querySelector<HTMLElement>('.lo-icon')
    if (row && (e.key === 'ArrowLeft' || e.key === 'ArrowRight')) {
      e.preventDefault()
      e.stopPropagation();
      (e.key === 'ArrowLeft' ? play : row.querySelector<HTMLElement>('.xtra-item'))?.focus({ preventScroll: true })
    } else if (t === play && (e.key === 'Enter' || e.key === ' ')) e.stopPropagation() // the button's own click plays it
    else keys(e)
  }
  /** The row the arrow keys reached scrolls into the cut menu. Never scrollIntoView: it scrolls the page behind too. */
  const show = (e: React.FocusEvent<HTMLElement>) => {
    const r = e.target.getBoundingClientRect(), m = e.currentTarget.getBoundingClientRect()
    e.currentTarget.scrollTop += Math.min(0, r.top - m.top - 5) || Math.max(0, r.bottom - m.bottom + 5)
  }
  return createPortal(
    <div ref={menu} className="xtra-menu snd-preset-menu" role="menu" aria-label="Swap sound" onKeyDown={onKeyDown}
      onFocus={show}
      style={{ position: 'fixed', top: pos?.top ?? -9999, right: pos?.right ?? 0, maxHeight: pos?.height }}>
      <button type="button" role="menuitem" className="lo-text-btn snd-upload" onClick={() => { close(); onUpload() }} title="Upload an audio file, or drop one on the card"><Upload size={14} aria-hidden />Upload a file</button>
      <div className="context-menu-separator" role="separator" />
      <div role="group" aria-labelledby="snd-built-in">
        <div className="context-menu-header" id="snd-built-in">Built in</div>
        {PRESETS.map(p => {
          const on = p.name === current, stopShown = iconPhase(playing, presetKey(p)) !== 'rest', act = `${stopShown ? 'Stop' : 'Play'} ${p.name}`
          return (
            <div key={p.id} className="snd-preset-row" role="none">
              {/* transitions.dev: Icon swap. Play and Stop share one slot */}
              <button type="button" role="menuitem" tabIndex={-1} className="lo-icon t-icon-swap" data-state={stopShown ? 'b' : 'a'} title={act} aria-label={act} onClick={() => onHear(p)}>
                <Play size={14} className="t-icon" data-icon="a" aria-hidden />
                <Square size={12} className="t-icon" data-icon="b" aria-hidden />
              </button>
              <button type="button" role="menuitemradio" aria-checked={on} className="xtra-item" onClick={() => onPick(p)} title={on ? undefined : `Use ${p.name} for this slot`}>
                <span className="snd-preset-name">{p.name}</span>{on && <Check size={14} aria-hidden />}
              </button>
            </div>
          )
        })}
      </div>
    </div>, document.body)
}

type FileStamp = { size: number; modified: number; volume: number; file: string }
export type SoundStamp = FileStamp & { parts: (FileStamp | null)[] }
type Replacement = { name: string; path: string; expect: SoundStamp }
export type SoundsProps = Pick<LoadoutProps, 'alert' | 'blocked'> & {
  mods: { path: string }[]
  folder: string
  onInstall: (path: string) => Promise<void>
  onReplace: (oldPath: string, path: string, expect: SoundStamp) => Promise<void>
}

const NAME_KEY = 'repakxtra.soundsName'
/** The name as xtra_sounds.rs mod_stem files it, lowercased: an installed mod with this stem is the one Install would duplicate */
export const soundStem = (name: string) => (name.replace(/[^A-Za-z0-9 _-]/g, '').trim().split(/\s+/).join(' ') || 'Custom sounds').toLowerCase()
const stemOf = (p: string) => (p.split(/[\\/]/).pop() ?? '').replace(/^!/, '').replace(/(\.pak)?\.(pak|utoc|ucas|bak_repak|pak_disabled)$/i, '').replace(/(_\d+)?_P$/i, '').toLowerCase()
console.assert(soundStem('  My  kill/sounds! v2 ') === 'my killsounds v2' && soundStem('?!') === 'custom sounds', 'the same stem as mod_stem')
console.assert(stemOf('C:\\m\\~mods\\Custom sounds_9999999_P.pak') === 'custom sounds', 'an installed sound mod reads back to its stem')

function spareName(paths: string[]) {
  const stems = new Set(paths.map(stemOf))
  let n = 1
  while (stems.has(`sound mod ${n}`)) n++
  return `Sound Mod ${n}`
}

export async function soundTarget(typed: string, current: () => boolean) {
  const paths = await invoke<string[]>('sounds_installed')
  if (!current()) return
  if (!typed.trim()) return { name: spareName(paths) }
  const stem = soundStem(typed)
  const path = paths.find(p => stemOf(p) === stem)
  if (!path) return { name: typed }
  const expect = await invoke<SoundStamp | null>('xtra_file_stamp', { path })
  if (!current()) return
  if (!expect) throw new Error('The installed copy could not be read.')
  return { name: typed, replace: { name: typed, path, expect } }
}

export default function SoundsScreen({ alert, blocked, mods, folder, onInstall, onReplace }: SoundsProps) {
  useHeroImages()
  const shown = useView() === 'sounds'
  const [group, setGroup] = useState(GROUPS[0].id)
  const [query, setQuery] = useState('')
  const [soundState, setSt] = useState<State | null>(null)
  const st = soundState ?? EMPTY_STATE
  const previewKitMissing = soundState?.can_play_original === false
  const previewKitHelpId = useId()
  const makeWhyId = useId()
  const [reading, setReading] = useState<Record<string, { name: string; n: number }>>({}) // slot -> the newest file being read, and how many are
  const [over, setOver] = useState<string | null>(null) // the slot (or 'folder') a drag is over
  const [playing, setPlaying] = useState<Playing | null>(null)
  const playingNow = useRef<Playing | null>(null) // the same, for the drop listener and a play's end (bound once, so their state is stale)
  playingNow.current = playing
  const [making, setMaking] = useState<string | null>(null)
  const audio = useRef<{ el: HTMLAudioElement; url: string } | null>(null)
  const playhead = useRef<HTMLSpanElement>(null) // how far the sound is, in the open waveform
  const [trim, setTrim] = useState<{ open?: string; closing?: string }>({}) // the slot whose trim and volume are open, and the one folding shut
  const [saves, setSaves] = useState<Record<string, number>>({}) // slot -> how often its sound was replaced, so an open waveform is read again
  const newest = useRef<Record<string, number>>({}) // per slot, the latest drop or pick that reached it: an earlier one never lands over it
  const committed = useRef<Record<string, number>>({}) // only a successful replacement or clear invalidates Undo
  const lastClearAll = useRef(0) // cancels older imports without invalidating Undo on slots that were already empty
  const dropSeq = useRef(0) // numbers each drop or pick when it happens (a folder's files share their drop's number)
  const [batches, setBatches] = useState(0) // folders or file sets being read: Install waits for all of them
  const [menuFor, setMenuFor] = useState<{ slot: Slot; anchor: HTMLElement } | null>(null) // the slot whose Swap sound menu is open
  const closeMenu = useCallback(() => setMenuFor(null), [])
  const playToken = useRef(0) // a play still loading when another starts (or Stop) never starts after it
  const writes = useRef<Promise<unknown>>(Promise.resolve()) // the app's commands run side by side: what is saved here goes in the order it was made
  const inOrder = <T,>(run: () => Promise<T>): Promise<T> => { const p = writes.current.then(run); writes.current = p.catch(() => undefined); return p }

  const asked = useRef(0) // only the newest state read lands: a slower, older one never overwrites it
  const lastRead = useRef<Promise<void>>(Promise.resolve())
  const settled = useRef(false) // the newest read landed: a save adds its slot to it, while one under way could miss that save
  // repakxtra: a failed read says so once (slots would look empty, as if nothing was saved)
  const readSounds = (recover: boolean) => {
    const n = ++asked.current
    settled.current = false
    return lastRead.current = invoke<State>('sounds_state', { recover }).then(v => { if (n === asked.current) { settled.current = true; setSt(v) } }).catch(e => {
      if (n !== asked.current) return
      const damaged = String(e) === 'The saved trims and volumes in edits.json are damaged.'
      if (damaged) {
        const id = alert.warning('Some sound edits are damaged', 'Recovery saves a copy of edits.json in the sounds folder and keeps readable edits. Other sounds play in full at their original volume.', {
          duration: 0, action: { label: 'Recover edits', onClick: () => { alert.dismissAlert(id); void readSounds(true) } },
        })
      } else alert.warning('Could not read your sounds', `The slots may look empty. ${String(e)}`, { action: { label: 'Try again', onClick: () => { void readSounds(false) } } })
    })
  }
  const refresh = () => readSounds(false)
  /** Settles when the newest state read has (a read started meanwhile is waited for too): only then is the state on screen read back. */
  const readBack = async () => { let p; do { p = lastRead.current; await p } while (p !== lastRead.current) }
  useEffect(() => { if (shown) void refresh() }, [shown])
  useEffect(() => { // the preview kit installed in Setup turns the Game buttons on
    window.addEventListener('preview-kit-changed', refresh)
    return () => window.removeEventListener('preview-kit-changed', refresh)
  }, [])

  const heard = useRef<{ ctx: AudioContext | null; src: AudioBufferSourceNode | null; token: number }>({ ctx: null, src: null, token: 0 })
  /** Ends a menu preview, and one still rendering never starts. */
  const hush = () => {
    heard.current.token++
    try { heard.current.src?.stop() } catch { /* already ended */ }
    heard.current.src = null
  }
  useEffect(() => () => void heard.current.ctx?.close(), [])
  useEffect(() => { if (playingNow.current?.key.startsWith('preset:')) stop() }, [menuFor?.slot.id]) // a menu closed, or opened on another slot, takes its preview with it
  const replay = useRef<string | null>(null)
  const stop = () => {
    replay.current = null
    playToken.current++
    hush() // one sound at a time: a slot's play and a menu preview never overlap
    if (audio.current) { audio.current.el.pause(); URL.revokeObjectURL(audio.current.url) }
    audio.current = null
    playingNow.current = null
    setPlaying(null)
  }
  useEffect(() => {
    if (!shown) setMenuFor(null)
    return () => { if (shown) stop() }
  }, [shown]) // leaving the tab also cancels a pending replay

  /** A menu preview in the slots' playing state: a click on the one playing stops it, a replaced one never starts. */
  const hear = async (p: Preset) => {
    const key = presetKey(p), next = nextPlay(playingNow.current, { t: 'click', key })
    stop()
    if (!next) return
    const token = heard.current.token
    setPlaying(playingNow.current = next)
    try {
      const buf = await renderPreset(p)
      if (token !== heard.current.token) return
      const ctx = heard.current.ctx ??= new AudioContext()
      const src = ctx.createBufferSource()
      src.buffer = buf
      src.connect(ctx.destination)
      src.onended = () => { if (heard.current.src === src) stop() }
      heard.current.src = src
      src.start()
      setPlaying(n => (playingNow.current = nextPlay(n, { t: 'started', key })))
    } catch {
      if (token === heard.current.token) stop()
    }
  }

  /** A dropped or browsed file into a slot. True when the slot got its sound. */
  const assign = (slot: Slot, path: string, seq = ++dropSeq.current, replaced?: Reverted[]) => put(slot, fileName(path), async () => {
    const bytes = await invoke<ArrayBuffer>('sounds_read', { path })
    return toWav(bytes).catch(() => { throw new Error(`${fileName(path)} could not be read as audio. Use a .wav, .mp3, or .ogg.`) })
  }, seq, { replaced })
  /** A built-in sound into a slot, under its name. */
  const pickPreset = (slot: Slot, anchor: HTMLElement, p: Preset) => {
    setMenuFor(null)
    if (clearingRef.current) return
    focusBack.current = anchor as HTMLButtonElement
    void put(slot, p.name, async () => ({ wav: encodeWav(await renderPreset(p)), cut: false }), ++dropSeq.current)
  }
  const focusBack = useRef<HTMLButtonElement | null>(null) // a pick's Swap sound button: off until the sound is in, then the focus is back on it
  useEffect(() => {
    const b = focusBack.current
    if (!b || b.disabled) return
    focusBack.current = null
    if (document.activeElement === document.body) b.focus({ preventScroll: true })
  }, [reading])
  const put = async (slot: Slot, name: string, load: () => Promise<{ wav: Uint8Array; cut: boolean }>, seq: number, { restoring = false, edit, replaced }: { restoring?: boolean; edit?: Edit; replaced?: Reverted[] } = {}): Promise<boolean> => {
    const several = restoring || !!replaced // one of many: whoever saves them reads the state again once, after the last
    let onScreen = false
    name = [...name].slice(0, 200).join('') // all sounds_set keeps, Undo compares the two
    const lost: Reverted[] = replaced ?? [] // an upload this one takes the place of, for Undo
    const cancelled = () => restoring ? committed.current[slot.id] !== seq : seq < lastClearAll.current || seq < (newest.current[slot.id] ?? 0)
    if (clearingRef.current || cancelled()) return false
    if (replay.current === slot.id) replay.current = null
    if (playingNow.current?.key.startsWith(`${slot.id}:`)) stop()
    if (!restoring) newest.current[slot.id] = seq
    setReading(r => ({ ...r, [slot.id]: { name, n: (r[slot.id]?.n ?? 0) + 1 } }))
    try {
      const { wav, cut } = await load()
      // a newer file was put on this slot while this one was read, or waited for another's save
      const saved = await inOrder(async () => {
        if (cancelled()) return false
        const { old, seconds } = await storeSound(slot, name, wav, edit, !restoring)
        committed.current[slot.id] = seq
        if (old) lost.push(old)
        if (several && settled.current) { onScreen = true; setSt(v => v && withSound(v, slot.id, name, edit, seconds)) }
        return true
      })
      if (!saved) return false
      if (!replaced) offerUndo(lost, seq)
      if (cut) alert.info(slot.name, `Only its first ${MAX_SECONDS} seconds are used.`)
      return true
    } catch (e) {
      cue('warning'); alert.warning(slot.name, e instanceof Error ? e.message : String(e))
      return false
    } finally {
      try { if (!onScreen) await refresh() } finally {
        setSaves(v => ({ ...v, [slot.id]: (v[slot.id] ?? 0) + 1 }))
        setReading(r => { const { [slot.id]: was, ...rest } = r; return was && was.n > 1 ? { ...r, [slot.id]: { ...was, n: was.n - 1 } } : rest })
      }
    }
  }

  /** Several files or folders: each file fills the slots its name stands for. */
  const fillByName = async (paths: string[], seq = ++dropSeq.current) => {
    setBatches(n => n + 1) // from the drop on, listing the folder included: Install waits until every file is in
    try { await fillFiles(paths, seq) } finally { setBatches(n => n - 1) }
  }
  const fillFiles = async (paths: string[], seq: number) => {
    const files = (await Promise.all(paths.map(async p => {
      const inside = await invoke<string[]>('sounds_folder', { path: p }).catch(() => [])
      return inside.length ? inside : [p]
    }))).flat().filter(p => AUDIO.includes(p.split('.').pop()?.toLowerCase() ?? ''))
    // one file per slot: a group-and-name file ("Combat Bodyshot kill") wins over a plain one, else the first found
    const bySlot = new Map<string, readonly [Slot, string]>()
    for (const f of files) {
      const s = slotFor(f)
      const full = s && ![s.name, ...oldNames(s.name)].some(x => norm(fileName(f)) === norm(x))
      if (s && (!bySlot.has(s.id) || full)) bySlot.set(s.id, [s, f])
    }
    const pairs = [...bySlot.values()]
    if (!pairs.length) {
      cue('warning')
      alert.warning('No file matched a slot', files.length ? 'Name each file like its slot, for example Double kill.wav, or drop one file on a slot.' : 'Drop .wav, .mp3, or .ogg files.')
      return
    }
    // one at a time: each file is read and decoded whole, a folder of songs at once would fill the WebView's memory
    let added = 0
    const replaced: Reverted[] = []
    for (const [s, f] of pairs) if (await assign(s, f, seq, replaced)) added++
    await refresh()
    const left = files.length - pairs.length
    if (added) { cue('success'); alert.success(`${added} ${added === 1 ? 'sound' : 'sounds'} added`, left ? `${left} ${left === 1 ? 'file was' : 'files were'} not used: no slot matched, or another file filled it.` : undefined) }
    offerUndo(replaced, seq)
  }

  // files dropped on the window fill the slot under them, or else the slots their names match
  const slotAt = (pos?: { x: number; y: number }) => {
    if (!pos) return null
    const el = document.elementFromPoint(pos.x / devicePixelRatio, pos.y / devicePixelRatio)
    return el?.closest<HTMLElement>('[data-snd-slot]')?.dataset.sndSlot ?? null
  }
  useEffect(() => {
    if (!shown) return
    type P = { paths?: string[]; position?: { x: number; y: number } }
    const offs = [
      listen<P>('tauri://drag-over', e => setOver(modalOpen() || clearingRef.current ? null : slotAt(e.payload.position))),
      listen('tauri://drag-leave', () => setOver(null)),
      listen<P>('tauri://drag-drop', e => {
        setOver(null)
        if (modalOpen() || clearingRef.current) return // a dialog over the tab gets the drop, and Clear all blocks new imports until done
        const paths = e.payload.paths ?? []
        const slot = SLOTS.find(s => s.id === slotAt(e.payload.position))
        const seq = ++dropSeq.current // numbered now, as dropped, not when the folder check below comes back
        if (slot && paths.length === 1) {
          setBatches(n => n + 1) // Install waits through the check too
          void invoke<string[]>('sounds_folder', { path: paths[0] })
            .then(async inside => { if (inside.length) await fillByName(paths, seq); else await assign(slot, paths[0], seq) })
            .finally(() => setBatches(n => n - 1))
        } else if (paths.length) void fillByName(paths, seq)
      }),
    ]
    return () => offs.forEach(o => void o.then(f => f()))
  }, [shown]) // eslint-disable-line react-hooks/exhaustive-deps

  const browse = async (slot: Slot) => {
    if (clearingRef.current) return
    const path = await pick({ multiple: false, filters: [{ name: 'Audio', extensions: AUDIO }] })
    if (typeof path === 'string' && !clearingRef.current) await assign(slot, path)
  }
  const browseFolder = async () => {
    if (clearingRef.current) return
    const path = await pick({ directory: true })
    if (typeof path === 'string' && !clearingRef.current) await fillByName([path])
  }
  const [unsetting, setUnsetting] = useState<Record<string, number>>({}) // slot -> clears not yet saved and read back: no play until then, it would read the old sound
  const restore = async (removed: Reverted[], cut: number) => {
    setBatches(n => n + 1)
    try {
      const { names } = await inOrder(() => invoke<State>('sounds_state'))
      const { retry, kept } = await restoreSounds(removed,
        slot => names[slot.id] === removed.find(r => r.slot.id === slot.id)?.now && committed.current[slot.id] === cut,
        ({ slot, name, wav, edit }) => put(slot, name, async () => ({ wav: new Uint8Array(await wav.arrayBuffer()), cut: false }), cut, { restoring: true, edit }))
      await refresh()
      if (kept) alert.info(kept === 1 ? 'Kept a newer sound choice' : `Kept ${kept} newer sound choices`)
      if (retry.length) offerUndo(retry, cut, true)
    } catch (e) { offerUndo(removed, cut, true, String(e)) }
    finally { setBatches(n => n - 1) }
  }
  const offerUndo = (removed: Reverted[], cut: number, retry = false, reason?: string) => {
    const [first] = removed
    if (!first) return
    const one = removed.length === 1, what = one ? first.slot.name : `${removed.length} sounds`
    const whole = one && wholeOf(first.slot), shared = whole && st.names[whole.id] // clearing one line leaves the sound set for all of them
    const title = retry ? `Could not restore ${what}` : !first.now && shared ? `${what} now plays ${shared}, your sound for all four lines` : !first.now ? `${what} ${one ? 'plays' : 'play'} the in-game sound again`
      : one ? `${what} now plays ${first.now}` : `${removed.length} uploads replaced`
    const id = alert.info(title, reason, {
      duration: 10000,
      onDismiss: () => { removed.length = 0 }, // release the WAVs even while the toast animates out
      action: { label: retry ? 'Try again' : 'Undo', onClick: () => {
        if (clearingRef.current || pending.current) {
          alert.info(clearingRef.current ? 'Wait for Clear all to finish, then try Undo again.' : 'Wait for Install to finish, then try Undo again.')
          return
        }
        const copies = removed.splice(0)
        alert.dismissAlert(id)
        void restore(copies, cut)
      } },
    })
  }
  const revert = async (slots: Slot[], cut: number) => {
    try {
      const { removed, failed } = await inOrder(async () => {
        const result = await revertSounds(slots, newest.current, cut)
        for (const { slot } of result.removed) committed.current[slot.id] = cut
        return result
      })
      if (failed.length) { cue('warning'); alert.warning(failed.length === 1 ? 'One sound was not cleared' : `${failed.length} sounds were not cleared`, failed.join(', ')) }
      offerUndo(removed, cut)
    } catch (e) { alert.warning('Could not bring back the original sounds', String(e)) }
  }
  const clear = async (slot: Slot) => {
    if (clearingRef.current) return
    const cut = ++dropSeq.current
    newest.current[slot.id] = cut // a folder import still running never fills it again
    if (replay.current === slot.id || playingNow.current?.key.startsWith(`${slot.id}:`)) stop()
    setUnsetting(u => ({ ...u, [slot.id]: (u[slot.id] ?? 0) + 1 }))
    // the slot clears at once; a read already asked for is dropped so it cannot bring the name back, and the read after a failure does
    ++asked.current
    const without = <T,>(all: Record<string, T>) => Object.fromEntries(Object.entries(all).filter(([id]) => id !== slot.id))
    setSt(v => v && { ...v, names: without(v.names), edits: without(v.edits) })
    try {
      await revert([slot], cut)
      void refresh()
      await readBack() // a newer read still pending writes the state, not this one: the slot stays held until it lands
    } finally {
      setUnsetting(u => { const { [slot.id]: n = 1, ...rest } = u; return n > 1 ? { ...u, [slot.id]: n - 1 } : rest })
    }
  }
  const edited = useRef(0)
  const lastEdit = useRef<Promise<unknown>>(Promise.resolve()) // a play waits for the newest change to be saved
  const saveEdit = async (slot: Slot, edit: Edit | null) => {
    if (reading[slot.id] || unsetting[slot.id] || clearingRef.current) return // the sound this was made for is being replaced
    revision.current++ // a mod being made without it is not installed
    const mine = ++edited.current
    ++asked.current // a read already asked for would bring the old trim back
    setSt(v => { if (!v) return v; const { [slot.id]: _, ...rest } = v.edits; return { ...v, edits: edit ? { ...rest, [slot.id]: edit } : rest } })
    if (playingNow.current?.key === `${slot.id}:yours`) {
      stop()
      replay.current = slot.id
    } else if (replay.current !== slot.id) replay.current = null
    try {
      await (lastEdit.current = inOrder(() => invoke('sounds_edit', { slot: slot.id, edit })))
      if (mine !== edited.current) return
      await refresh()
      if (replay.current === slot.id && mine === edited.current) void play(slot, 'yours')
    } catch (e) {
      if (mine === edited.current) replay.current = null
      cue('warning'); alert.warning(slot.name, `Could not save the trim and volume. ${String(e)}`)
      await refresh()
      setSaves(v => ({ ...v, [slot.id]: (v[slot.id] ?? 0) + 1 }))
    }
  }
  /** Opens a card's trim and volume, or shuts them. */
  const adjust = (id: string, card: HTMLElement) => {
    setTrim(t => ({ open: t.open === id ? undefined : id, closing: t.open }))
    // the pressed card stays under the pointer while another folds shut above it, and what opens ends up in view
    const list = card.parentElement!, panel = card.querySelector('.snd-trim'), top = card.getBoundingClientRect().top, end = performance.now() + 400
    const follow = () => {
      list.scrollTop += card.getBoundingClientRect().top - top
      const c = card.getBoundingClientRect(), v = list.getBoundingClientRect(), below = c.bottom + 2 - v.bottom
      if (below > 0) list.scrollTop += Math.min(below, c.top - v.top - 4)
      if (performance.now() < end || panel?.getAnimations().length) requestAnimationFrame(follow) // a busy computer can still be opening it after that
    }
    requestAnimationFrame(follow)
  }
  useEffect(() => { const name = trim.open && st.names[trim.open]; if (trim.open && soundState && (!name || isBuiltIn(name))) setTrim({}) }, [soundState, trim.open]) // nothing left to adjust there

  const [askClear, setAskClear] = useState(false)
  const clearBtn = useRef<HTMLButtonElement>(null)
  const [clearing, setClearing] = useState(false)
  const clearingRef = useRef(false)
  const importing = batches > 0 || Object.keys(reading).length > 0
  useEffect(() => { if (!Object.keys(st.names).length) setAskClear(false) }, [st]) // nothing left to clear: the ask goes, never comes back on its own
  /** Every filled slot back to the game's sound, waiting for imports first and blocking new ones until done. */
  const clearAll = async () => {
    if (clearingRef.current || importing || making) return
    clearingRef.current = true
    setMenuFor(null)
    const cut = ++dropSeq.current
    lastClearAll.current = cut
    stop()
    setClearing(true)
    try {
      await revert(SLOTS, cut)
      await refresh()
    } finally {
      clearingRef.current = false
      setClearing(false)
      setAskClear(false)
    }
  }
  const play = async (slot: Slot, kind: 'yours' | 'game') => {
    const key = `${slot.id}:${kind}`
    const next = nextPlay(playingNow.current, { t: 'click', key })
    stop()
    if (!next) return
    const token = playToken.current
    setPlaying(playingNow.current = next)
    try {
      if (kind === 'yours') await lastEdit.current.catch(() => undefined)
      const wav = await invoke<ArrayBuffer>(kind === 'yours' ? 'sounds_get' : 'sounds_original', { slot: slot.id })
      if (token !== playToken.current) return // stopped, or another sound started, while this one loaded
      const url = URL.createObjectURL(new Blob([wav], { type: 'audio/wav' }))
      const el = new Audio(url)
      audio.current = { el, url }
      el.onended = () => { if (audio.current?.el === el) stop() }
      await el.play() // resolves once the audio starts: the loader gives way to Stop
      if (token !== playToken.current) return
      setPlaying(p => (playingNow.current = nextPlay(p, { t: 'started', key })))
      const tick = () => {
        if (audio.current?.el !== el || el.ended) return
        if (playhead.current && el.duration) playhead.current.style.left = `${el.currentTime / el.duration * 100}%`
        if (document.documentElement.dataset.motion === 'off') el.ontimeupdate = tick
        else {
          el.ontimeupdate = null
          requestAnimationFrame(tick)
        }
      }
      tick()
    } catch (e) {
      if (token !== playToken.current) return
      stop() // its audio and blob URL go too, not just the loader
      cue('warning'); alert.warning(slot.name, e instanceof Error ? e.message : String(e))
    }
  }

  const count = Object.keys(st.names).length
  const [typed, setName] = useState(() => savedItem(NAME_KEY) ?? '')
  const spare = useMemo(() => shown && !typed.trim() ? spareName(mods.map(m => m.path)) : '', [mods, shown, typed])
  const [taken, setTaken] = useState<Replacement | null>(null)
  const installBtn = useRef<HTMLButtonElement>(null)
  const pending = useRef(false)
  const revision = useRef(0)
  const why = blocked ? 'Close Marvel Rivals first' : clearing ? 'Wait for the sounds being cleared' : importing ? 'Wait for the sounds being read'
    : !count ? 'Change a sound first' : null
  useLayoutEffect(() => {
    setTaken(null)
    return () => { revision.current++ }
  }, [shown, folder, why])
  const make = async (replace?: Replacement) => {
    if (pending.current || !shown || why || (replace && replace.name !== typed)) return
    pending.current = true
    const id = ++revision.current
    const current = () => id === revision.current
    setTaken(null)
    try {
      let name = typed
      if (!replace) {
        setMaking('Checking name')
        try {
          const target = await soundTarget(typed, current)
          if (!target || !current()) return
          if (target.replace) { setTaken(target.replace); cue('warning'); return }
          name = target.name
        } catch (e) {
          if (current()) alert.warning('Could not check installed mods', e instanceof Error ? e.message : String(e),
            { action: { label: 'Try again', onClick: () => { if (current()) installBtn.current?.click() } } })
          return
        }
      }
      setMaking('Encoding sounds')
      const made = await inOrder(async () => { await refresh(); return current() ? invoke<string>('sounds_make', { name }) : null })
      if (made && current()) await (replace ? onReplace(replace.path, made, replace.expect) : onInstall(made))
      else if (!current()) alert.warning('Sound mod not installed', 'The editor changed during encoding. Check your choices and press Install again.')
    } catch (e) {
      cue('warning'); alert.warning('Could not make the sound mod', e instanceof Error ? e.message : String(e))
    } finally {
      pending.current = false
      setMaking(null)
    }
  }
  const q = words(query)
  const inGroup = SLOTS.filter(s => q ? matchesSound(s, q, st.names[s.id]) : s.group === group)

  return (
    <section className="lo-screen snd-screen" hidden={!shown} aria-label="Sound Editor">
      {/* no title row: the page head is one toolbar, with Install as its one filled button at the end */}
      <header className="lo-screen-head snd-toolbar">
        <label className="lp-search lo-search">
          <Search size={14} aria-hidden="true" />
          <input value={query} placeholder="Search sounds" aria-label="Search sounds and filenames in every group"
            aria-describedby={previewKitMissing ? previewKitHelpId : undefined} onChange={e => { setQuery(e.target.value); setTrim({}) }}
            onKeyDown={e => { e.stopPropagation(); if (e.key === 'Escape') setQuery('') }} />
          {query && <button type="button" className="lo-icon" aria-label="Clear search" title="Clear search" onClick={() => setQuery('')}><X size={13} /></button>}
        </label>
        <div className="lo-head-tools">
          {SHOW_ADD_FOLDER && <button type="button" data-snd-slot="folder" className={`lo-text-btn snd-add-folder${over === 'folder' ? ' is-over' : ''}`} disabled={clearing} onClick={() => void browseFolder()}
            title="Pick a folder of sounds, or drop one anywhere. Files named like a slot fill it, for example Double kill.wav"><FolderOpen size={16} aria-hidden />Add folder</button>}
          {count > 0 && <button type="button" ref={clearBtn} className="lo-text-btn snd-clear-all" disabled={clearing || importing || Boolean(making)} onClick={() => setAskClear(true)}
            title={making ? 'Wait for the mod being made' : importing ? 'Wait for the sounds being read' : "Put every slot back to the game's sound"}>Clear all</button>}
          {askClear && count > 0 && <ConfirmRow anchor={clearBtn} busy={clearing || importing || Boolean(making)} yes={clearing ? 'Clearing…' : 'Clear all'} onYes={() => void clearAll()} onNo={() => setAskClear(false)}
            text={count === 1 ? "Clear your sound? Its slot plays the game's own again." : `Clear all ${count} sounds? Their slots play the game's own again.`} />}
          <label className="ko-label" htmlFor="snd-name">Name</label>
          <input id="snd-name" className="ko-input" value={typed} placeholder={spare} maxLength={60} onKeyDown={e => e.stopPropagation()}
            onChange={e => { revision.current++; setName(e.target.value); setTaken(null); localStorage.setItem(NAME_KEY, e.target.value) }} />
          {taken && !making && !why && <ConfirmRow anchor={installBtn} danger={false} yes="Replace" onYes={() => void make(taken)} onNo={() => { setTaken(null); cue('close') }}
            text={`Replace ${taken.name.trim()}?`} why={taken.path} />}
          <button type="button" ref={installBtn} className={`lo-text-btn ko-install${making ? ' is-working' : why ? ' is-locked' : ' is-primary'}`}
            onClick={() => { if (!making) void make() }} aria-busy={Boolean(making)} aria-disabled={!making && Boolean(why)} disabled={Boolean(making) || Boolean(why)}
            title={why ?? 'Build a mod with every sound you added, then choose how to install it'} aria-describedby={why && !making ? makeWhyId : undefined}>
            {making ? <span className="t-text-in"><span className="t-shimmer">{making}</span></span>
              : <span className="ko-btn-in">{why ? <Lock size={16} aria-hidden /> : <Download size={16} aria-hidden />}Install</span>}
          </button>
          {why && !making && <p id={makeWhyId} className="ko-note snd-why" role="status">{why}.</p>}
        </div>
      </header>
      {/* always on the page, so a screen reader hears the notes as they arrive */}
      <div className="snd-notes" role="status">{previewKitMissing && <p className="snd-kit-note" id={previewKitHelpId}>{PREVIEW_KIT_HELP}</p>}</div>
      <div className="lo-body snd">
      <aside className="snd-side" aria-label="Sound groups">
        {RAIL.map(sec => (
          <div key={sec.label} className="snd-rail-section">
            <span className="snd-rail-label" id={`snd-rail-${sec.label.replace(/\W+/g, '-')}`}>{sec.label}</span>
            <div className="snd-groups" role="group" aria-labelledby={`snd-rail-${sec.label.replace(/\W+/g, '-')}`}>
              {sec.groups.map(g => {
                const all = SLOTS.filter(s => s.group === g.id)
                const done = all.filter(s => st.names[s.id]).length
                return (
                  <button key={g.id} type="button" aria-pressed={g.id === group && !q} className={`snd-group${g.id === group && !q ? ' is-active' : ''}`} onClick={() => { setGroup(g.id); setQuery(''); setTrim({}) }}>
                    <span className="snd-group-name">{g.name}</span>
                    <span className={`lo-group-count${done ? ' is-some' : ''}`}><Num id={`snd-${g.id}`} value={done} />/{all.length}</span>
                  </button>
                )
              })}
            </div>
          </div>
        ))}
      </aside>

      <div className="snd-main">
        <ul className="snd-slots" key={q ? 'search' : group} aria-label={q ? `Sounds matching ${query.trim()}` : GROUPS.find(g => g.id === group)?.name}>
          {!inGroup.length && <li className="snd-none">No sound matches “{query.trim()}”. Try a group name, like Announcer.</li>}
          {inGroup.map(s => {
            const name = st.names[s.id]
            const portrait = getHeroImageById(heroOf(s))
            const kind = name ? 'yours' : 'game'
            const phase = iconPhase(playing, `${s.id}:${kind}`)
            const gamePhase = name ? iconPhase(playing, `${s.id}:game`) : 'rest'
            const slotLabel = s.group.startsWith('ult-') ? `${s.name}, ${groupOf(s)?.name}` : s.name
            const needsKit = !name && previewKitMissing // not before the first read: the link would flash on every row
            const busy = reading[s.id]?.name
            const canAdjust = !!name && !isBuiltIn(name), open = canAdjust && trim.open === s.id
            const whole = name ? undefined : wholeOf(s), shared = whole && st.names[whole.id]
            const note = shared ? `Plays ${shared} for all four` : canAdjust && !open && editNote(st.edits[s.id], st.seconds[s.id])
            const held = Boolean(busy) || Boolean(unsetting[s.id]) // reading a file, or clearing: nothing to play yet
            return (
              <li key={s.id} data-snd-slot={s.id} className={`snd-slot${name ? ' is-set' : ''}${over === s.id ? ' is-over' : ''}`}
                onClick={e => { if (!(e.target as HTMLElement).closest('button, .snd-trim') && !busy && !clearing) void browse(s) }}
                onKeyDown={e => { if (e.key !== 'Escape' || !open) return; e.stopPropagation(); adjust(s.id, e.currentTarget); e.currentTarget.querySelector<HTMLElement>('.snd-adjust')?.focus({ preventScroll: true }) }}>
                <span className="snd-icon" aria-hidden>
                  {portrait ? <img src={portrait} alt="" /> : <Volume2 size={16} aria-hidden />}
                </span>
                <span className="snd-text">
                  <span className="snd-name" title={s.line}>{s.name}{q && <span className="snd-in"> · {groupOf(s)?.name}</span>}{note && <span className="snd-in snd-note">{note}</span>}{s.line && <span className="snd-in snd-line">{s.line}</span>}</span>
                  {busy ? <span className="snd-hint"><span className="t-shimmer">Reading {busy}</span></span>
                    : needsKit ? <span className="snd-hint snd-kit-line">In-game sound<button type="button" className="snd-kit-link" onClick={openPreviewSetup} title={PREVIEW_KIT_HELP}>Preview setup</button></span>
                    : <span className="snd-audition">
                      <Listen label={name ?? 'In-game sound'} title={`${slotLabel}: ${name ?? 'in-game sound'}`} phase={phase} yours={Boolean(name)} disabled={held || clearing} onClick={() => void play(s, kind)} />
                      {name && (previewKitMissing
                        ? <button type="button" className="snd-kit-link" onClick={openPreviewSetup} title={PREVIEW_KIT_HELP}>Preview setup</button>
                        : <Listen label="Original" title={`the in-game sound for ${slotLabel}`} phase={gamePhase} disabled={held || clearing} onClick={() => void play(s, 'game')} />)}
                    </span>}
                </span>
                <span className="snd-tools">
                  {canAdjust && <button type="button" className="snd-revert snd-adjust" aria-expanded={open} aria-controls={`snd-trim-${s.id}`} disabled={held || clearing} onClick={e => adjust(s.id, e.currentTarget.closest('li')!)}
                    title="Trim this sound or change its volume" aria-label={`Adjust ${slotLabel}`}><SlidersHorizontal size={14} aria-hidden />Adjust</button>}
                  {name && <button type="button" className="snd-revert" disabled={held || clearing || Boolean(making)} onClick={() => void clear(s)} title="Remove your sound and play the in-game one again" aria-label={`Use original sound for ${slotLabel}`}><Undo2 size={14} aria-hidden />Use original</button>}
                  <button type="button" className="lo-text-btn snd-swap" aria-label={`Swap sound for ${slotLabel}`} aria-haspopup="menu" aria-expanded={menuFor?.slot.id === s.id} disabled={Boolean(busy) || clearing}
                    onClick={e => { const anchor = e.currentTarget; setMenuFor(m => m?.slot.id === s.id ? null : { slot: s, anchor }) }} title="Upload a file or pick a built-in sound"><ArrowLeftRight size={14} aria-hidden />Swap sound</button>
                </span>
                {/* transitions.dev: Accordion */}
                {canAdjust && <div id={`snd-trim-${s.id}`} className="snd-trim t-acc-panel" data-open={open} ref={el => el?.toggleAttribute('inert', !open)}>
                  <div className="t-acc-panel-inner">
                    {(open || trim.closing === s.id) && <SoundTrim key={`${saves[s.id] ?? 0} ${st.seconds[s.id]} ${name}`} slot={s.id} label={slotLabel} whole={st.seconds[s.id] ?? 0} inGame={s.seconds} saved={st.edits[s.id]}
                      head={phase === 'stop' ? playhead : undefined} held={held || clearing} onSave={edit => void saveEdit(s, edit)} onPlay={() => void play(s, 'yours')} />}
                  </div>
                </div>}
              </li>
            )
          })}
        </ul>
        {menuFor && <SwapMenu key={menuFor.slot.id} anchor={menuFor.anchor} current={st.names[menuFor.slot.id]} playing={playing} onUpload={() => void browse(menuFor.slot)} onPick={p => pickPreset(menuFor.slot, menuFor.anchor, p)} onHear={p => void hear(p)} onClose={closeMenu} />}
      </div>
      </div>
    </section>
  )
}
