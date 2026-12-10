// repakxtra: settings from the old key prefix are copied once to their new names, where nothing is saved yet; old entries stay
const OWN = /^(?!repakxtra\.)[a-z]+\.(loadouts|groups|view|loadoutsHeight|loadoutGroupBy|setup\.autoCheck|setup\.galactaFolder|uiScale|hideTags|sound|motion|show\.[\w-]+)$/

/** [new key, old key, value] for the old-prefix keys whose repakxtra.* name is not saved yet. Pure. */
export const carryOver = (saved: Record<string, string>) =>
  Object.entries(saved).flatMap(([k, v]) => {
    const name = k.match(OWN)?.[1]
    return name && !(`repakxtra.${name}` in saved) ? [[`repakxtra.${name}`, k, v] as const] : []
  })

/** New key -> old key, for an entry that could not be carried over at all: read from the old one. */
const fallback = new Map<string, string>()

/** when the store is too full for a second copy, the entry moves: the old copy's room makes space, else it is read from the old key */
export function carryOverInto(store: Pick<Storage, 'getItem' | 'setItem' | 'removeItem'>, entries: ReturnType<typeof carryOver>, missing = fallback) {
  for (const [k, old, v] of entries) {
    try {
      store.setItem(k, v)
    } catch {
      try {
        store.removeItem(old)
        store.setItem(k, v)
      } catch (e) {
        try { if (store.getItem(old) === null) store.setItem(old, v) } catch { /* it still fit a moment ago */ }
        missing.set(k, old)
        console.warn(`Could not carry over ${old}:`, e)
      }
    }
  }
}

try {
  carryOverInto(localStorage, carryOver({ ...localStorage }))
} catch (e) {
  console.warn('Settings were not carried over:', e)
}

/** a new user's first run: nothing saved under any key before this start; read before any module writes a key */
export const isFirstRun = (keys: string[], carriedOver: boolean) => !carriedOver && !keys.some(k => k.startsWith('repakxtra.'))
export const firstRun = (() => { try { return isFirstRun(Object.keys(localStorage), fallback.size > 0) } catch { return false } })()

/** localStorage.getItem for a repakxtra.* key; an entry that could not be carried over is read from its old name. */
export const savedItem = (key: string) => localStorage.getItem(key) ?? (fallback.has(key) ? localStorage.getItem(fallback.get(key)!) : null)

if (import.meta.env.DEV) {
  const out = carryOver({ 'old.loadouts': '[1]', 'old.show.tags': '0', 'old.view': 'home', 'repakxtra.view': 'library',
    'mock.kit': '1', hasSeenOnboarding: 'true' })
  console.assert(JSON.stringify(out) === JSON.stringify([['repakxtra.loadouts', 'old.loadouts', '[1]'], ['repakxtra.show.tags', 'old.show.tags', '0']]),
    `carryOver copies only unsaved old keys: ${JSON.stringify(out)}`)
  console.assert(isFirstRun([], false) && isFirstRun(['hasSeenOnboarding', 'lastSeenVersion'], false), 'isFirstRun: nothing of ours saved (Repak X keys are not ours)')
  console.assert(!isFirstRun(['repakxtra.hotkeysPinned'], false) && !isFirstRun([], true), 'isFirstRun: any saved setting, or one that could not be carried over, is an existing user')
  // A store with room for 2 entries: the first copy fits, the second moves, the third fails and keeps its old entry
  const fake = (room: number) => {
    const m = new Map<string, string>()
    return { m, getItem: (k: string) => m.get(k) ?? null, removeItem: (k: string) => void m.delete(k),
      setItem: (k: string, v: string) => { if (!m.has(k) && m.size >= room) throw new Error('full'); m.set(k, v) } }
  }
  const s = fake(3)
  s.m.set('old.view', 'library'); s.m.set('old.groups', '["A"]')
  const missing = new Map<string, string>()
  carryOverInto(s, [['repakxtra.view', 'old.view', 'library'], ['repakxtra.groups', 'old.groups', '["A"]']], missing)
  console.assert(s.m.get('repakxtra.view') === 'library' && s.m.get('old.view') === 'library', 'carryOverInto copies when it fits')
  console.assert(s.m.get('repakxtra.groups') === '["A"]' && !s.m.has('old.groups'), 'carryOverInto moves when full')
  const t = fake(1)
  t.m.set('old.loadouts', '[1]')
  carryOverInto({ ...t, setItem: (k, v) => { if (k.startsWith('repakxtra.')) throw new Error('full'); t.setItem(k, v) } }, [['repakxtra.loadouts', 'old.loadouts', '[1]']], missing)
  console.assert(t.m.get('old.loadouts') === '[1]' && missing.get('repakxtra.loadouts') === 'old.loadouts', 'carryOverInto keeps the old entry and reads it')
}
