import prefs from './uiPrefs.tsx?raw'
import theme from './theme.css?raw'

// Inline shortcut hints share their label's font. A real keycap keeps the global kbd style.
console.assert(!/<kbd\b/i.test(prefs), 'Settings shortcut hints are plain text')
console.assert(!/\.setting-shortcut\b[^{]*\{[^}]*\b(?:font-mono|monospace)\b/.test(theme), 'Settings shortcut hints use the label font')
console.assert(/\.repakx-checkbox \+ \.setting-subtext\s*\{[^}]*margin-top: -6px/.test(theme), 'Checkbox descriptions line up with other Settings rows')
console.assert(/\.setting-item:last-child > \.repakx-checkbox \+ \.setting-subtext\s*\{[^}]*padding-bottom: 3px/.test(theme), 'The last checkbox leaves the standard gap before the next section')

// A toast's button never breaks inside a word: neither it nor its column gets narrower than the longest one.
const rule = (name: string) => theme.match(new RegExp(`^\\.${name} \\{([^}]*)\\}`, 'm'))?.[1] ?? ''
console.assert(['toast-end-content', 'toast-action-btn'].every(name => /min-width: min-content/.test(rule(name))), 'A toast button keeps its longest word whole')
console.assert(!/overflow-wrap: anywhere/.test(rule('toast-action-btn')), 'A toast button wraps between words')
