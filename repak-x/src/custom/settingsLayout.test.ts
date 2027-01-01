import prefs from './uiPrefs.tsx?raw'
import theme from './theme.css?raw'
import vfx from './vfx/vfx.css?raw'

// Inline shortcut hints share their label's font. A real keycap keeps the global kbd style.
console.assert(!/<kbd\b/i.test(prefs), 'Settings shortcut hints are plain text')
console.assert(!/\.setting-shortcut\b[^{]*\{[^}]*\b(?:font-mono|monospace)\b/.test(theme), 'Settings shortcut hints use the label font')
// One spacing system for every Settings page: the gaps sit on the section, the group, and the row, never on one kind of row.
console.assert(/\.settings-content \.setting-group \{ gap: 16px !important; \}/.test(theme) && /\.settings-content \.setting-item > \.setting-subtext \{ margin-top: 2px !important; \}/.test(theme), 'Settings rows share one gap, and a description sits 2px under its name')
console.assert(!/\.setting-item:last-child|\.repakx-checkbox \+ \.setting-subtext/.test(theme), 'No Settings row has spacing of its own')
console.assert([...theme.matchAll(/\+ \.setting-section[^{]*\{([^}]*)\}/g)].every(m => !/padding-top/.test(m[1] ?? '') || /padding-top: 24px/.test(m[1] ?? '')), 'Every Settings divider has the same space under it')

// A toast's button never breaks inside a word: neither it nor its column gets narrower than the longest one.
const rule = (name: string) => theme.match(new RegExp(`^\\.${name} \\{([^}]*)\\}`, 'm'))?.[1] ?? ''
console.assert(['toast-end-content', 'toast-action-btn'].every(name => /min-width: min-content/.test(rule(name))), 'A toast button keeps its longest word whole')
console.assert(!/overflow-wrap: anywhere/.test(rule('toast-action-btn')), 'A toast button wraps between words')

// A running toast shimmers in one place: its second line, or its title when that is all it says.
const shimmers = [...theme.matchAll(/([^{}]*)\{[^}]*animation: t-shimmer\b/g)].flatMap(m => (m[1] ?? '').split(','))
console.assert(shimmers.some(s => s.includes('.toast-description')), 'The second line of a running toast shimmers')
console.assert(shimmers.every(s => !s.includes('.toast-title') || s.trim().endsWith('.toast-title:last-child')), 'A running toast title stays still over its second line')

console.assert(/font-weight: 500/.test(rule('toast-title')) && /font-weight: 400/.test(rule('toast-title:last-child')), 'Only a toast title over a second line is heavier')

// The tab button's gap already spaces the count from its name.
console.assert(/margin-left: 0;/.test(rule('hdr-count')) && !/\.view-tabs \.hdr-count[^{]*\{[^}]*margin/.test(theme), 'The Mod Updater count adds no space of its own')
// The Mod Updater count is the yellow of the banner it counts for.
const yellow = (css: string, from: string) => css.slice(css.indexOf(from)).match(/#[0-9a-f]{6}/)?.[0]
console.assert(yellow(theme, '\n.hdr-count.is-amber {') === yellow(vfx, '\n.vfx-notice {'), 'The Mod Updater count matches its banner')
