// repakxtra: small pieces shared by Home (LoadoutsScreen.tsx), the loadout page and the New strip.
import { showKeptOff } from './safeOff'
import { KO_BEAT } from './ko/beat'
import { useEffect, useRef, useState } from 'react'
import { Ban, Camera, ChevronLeft, ChevronRight, Image as ImageIcon, ImagePlus, Library, Lock, Pencil, Type, Volume2, VolumeX, WandSparkles, X } from 'lucide-react'
import Switch from '../components/ui/Switch'
import { useStableCallback } from '../hooks/useStableCallback'
import type { LoadoutProps } from './Loadouts'
import { showInLibrary } from './showInLibrary'
import { useMediaUrl } from './loadoutMedia'
import { useModMembership, COVERS, type Cover, type Loadout, type Mod, captureKey, coverFills, displayName, flipMods, memberName, modKey, modsByKey, nameKey, patchLoadout, pickCover } from './loadoutStore'
import { ModName, ordinal } from './modName'
import { predecode, revealOnLoad, SwapText } from './motion'
import { isIdle } from './idlePause'
import { BeatVideo, cachedPreviewUrl, clipStill, formKeys, hasPreview, isBoosted, isDecoded, isKoPreview, isLoopClip, isOlderLook, redrawLoadoutIfOlderLook, isVideoPreview, noPreviewPossible, previewMade, previewEngine, previewSetKey, previewsListed, readyPreview, useCovers, usePreviewStage, usePreviewsAvailable, usePreviewState, usePreviewUrl, usePreviewVersion } from './previews'
import { isEmoteAnim, playEmoteSound, stopEmoteSound, useEmoteSound } from './emoteSound'
import { clipOf } from './clipCache'
import { Dance, dances, warmDance, type Player } from './viewer3d/Dance'
import { useUpdating, useVerdict } from './brokenMods'
import { UpdatingBadge, VerdictBadge } from './VerdictBadge'
import { GAME_RUNNING } from './keepOne'
import { CaptionIcon, CaptionStyleBar } from './captionStyle'
import { loadoutHero, silhouetteOf } from './silhouettes'
import { CardTools } from './CardTools'
import { CarouselSlide } from './Carousel'
import WipeCompare from './WipeCompare'
import './support.css'
import { captionBackgroundKey } from './loadoutStore'
import { changeRows, flipChange } from './optimisticRows'
import { modBase } from './loadoutIdentity'
import { NameBubble, nameProblem } from './typedName'
import { SiBlender } from 'react-icons/si'
import { ThreeLogo } from './icons/ThreeLogo'

/** The home screen's badge color class for a mod type (theme.css *-badge sets --badge-dot). */
export const typeClass = (category?: string | null) => `${(category || 'unknown').toLowerCase().replace(/\s+/g, '-')}-badge`

const TYPE_ORDER = ['Animation', 'Mesh', 'Texture', 'Material', 'VFX', 'UI', 'Text', 'Audio']   // Audio: the generator's list of changed sounds
function RendererMark({ engine }: { engine: 'three' | 'blender' }) {
  const label = engine === 'three' ? 'Rendered with Three.js' : 'Rendered with Blender'
  return <span className="lo-renderer" role="img" title={label} aria-label={label}>
    {engine === 'three' ? <ThreeLogo /> : <SiBlender aria-hidden="true" size={17} />}
  </span>
}

const SHARED = ['Material', 'VFX'] // types whose previews go on one slide together
const rank = (c?: string | null) => { const i = TYPE_ORDER.indexOf(c ?? ''); return i < 0 ? TYPE_ORDER.length : i }

/** a loadout's generated previews in order: animations, combined render, other mods; Older render when made for other mods */
type Slide = { key: string; label: string; older?: boolean; keys?: string[] }
function usePreviewSlides(p: LoadoutProps, l: Loadout, visible: boolean): [Slide[], string[]] {
  const set = previewSetKey(l.id)
  const original = useCovers(set, visible)
  const alias = l.previewAlias
  const info = alias && original?.members?.length === 1 && original.members[0] === alias[0]
    ? { members: [alias[1]], covers: original.covers.map(k => k === alias[0] ? alias[1] : k) } : original
  if (!visible) return [[], []]
  const byKey = modsByKey(p.mods)
  // Previews are cached by name (nameKey), not by member key: each member's preview is its mod's, by that mod's name
  const members = [...new Set(l.on.map(displayName))]
  const byName = new Map(members.map(k => { const m = byKey.get(k); return [m ? nameKey(m.path) : memberName(k), m] as const }))
  // A slide is typed by what its preview shows: an emote animation is Animation even when the mod's files read as Audio
  const categoryOf = (k: string) => { const m = byName.get(k); return isEmoteAnim(k) ? 'Animation' : (m && p.modDetails?.[m.path]?.category) || undefined }
  const mine = [...byName.keys()]
  const covered = new Set((info?.covers ?? []).filter(k => byName.has(k)))
  const keys = mine.filter(k => hasPreview(k) && !covered.has(k))
    .sort((a, b) => rank(categoryOf(a)) - rank(categoryOf(b)))
  // Material and VFX previews each share one slide, however many mods of that type the loadout has
  const groups = new Map(SHARED.map(c => [c, [] as string[]]))
  for (const k of keys) groups.get(categoryOf(k) ?? '')?.push(k)
  const slides: Slide[] = keys.flatMap(k => {
    const g = groups.get(categoryOf(k) ?? '') ?? [k]
    if (g.length < 2) return [{ key: k, label: categoryOf(k) ?? 'Mod' }]
    return k === g[0] ? [{ key: k, keys: g, label: `${g.length} ${categoryOf(k)}` }] : []
  })
  if (hasPreview(set)) {
    const installed = new Set(mine.filter(k => byName.get(k) && !isKoPreview(k))) // KO prompts never go to the kit's render
    const older = info !== undefined && !(info.members && info.members.length === installed.size && info.members.every(k => installed.has(k)))
    const kinds = [...new Set([...covered].map(categoryOf).filter((c): c is string => Boolean(c)))].sort((a, b) => rank(a) - rank(b))
    const after = slides.findIndex(s => categoryOf(s.key) !== 'Animation')
    slides.splice(after < 0 ? slides.length : after, 0, { key: set, label: older ? 'Older render' : kinds.join(' + ') || 'Character', older }) // e.g. "Mesh + Texture + Material"
  }
  // a hero with forms, or a mod with several emotes: each other image follows its first; a shared slide gets one more for their forms
  const all = slides.flatMap((s): Slide[] => {
    if (!s.keys) return [s, ...formKeys(s.key).map((k, i) => ({ key: k, label: `${s.label} · ${s.label === 'Animation' ? 'emote' : 'form'} ${i + 2}`, older: s.older }))]
    const more = s.keys.flatMap(formKeys)
    return more.length ? [s, { key: more[0], keys: more, label: `${s.label} · other forms` }] : [s]
  })
  return [all, mine] as [Slide[], string[]] // mine: the members' preview names (the emote sound looks them up)
}

/** hidden for now: its controls and any saved picture stay, and the code is kept for later */
const CAPTION_BACKGROUND = false

/** What the card's Cover switch calls each source, and its icon. */
const COVER_LABEL: Record<Cover, string> = { preview: 'Preview', capture: 'Capture', image: 'Image', text: 'Text' }
const COVER_ICON: Record<Cover, typeof WandSparkles> = { preview: WandSparkles, capture: Camera, image: ImageIcon, text: Type }
const COVER_WHAT: Record<Cover, string> = {
  preview: 'a generated preview', capture: 'an in-game capture', image: 'your own image', text: 'typed text',
}

/** The page's capture button and whether a capture fits this loadout (CapturePreview.tsx captureTarget). */
export type CaptureSlot = { show: boolean; hero?: string; button: (className: string, label: string, note?: boolean) => React.ReactNode }

/** a loadout's picture has four sources, each in its own slot so one never replaces another; the cover switch picks the one shown */
const slideAtById = new Map<string, number>() // the slide a card was turned to, kept while Loadouts unmounts it far from view
export function CardMedia({ p, l, className = '', title, onClick, onRemoveImage, onRemoveCapture, emptyText = 'Click to add an image, or paste one', generate, capture }: {
  p: LoadoutProps; l: Loadout; className?: string; title: string; onClick: () => void; onRemoveImage?: () => void; onRemoveCapture?: () => void
  emptyText?: string; generate?: (className: string) => React.ReactNode; capture?: CaptureSlot
}) {
  usePreviewVersion()
  const page = Boolean(generate)
  const fills = coverFills(l, previewMade(l))
  const auto = pickCover(l, fills)
  // the page shows the picked source even while empty (with its way to fill it); Home shows what there is
  const cover: Cover | null = page ? (l.cover ?? auto ?? 'preview') : auto
  const ownUrl = useMediaUrl(l.id, cover === 'image' ? l.mediaRev : undefined)
  const own = ownUrl ?? l.image
  const shot = useMediaUrl(captureKey(l.id), cover === 'capture' ? l.captureRev : undefined)
  const captionBackground = useMediaUrl(captionBackgroundKey(l.id), CAPTION_BACKGROUND && cover === 'text' ? l.captionBackgroundRev : undefined)
  const [slides, previewNames] = usePreviewSlides(p, l, cover === 'preview')
  const [index, setIndex] = useState(() => slideAtById.get(l.id) ?? 0)
  const [dir, setDir] = useState<1 | -1>(1)
  const at = slides.length ? ((index % slides.length) + slides.length) % slides.length : 0
  // a turn waits until the next picture is read and decoded, so it slides in whole instead of blank, then popping in
  const slideAt = (i: number) => slides[((i % slides.length) + slides.length) % slides.length]
  const ready = (i: number) => Promise.all((slideAt(i)?.keys ?? [slideAt(i)?.key]).map(k => readyPreview(k || undefined, !page)))
  const target = useRef(index)
  const picture = useRef<HTMLButtonElement>(null)
  const turn = (d: 1 | -1) => {
    const to = target.current = target.current + d
    void ready(to).then(() => { if (target.current === to) { setDir(d); setIndex(to); slideAtById.set(l.id, to) } })
  }
  const slide = slides[at]
  // a card draws the card-sized copy, a loadout's page the full picture
  const generated = usePreviewUrl(cover === 'preview' ? slide?.key || undefined : undefined, !page)
  const src = cover === 'image' ? own : cover === 'capture' ? shot : cover === 'preview' ? generated : undefined
  const engines = page && cover === 'preview' && src && slide
    ? [...new Set((slide.keys ?? [slide.key]).map(previewEngine))].filter((e): e is 'three' | 'blender' => !!e) : []
  const video = cover === 'image' && l.mediaType === 'video' ? ownUrl : undefined
  const [warm] = useState(src) // already cached when the card mounted: shown at once, without the blur-in
  // the loaded picture is kept in state: a render that changes className drops the class revealOnLoad adds by hand
  const [loaded, setLoaded] = useState<string | null>(null)
  const state = usePreviewState(previewSetKey(l.id))
  const working = state && (cover === 'preview' || cover === null) ? state : null // a card showing another source stays put
  const stage = usePreviewStage(working?.kind === 'running')
  // while it renders, the hero's shape sits behind the status; a loadout that already has a picture keeps it under the shimmer
  const shape = working && !src ? silhouetteOf(loadoutHero(l.on, p.mods, p.modDetails)) : undefined
  const caption = l.caption?.trim() || ''
  const [typing, setTyping] = useState(false)
  const words = cover === 'text' && fills.text
  const editing = page && cover === 'text' && (typing || !fills.text)
  const empty = !src && !words
  const impossible = noPreviewPossible(l)
  // right after launch the picture or saved previews are not read yet. shortcut: a picture that never reads keeps the skeleton, give it a failed state
  const loading = !working && (cover ? cover !== 'text' && !src : !previewsListed())
  const saveCaption = (text: string) => { setTyping(false); if (text.trim() !== caption) patchLoadout(l.id, { caption: text.trim() || undefined }) }
  const clearCaption = () => { setTyping(false); patchLoadout(l.id, { caption: undefined, captionIcon: undefined, captionColor: undefined }) }
  // picking Text goes straight into its field, the cursor in it ready to type (also when the field was already showing)
  const captionRef = useRef<HTMLTextAreaElement>(null)
  useEffect(() => { if (typing) captionRef.current?.focus() }, [typing, cover])
  const older = cover === 'preview' && [previewSetKey(l.id), ...previewNames].some(isOlderLook)
  useEffect(() => { // a preview drawn in an older look redraws once its card is in view
    const card = picture.current
    if (!older || !card) return
    const seen = new IntersectionObserver(entries => { if (entries.some(e => e.isIntersecting)) { seen.disconnect(); redrawLoadoutIfOlderLook(l, p.mods) } })
    seen.observe(card)
    return () => seen.disconnect()
  }, [older, l, p.mods])
  const pick = (c: Cover) => { setTyping(c === 'text'); setIndex(0); target.current = 0; slideAtById.delete(l.id); if (l.cover !== c) patchLoadout(l.id, { cover: c }) }
  const tint = l.captionColor ? { '--cap': l.captionColor } as React.CSSProperties : undefined
  // an emote with a sound: hover restarts the clip and plays the sound once it is on screen; paging ends both
  const slideKey = slide?.keys ? undefined : slide?.key || undefined
  const sound = useEmoteSound(slideKey, previewNames)
  // muted: the clip still plays, without its sound and its restart. While a new preview renders: no sound at all
  const audible = l.muted || working ? null : sound
  const [restart, setRestart] = useState<{ key: string; url: string; seconds: number } | null>(null)
  const hovering = useRef(false)
  const deliberate = useRef(false)
  const dancer = useRef<Player | null>(null)
  const shownKey = useRef(slideKey)
  shownKey.current = slideKey
  const reading = useRef<AbortController>()
  const restartUrl = useRef<string>()
  const releaseRestart = () => {
    reading.current?.abort()
    const url = restartUrl.current
    restartUrl.current = undefined
    // revoked later: a card picked up to drag carries a copy of this image for a while
    if (url) setTimeout(() => URL.revokeObjectURL(url), 30000)
  }
  const dropRestart = () => { stopEmoteSound(hovering); releaseRestart(); setRestart(null) }
  const startRestart = useStableCallback(() => {
    // not while another window has focus: the pointer can rest on a card behind it, and no sound should play then
    if (!deliberate.current || !audible || !src || !slideKey || isIdle() || document.documentElement.classList.contains('is-dragging-card')) return
    if (dances.has(src)) {
      if (dancer.current?.src === src) {
        void playEmoteSound(audible, dancer.current.loop, dancer.current.intro, hovering, dancer.current.restart)
      }
      return
    }
    const key = slideKey, mine = new AbortController()
    releaseRestart()
    reading.current = mine
    clipOf(cachedPreviewUrl(key) ?? src, mine.signal).then(({ blob, seconds }) => { // the animated picture itself, not the card's video of it
      // paged on, left, or picked up while it loaded
      if (mine.signal.aborted || !hovering.current || shownKey.current !== key || document.documentElement.classList.contains('is-dragging-card')) return
      const url = restartUrl.current = URL.createObjectURL(blob) // a new URL each time: the same one would not start over
      setRestart({ key, url, seconds })
    }).catch(() => undefined)
  })
  useEffect(() => { dropRestart(); startRestart() }, [slideKey, src, audible?.key, audible?.emote, startRestart])
  // The sound waits for a deliberate hover (HOVER_MS): sliding the cursor across a card plays nothing
  const hoverTimer = useRef<ReturnType<typeof setTimeout>>()
  useEffect(() => () => { hovering.current = false; clearTimeout(hoverTimer.current); stopEmoteSound(hovering); releaseRestart() }, []) // eslint-disable-line react-hooks/exhaustive-deps
  const live = restart && restart.key === slideKey ? restart : null
  const enter = () => {
    hovering.current = true; clearTimeout(hoverTimer.current); hoverTimer.current = setTimeout(() => { deliberate.current = true; startRestart() }, HOVER_MS)
    warmNeighbors()
  }
  useEffect(() => {
    if (hovering.current) warmNeighbors()
  }, [at])
  function warmNeighbors() {
    if (slides.length < 2) return
    for (const i of slides.length === 2 ? [index + 1] : [index + 1, index - 1]) {
      const key = slideAt(i)?.key
      void ready(i).then(() => {
        if (!hovering.current || !key || !picture.current) return
        const url = cachedPreviewUrl(key, !page)
        if (url) warmDance(url, picture.current)
      })
    }
  }
  const leave = () => { hovering.current = deliberate.current = false; clearTimeout(hoverTimer.current); dropRestart() }
  // focus leaving the app ends the hover, since no mouseleave comes: the restarted clip and its sound stop
  useEffect(() => {
    const blur = () => { if (hovering.current) leave() }
    window.addEventListener('blur', blur)
    return () => window.removeEventListener('blur', blur)
  }, []) // eslint-disable-line react-hooks/exhaustive-deps

  // On the page a click on the card does what its source is for: choose a file, or edit the text
  const cardClick = !page || cover === 'image' ? onClick : words ? () => setTyping(true) : undefined
  const cardTitle = !page ? title : cover === 'image' ? (own ? 'Click to change the image (or paste one)' : 'Click to add an image, GIF, or video (or paste one)')
    : words ? 'Click to edit the text' : undefined
  const remove = !page || empty || editing ? undefined
    : cover === 'image' ? { what: 'image', run: onRemoveImage } : cover === 'capture' ? { what: 'capture', run: onRemoveCapture }
    : cover === 'text' && (caption || l.captionIcon) ? { what: 'text and icon', run: clearCaption } : undefined // a background has its own remove
  const canGenerate = usePreviewsAvailable()
  const ctaButton = 'lo-text-btn lo-media-gen-btn'

  const media = (
    <div className={`lo-media ${className}${working ? ` is-${working.kind}` : ''}`} onMouseEnter={enter} onMouseLeave={leave}>
      {/* transitions.dev: Skeleton loader. Shown over the card while its preview renders or waits; the new image
          blurs in when it lands (revealOnLoad). One sign of work, the sweep, with what the render is doing written on it */}
      {working && (
        <span className="lo-skel" role="status">
          {shape && <span className="lo-skel-shape" aria-hidden="true" style={{ maskImage: `url(${shape})`, WebkitMaskImage: `url(${shape})` }} />}
          <span className="lo-skel-label">
            {/* transitions.dev: Text states swap. One label from queued to each render step, so every change rises in */}
            <span className={working.kind === 'running' ? 'lo-skel-stage' : undefined}>
              <SwapText text={working.kind === 'running' ? stage : `Queued, ${ordinal(working.at)} in line`} />
            </span>
          </span>
        </span>
      )}
      <button ref={picture} type="button" className={`lo-card-image${cardClick ? '' : ' is-still'}`} onClick={cardClick} title={cardTitle} tabIndex={cardClick ? undefined : -1}>
        {cover === 'text' && captionBackground && <span className={`caption-background${l.captionBlur ? ' is-blur' : ''}`} aria-hidden="true">
          <img src={captionBackground} alt="" decoding="async" className="is-loaded" />
          {l.captionDark && <span className="caption-background-tint" />}
        </span>}
        {words && !editing /* while typing, only the field shows the words: no second copy under it */
          ? <span className="lo-card-placeholder lo-card-caption" style={tint}>
              <CaptionIcon name={l.captionIcon} className="lo-cap-icon" />{caption && <span>{caption}</span>}
            </span>
          : !src
            ? page ? <span className="lo-card-placeholder" />
              : loading ? <span className="lo-card-placeholder is-loading" role="status" aria-label="Loading" />
              : impossible
                ? <span className="lo-card-placeholder is-none"><Ban size={28} aria-hidden="true" /><span>No render possible. Open it to type text, or hover and paste an image.</span></span>
                : <span className="lo-card-placeholder"><ImagePlus size={28} aria-hidden="true" /><span>{emptyText}</span></span>
          : slide?.keys
            ? <CarouselSlide slide={at} dir={dir}><span className="lo-media-multi">{slide.keys.map(k => <SlideImage key={k} k={k} thumb={!page} />)}</span></CarouselSlide>
          : dances.has(src)
            ? <CarouselSlide slide={slides.length > 1 ? at : 0} dir={dir}><Dance key={src} src={src} player={dancer} ready={startRestart} onStop={() => stopEmoteSound(hovering)} /></CarouselSlide>
          : video
            ? l.mediaBeat ? <BeatVideo src={video} beat={l.mediaBeat} card /> : <LoopClip src={video} />
            : <CarouselSlide slide={slides.length > 1 ? at : 0} dir={dir}>
                {/* keys apart from the picture's below: the clip now stays under a restarted picture until it loads, and two children
                    with one key left the clip in place, a second figure under the restarted one */}
                {live && loaded === live.url ? null : isLoopClip(src) ? <LoopClip key={`clip:${src}`} src={src} /> : isVideoPreview(src) ? <BeatVideo key={`clip:${src}`} src={src} beat={KO_BEAT} card /> : null}
                {(live || !isVideoPreview(src)) && <img key={src} src={live?.url ?? src} alt="" className={`${cover === 'preview' && slide?.key && !isKoPreview(slide.key) && !isBoosted(live?.url ?? src) ? 'pv-kit' : ''}${src === warm || isDecoded(src) || loaded === src || (live && loaded === live.url) ? ' is-loaded' : ''}${live ? ' is-restart' : ''}`} decoding="async" crossOrigin="anonymous"
                  onLoad={e => { revealOnLoad(e); setLoaded(e.currentTarget.getAttribute('src')); predecode(e.currentTarget); if (audible && live && hovering.current && !isIdle() && e.currentTarget.src === live.url) playEmoteSound(audible, live.seconds, 0, hovering) }} />}
              </CarouselSlide>}
      </button>
      {/* before and after, once the kit has the hero's vanilla render (before the arrows, so they stay on top) */}
      {page && cover === 'preview' && !working && src && slide?.key && !slide.keys && <WipeCompare key={slide.key} previewKey={slide.key} />}
      {slides.length > 1 && !working && ( /* no paging while a new preview renders */
        <>
          <button type="button" className="lo-media-arrow is-prev" title="Previous preview" aria-label="Previous preview" onClick={() => turn(-1)}>
            <ChevronLeft size={16} />
          </button>
          <button type="button" className="lo-media-arrow is-next" title="Next preview" aria-label="Next preview" onClick={() => turn(1)}>
            <ChevronRight size={16} />
          </button>
        </>
      )}
      {!working && engines.length > 0 && <span className="lo-renderers">
        {engines.map(engine => <RendererMark key={engine} engine={engine} />)}
      </span>}
      {cover === 'preview' && !working && slide && (slides.length > 1 || slide.older) &&
        <span className="lo-media-label"><span className="lo-slide-name">{slide.label}</span></span>}
      {/* The page's empty source, one build for every option: a line on what it does, then its one
          button with an icon. An option that cannot work here says why, its button locked (as Capture is while the game
          is closed) */}
      {page && empty && !working && !editing && (
        <div className="lo-media-cta">
          {/* "Nothing to show" is remembered from the last run, which an older preview kit made: it can always try again */}
          {cover === 'preview' && <><small>{impossible ? 'The last run found nothing to render here.' : canGenerate ? 'Renders this loadout on its hero, on this PC.' : 'The preview reader is missing from this installation.'}</small>{generate!(ctaButton)}</>}
          {cover === 'capture' && (capture?.show
            ? capture.button(ctaButton, 'Capture screenshot', true)
            : <><small>Capture needs a skin, mesh, or texture mod in this loadout.</small>
                <button type="button" className={ctaButton} aria-disabled="true" title="Nothing to capture: try Image or Text"><Lock size={14} aria-hidden="true" /> Capture screenshot</button></>)}
          {/* the same build as Preview and Capture: a line on what it does, then its button */}
          {cover === 'image' && <>
            <small>Shows your own picture, GIF, or video on the card. You can also paste one.</small>
            <span className="nx-cta-pair">
              <button type="button" className={ctaButton} onClick={onClick}><ImagePlus size={14} aria-hidden="true" /> Choose an image</button>
            </span>
          </>}
        </div>
      )}
      {editing && (
        <div className="lo-caption-wrap" style={{ ...tint, ...(captionBackground ? { background: 'transparent' } : {}) }}>
          <CaptionIcon name={l.captionIcon} className="lo-cap-icon" />
          <textarea ref={captionRef} className="lo-caption-edit" autoFocus={typing} defaultValue={caption} maxLength={80} placeholder="Type a title"
            aria-label={`Text on ${l.name}'s card`} spellCheck={false} onFocus={e => e.currentTarget.select()}
            onBlur={e => saveCaption(e.currentTarget.value)}
            onKeyDown={e => {
              e.stopPropagation()
              if (e.key === 'Enter' && !e.shiftKey) { e.preventDefault(); e.currentTarget.blur() }
              if (e.key === 'Escape') { e.currentTarget.value = caption; e.currentTarget.blur() }
            }} />
          <CaptionStyleBar icon={l.captionIcon} color={l.captionColor}
            // typing stays on: on an empty card the first icon would close the field and drop the unsaved words
            onIcon={captionIcon => { setTyping(true); patchLoadout(l.id, { captionIcon }) }} onColor={captionColor => { setTyping(true); patchLoadout(l.id, { captionColor }) }} />
        </div>
      )}
      {/* A filled source keeps its way to redo it in the corner (the preview's also shows Stop while it renders) */}
      {page && !editing && (!empty || working) && (cover === 'preview' || cover === 'capture') && (
        <div className={`lo-media-gen${working ? ' is-busy' : ''}`}>
          {cover === 'preview' && !impossible && generate!('lo-media-chip')}
          {cover === 'capture' && capture?.show && capture.button('lo-media-chip', 'Capture again')}
        </div>
      )}
      {/* An Image cover's way to swap it: one button in the corner, like the preview's Regenerate. Text keeps its
          background picker behind the arrow (CardTools.tsx) */}
      {page && !working && !editing && cover === 'image' && !empty && (
        <div className="lo-media-gen">
          <button type="button" className="lo-media-chip" onClick={onClick}><ImagePlus size={14} aria-hidden="true" /> Change image</button>
        </div>
      )}
      {page && !working && cover === 'text' && CAPTION_BACKGROUND && <CardTools l={l} top={editing} alert={p.alert} />}
      {remove?.run && (
        <button type="button" className="lo-media-remove" title={`Remove the ${remove.what}`} aria-label={`Remove the ${remove.what}`} onClick={remove.run}>
          <X size={14} />
        </button>
      )}
      {sound && !working && ( /* the speaker steps aside while it renders */
        <button type="button" className={`lo-media-mute${l.muted ? ' is-muted' : ''}`} aria-pressed={Boolean(l.muted)}
          title={l.muted ? `Play ${l.name}'s emote sound on hover` : `Mute ${l.name}'s emote sound (the animation still plays)`}
          aria-label={l.muted ? `Unmute ${l.name}` : `Mute ${l.name}`}
          onClick={() => patchLoadout(l.id, { muted: l.muted ? undefined : true })}>
          {l.muted ? <VolumeX size={14} /> : <Volume2 size={14} />}
        </button>
      )}
    </div>
  )
  if (!page) return media
  return (
    <div className="lp-cover">
      {media}
      {/* What the card shows, everywhere: one source at a time, picked from four */}
      <div className="cover-tabs" role="radiogroup" aria-label="The card shows">
        {COVERS.map(c => {
          // a source that cannot work for this loadout shows a lock, as Capture does while the game is closed
          const locked = c === 'capture' && capture && !capture.show
          const Icon = locked ? Lock : COVER_ICON[c]
          return (
            <button key={c} type="button" role="radio" aria-checked={cover === c} className={`cover-tab${fills[c] ? ' is-filled' : ''}`} onClick={() => pick(c)}
              title={`${fills[c] ? 'Show' : 'Add'} ${COVER_WHAT[c]} on the card`}>
              <Icon size={14} aria-hidden="true" />{COVER_LABEL[c]}
            </button>
          )
        })}
      </div>
    </div>
  )
}

/** How long the pointer rests on an animation card before its emote sound plays. */
const HOVER_MS = 250

/** a looping clip draws onto a canvas and the video is never rendered, so a fast scroll keeps its frame rate */
function LoopClip({ src }: { src: string }) {
  const still = clipStill(src)
  return <span className="lo-clip-box">{/* its own box: the canvas covers this clip only, also in a slide of several */}
    <canvas className="lo-clip" aria-hidden="true" />
    <video src={src} autoPlay loop muted playsInline data-poster="" />
    {/* after the canvas, so theme.css can hide it while the canvas shows a frame: a clip's background is clear, and the still showed through as a second figure */}
    {still && <img src={still} alt="" className={`is-loaded${isBoosted(src) ? ' pv-kit' : ''}`} decoding="async" />}
  </span>
}

/** One preview of a slide that shows several (a loadout's VFX swatches). */
function SlideImage({ k, thumb }: { k: string; thumb: boolean }) {
  const src = usePreviewUrl(k, thumb)
  const [warm] = useState(src)
  const [loaded, setLoaded] = useState<string | null>(null)
  if (src && dances.has(src)) return <Dance key={src} src={src} />
  return !src ? <span /> : isLoopClip(src) ? <LoopClip src={src} /> : isVideoPreview(src) ? <BeatVideo src={src} beat={KO_BEAT} card />
    : <img src={src} alt="" decoding="async" className={`${isKoPreview(k) || isBoosted(src) ? '' : 'pv-kit'}${src === warm || isDecoded(src) || loaded === src ? ' is-loaded' : ''}`} onLoad={e => { revealOnLoad(e); setLoaded(src) }} crossOrigin="anonymous" />
}


const switching = new Set<string>()
/** Turns single mods on or off from Home, with the same game-running guard as loadouts. */
export async function toggleMod(p: LoadoutProps, mod: Mod) {
  if (p.blocked) {
    p.alert.warning(...GAME_RUNNING)
    return
  }
  // a second click before the first switch is through would send the old path: one switch per mod, keyed by its stem
  const key = modBase(mod.path)
  if (switching.has(key)) return
  switching.add(key)
  // the row switches on click and goes back when the switch fails (optimisticRows.ts); the folder watcher reloads the list
  const flip = changeRows(p.mods, [flipChange(mod)])
  let failed: Awaited<ReturnType<typeof flipMods>>
  try {
    failed = await flipMods([mod])
  } finally {
    switching.delete(key)
  }
  if (failed.length) flip.undo()
  else { flip.settleSkipped(); flip.done() } // settled: a row that could not move at once (its other copy was there)
  if (failed.keptOff?.length) showKeptOff(p.alert, failed.keptOff, p.reload) // repakxtra: turned off because it can crash
  else if (failed.length) p.alert.warning('Not switched', failed.reason ?? `${nameKey(mod.path)} could not be switched.`)
  if (!failed.length && /\.pak\.bak_repak$/i.test(mod.path)) void p.reload() // an older X.pak.pak comes on under that name: the files tell
}

/** one mod row: name, type, the optional on/off switch on the right, and trailing actions; onRename adds the pencil and double-click */
export function ModRow({ p, k: key, mod, onToggle, onRename, unsure, children }: {
  p: LoadoutProps; k: string; mod?: Mod; onToggle?: boolean; onRename?: (mod: Mod, name: string) => void; children?: React.ReactNode
  unsure?: boolean // not installed under its key, but installed mods could be it: the row offers them (LoadoutPage)
}) {
  const k = mod ? nameKey(mod.path) : memberName(key)
  const { label } = useModMembership(mod?.path ?? key, k)
  const category = mod && p.modDetails?.[mod.path]?.category
  const verdict = useVerdict(mod?.path ?? '') // Broken or May crash, as in the Library
  const vfxUpdating = useUpdating(mod?.path) // an update is working on it, or an automatic one is about to: its name shimmers
  const [draft, setDraft] = useState<string | null>(null)
  const cancelled = useRef(false) // Esc: the blur that follows must not rename
  const canRename = Boolean(mod && onRename)
  const begin = () => { cancelled.current = false; setDraft(k) }
  const field = useRef<HTMLInputElement>(null)
  const finish = () => { if (!cancelled.current && draft !== null && !nameProblem(draft) && mod && onRename) onRename(mod, draft); setDraft(null) }
  return (
    <li className={`mod-row ${mod ? (mod.enabled ? 'is-on' : '') : 'is-missing'}`}
      onContextMenu={mod && p.onModContextMenu ? e => p.onModContextMenu!(e, mod, canRename ? begin : undefined) : undefined}
      title={draft !== null || mod ? undefined : unsure ? 'Pick the installed mod this loadout means' : 'Not installed anymore'}>{/* an installed row's badge and switch already say its type and state */}
      {draft !== null
        ? <><input ref={field} className="mod-row-rename" autoFocus value={draft} aria-invalid={Boolean(nameProblem(draft))} aria-label={`New name for ${k}`} onFocus={e => e.target.select()}
            onChange={e => setDraft(e.target.value)} onBlur={finish}
            onKeyDown={e => { e.stopPropagation(); if (e.key === 'Enter' && !nameProblem(draft)) e.currentTarget.blur(); if (e.key === 'Escape') { cancelled.current = true; e.currentTarget.blur() } }} /><NameBubble field={field} typed={draft} /></>
        : <span className="mod-row-main">
            <span className="mod-row-name" title={label === k ? undefined : k} onDoubleClick={canRename ? begin : undefined}>{vfxUpdating ? <span className="t-shimmer"><ModName name={label} /></span> : <ModName name={label} />}</span>
            {mod && (
              <button type="button" className="lo-icon row-rename" title="Show in Library" aria-label={`Show ${k} in the Library`} onClick={() => showInLibrary([mod.path])}>
                <Library size={13} />
              </button>
            )}
            {canRename && (
              <button type="button" className="lo-icon row-rename" title={`Rename ${k} (renames its files)`} aria-label={`Rename ${k}`} onClick={begin}>
                <Pencil size={13} />
              </button>
            )}
          </span>}
      {vfxUpdating ? <UpdatingBadge /> : verdict && <VerdictBadge path={mod!.path} verdict={verdict} />}
      <span className={`mod-type-badge category-badge ${typeClass(category)}`}>{category ?? 'Unknown'}</span>
      {onToggle && (mod
        ? <Switch size="sm" color="primary" checked={Boolean(mod.enabled)} title={mod.enabled ? `Turn ${k} off` : `Turn ${k} on`}
            aria-label={mod.enabled ? `Turn ${k} off` : `Turn ${k} on`} onChange={() => toggleMod(p, mod)} />
        : unsure
          ? <span className="mod-type-badge category-badge unknown-badge" title="Installed mods in other folders have this name: pick one">Which one?</span>
          : <span className="mod-type-badge category-badge deleted-badge" title="This mod was deleted: it is no longer installed">Deleted</span>)}
      {children}
    </li>
  )
}
