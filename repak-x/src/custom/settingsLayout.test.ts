import prefs from './uiPrefs.tsx?raw'
import theme from './theme.css?raw'
import vfx from './vfx/vfx.css?raw'

// Inline shortcut hints share their label's font. A real keycap keeps the global kbd style.
console.assert(!/<kbd\b/i.test(prefs), 'Settings shortcut hints are plain text')
console.assert(!/\.setting-shortcut\b[^{]*\{[^}]*\b(?:font-mono|monospace)\b/.test(theme), 'Settings shortcut hints use the label font')
console.assert(/\.repakx-checkbox \+ \.setting-subtext\s*\{[^}]*margin-top: -6px/.test(theme), 'Checkbox descriptions line up with other Settings rows')
console.assert(/\.setting-item:last-child > \.repakx-checkbox \+ \.setting-subtext\s*\{[^}]*padding-bottom: 3px/.test(theme), 'The last checkbox leaves the standard gap before the next section')

// A toast's button never breaks inside a word: neither it nor its column gets narrower than the longest one.
const rule = (name: string) => theme.match(new RegExp(`^\\.${name} \\{([^}]*)\\}`, 'm'))?.[1] ?? ''
console.assert(['toast-end-content', 'toast-action-btn'].every(name => /min-width: min-content/.test(rule(name))), 'A toast button keeps its longest word whole')
console.assert(!/overflow-wrap: anywhere/.test(rule('toast-action-btn')), 'A toast button wraps between words')

// A running toast shimmers in one place: its second line, or its title when that is all it says.
const shimmers = [...theme.matchAll(/([^{}]*)\{[^}]*animation: t-shimmer\b/g)].flatMap(m => (m[1] ?? '').split(','))
console.assert(shimmers.some(s => s.includes('.toast-description')), 'The second line of a running toast shimmers')
console.assert(shimmers.every(s => !s.includes('.toast-title') || s.trim().endsWith('.toast-title:last-child')), 'A running toast title stays still over its second line')

// The Mod Updater count is the yellow of the banner it counts for.
const yellow = (css: string, from: string) => css.slice(css.indexOf(from)).match(/#[0-9a-f]{6}/)?.[0]
console.assert(yellow(theme, '\n.hdr-count.is-amber {') === yellow(vfx, '\n.vfx-notice {'), 'The Mod Updater count matches its banner')
