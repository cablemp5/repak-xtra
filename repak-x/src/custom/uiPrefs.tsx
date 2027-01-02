// repakxtra: UI scale and show/hide switches, saved in localStorage and applied in every window through data attributes
import { useEffect, useRef, useState, useSyncExternalStore } from 'react'
import { getCurrentWebview } from '@tauri-apps/api/webview'
import { currentMonitor } from '@tauri-apps/api/window'
import { invoke } from '@tauri-apps/api/core'
import { Bell, ChevronDown, Droplets, EyeOff, Keyboard, Music, Tags, Trash2 } from 'lucide-react'
import type { useAlert } from '../components/AlertHandler'
import { MotionGlobalConfig } from 'framer-motion'
import Checkbox from '../components/ui/Checkbox'
import { SOUND_PACKS, type ThemeName, cue, setSoundOn, setSoundPack, soundPackOf, unlockSound } from './sounds'
import { carryOver, savedItem } from './storageCarryOver'
import ConfirmRow from './ConfirmRow'
import { BUILD } from './version'

// `on`: shown until switched off, since the rest start hidden; `group`: the Settings section it is drawn in
const PREFS: { key: string; label: string; on?: boolean; group?: 'header' | 'mod' | 'warn' | 'search' }[] = [
  { key: 'ko-tab', label: 'KO Editor (Shift+K)', on: true, group: 'header' },
  { key: 'sounds-tab', label: 'Sound Editor (Shift+U)', on: true, group: 'header' },
  { key: 'vfx-updater', label: 'Mod Updater (Shift+M)', on: true, group: 'header' },
  { key: 'galacta', label: 'Galacta Converter (Shift+G)', on: true, group: 'header' }, // also in Tools
  { key: 'tools', label: 'Tools (Shift+T)', group: 'header' },
  { key: 'header-icons', label: 'Icons only (Shift+I)', group: 'header' }, // off by default: theme.css hides .hdr-label
  { key: 'mod-size', label: 'File size', group: 'mod' },
  { key: 'priority', label: 'Load priority counter (P)', group: 'mod' },
  { key: 'nexus', label: 'Nexus source badge', on: true, group: 'mod' },
  { key: 'loadout-tag', label: 'In loadout tag, the loadouts a mod is in (I)', on: true, group: 'mod' },
  { key: 'encrypted', label: 'Encrypted tag on encrypted mods, and the Encrypted tab (E)', group: 'mod' },
  { key: 'broken', label: 'Broken and May crash warnings, and the Problems tab (B)', on: true, group: 'warn' },
  { key: 'ban-risk', label: 'Ban risk badge on mods that match what Marvel Rivals bans', on: true, group: 'warn' },
  { key: 'conflicts', label: 'Conflict warnings, the badge, and the count on Check conflicts (Shift+C)', on: true, group: 'warn' },
  { key: 'quick-organize', label: 'Show Quick Organize when dropping files on the window' }, // shown under Installing mods
  { key: 'update-new-mods', label: 'Update new mods that need it after installing', on: true }, // shown under Installing mods (vfx/autoUpdate.ts)
  { key: 'automatic-previews', label: 'Automatic previews', on: true },
  { key: 'library-sections', label: 'Group mods by loadout (G)' }, // off by default (SectionsPref, librarySections.tsx)
  { key: 'clean-loadouts', label: 'Names over artwork on Loadouts', on: true },
  { key: 'auto-update', label: 'Install updates automatically', on: true }, // AutoUpdatePref, read by App's start-up check
  // Settings > Interface > Search (SearchSection), read by the Library's and the Loadouts screen's search (smartSearch.ts)
  { key: 'search-exact', label: 'Match exact phrase', group: 'search' },
  { key: 'search-in-loadouts', label: 'Include mod names in loadout search', on: true, group: 'search' },
]

// 100% is the webview's 120%, the old 125% step made a little smaller; the key is new, so everyone starts at 100%
const SCALES = [75, 90, 100, 110, 125]
const BASE_ZOOM = 1.2
export const SCALE_KEY = 'repakxtra.uiScale2'
const HIDE_TAGS_KEY = 'repakxtra.hideTags' // tags show by default, so this one stores the hidden state
const SOUND_KEY = 'repakxtra.sound'   // on by default: '0' = off
const SOUND_PACK_KEY = 'repakxtra.soundPack' // unset = mech
// 'system' is saved, not removed, since storageCarryOver would copy an old '0' back over a missing key
const MOTION_KEY = 'repakxtra.motion'
// unset = automatic (on for a PC with 4 CPU threads or fewer, or 4 GB of memory or less), '1' = on, '0' = off
const LITE_KEY = 'repakxtra.lite'
const MINIMAL_TOASTS_KEY = 'repakxtra.minimalToasts' // off by default: '1' = on (shown as Fewer pop-ups)
const DEFAULTS_KEY = 'repakxtra.defaults.v2'
const PLAIN_INSTALL_KEY = 'repakxtra.install.plain' // off by default: '1' = the install dialog starts without a loadout
const TAGS_OFF_KEY = 'repakxtra.tagsOff' // tag features hidden by default: '0' = shown
const RELEASE_LOOK_KEY = 'repakxtra.releaseLook' // test copies only: '1' = release colors and no test build label, for screenshots

const PACK_ICON: Record<ThemeName, typeof Bell> = { default: Bell, mech: Keyboard, bubble: Droplets, press: Music }

const storageKey = (key: string) => `repakxtra.show.${key}`
const listeners = new Set<() => void>()

/** What a setting here reads as while nothing is saved, spelled as its switch saves it; null for one with no fixed default. */
const FIXED: Record<string, string> = { [SOUND_KEY]: '1', [SOUND_PACK_KEY]: 'mech', [MOTION_KEY]: 'system', [LITE_KEY]: 'system', [MINIMAL_TOASTS_KEY]: '0', [PLAIN_INSTALL_KEY]: '0', [TAGS_OFF_KEY]: '1', [HIDE_TAGS_KEY]: '0' }
export const defaultPref = (key: string): string | null => key.startsWith(storageKey('')) ? (resolvePref(key.slice(storageKey('').length), null) ? '1' : '0') : FIXED[key] ?? null

/** A show/hide pref from what is saved: nothing saved is its default, else the saved '1' or '0'. */
const resolvePref = (key: string, saved: string | null) => saved === null ? Boolean(PREFS.find(p => p.key === key)?.on) : saved === '1'
const isOn = (key: string) => resolvePref(key, savedItem(storageKey(key)))
const getScale = () => { const s = Number(savedItem(SCALE_KEY)); return SCALES.includes(s) ? s : 100 }
const tagsHidden = () => savedItem(HIDE_TAGS_KEY) === '1'
const soundOn = () => savedItem(SOUND_KEY) !== '0'
const soundPack = () => soundPackOf(savedItem(SOUND_PACK_KEY))
/** a saved '1' or '0' wins; otherwise the OS reduce-motion setting decides; index.html repeats this for the splash */
export const resolveMotion = (saved: string | null, osReduce: boolean) => saved === '1' ? true : saved === '0' ? false : !osReduce
const reduceQuery = typeof matchMedia === 'function' ? matchMedia('(prefers-reduced-motion: reduce)') : null
const motionOn = () => resolveMotion(savedItem(MOTION_KEY), !!reduceQuery?.matches)
/** a saved '1' or '0' wins; otherwise a PC with 4 threads or fewer, or 4 GB of memory or less, gets lighter graphics */
export const resolveLite = (saved: string | null, threads: number, memoryGb?: number) =>
  saved === '1' ? true : saved === '0' ? false : threads <= 4 || (memoryGb !== undefined && memoryGb <= 4)
export const liteOn = () => resolveLite(savedItem(LITE_KEY), navigator.hardwareConcurrency || 8, (navigator as { deviceMemory?: number }).deviceMemory)
const minimalToasts = () => savedItem(MINIMAL_TOASTS_KEY) === '1'
/** Fewer pop-ups is on (Settings): a show/hide hotkey's toast stays away, its sound still plays. */
export const fewerPopups = minimalToasts
const tagsOff = () => savedItem(TAGS_OFF_KEY) !== '0'
/** Settings > Install mods without a loadout: the install dialog opens on Install without a loadout. */
export const installsPlain = () => savedItem(PLAIN_INSTALL_KEY) === '1'
export const releaseLook = () => BUILD === 'test' && savedItem(RELEASE_LOOK_KEY) === '1'
export const useReleaseLook = () => useSyncExternalStore(subscribe, releaseLook)

/** settings whose default changed reach installs made before the change, once: applied to loaded settings, then saved */
export function newDefaultsOnce<T extends { autoOpenDetails?: boolean; holdToDelete?: boolean }>(settings: T): T {
  if (localStorage.getItem(DEFAULTS_KEY)) return settings
  localStorage.setItem(DEFAULTS_KEY, '1')
  const next = { ...settings, autoOpenDetails: false, holdToDelete: false }
  invoke('save_app_settings', { settings: next }).catch(e => console.warn('[uiPrefs] new defaults not saved', e))
  return next
}

/** minimal toasts skip everyday confirmations, but errors, warnings, update offers and deletions still show; keep shows a next step */
type ToastLike = { id?: number; color?: string; duration?: number; title?: unknown; description?: unknown; action?: unknown; link?: unknown; isLoading?: boolean; keep?: unknown }
let held: ((t: ToastLike) => void) | null = null
/** the welcome flow holds every toast while open; each goes to its page instead, which shows a warning on its own */
export const holdToasts = (to: typeof held) => { held = to; document.documentElement.toggleAttribute('data-toasts-held', Boolean(to)) } // theme.css hides toasts already up
export const quietToast = (t: ToastLike) => held ? (held(t), true) :
  minimalToasts() && (!t.color || t.color === 'success' || t.color === 'primary' || t.color === 'default') && !t.action && !t.isLoading && !t.keep

const apply = () => {
  PREFS.forEach(({ key }) => document.documentElement.toggleAttribute(`data-show-${key}`, isOn(key)))
  document.documentElement.toggleAttribute('data-hide-tags', tagsHidden())
  document.documentElement.toggleAttribute('data-tags-off', tagsOff()) // theme.css hides the tags on mods
  // Motion off: theme.css zeroes every CSS transition and animation, framer-motion jumps to the end state
  document.documentElement.setAttribute('data-motion', motionOn() ? 'on' : 'off')
  document.documentElement.toggleAttribute('data-lite', liteOn()) // theme.css drops blur and glass
  if (BUILD) document.documentElement.dataset.build = releaseLook() ? 'release' : BUILD // theme.css colors only "test" and "dev"
  MotionGlobalConfig.skipAnimations = !motionOn()
  setSoundOn(soundOn())
  setSoundPack(savedItem(SOUND_PACK_KEY))
  getCurrentWebview().setZoom(getScale() / 100 * BASE_ZOOM).catch(e => console.warn('[uiPrefs] zoom failed', e))
}
apply()
/** The scale a screen suits by its height after Windows scaling: 1080p 90%, 1440p 100%, 4K 110% (ultrawides by height). */
export const scaleFor = (height: number) => height <= 1200 ? 90 : height <= 1700 ? 100 : 110
// First launch only (no scale saved, onboarding never finished): start at the scale the screen suits
if (savedItem(SCALE_KEY) === null && !localStorage.getItem('repakxtra.onboarded2')) {
  currentMonitor().then(m => { if (m && savedItem(SCALE_KEY) === null) update(SCALE_KEY, String(scaleFor(m.size.height / m.scaleFactor))) }).catch(() => undefined)
}
// Ctrl + / Ctrl - step through the scales, Ctrl 0 resets to 100%
window.addEventListener('keydown', e => {
  if (!e.ctrlKey || e.altKey) return
  const i = SCALES.indexOf(getScale())
  const step = e.key === '=' || e.key === '+' ? 1 : e.key === '-' || e.key === '_' ? -1 : e.key === '0' ? 0 : null
  if (step === null) return
  e.preventDefault()
  const next = step === 0 ? 100 : SCALES[Math.max(0, Math.min(SCALES.length - 1, (i < 0 ? SCALES.indexOf(100) : i) + step))]
  if (next !== getScale()) cue('select')
  update(SCALE_KEY, String(next))
})
// Other windows (Asset Explorer, VFX Updater) pick up changes made in Settings
window.addEventListener('storage', e => { if (e.key?.startsWith('repakxtra.')) { apply(); listeners.forEach(l => l()) } })
// Animations not chosen yet: every window follows a Windows change while it runs (this module lives as long as the window)
reduceQuery?.addEventListener('change', () => { apply(); listeners.forEach(l => l()) })

const update = (key: string, value: string) => {
  localStorage.setItem(key, value)
  apply()
  listeners.forEach(l => l())
}

const subscribe = (l: () => void) => {
  listeners.add(l)
  return () => listeners.delete(l)
}

/** Whether a show/hide pref is on, re-rendering when it changes (e.g. 'mod-size'). */
export const useUiPref = (key: string) => useSyncExternalStore(subscribe, () => isOn(key))
/** Broken mod warnings are on (Settings > On each mod): read where a hook cannot be (runChanges' toasts). */
export const brokenShown = () => isOn('broken')
export function onPreviewChoice(change: () => void) {
  let last = blenderPreviews()
  return subscribe(() => {
    const current = blenderPreviews()
    if (current !== last) { last = current; change() }
  })
}
export const blenderPreviews = () => isOn('blender-previews')
export const previewChoice = () => savedItem(storageKey('blender-previews'))
export const usePreviewChoice = () => useSyncExternalStore(subscribe, previewChoice)
// Only '1' selects Blender. 'auto' uses Three.js immediately and keeps the upgrade notice until acknowledged.
// Only someone with the Blender kit had Blender previews to explain: everyone else gets Three.js quietly.
export async function upgradePreviewRenderer() {
  if (previewChoice() !== null) return
  const kit = await invoke<{ version: string | null }>('preview_kit_status').catch(() => null)
  if (previewChoice() === null) update(storageKey('blender-previews'), kit?.version ? 'auto' : '0')
}

/** a show/hide flip says so in a toast, and that toast's Undo flips it back */
export const PREF_TOGGLED = 'repakxtra-pref-toggled'
export type PrefToggled = { key: string; name: string; on: boolean }
export function togglePref(key: string, name: string) {
  const on = !isOn(key)
  update(storageKey(key), on ? '1' : '0')
  cue('toggle', { direction: on ? 'forward' : 'back' }) // a switch flipped: the same sound as clicking it in Settings
  window.dispatchEvent(new CustomEvent<PrefToggled>(PREF_TOGGLED, { detail: { key, name, on } }))
}

/** Sets a show/hide pref to a given state, quietly (a toggle toast's Undo puts back the state from before its press). */
export const prefOn = isOn
export const setPref = (key: string, on: boolean) => update(storageKey(key), on ? '1' : '0')

/** Show or hide the custom tag chips on mods (T, or the button next to the tag filter). */
export const toggleTags = () => update(HIDE_TAGS_KEY, tagsHidden() ? '0' : '1')

type TagMod = { path: string; custom_tags?: string[] }

/** Every tag removed from every mod and the tag list, with Undo (it puts each tag back on the mods that had it). */
async function deleteAllTags(tags: string[], mods: TagMod[], onChanged: () => Promise<unknown>, alert: ReturnType<typeof useAlert>) {
  const had = mods.filter(m => m.custom_tags?.length).length
  let deleted: unknown[]
  try {
    deleted = await invoke<unknown[]>('delete_tags_from_all_mods', { tags })
  } catch (e) {
    alert.error('No tags deleted', String(e))
    return
  }
  const undo = async (id: number) => {
    alert.dismissAlert(id)
    try {
      await invoke('restore_deleted_tags', { deleted })
    } catch (e) {
      const retry = alert.error('Tags not restored', `${String(e)} · ${tags.join(', ')}`, { duration: 0, deduplicate: false, action: { label: 'Try again', onClick: () => undo(retry) } })
      return
    }
    await onChanged()
  }
  const id = alert.info(`Deleted ${tags.length} tag${tags.length === 1 ? '' : 's'}`, `Taken off ${had} mod${had === 1 ? '' : 's'}.`, {
    duration: 12000,
    action: { label: 'Undo', onClick: () => undo(id) },
  })
  await onChanged()
}

/** tags off hides every tag feature: tags on mods, the tag filter, the Tags button and Assign Tag */
export const useTagsOff = () => useSyncExternalStore(subscribe, tagsOff)

export function TagsToggle(props: Parameters<typeof TagsToggleButton>[0]) {
  return useTagsOff() ? null : <TagsToggleButton {...props} />
}

function TagsToggleButton({ tags, mods, onChanged, alert }: {
  tags: string[]; mods: TagMod[]; onChanged: () => Promise<unknown>; alert: ReturnType<typeof useAlert>
}) {
  const hidden = useSyncExternalStore(subscribe, tagsHidden)
  const [menu, setMenu] = useState(false)
  const [confirm, setConfirm] = useState(false)
  const wrap = useRef<HTMLDivElement>(null)
  useEffect(() => {
    if (!menu) return
    const close = (e: MouseEvent) => { if (!wrap.current?.contains(e.target as Node)) { setMenu(false); setConfirm(false) } }
    const esc = (e: KeyboardEvent) => { if (e.key === 'Escape' && !(e.target as Element).closest?.('.confirm-pop')) { e.stopPropagation(); setMenu(false); setConfirm(false) } }
    document.addEventListener('mousedown', close)
    window.addEventListener('keydown', esc, true)
    return () => { document.removeEventListener('mousedown', close); window.removeEventListener('keydown', esc, true) }
  }, [menu])
  const tagged = mods.filter(m => m.custom_tags?.length).length
  // the tag list plus any tag a mod carries that the list lacks
  const every = [...new Set([...tags, ...mods.flatMap(m => m.custom_tags ?? [])])]
  return (
    <div className={`tags-toggle-wrap ${hidden ? 'is-hidden' : 'is-shown'}`} ref={wrap}>
      <button type="button" className="tags-toggle" aria-pressed={!hidden} onClick={toggleTags}
        title={hidden ? 'Tags are hidden on mods. Click (or T) to show them' : 'Tags are shown on mods. Click (or T) to hide them'}>
        {hidden ? <EyeOff size={15} /> : <Tags size={15} />}
        <span>{hidden ? 'Tags hidden' : 'Tags shown'}</span>
      </button>
      <button type="button" className="tags-toggle-more" aria-label="More tag actions" aria-haspopup="menu" aria-expanded={menu}
        onClick={() => { setMenu(v => !v); setConfirm(false) }}>
        <ChevronDown size={14} />
      </button>
      {menu && (
        <div className="xtra-menu tags-menu" role="menu">
          <button type="button" role="menuitem" className="xtra-item" disabled={every.length === 0} onClick={() => setConfirm(true)}>
            <span><Trash2 size={14} /> Delete all tags</span><small>{every.length}</small>
          </button>
          {confirm && <ConfirmRow yes="Delete all" onNo={() => setConfirm(false)}
            text={`Delete all ${every.length} tags and take them off ${tagged} mod${tagged === 1 ? '' : 's'}? Undo stays up for a few seconds.`}
            onYes={() => { setMenu(false); setConfirm(false); deleteAllTags(every, mods, onChanged, alert) }} />}
        </div>
      )}
    </div>
  )
}

/** One show/hide pref as a checkbox (applies right away, in every window). */
function PrefBox({ k, label }: { k: string; label: string }) {
  const on = useSyncExternalStore(subscribe, () => isOn(k))
  const shortcut = label.match(/ \((Shift\+[^)]+)\)$/)
  return (
    <div className="setting-item">
      <Checkbox checked={on} onChange={(checked: boolean) => update(storageKey(k), checked ? '1' : '0')}>
        <span>{shortcut ? label.slice(0, shortcut.index) : label}</span>{shortcut && <span className="setting-shortcut">{shortcut[1]}</span>}
      </Checkbox>
    </div>
  )
}
const useAll = () => useSyncExternalStore(subscribe, () => PREFS.map(p => (isOn(p.key) ? 1 : 0)).join('') + '|' + getScale() + '|' + soundOn() + soundPack() + motionOn() + liteOn() +minimalToasts() + installsPlain() + tagsOff() + releaseLook())

export function UiScaleSection() {
  useAll()
  const scale = getScale()
  return (
    <div className="setting-section">
      <h3>UI scale</h3>
      <div className="setting-group">
        <div className="mod-state-filter ui-scale" role="group" aria-label="UI scale">
          {SCALES.map(s => (
            <button key={s} type="button" aria-pressed={scale === s} onClick={() => update(SCALE_KEY, String(s))}>{s}%</button>
          ))}
        </div>
      </div>
    </div>
  )
}

function Options({ label, options, selected, choose }: {
  label: string; options: string[]; selected: number; choose: (index: number) => void
}) {
  return <div className="mod-state-filter ui-scale" role="group" aria-label={label}>
    {options.map((name, i) => <button key={name} type="button" aria-pressed={selected === i} onClick={() => choose(i)}>{name}</button>)}
  </div>
}

function AutomaticMode({ pref, label, automatic, on, children }: {
  pref: string; label: string; automatic: string; on: boolean; children?: React.ReactNode
}) {
  const saved = useSyncExternalStore(subscribe, () => savedItem(pref))
  return <div className="setting-item" data-search={pref === LITE_KEY ? 'lighter graphics performance glass' : 'motion windows'}>
    <h4>{label}</h4>
    <Options label={label} options={[saved === '1' || saved === '0' ? automatic : `${automatic} (${on ? 'on' : 'off'})`, 'On', 'Off']}
      selected={saved === '1' ? 1 : saved === '0' ? 2 : 0}
      choose={i => update(pref, i === 0 ? 'system' : i === 1 ? '1' : '0')} />
    {children && <fieldset className="settings-motion-child" disabled={!on}>{children}</fieldset>}
  </div>
}

/** Sound, motion and pop-ups. `extra` is the card animations setting (App state), drawn under Animations. */
export function MotionSection({ extra }: { extra?: React.ReactNode }) {
  useAll()
  return (
    <div className="setting-section">
      <h3>Sound, motion, and pop-ups</h3>
      <div className="setting-group">
        <div className="setting-item">
          <Checkbox checked={soundOn()} onChange={(checked: boolean) => { update(SOUND_KEY, checked ? '1' : '0'); if (checked) unlockSound() }}>
            <span>Sound effects</span>
          </Checkbox>
          <p className="setting-subtext">Click sounds on buttons, typing, switches, and alerts, and an emote's sound when you hover its preview.</p>
          <div className={`setting-sub${soundOn() ? '' : ' is-off'}`}>
            <div className="mod-state-filter sound-pack" role="group" aria-label="Sound pack">
              {SOUND_PACKS.map(pack => { const Icon = PACK_ICON[pack]; return (
                <button key={pack} type="button" aria-pressed={soundPack() === pack} disabled={!soundOn()}
                  onClick={() => { update(SOUND_PACK_KEY, pack); cue('select') }}><Icon size={14} aria-hidden="true" />{pack === 'default' ? 'Bell' : pack[0].toUpperCase() + pack.slice(1)}</button>
              ) })}
            </div>
          </div>
        </div>
        <AutomaticMode label="Animations" pref={MOTION_KEY} automatic="System" on={motionOn()}>{extra}</AutomaticMode>
        <AutomaticMode label="Reduce blur and transparency" pref={LITE_KEY} automatic="Auto" on={liteOn()} />
        <div className="setting-item">
          <Checkbox checked={minimalToasts()} onChange={(checked: boolean) => update(MINIMAL_TOASTS_KEY, checked ? '1' : '0')}>
            <span>Fewer pop-ups</span>
          </Checkbox>
          <p className="setting-subtext">Hide routine confirmations. Errors, warnings, updates, and Undo still appear.</p>
        </div>
        {BUILD === 'test' && <div className="setting-item">
          <Checkbox checked={releaseLook()} onChange={(checked: boolean) => update(RELEASE_LOOK_KEY, checked ? '1' : '0')}>
            <span>Release look</span>
          </Checkbox>
          <p className="setting-subtext">Test builds only. Shows the release colors and hides “test build” in the header and Credits, for screenshots.</p>
        </div>}
      </div>
    </div>
  )
}

export function InstallingSection() {
  useAll()
  return (
    <div className="setting-section">
      <h3>Installing mods</h3>
      <div className="setting-group">
        <div className="setting-item">
          <h4>Default install</h4>
          <Options label="Default install" options={['Save as a loadout', 'Install without a loadout']} selected={installsPlain() ? 1 : 0}
            choose={i => update(PLAIN_INSTALL_KEY, i ? '1' : '0')} />
        </div>
        <PrefBox k="update-new-mods" label="Update new mods that need it after installing" />
        <div className="setting-item">
          <Checkbox checked={isOn('quick-organize')} onChange={(checked: boolean) => update(storageKey('quick-organize'), checked ? '1' : '0')}>
            <span>Show Quick Organize when dropping files on the window</span>
          </Checkbox>
          <p className="setting-subtext">A second panel beside Install while you drag files in, for dropping them straight into a folder.</p>
        </div>
      </div>
    </div>
  )
}

/** Header buttons: the optional buttons at the top of the window. */
export function HeaderButtonsSection() {
  useAll()
  return (
    <div className="setting-section">
      <h3>Header buttons</h3>
      <div className="setting-group">
        <p className="setting-hint">Shortcuts show or hide these buttons.</p>
        {PREFS.filter(p => p.group === 'header').map(p => <PrefBox key={p.key} k={p.key} label={p.label} />)}
      </div>
    </div>
  )
}

/** The show/hide prefs drawn in On each mod (the App-state ones come first, passed in by SettingsPanel), and tags. */
export function ModPrefs() {
  useAll()
  return (
    <>
      {PREFS.filter(p => p.group === 'mod').map(p => <PrefBox key={p.key} k={p.key} label={p.label} />)}
      <div className="setting-item">
        <Checkbox checked={!tagsOff()} onChange={(checked: boolean) => update(TAGS_OFF_KEY, checked ? '0' : '1')}>
          <span>Tags</span>
        </Checkbox>
        <p className="setting-subtext">Tags on mods, the tag filter, the tags button, and Assign Tag. Off keeps your tags, just out of sight.</p>
      </div>
    </>
  )
}

/** Settings > Interface > Search: how the Library's and the Loadouts screen's search bars match (smartSearch.ts). */
export function SearchSection() {
  useAll()
  return (
    <div className="setting-section">
      <h3>Search</h3>
      <div className="setting-group">
        <div className="setting-item">
          <Checkbox checked={isOn('search-exact')} onChange={(checked: boolean) => update(storageKey('search-exact'), checked ? '1' : '0')}>
            <span>Match exact phrase</span>
          </Checkbox>
          <p className="setting-subtext">Match words in order in Library and Loadouts. Spaces and underscores count as the same.</p>
        </div>
        <div className="setting-item" data-search="search inside loadouts">
          <Checkbox checked={isOn('search-in-loadouts')} onChange={(checked: boolean) => update(storageKey('search-in-loadouts'), checked ? '1' : '0')}>
            <span>Include mod names in loadout search</span>
          </Checkbox>
        </div>
      </div>
    </div>
  )
}

/** Settings > Library: the Library's loadout sections, off until switched on (librarySections.tsx). */
export function SectionsPref() {
  const on = useUiPref('library-sections')
  return (
    <div className="setting-item">
      <Checkbox checked={on} onChange={(checked: boolean) => update(storageKey('library-sections'), checked ? '1' : '0')}>
        <span>Group mods by loadout (G)</span>
      </Checkbox>
      <p className="setting-subtext">The Library lists mods under their loadouts, and each loadout folds shut. A mod in several loadouts shows under each of them.</p>
    </div>
  )
}

export function AutoUpdatePref({ check, setCheck }: { check: boolean; setCheck: (check: boolean) => void }) {
  const download = useUiPref('auto-update')
  return <div className="setting-item" data-search="install updates automatically check at startup">
    <h4>At startup</h4>
    <Options label="App updates at startup" options={['Manual', 'Ask first', 'Auto-download']}
      selected={!check ? 0 : download ? 2 : 1}
      choose={i => {
        if (i) setPref('auto-update', i === 2)
        if (check !== (i !== 0)) setCheck(i !== 0)
      }} />
    <p className="setting-hint">{!check ? 'Only check when you choose Check now.' : download
      ? 'Download updates at startup. Restart when you’re ready to install.'
      : 'Check at startup and ask before downloading.'}</p>
  </div>
}

/** Warnings: the show/hide prefs that flag a mod (Broken, May crash, conflicts), their own section under On each mod. */
export function WarningPrefs() {
  useAll()
  return (
    <div className="setting-section">
      <h3>Warnings</h3>
      <div className="setting-group">
        {PREFS.filter(p => p.group === 'warn').map(p => <PrefBox key={p.key} k={p.key} label={p.label} />)}
      </div>
    </div>
  )
}

// Only Interface and Library own these keys. General includes independent download choices.
const resetKeys = [
  ...PREFS.filter(p => p.group || p.key.startsWith('clean-')).map(p => storageKey(p.key)),
  ...['quick-organize', 'update-new-mods', 'library-sections', 'automatic-previews'].map(storageKey),
  SCALE_KEY, SOUND_KEY, SOUND_PACK_KEY, MOTION_KEY, LITE_KEY, MINIMAL_TOASTS_KEY, PLAIN_INSTALL_KEY, TAGS_OFF_KEY, HIDE_TAGS_KEY,
  ...(BUILD === 'test' ? [RELEASE_LOOK_KEY] : []),
]
export function resetUiPrefs() {
  for (const key of resetKeys) localStorage.removeItem(key)
  // Keep explicit defaults wherever an older profile would restore its previous value.
  for (const [key] of carryOver({ ...localStorage })) {
    if (!resetKeys.includes(key)) continue
    const value = defaultPref(key)
    if (value !== null) localStorage.setItem(key, value)
  }
  // An explicit choice also prevents the first-run renderer upgrade from taking over.
  localStorage.setItem(storageKey('blender-previews'), '0')
  void currentMonitor().then(m => {
    if (m && savedItem(SCALE_KEY) === null) update(SCALE_KEY, String(scaleFor(m.size.height / m.scaleFactor)))
  }).catch(() => undefined)
  apply()
  listeners.forEach(l => l())
}

if (import.meta.env.DEV) {
  console.assert(!resetKeys.includes(storageKey('auto-update')), 'general settings survive reset')
  console.assert(resetKeys.includes(storageKey('automatic-previews')), 'automatic previews reset')
  console.assert(resolvePref('automatic-previews', null) && !resolvePref('automatic-previews', '0'), 'automatic previews start on and respect off')
  console.assert(resolveMotion('system', false) && !resolveMotion('system', true), 'System stays automatic after a previous Off')
  console.assert(resolveMotion(null, false) === true && resolveMotion(null, true) === false, 'unset Animations follows the OS reduce motion setting')
  console.assert(resolveMotion('1', true) === true && resolveMotion('0', false) === false, 'a saved 1 or 0 overrides the OS')
  console.assert(resolveMotion('junk', true) === false, 'an unknown saved value counts as System')
  console.assert(resolveLite(null, 4) && resolveLite(null, 16, 4) && !resolveLite(null, 8, 8) && !resolveLite(null, 16), 'unset Lighter graphics follows the PC')
  console.assert(resolveLite('0', 2, 2) === false && resolveLite('1', 32, 8) === true, 'a saved 1 or 0 overrides the PC')
  console.assert([864, 1080, 1440, 2160].map(scaleFor).join() === '90,90,100,110', 'scaleFor: 1080p 90, 1440p 100, 4K 110')
  // Galacta Converter, KO Editor, Sounds, and Mod Updater show by default, and a choice already saved stands
  console.assert(resolvePref('clean-loadouts', null) && !resolvePref('clean-loadouts', '0'), 'Names over artwork starts on and remembers off')
  const shownByDefault = ['galacta', 'ko-tab', 'sounds-tab', 'vfx-updater']
  console.assert(shownByDefault.every(k => resolvePref(k, null)), 'Galacta Converter, KO Editor, Sounds, and Mod Updater show by default')
  console.assert(shownByDefault.every(k => !resolvePref(k, '0') && resolvePref(k, '1')), 'a saved choice stands')
}
