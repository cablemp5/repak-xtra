// repakxtra: extra shortcuts and the F1 help list; these drive existing buttons and follow their locks and confirmations
import { cue } from './sounds'
import { togglePref, toggleTags } from './uiPrefs'
import { modalOpen } from './dialogFocus'

export type Shortcut = { keys: string[]; action: string }
/** each header button's Shift + letter shows or hides it; Shift+C stays the conflict warnings; Shift never fires its plain letter */
const HEADER = [
  { key: 'k', pref: 'ko-tab', name: 'KO Editor tab' },
  { key: 'u', pref: 'sounds-tab', name: 'Sound Editor tab' },
  { key: 'm', pref: 'vfx-updater', name: 'Mod Updater' },
  { key: 'g', pref: 'galacta', name: 'Galacta Converter' },
  { key: 't', pref: 'tools', name: 'Tools' },
]
export const SHORTCUT_GROUPS: { title: string; items: Shortcut[] }[] = [
  {
    title: 'General',
    items: [
      { keys: ['F1'], action: 'Show this list' },
      { keys: ['Ctrl', 'G'], action: 'Launch the game' },
      { keys: ['Ctrl', 'O'], action: 'Install PAKs or archives' },
      { keys: ['Ctrl', 'S'], action: 'Open Setup' },
      { keys: ['Ctrl', 'M'], action: 'Open the Mod Updater' },
      { keys: ['Ctrl', 'T'], action: 'Open Tools' },
      { keys: ['Ctrl', 'Shift', 'G'], action: 'Open the Galacta Converter' },
      { keys: ['Ctrl', ','], action: 'Open Settings' },
      { keys: ['Ctrl', 'F'], action: 'Search (or press /)' },
      { keys: ['Esc'], action: 'Close panel / deselect' },
      { keys: ['Ctrl', 'Shift', 'R'], action: 'Refresh the mod list' },
      { keys: ['Ctrl', 'R'], action: 'Reload the whole app' },
    ],
  },
  {
    title: 'Mods',
    items: [
      { keys: ['↑ ↓ ← →'], action: 'Move through the list' },
      { keys: ['Space'], action: 'Turn the selected mod on or off (or Ctrl+E)' },
      { keys: ['Enter'], action: 'Open mod details' },
      { keys: ['F2'], action: 'Rename mod' },
      { keys: ['Del'], action: 'Delete the mod under the mouse, or the selected mods (Undo for 10 s)' },
      { keys: ['Shift', 'F10'], action: 'Open the right-click menu for the selected mod (or the Menu key)' },
      { keys: ['C'], action: 'Check conflicts' },
      { keys: ['Shift', 'Click'], action: 'Select a range of mods' },
      { keys: ['Shift', 'Ctrl', 'Click'], action: 'Deselect a range of mods' },
    ],
  },
  {
    title: 'View',
    items: [
      { keys: ['1'], action: 'Show all mods' },
      { keys: ['2'], action: 'Show mods that are on' },
      { keys: ['3'], action: 'Show mods that are off' },
      { keys: ['V'], action: 'Cycle list / grid / compact grid' },
      { keys: ['G'], action: 'Show / hide loadout sections in the Library' },
      { keys: ['X'], action: 'Clear hero and type filters' },
      { keys: ['T'], action: 'Show / hide tags on mods' },
      { keys: ['P'], action: 'Show / hide the load priority counter' },
      { keys: ['I'], action: 'Show / hide the In loadout tag' },
      { keys: ['E'], action: 'Show / hide the Encrypted tag and the Encrypted tab' },
      { keys: ['B'], action: 'Show / hide Broken and May crash warnings and the Problems tab' },
      { keys: ['N'], action: 'Clean mode on Loadouts on or off' },
      { keys: ['Shift', 'C'], action: 'Show / hide conflict warnings' },
      { keys: ['Ctrl', '+'], action: 'Zoom in' },
      { keys: ['Ctrl', '-'], action: 'Zoom out' },
      { keys: ['Ctrl', '0'], action: 'Reset zoom' },
      { keys: ['F3'], action: 'Show / hide the frame rate counter' },
      { keys: ['Ctrl', 'Shift', '↑ ↓'], action: 'Window opacity up or down by 5%' },
      { keys: ['Ctrl', 'Shift', 'O'], action: 'Window opacity solid / your value' },
    ],
  },
  {
    title: 'Header buttons',
    items: [...HEADER.map(h => ({ keys: ['Shift', h.key.toUpperCase()], action: `Show / hide ${h.name}` })), { keys: ['Shift', 'I'], action: 'Icons only on / off' }],
  },
  {
    title: 'Loadouts',
    items: [
      { keys: ['L'], action: 'Switch between Loadouts and Library' },
      { keys: ['Ctrl', '1-9'], action: 'Turn the loadout pinned to that number on or off (its page: More > Hotkey)' },
      { keys: ['F2'], action: 'Rename the focused loadout card' },
      { keys: ['Del'], action: 'Delete the loadout card under the mouse (Undo)' },
      { keys: ['Ctrl', 'V'], action: 'Paste an image onto the card under the mouse' },
      { keys: ['Ctrl', 'Scroll'], action: 'Change the card size on Loadouts' },
      { keys: ['Esc'], action: "Back from a loadout's page" },
    ],
  },
]

/** True when the key belongs to a text field, so single-letter shortcuts stay out of the way. */
export const isTyping = (target: EventTarget | null) => {
  const el = target as HTMLElement | null
  return Boolean(el && (el.tagName === 'INPUT' || el.tagName === 'TEXTAREA' || el.tagName === 'SELECT' || el.isContentEditable))
}

/** the path of the Library row under the mouse; built-in rows have no Delete */
export const hoveredMod = () => document.querySelector<HTMLElement>('.mod-card:hover:not([data-builtin])')?.dataset.modPath

/** a dialog is open, or Home or Nexus shows: the Library's plain-letter shortcuts pause */
export const dialogOpen = () => modalOpen() || document.documentElement.dataset.view !== 'library'

const VIEWS = ['List View', 'Grid View', 'Compact Grid View'] // the three view buttons, in the menu's order

window.addEventListener('keydown', e => {
  // A dialog owns the keyboard, Ctrl+G and Ctrl+O included; an IME finishing a word is not a shortcut
  if (e.defaultPrevented || e.isComposing || isTyping(e.target) || modalOpen()) return
  const click = (selector: string) => {
    const el = document.querySelector<HTMLElement>(selector)
    if (!el) return
    e.preventDefault()
    el.click()
  }
  const key = e.key.toLowerCase()

  // header buttons open on Ctrl + their letter; a hidden button is not there, so its keys do nothing
  if (e.ctrlKey && !e.shiftKey && !e.altKey) {
    if (key === 'g') click('[data-tour="launch-btn"]')
    else if (key === 'o') click('[data-tour="install-btn"]')
    else if (key === 's') click('[data-tour="setup-btn"]')
    else if (key === 'm') click('[data-tour="vfx-updater-btn"]')
    else if (key === 't') click('[data-tour="tools-btn"]')
    return
  }
  if (e.ctrlKey && e.shiftKey && !e.altKey && key === 'g') { click('[data-tour="galacta-btn"]'); return } // Ctrl+G launches
  if (e.ctrlKey || e.altKey || e.metaKey) return
  const header = e.shiftKey ? HEADER.find(h => h.key === key) : undefined
  if (header) { e.preventDefault(); togglePref(header.pref, `${header.name} button`); return }
  if (e.shiftKey && key === 'i') { e.preventDefault(); togglePref('header-icons', 'Icons only'); return }
  if (!e.shiftKey && !e.repeat && key === 'n' && document.documentElement.dataset.view === 'home') { e.preventDefault(); togglePref('clean-loadouts', 'Clean mode on Loadouts'); return }
  if (dialogOpen()) return
  // / focuses the Library's search, as F1 lists (never typed into it)
  if (key === '/') { // the character, whatever keys type it on this layout
    const search = document.querySelector<HTMLInputElement>('.main-search-input')
    if (search) { e.preventDefault(); cue('select'); search.focus() }
    return
  }

  // Shift+F10 and the Menu key fire on the focused element, and arrows leave focus on the page: focus the selected row first
  if (key === 'contextmenu' || (key === 'f10' && e.shiftKey)) {
    const rows = [...document.querySelectorAll('.mod-card.viewing')] // a mod in several loadout sections has several
    const row = rows.find(r => r.contains(document.activeElement)) ?? rows[0]
    if (row) {
      if (!row.contains(document.activeElement)) row.querySelector<HTMLElement>('.mod-name-button')?.focus()
      cue('open')
    }
    return
  }

  switch (key) {
    case '/': {
      e.preventDefault()
      const search = document.querySelector<HTMLInputElement>('.main-search-input')
      if (search) { search.focus(); cue('select') }
      break
    }
    case '1': case '2': case '3':
      // the Library's own tabs: the Loadouts screen stays in the page once opened, and its All / On / Off tabs come first
      click(`[data-tour="mod-state"] .mod-state-filter button:nth-child(${key})`)
      break
    case ' ': {
      // A focused control keeps its own Space; the mod name button is the usual focus after a click
      const focused = document.activeElement as HTMLElement | null
      if (focused && focused !== document.body && !focused.classList.contains('mod-name-button')) return
      click('.mod-card.viewing .repakx-switch-control')
      break
    }
    case 'c':
      if (e.shiftKey) { e.preventDefault(); togglePref('conflicts', 'Conflict warnings') }
      else click('.btn-check-conflicts')
      break
    case 'g':
      e.preventDefault()
      togglePref('library-sections', 'Group by loadout')
      break
    case 'p':
      e.preventDefault()
      togglePref('priority', 'Load priority counter')
      break
    case 'i':
      e.preventDefault()
      togglePref('loadout-tag', 'In loadout tag')
      break
    case 'b':
      e.preventDefault()
      togglePref('broken', 'Broken and May crash warnings')
      break
    case 'e':
      e.preventDefault()
      togglePref('encrypted', 'Encrypted tag')
      break
    case 'v': {
      const buttons = VIEWS.map(t => document.querySelector<HTMLElement>(`[title="${t}"]`))
      const current = buttons.findIndex(b => b?.classList.contains('active'))
      e.preventDefault()
      buttons[(current + 1) % VIEWS.length]?.click()
      break
    }
    case 'x':
      click('.filter-panel .fp-clear') // never the KO Editor's Reset all, which shares the class
      break
    case 't':
      e.preventDefault()
      toggleTags()
      cue('toggle')
      break
  }
})
