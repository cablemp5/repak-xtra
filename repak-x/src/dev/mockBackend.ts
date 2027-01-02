// browser preview only: answers invoke() from a snapshot of the real library, so it never runs in the app
import { lockKey } from '../custom/galactaLock'
import { flippedPath } from '../custom/loadoutIdentity'
import soundSlots from '../data/sound_slots.json'
import characters from '../data/character_data.json'
import { mockIPC, mockWindows } from '@tauri-apps/api/mocks'
import { emit } from '@tauri-apps/api/event'
import { normalizeModBaseName } from '../utils/format'
import { applyDataMode, dataMode, mountDataToggle } from './worstCase'

/** keeps the snapshot out of release bundles; the mock game's update time stays fixed for each load */
const MOCK_GAME_UPDATED = Math.floor(Date.now() / 1000) - 3600 * 5
const fixtures = import.meta.env.DEV ? import.meta.glob('./fixture.local.json', { eager: true, import: 'default' }) : {}
const data: any = Object.values(fixtures)[0] ?? {
  gamePath: '', settings: {}, tags: [], characterData: [], mods: [], folders: [], details: {},
}

// 'mock.fresh' = '1' is a fresh PC with no game folder, bypass, Galacta or mods; 'mock.noPreviews' = '1' removes the preview kit
const fresh = localStorage.getItem('mock.fresh') === '1'
const held: any[] = fresh ? data.mods.splice(0) : []
applyDataMode(data) // ?data=worst|one|empty|1000 (worstCase.ts)
// localStorage 'mock.mods' = N: a library of N mods, the snapshot's repeated under numbered names (Library speed checks)
const many = dataMode === '1000' ? 1000 : Number(localStorage.getItem('mock.mods') || 0)
if (many > 0 && data.mods.length) {
  const base = data.mods.slice()
  data.mods = Array.from({ length: many }, (_, i) => {
    const m = base[i % base.length]
    if (i < base.length) return m
    const path = m.path.replace(/((_\d+_P)?\.(pak|bak_repak|pak_disabled))$/i, ` ${i}$1`)
    data.details[path] ??= data.details[m.path]
    return { ...m, path, custom_name: m.custom_name ? `${m.custom_name} ${i}` : m.custom_name }
  })
}
const freshGame = data.gamePath
const installs = () => [['steam', freshGame.replace(/[\\/]~mods$/, '')],
  ['epic', 'E:\\Epic Games\\A very long library folder name that does not fit in the row at all, not even a wide one\\MarvelRivals\\MarvelGame\\Marvel\\Content\\Paks'],
  ['loadingbay', 'F:\\Loading Bay Games\\Marvel Rivals\\MarvelGame\\Marvel\\Content\\Paks']].slice(0, Number(localStorage.getItem('mock.installs') ?? 1))
  .map(([launcher, paks]) => ({ paks, launcher, reason: launcher === 'epic' && localStorage.getItem('mock.noPick') !== '1' ? 'has your mods' : null }))
if (fresh) data.gamePath = ''
// localStorage 'mock.slow' = ms: installs take about that long and report progress like the real ones (README demos)
const slow = () => Number(localStorage.getItem('mock.slow') || 0)
const wait = (k: number) => new Promise(r => setTimeout(r, slow() * k))
const baseName = (p: string) => (p.split(/[\\/]/).pop() || p).replace(/(_\d+_P)?\.(pak|bak_repak|pak_disabled)$/i, '').toLowerCase()

// 'mock.unset' = '1': the library as it is, but neither installed yet (the README's have-mods demo)
const unset = fresh || localStorage.getItem('mock.unset') === '1'
let mockBypass = unset ? 'missing' : localStorage.getItem('mock.oldBypass') === '1' ? 'outdated' : localStorage.getItem('mock.bypassBlocked') === '1' ? 'partial' : 'installed'   // a fresh PC has neither, 'mock.oldBypass' = '1': the older release
let mockSnapshots: any[] = []
let mockGalacta: any = { installed: unset ? null : 'C:/Game/~mods', disabled: false, up_to_date: false, other_loader: localStorage.getItem('mock.otherLoader') ? 'Another mod loader' : null }
const galactaRelease = { latest: 'v1.4.1', published: '2026-10-14T14:29:44Z', url: 'https://github.com/0xSaturno/ProjectGalacta/releases/tag/v1.4.1',
  notes: "## What's new:\n\n### Mod Loader:\n- Mods that add custom VFX to abilities are no longer blocked." }
const setupBypass = () => ({ state: mockBypass, license: 'MIT License\n\nCopyright (c) 2023 ThirteenAG',
  files: [{ name: 'dsound.dll', place: 'Binaries\\Win64', size: 415232, sha256: 'bb8767f918c52a2ad055d2de9baffd2478598643b9894f09abd20d1f1ffd170c', found: mockBypass === 'installed' || mockBypass === 'partial' ? 'same' : 'missing' },
    { name: 'MarvelRivalsUTOCSignatureBypass.asi', place: 'Binaries\\Win64\\plugins', size: 45056, sha256: '39a5ec6e27f419e019402a362ad02ea37b1f8f4b3550882ab924ca775d774282', found: mockBypass === 'missing' ? 'missing' : mockBypass === 'outdated' ? 'old' : mockBypass === 'partial' ? 'blocked' : 'same' }] })
const trash = new Map<string, any>() // trash id -> the deleted mod record
const clearAtStart = new Set<string>(['browser']) // Settings > Storage sections marked to clear at the next start
// window.__mockGameRunning flips the game check live; localStorage 'mock.bypass' = 'false' turns the game-lock bypass off
const mock = window as any
mock.__mockData = data // browser checks add or change mods here, then refresh (Ctrl+Shift+R)
mock.__emit = emit // browser checks fire backend events (mod-preview-ready, ...)
mock.__calls = {} as Record<string, number>
// window.__previewDelay (ms) holds get_mod_preview and get_preview_covers answers back, for cache race checks
const later = <T,>(v: T | Promise<T>) => (mock.__previewDelay ? new Promise<T>(r => setTimeout(() => r(v), mock.__previewDelay)) : v)
// lazy loaders, so the production build drops this dev-only branch; eager imports copied every local preview PNG
const previewUrls: Record<string, () => Promise<string>> = import.meta.env.DEV
  ? import.meta.glob<string>('./previews.local/*.{png,webp,webm}', { query: '?url', import: 'default' })
  : {}
const previewCovers: Record<string, () => Promise<{ covers?: string[]; members?: string[] }>> = import.meta.env.DEV
  ? import.meta.glob<{ covers?: string[]; members?: string[] }>('./previews.local/*.json', { import: 'default' })
  : {}
// Loadout renders made in this page: what get_preview_covers reports for them (the local copies have no members)
const setCovers = new Map<string, { covers: string[]; members: string[] | null }>()
// window.__previewMock picks generate_mod_previews' answer: ok, busy, fail-set, throw or refuse; an array gives one per call
const previewMode = (): string => (Array.isArray(mock.__previewMock) ? mock.__previewMock.shift() : mock.__previewMock) ?? 'ok'

// repakxtra: the built-in mods' saved state (xtra_builtins.rs BuiltinView)
const builtins: any[] = ['skip-intro-movies', 'attack-or-defend', 'full-color-mvps', 'stretched-hud', 'stretched-view'].map(id => ({ id, on: false, current: false, active: false,
  path: `C:/Mock/Paks/~mods/.repakxtra-builtin/repakxtra-${id}_9999999_P.pak`, size: 150000,
  ...JSON.parse(localStorage.getItem('mock.builtins') ?? '{}')[id] })) // their first state: {"attack-or-defend":{"on":true}}
const buildMs = () => Number(localStorage.getItem('mock.buildMs') ?? 2500)

if (import.meta.env.DEV && !('__TAURI_INTERNALS__' in window)) {
  mockWindows('main')
  // picture files (list_preview_files, get_hero_cache_dir) are Vite paths here: served as they are, not by the asset protocol
  mock.__TAURI_INTERNALS__.convertFileSrc = (p: string) => p.replace(/\\/g, '/').split('/').map(encodeURIComponent).join('/')
  mountDataToggle()
  mock.__mockRelease = localStorage.getItem('mock.release') === '1' // custom/AppFiles.tsx
  mockIPC((cmd, args: any) => {
    mock.__calls[cmd] = (mock.__calls[cmd] ?? 0) + 1
    switch (cmd) {
      case 'get_pak_files': return data.mods.map((m: any) => ({ ...m })) // fresh objects, like the real backend
      case 'get_folders': return data.folders
      case 'get_app_settings':
        return localStorage.getItem('mock.bypass') === 'false' ? { ...data.settings, bypassGameRunningLock: false } : data.settings
      // localStorage 'mock.saveFails' = '1': no settings save works
      case 'save_app_settings': if (localStorage.getItem('mock.saveFails') === '1') throw 'Access is denied. (os error 5)'; Object.assign(data.settings, args?.settings); return null // the first-launch flow's Discord switch
      case 'stretch_modes': return [[[1728, 1080], [1440, 1080], [1280, 960]]]
      case 'cancel_stretch': return null
      case 'discord_connect': case 'discord_disconnect': case 'discord_set_status': case 'discord_set_theme': case 'launch_game': return null
      case 'get_game_path': return new Promise(r => setTimeout(() => r(data.gamePath), 300)) // async like the real one: first-run setup must wait for it
      case 'get_all_tags': return data.tags
      case 'delete_tags_from_all_mods': {
        const tags: string[] = args?.tags ?? []
        const deleted = tags.map(tag => ({ tag, keys: data.mods.filter((m: any) => m.custom_tags?.includes(tag)).map((m: any) => m.path), names: [] }))
        data.tags = data.tags.filter((t: string) => !tags.includes(t))
        data.mods.forEach((m: any) => { m.custom_tags = (m.custom_tags ?? []).filter((t: string) => !tags.includes(t)) })
        return deleted
      }
      case 'restore_deleted_tags':
        for (const d of args?.deleted ?? []) {
          data.tags = [...data.tags, d.tag].sort()
          data.mods.forEach((m: any) => { if (d.keys.includes(m.path)) m.custom_tags = [...(m.custom_tags ?? []), d.tag].sort() })
        }
        return null
      case 'add_tag_to_catalog': if (!data.tags.includes(args?.tag)) data.tags = [...data.tags, args?.tag].sort(); return null
      case 'change_mod_tags':
        for (const [path, tags] of args?.changes ?? []) {
          const mod = data.mods.find((m: any) => m.path === path)
          if (args?.add) data.tags = [...new Set([...data.tags, ...tags])].sort()
          if (mod) mod.custom_tags = args?.add ? [...new Set([...(mod.custom_tags ?? []), ...tags])].sort() : (mod.custom_tags ?? []).filter((t: string) => !tags.includes(t))
        }
        return null
      case 'add_custom_tag': {
        const mod = data.mods.find((m: any) => m.path === args?.modPath)
        if (mod && !(mod.custom_tags ?? []).includes(args?.tag)) mod.custom_tags = [...(mod.custom_tags ?? []), args?.tag]
        return null
      }
      case 'get_character_data': return data.characterData
      // repakxtra: built-in mods (xtra_builtins.rs): a build takes a few seconds, like the real one's 10 to 25
      case 'xtra_builtins_list': return structuredClone(builtins)
      case 'xtra_builtins_notice': return null
      case 'xtra_builtins_refresh': return new Promise(r => setTimeout(r, buildMs())).then(() => {
        builtins.filter(b => b.on && !b.current && !b.gaveUp).forEach(b => Object.assign(b, { current: true, active: true, builtAt: Math.floor(Date.now() / 1000) }))
        return structuredClone(builtins)
      })
      case 'xtra_builtins_set': {
        const b = builtins.find(x => x.id === args?.id)!
        if (args?.on !== undefined) b.on = args.on
        if (!b.on) { b.current = b.active = false; return structuredClone(builtins) }
        return new Promise(r => setTimeout(r, buildMs())).then(() => {
          Object.assign(b, { current: true, active: true, builtAt: Math.floor(Date.now() / 1000), error: undefined, summary: '12 startup logo videos turned off' })
          return structuredClone(builtins)
        })
      }
      case 'unreadable_mods': { // window.__unreadable or localStorage mock.unreadable = part of a path (the guard skipped it)
        const part = mock.__unreadable ?? localStorage.getItem('mock.unreadable')
        return part ? data.mods.filter((m: any) => m.path.includes(part)).map((m: any) => m.path) : []
      }
      case 'get_mod_details': return data.details[args?.modPath] ?? null
      case 'get_cached_mod_details': { // localStorage 'mock.slowDetails' = ms: the next read takes that long (the Library's loading states)
        const found = Object.fromEntries((args?.modPaths ?? []).filter((p: string) => data.details[p]).map((p: string) => [p, data.details[p]]))
        const ms = Number(localStorage.getItem('mock.slowDetails') || 0)
        localStorage.removeItem('mock.slowDetails')
        return ms ? new Promise(r => setTimeout(() => r(found), ms)) : found
      }
      case 'plugin:webview|set_webview_zoom': // the browser has no webview zoom; CSS zoom stands in
        document.documentElement.style.zoom = String(args?.value ?? 1)
        return null
      // Setup panel: fake bypass files and a fake Galacta release (no game folder, no network)
      case 'setup_bypass_status': return setupBypass()
      // localStorage mock.zipMove = waiting, downloading, ready, failed or complete: the ZIP copy's move screen (xtra_zip_move.rs)
      case 'xtra_zip_move_status': { const phase = localStorage.getItem('mock.zipMove'); return phase ? { phase, restartAt: phase === 'ready' ? Date.now() + 5000 : null } : null }
      case 'xtra_zip_move_dismiss': localStorage.removeItem('mock.zipMove'); return null
      case 'xtra_zip_move_restart': return null
      // localStorage mock.update = '1': the start-up check finds v9.9.9 and its download takes about 4 seconds
      case 'check_for_updates': return localStorage.getItem('mock.update') === '1' ? { latest: '9.9.9', current: '1.2.1', url: '', asset_url: 'mock://update.zip', asset_name: 'update.zip' } : null
      case 'download_update': return (async () => {
        for (let i = 1; i <= 20; i++) { await new Promise(r => setTimeout(r, 200)); void emit('update_download_progress', { id: args?.id, percentage: i * 5, status: 'downloading' }) }
        return 'C:\\mock\\update.zip'
      })()
      case 'snapshot_list': return mockSnapshots
      case 'xtra_storage_sections': return [['caches', 3.5e7], ['preview-work', 6.1e8], ['vfx', 1.9e9], ['browser', 1.2e8], ['previews', 1.4e9], ['kit', 2.7e8], ['trash', 5.2e8], ['snapshots', 2.6e9], ['encryption', 4e7], ['plugins', 0]].map(([id, bytes]) => ({ id, bytes, pending: clearAtStart.has(id as string) }))
      case 'xtra_storage_clear': return wait(0.6).then(() => 1e9)
      case 'xtra_storage_clear_at_start': (args?.ids as string[]).forEach(id => clearAtStart.add(id)); return (args?.ids as string[]).includes('vfx') ? 1.9e9 : 1.2e8
      case 'xtra_why_mod': return wait(0.3).then(() => /\.bak_repak$/i.test(args?.modPath ?? '') ? [{ level: 'problem', title: 'It is switched off', detail: 'The game loads it from the next launch once it is on.', action: 'turn_on' }] : [])
      // the second Why pass and Check Conflicts' hidden mods: set mock.whyOverrides / mock.hidden in localStorage to show them
      case 'xtra_why_overrides': return wait(1.2).then(() => JSON.parse(localStorage.getItem('mock.whyOverrides') || '[]'))
      case 'xtra_load_order': return wait(0.6).then(() => { const get = (k: string, d: string) => JSON.parse(localStorage.getItem(k) || d); return { hidden: get('mock.hidden', '[]'), tied: get('mock.tied', '[]'), unsure: get('mock.unsure', '[]'), unread: get('mock.unread', '[]') } })
      // 'mock.safety' = {"risks": Risk[], "unread": string[], "plugins": Plugin[]} shows Setup's Ban risk findings
      case 'xtra_safety_plugins': return [...(JSON.parse(localStorage.getItem('mock.safety') || '{}').plugins ?? []), { name: 'dsound.dll', place: '', kind: 'bundled' }, { name: 'MarvelRivalsUTOCSignatureBypass.asi', place: 'plugins', kind: 'bundled' }]
      case 'xtra_safety_mods': return { risks: [], unread: [], ...JSON.parse(localStorage.getItem('mock.safety') || '{}') } // the mock's file lists are guessed: no risk badges
      case 'snapshot_estimate': return [data.mods.length * 3, data.mods.length * 3 * 4e7]
      case 'snapshot_create': return wait(1).then(() => { const s = { id: String(Math.floor(Date.now() / 1000)), created: Math.floor(Date.now() / 1000), files: data.mods.length * 3, bytes: data.mods.length * 3 * 4e7 }; mockSnapshots = [s, ...mockSnapshots].slice(0, 3); return s })
      case 'snapshot_import': return wait(0.8).then(() => { const s = { id: String(Math.floor(Date.now() / 1000)), created: Math.floor(Date.now() / 1000), files: 9, bytes: 3.6e8 }; mockSnapshots = [s, ...mockSnapshots]; return s })
      case 'snapshot_restore': return wait(0.6).then(() => ({ mods: 0, setup: 0 }))
      case 'snapshot_restore_app': return null
      case 'snapshot_delete': mockSnapshots = mockSnapshots.filter((s: any) => s.id !== args?.id); return null
      case 'snapshot_missing': return null
      case 'setup_bypass': return wait(0.6).then(() => {
        // 'mock.bypassBlocked' = '1': an antivirus takes the .asi again right after Repair writes it
        if (mockBypass === 'partial') throw 'MarvelRivalsUTOCSignatureBypass.asi was removed or blocked right after it was written. An antivirus most likely blocked it.'
        mockBypass = ({ install: 'installed', update: 'installed', enable: 'installed', disable: 'disabled', remove: 'missing' } as any)[args?.action] ?? mockBypass
        return setupBypass()
      })
      case 'setup_galacta_status': mockGalacta.file = mockGalacta.installed && `${mockGalacta.installed}/!ProjectGalacta_9999999_P.${mockGalacta.disabled ? 'bak_repak' : 'pak'}`
        return args?.online ? { ...mockGalacta, ...galactaRelease } : { ...mockGalacta, up_to_date: null } // offline: no release info, like the backend
      case 'setup_galacta_install': return wait(1.4).then(() => {
        mockGalacta = { installed: 'C:/Game/~mods', disabled: false, up_to_date: true }
        return { ...mockGalacta, ...galactaRelease }
      })
      case 'get_hero_image_ids': return data.heroIds ?? []
      case 'get_hero_cache_dir': return '/src/dev/heroes.local' // served by Vite (convertFileSrc below)
      // the real one lists %APPDATA%\repakxtra\previews; a loadout render made in this page shows a local copy ('mock.setImage')
      case 'list_preview_files': {
        const files: Record<string, [string, number]> = {}
        for (const f of Object.keys(previewUrls)) files[f.replace(/^.*\//, '').replace(/\.(png|webp|webm)$/, '')] = [f.replace(/^.*\//, ''), 0]
        const made = `${localStorage.getItem('mock.setImage') ?? ''}.png`
        const first = Object.keys(previewUrls)[0]?.replace(/^.*\//, '')
        for (const k of setCovers.keys()) files[k] = [previewUrls[`./previews.local/${made}`] ? made : first, Date.now()]
        const keys = Object.keys(files).filter(k => k.startsWith('loadout-') && !/[.@]/.test(k))
        return later(Promise.all(keys.map(async k => [k, setCovers.get(k) ?? await previewCovers[`./previews.local/${k}.json`]?.()
          .then(c => ({ covers: c?.covers ?? [], members: c?.members ?? null })) ?? { covers: [], members: null }] as const))
          .then(covers => ({ dir: '/src/dev/previews.local', files, covers: Object.fromEntries(covers) })))
      }
      case 'list_mod_previews': // copies of %APPDATA%\repakxtra\previews in src/dev/previews.local
        return Object.keys(previewUrls).map(f => f.replace(/^.*\/|\.(png|webp|webm)$/g, ''))

      case 'generate_mod_previews': { // pretend run: each job reports back as already rendered
        const mode = previewMode()
        if (mode === 'throw') throw 'Preview generator not found at C:/Fake/tools/previews/mod_previews.py'
        if (mode === 'refuse') return false
        const keys: string[] = (args?.jobs ?? []).map(([, key]: [string, string]) => key)
        const set: string | null = args?.set ?? null
        let t = 0
        const at = (f: () => void) => setTimeout(f, (t += mock.__previewStep ?? 600))
        if (mode === 'busy') {
          at(() => emit('mod-previews-busy'))
          at(() => emit('mod-previews-done', false))
          return true
        }
        let alone = keys
        if (set && mode === 'fail-set') at(() => emit('mod-preview-failed', set))
        else if (set) { // the first mod renders in the loadout's image, the rest alone
          alone = keys.slice(1)
          at(() => {
            setCovers.set(set, { covers: keys.slice(0, 1), members: [...keys].sort() })
            emit('mod-preview-ready', set)
            emit('mod-preview-in', keys[0])
          })
        }
        alone.forEach(k => at(() => emit('mod-preview-ready', k)))
        at(() => emit('mod-previews-done', true))
        return true
      }
      case 'cancel_mod_previews': return null
      // a kit counts as installed unless 'mock.noPreviews' = '1'; 'mock.kit' and 'mock.kitLatest' override the kit and GitHub's newest
      case 'previews_available': return localStorage.getItem('mock.noPreviews') !== '1'
      case 'preview_kit_status': {
        const version = localStorage.getItem('mock.kit') ?? (localStorage.getItem('mock.noPreviews') === '1' ? null : '4')
        return { version, source: version ? localStorage.getItem('mock.kitSource') || 'file' : null, blender: fresh && !version ? null : 'C:\\Program Files\\Blender Foundation\\Blender 5.2\\blender.exe' }
      }
      case 'preview_kit_latest': return localStorage.getItem('mock.kitLatest') === 'none' ? null
        : { version: localStorage.getItem('mock.kitLatest') || '4', published: '2026-10-15T12:00:00Z', notes: '## Kit v4\n- Previews for each hero form', url: 'https://github.com/cablemp5/repak-xtra/releases', asset: '', size: 113000000 }
      case 'preview_kit_install': return (async () => {
        const v = localStorage.getItem('mock.kitLatest') || '4', total = 116957394
        for (let i = 1; slow() && i <= 20; i++) { emit('preview-kit-progress', { stage: 'download', done: (total * i) / 20, total }); await wait(0.1) }
        if (slow()) { emit('preview-kit-progress', { stage: 'unpack', done: 0, total: 0 }); await wait(0.8) }
        localStorage.setItem('mock.kit', v); localStorage.setItem('mock.kitSource', args?.file ? 'file' : 'github'); localStorage.removeItem('mock.noPreviews')
        return v
      })()
      // The confirm before a kit from a file: localStorage 'mock.kitMatch' = 'no' (another file) or 'offline' (GitHub not asked)
      case 'preview_kit_check_file': { const m = localStorage.getItem('mock.kitMatch'); return { size: 116985301, published: m === 'offline' || m === 'unsigned' ? null : '13', matches: m === 'offline' || m === 'unsigned' ? null : m !== 'no', refused: m === 'unsigned' } }
      case 'preview_kit_remove': localStorage.setItem('mock.noPreviews', '1'); localStorage.removeItem('mock.kit'); return null
      case 'preview_kit_set_blender': return args?.path ?? null
      // localStorage 'mock.shortcut' is '1' once made, 'taken' for a same-named link that opens something else
      case 'shortcut_status': { const m = localStorage.getItem('mock.shortcut'); return { state: m === '1' ? 'here' : m === 'taken' ? 'taken' : 'none', name: 'repakxtra' } }
      case 'shortcut_create':
        if (localStorage.getItem('mock.shortcut') === 'taken') throw 'A desktop shortcut named repakxtra already exists and was left as it is. Remove it to make a new one.'
        localStorage.setItem('mock.shortcut', '1'); return null
      case 'plugin:window|is_maximized': return false   // polled every second: answered, so the console stays readable
      case 'get_ui_log_backlog': return []
      case 'preview_kit_install_blender': return (async () => {
        for (const text of ['Found Blender [BlenderFoundation.Blender] Version 5.2.0', 'Downloading https://download.blender.org/release/Blender5.2/blender-5.2.0-windows-x64.msi', 'Successfully installed'])
          if (slow()) { emit('preview-kit-progress', { stage: 'blender', done: 0, total: 0, text }); await wait(0.7) }
        return 'C:\\Program Files\\Blender Foundation\\Blender 5.2\\blender.exe'
      })()
      case 'set_game_path': if (fresh) data.gamePath = String(args?.path ?? ''); return String(args?.path ?? '')
      // 'mock.noGame' finds nothing, 'mock.foundGame' finds another install, 'mock.installs' = 2 or 3 makes several installs
      case 'xtra_game_installs': return installs().map(i => ({ ...i, current: data.gamePath === `${i.paks}\\~mods` })).sort((a, b) => Number(!a.reason) - Number(!b.reason))
      case 'xtra_other_install_keys': return [data.gamePath.replace(/\\/g, '/').toLowerCase(), []]
      case 'auto_detect_game_path': {
        if (args?.paks) { data.gamePath = `${args.paks}\\~mods`; return wait(0.8).then(() => ({ path: data.gamePath, launcher: installs().find(i => i.paks === args.paks)?.launcher })) }
        if (installs().length > 1) return { path: data.gamePath, several: true }
        if (localStorage.getItem('mock.noGame') === '1') throw 'Could not auto-detect Marvel Rivals installation'
        const other = localStorage.getItem('mock.foundGame')
        if (other && data.gamePath && !args?.replace) return { path: data.gamePath, found: other }
        if (other) { data.gamePath = other; return { path: other } }
        if (fresh) data.gamePath = freshGame; return { path: freshGame }
      }
      case 'previews_doctor': return localStorage.getItem('mock.doctor') === 'fail'
        ? { ok: false, problems: ["The game's Paks folder was not found (REPAKXTRA_PAKS is not set)."] } : { ok: true, problems: [] }
      // Capture: the game counts as open while window.__mockGameRunning is set; captures fail (no game to picture)
      case 'capture_game_status': return { running: Boolean(mock.__mockGameRunning), width: 2560, height: 1440 }
      case 'capture_game_now':
      case 'capture_game_hotkey': throw 'The browser preview has no game window to capture.'
      case 'capture_game_cancel': return null
      case 'get_preview_covers':
        return later(setCovers.get(args?.key) ?? previewCovers[`./previews.local/${args?.key}.json`]?.()
          .then(c => ({ covers: c?.covers ?? [], members: c?.members ?? null })) ?? { covers: [], members: null })
      case 'get_hero_image':
        return fetch(`/src/dev/heroes.local/${args?.id}.png`).then(r => r.arrayBuffer()).then(b => new Uint8Array(b))
      case 'get_app_version': return __APP_VERSION__
      case 'get_last_seen_version': return __APP_VERSION__
      case 'get_sig_bypasser_status': return 'installed'
      case 'check_game_running': return Boolean(mock.__mockGameRunning)
      // Galacta Mode (xtra_lock.rs): window.__mockLoaded = parts of paths the game has loaded ([] unloaded), unset: every mod is locked
      case 'xtra_lock_status': return !mock.__mockGameRunning ? { mode: 'open', keys: [], toggleKey: 'F7' }
        : !mock.__mockLoaded ? { mode: 'all', keys: [], toggleKey: 'F7' }
        : { mode: 'loaded', toggleKey: mock.__mockToggleKey ?? 'F7', keys: data.mods.map((m: any) => m.path).filter((p: string) => mock.__mockLoaded.some((x: string) => p.includes(x))).map(lockKey) }
      case 'setup_needs_galacta': return Boolean(mock.__mockNeedsGalacta)
      // Galacta Converter sample mods: one ships its own skin card, one changes several skins so no card is made from the game's
      case 'xtra_galacta_list': return [
        ['Gothic Hela', 'Hela', false, true, true], ['Classic Spider-Man Suit', 'Spider-Man', true, true, true],
        ['Luna Snow Idol Recolor', 'Luna Snow', false, false, false], ['Psylocke Kunoichi Hood and Mask Retexture with Long Cape', 'Psylocke', false, false, true],
      ].map(([name, hero, ownCard, enabled, oneSkin], i) => ({ path: `C:\\Game\\~mods\\${name}_9999999_P.pak`, owner: `GMock${i}`, name, enabled, hero,
        modified: MOCK_GAME_UPDATED - i * 60, kind: 'mesh', made: false, ownCard, oneSkin }))
      case 'xtra_galacta_portraits_get': return mock.__galactaPortraits ?? null
      case 'xtra_galacta_portraits_set': mock.__galactaPortraits = args?.prefs; return null
      case 'xtra_toggle_mods': { // whole or not at all, as xtra_toggle.rs
        const paths = args?.modPaths as string[]
        const held = paths.filter(p => mock.__mockGameRunning && mock.__mockLoaded?.some((x: string) => p.includes(x)))
        if (held.length) throw `[loaded] The game has ${held[0].split(/[\\/]/).pop()}${held.length > 1 ? ` and ${held.length - 1} more` : ''} loaded. Press F7 in the game to unload its mods, or close the game. Nothing was changed.`
        if (mock.__repakXOpen) throw 'Repak X is open too. Close it to change mods in repakxtra: both apps change the same files.'
        return paths.flatMap(p => {
          if (mock.__toggleFail && p.includes(mock.__toggleFail)) return [{ path: p, error: 'The file is in use' }]
          const mod = data.mods.find((m: any) => m.path === p)
          if (mod) mod.enabled = !mod.enabled
          return mod ? [] : [{ path: p, error: 'Mod file does not exist' }]
        })
      }
      case 'delete_mod': {
        if (mock.__mockGameRunning && /ProjectGalacta/.test(args?.path)) throw '[game_running] Marvel Rivals is running. Close it first.'
        if (/ProjectGalacta/.test(args?.path)) { mockGalacta.installed = null; return null }
        if (trash.has(args?.trashId)) throw `Trash id ${args?.trashId} is already used`
        const i = data.mods.findIndex((m: any) => m.path === args?.path)
        if (i >= 0) trash.set(args?.trashId, data.mods.splice(i, 1)[0])
        return null
      }
      // Recently deleted: what delete_mod put in the trash, newest first
      case 'list_trashed_mods': return [...trash.entries()].reverse().map(([id, m]) => ({ id, paths: [m.path], size: m.file_size ?? 1048576,
        deleted: Math.floor(Date.now() / 1000) - 120, expires: Math.floor(Date.now() / 1000) + 7 * 86400 - 120 }))
      case 'empty_trashed_mods': { let n = 0; for (const id of args?.ids ?? []) if (trash.delete(id)) n++; return n }
      case 'restore_trashed_mods': {
        let restored = 0
        const failed: string[] = []
        for (const id of args?.ids ?? []) {
          const mod = trash.get(id)
          if (!mod) failed.push(`trash ${id}: not found`)
          else if (data.mods.some((m: any) => m.path === mod.path)) failed.push(`${mod.path} already exists, left the trashed copy alone`)
          else { data.mods.push(mod); trash.delete(id); restored++ }
        }
        if (restored) setTimeout(() => emit('mods_dir_changed', null), 200) // the real app's folder watcher sees them come back
        if (failed.length) throw `Restored ${restored} file${restored === 1 ? '' : 's'}. What went wrong: ${failed.join('. ')}.`
        return restored
      }
      // localStorage 'mock.crash' = '1' shows two crashes; 'worst' adds long names and errors; 'live' makes the newest happen now
      case 'xtra_recent_crashes': return localStorage.getItem('mock.crash') ? [
        { id: 'UECC-Windows-MOCK2_0000', time: Math.floor(Date.now() / 1000) - (localStorage.getItem('mock.crash') === 'live' ? 0 : 600), crash_type: 'Access Violation', asset_path: null },
        { id: 'UECC-Windows-MOCK1_0000', time: Math.floor(Date.now() / 1000) - 3600, crash_type: 'Assertion failed', asset_path: '/Game/Marvel/Characters/1026/1026001/Meshes/SK_1026_1026001' },
        { id: 'UECC-Windows-NOLOG_0000', time: Math.floor(Date.now() / 1000) - 7200, crash_type: 'Access Violation', asset_path: null },
      ] : []
      // What changed? mock data: MOCK2 has a full recorded span, MOCK1 none, NOLOG is covered and empty
      case 'xtra_activity_record': return null
      case 'xtra_crash_timeline': {
        const now = Math.floor(Date.now() / 1000), worst = localStorage.getItem('mock.crash') === 'worst'
        if (args?.id === 'UECC-Windows-MOCK1_0000') return { crash: now - 3600, from: null, started: now - 3900, coverage: 'none', events: [] }
        if (args?.id === 'UECC-Windows-NOLOG_0000') return { crash: now - 7200, from: now - 90000, started: now - 7500, coverage: 'full', events: [] }
        const ev = (ago: number, kind: string, ok: string[], failed: string[] = [], detail = '') => ({ t: now - ago, kind, ok, failed, detail })
        const long = worst ? 'An Extremely Long Mod Name That Someone Typed Without Thinking About Rows_v12 Purple Black Panther Recolor' : 'Purple VFX'
        return { crash: now - 600, from: now - 86400, started: now - 1500, coverage: 'full', events: [
          ev(80000, 'game_update', [], [], '3962284'), ev(70000, 'app_update', [], [], '1.0.3'),
          ev(5000, 'install', [long]), ev(4000, 'install', ['Cool Skin', 'Blue Trails', 'Hero Icons'], ['Broken Pack', 'Old Mesh']),
          ev(3000, 'enable', ['A']), ev(2990, 'enable', ['B']), ev(2980, 'enable', ['C']),
          ev(2500, 'disable', ['X']), ev(2499, 'enable', ['Y']), ev(2495, 'loadout', ['X', 'Y'], [], 'Panther looks on'),
          ev(2000, 'update', ['Yellow Colored VFX'], [], 'partial'), ev(1900, 'update_failed', [], ['Catboy Panther VFX']),
          ev(1700, 'delete', ['Old Hat']), ...(worst ? Array.from({ length: 12 }, (_, i) => ev(1600 - i, 'install', [`Bulk mod ${i + 1}`])) : []),
        ] }
      }
      case 'xtra_crash_log_summary': {
        if (args?.id === 'UECC-Windows-NOLOG_0000') throw localStorage.getItem('mock.crash') === 'worst' ? 'log_unreadable' : 'log_missing'
        const worst = localStorage.getItem('mock.crash') === 'worst'
        const mods = (data.mods as { path: string }[]).map(m => m.path)
        return {
          map: worst ? 'Klyntar Symbiotic Surface Convoy Escort Final Round Overtime' : 'Practice Range', hero_id: '1045', hero: worst ? 'Invisible Woman (Malice of the Long Name Skin)' : 'Namor',
          events: worst
            ? Array.from({ length: 12 }, (_, i) => ({ secs: 9.9 - i * 0.8, text: i % 3 ? 'A bot respawned' : 'Invisible Woman (Malice of the Long Name Skin) ability effect loaded for the first time', count: i % 4 ? 1 : 14 }))
            : [{ secs: 8.8, text: 'Loaded Practice Range', count: 1 }, { secs: 6.3, text: 'Double kill', count: 1 }, { secs: 5.2, text: 'A bot respawned', count: 3 }, { secs: 1.9, text: 'Triple kill', count: 1 }],
          errors: worst
            ? Array.from({ length: 6 }, (_, i) => ({ text: `[get_layer] layer_tag(<FGameplayTag "UI.Panel.Root.Popup.Chat${i}">) not found, available tags=['UI.Panel.Root.Main', 'UI.Panel.Root.Popup.Low', 'UI.Panel.Root.Popup.Side', 'UI.Panel.Root.Popup.Float'`, count: 120 - i * 19 }))
            : [{ text: 'FTeamVisual::GetEnemyParam called without CachedSubsystem, returning 0.', count: 38 }, { text: 'OverlapPlayerExit Map value error', count: 1 }],
          mounted: worst ? Array.from({ length: 60 }, (_, i) => `Sub Folder With A Long Name/an_extremely_long_mod_file_name_that_goes_on_and_on_${i}_9999999_P`) : ['Cool Skin_9999999_P', 'Sub/Io Mod_9999999_P', 'bp-hero-cooldowns_9999999_P'],
          iostore: worst ? 41 : 1, events_more: worst ? 9 : 0, errors_more: worst ? 3 : 0,
          headline: worst ? { secs: 1.9, text: 'Invisible Woman (Malice of the Long Name Skin) ability effect loaded for the first time', count: 1 } : { secs: 1.9, text: 'Triple kill', count: 1 },
          not_mounted: worst ? mods.slice(0, 5).map(p => p.replaceAll('\\', '/').toLowerCase().replace(/[.](pak|bak_repak|utoc|ucas)$/, '')) /* setupReport onKey */ : [],
        }
      }
      // NOLOG has no engine log (xtra_crash_log.rs log_status's code)
      case 'xtra_crash_log_text': if (args?.id === 'UECC-Windows-NOLOG_0000') throw 'log_missing'
        return Array.from({ length: 200 }, (_, i) => `[2026.11.21-21.0${i % 10}] LogPakFile: Display: Mounted Pak file line ${i}`).join(String.fromCharCode(10))
      // Copy setup report's Recent activity when there is no crash
      case 'xtra_recent_activity': { const now = Math.floor(Date.now() / 1000)
        return { crash: now, from: null, started: null, coverage: 'full', events: [{ t: now - 900, kind: 'install', ok: ['Purple VFX'], failed: [], detail: '' }, { t: now - 300, kind: 'disable', ok: ['Old Hat'], failed: [], detail: '' }] } }
      // localStorage 'mock.crash' = '1': the newest crash the setup report names
      case 'xtra_newest_crash': return localStorage.getItem('mock.crash') === '1'
        ? { id: 'UECC-Windows-MOCK2_0000', time: Math.floor(Date.now() / 1000) - 3600, crash_type: 'Access Violation', asset_path: '/Game/Marvel/Characters/1026/1026001/Meshes/SK_1026_1026001', seconds_since_start: 412,
            message: 'Fatal error: [File:D:/build/Engine/Source/Runtime/CoreUObject/ObjectSerializationError.cpp] ObjectSerializationError', detail: 'Serial size mismatch: Got 4096, Expected 4112',
            build_version: '3962284', engine_version: '5.3.2-3962284+++depot_marvel+S10.5_release', cpu: 'AMD Ryzen 5 5600X 6-Core Processor', gpu: 'AMD Radeon RX 6700 XT',
            gpu_driver: 'AMD Software: Adrenalin Edition 26.10.1', rhi: 'D3D12', os: 'Windows 10 (22H2) [10.0.19045.6466]', ram_gb: 16, oom: false, thread: 'FAsyncLoadingThread',
            faulting_module: 'Marvel-Win64-Shipping', faulting_class: 'game', third_party: ['dsound.dll', 'MarvelRivalsUTOCSignatureBypass.asi'],
            stack: ['Marvel-Win64-Shipping + 10c296b (game)', 'Marvel-Win64-Shipping + 10c38e4 (game)', 'Marvel-Win64-Shipping + 10c41e7 (game)', 'Marvel-Win64-Shipping + 10ca04a (game)', 'Marvel-Win64-Shipping + 10ced44 (game)'] } : null
      case 'xtra_niagara_mods': return (args?.modPaths ?? []).filter((p: string) => /vfx/i.test(p))
      case 'xtra_upstream_running': return Boolean(mock.__repakXOpen)
      case 'xtra_stage_off_files': { // like xtra_offfiles.rs: a .off set becomes one staged .pak
        const out: string[] = []
        for (const p of args?.paths ?? []) {
          const m = p.match(/^(.*[\\/])?(.+)\.(pak|utoc|ucas)\.off$/i)
          const next = m ? `C:/Temp/repakxtra-off/${m[2]}.pak` : p
          if (!out.includes(next)) out.push(next)
        }
        return out
      }
      case 'update_mod': return { new_mod_path: String(args?.oldModPath), installed: [String(args?.oldModPath)] } // the update keeps the mod's name, as with Keep name on
      // xtra_nexus.rs install_paks: the pak names each install source holds (a dropped .pak is itself)
      case 'xtra_install_paks': return (args?.paths ?? []).map((p: string) => { const m = p.match(/([^\\/]+)\.pak$/i); return m ? [m[1]] : [] })
      case 'xtra_nexus_sources': return (args?.paths ?? []).map((p: string) => { // same rule as xtra_nexus.rs
        const file = p.split(/[\\/]/).pop()!
        const m = file.match(/^(.+)[_ ](\d+)[_ ]([0-9A-Za-z.-]+)[_ ](\d{4})-(\d{2})-(\d{2})T(\d{2})-(\d{2})Z[_ ][0-9A-Za-z]+\.(zip|rar|7z)$/i)
        if (m) return { id: Number(m[2]), version: m[3].replace(/-/g, '.'), uploaded: Date.UTC(+m[4], +m[5] - 1, +m[6], +m[7], +m[8]) / 1000, paks: [m[1]] }
        const o = file.match(/^(.+?)-(\d+)-([0-9A-Za-z]+(?:-[0-9A-Za-z]+)*)-(\d{9,11})\.(zip|rar|7z)$/i)
        return o ? { id: Number(o[2]), version: o[3].replace(/-/g, '.'), uploaded: Number(o[4]), paks: [o[1]] } : null
      })
      // Crash suspects: mods whose path has window.__suspectMatch (part of a name) hold the crashed asset
      case 'xtra_crash_suspects': return (args?.modPaths ?? []).filter((p: string) => mock.__suspectMatch && p.includes(mock.__suspectMatch))
      case 'xtra_crash_holders': return (args?.assetPaths ?? []).map(() => (args?.modPaths ?? []).filter((p: string) => mock.__suspectMatch && p.includes(mock.__suspectMatch)))
      case 'xtra_mods_on_at_each': return (args?.times ?? []).map(() => null)
      // Crash tiers (xtra_crash.rs): __suspectMatch holds the asset, __suspectSkin the same skin, __suspectHero the same hero
      case 'xtra_crash_tiers': {
        const tiers: [string, string][] = [['asset', mock.__suspectMatch], ['skin', mock.__suspectSkin], ['hero', mock.__suspectHero]]
        return (args?.modPaths ?? []).flatMap((p: string) => {
          const t = tiers.find(([, m]) => m && p.includes(m))
          return t ? [{ path: p, tier: t[0], ...(t[0] === 'hero' && mock.__suspectSkin ? { other_skin: true } : {}) }] : []
        }).sort((a: { tier: string }, b: { tier: string }) => tiers.findIndex(t => t[0] === a.tier) - tiers.findIndex(t => t[0] === b.tier))
      }
      // localStorage 'mock.gameUpdate' = '1': the game updated an hour ago (custom/gameUpdate.ts), until the notice is seen
      case 'xtra_game_update_check': return localStorage.getItem('mock.gameUpdate') === '1' ? { updated: Math.floor(Date.now() / 1000) - 3600, previous: Math.floor(Date.now() / 1000) - 86400 * 14 } : null
      case 'xtra_game_update_seen': localStorage.removeItem('mock.gameUpdate'); return null
      // localStorage 'mock.release' = '1' acts as a release; 'mock.appFiles' = 'ok' matches every file, 'fail' cannot reach GitHub
      case 'xtra_check_app_files': return wait(4).then(() => {
        const mode = localStorage.getItem('mock.appFiles')
        if (mode === 'fail') throw 'Could not reach GitHub (error sending request). Check your connection and try again.'
        return mode === 'ok' ? { missing: [], different: [], total: 412 } : { missing: ['data/character_data.json'], different: ['uassettool-cli.exe', 'UAssetTool.dll'], total: 412 }
      })
      case 'xtra_repair_app_files': throw 'The browser preview cannot restart the app.'
      // localStorage 'mock.prevCrash' = '1': a crash from before the app started (its toast at startup)
      case 'check_for_previous_crash': {
        if (localStorage.getItem('mock.prevCrash') !== '1') return null
        const crash_folder = 'C:/Users/you/AppData/Local/Marvel/Saved/Crashes/UECC-Windows-MOCK_0000'
        setTimeout(() => emit('game_crash_detected', { title: 'Game crashed', description: 'Error: Access Violation', type: 'danger', crash_folder,
          crash_type: 'Access Violation', asset_path: '/Game/Marvel/Characters/1026/1026001/Meshes/SK_1026_1026001', character_id: '1026', is_mesh_crash: true }), 500)
        return { crash_folder }
      }
      // repakxtra: localStorage 'mock.discordClaim' picks the answer: ok (default), not_member, denied, error, unset, or wait (no answer)
      case 'xtra_role_ready': return localStorage.getItem('mock.discordClaim') !== 'unset'
      case 'xtra_role_claim_start': {
        const mode = localStorage.getItem('mock.discordClaim') || 'ok'
        if (mode === 'unset') throw 'Claim role is not set up yet'
        const state = `mock${Date.now()}`
        if (mode !== 'wait') setTimeout(() => emit('xtra-role-claimed', { state, result: mode }), 1000)
        return `https://discord.com/oauth2/authorize?client_id=mock&state=${state}`
      }
      case 'get_skip_launcher_status': return false
      // localStorage 'mock.clashes': a JSON list of { file_path, mod_paths } to show conflicts (custom/conflicts.ts)
      case 'check_mod_clashes': {
        const clashes: { mod_paths: string[] }[] = JSON.parse(localStorage.getItem('mock.clashes') || '[]')
        return args.pairsOnly ? { paths: clashes.flatMap(c => c.mod_paths), pairs: clashes.flatMap((c, i, all) => { const at = all.slice(0, i).reduce((n, x) => n + x.mod_paths.length, 0); return c.mod_paths.slice(1).map((_, n) => [at, at + n + 1]) }) } : clashes
      }
      // 'mock.broken' = '1' marks the first mod Broken and the second May crash; 'vfx' marks VFX-named mods Needs VFX update
      case 'xtra_vfx_never_touch': return (args?.modPaths ?? []).map((path: string) => ({ path, state: 'ordinary' })) // repakxtra: the mock knows no mod's listing
      case 'xtra_broken_mods': { // repakxtra: with `judged`, the verdicts and every mod asked (the mock reads them all)
        const list = ((): unknown[] => {
        // 'mock.vfxStale' and 'mock.usmapBehind' add stale Niagara files and waits; a kept failed outcome clears Needs update
        if (localStorage.getItem('mock.broken') === 'vfx') return (args?.modPaths ?? []).filter((p: string) => /vfx/i.test(p) && !/_UPDATED_|_PARTIAL_|_ORIGINAL_/i.test(p) && (mockOutcomes()[stemKey(p)]?.status !== 'failed' || mockOutcomes()[stemKey(p)].next === 'again') && !mockPlaced.has(stemKey(p))).map((path: string, i: number) => (i % 4 === 0 && !mockPlaced.size && waitsFirst.add(path), { path, kind: 'vfx',
          reason: 'A game update changed 381 of the game files this VFX mod replaces, so its effects may look wrong or crash the game. The Mod Updater rebuilds it on the new game files.',
          stamp: `mock|${path}`, ...(mockStale(path) ? { staleNiagara: 6 } : {}), ...(localStorage.getItem('mock.usmapBehind') === '1' && (/wait/i.test(path) || waitsFirst.has(path) || mockOutcomes()[stemKey(path)]?.status === 'waiting') ? { usmapWait: 3 } : {}) }))
        // 'mock.broken' = 'kinds' gives the first four mods Broken, May crash, Safety unknown and Needs update, one each
        if (localStorage.getItem('mock.broken') === 'kinds') {
          const kinds = JSON.parse(localStorage.getItem('mock.kinds') ?? 'null') ?? ['broken', 'risky', 'unknown', 'vfx']
          const reasons = JSON.parse(localStorage.getItem('mock.reasons') ?? 'null') ?? ['None of the 3 game files it replaces exist in this game version.', 'A Blueprint mod installed before the last game update.', 'Part of it could not be checked against this game version.', 'A game update changed 12 of the game files this VFX mod replaces.']
          return (args?.modPaths ?? []).slice(0, 4).map((path: string, i: number) => ({ path, stamp: `mock|${path}`, kind: kinds[i], reason: reasons[i] }))
        }
        return localStorage.getItem('mock.broken') ? (args?.modPaths ?? []).slice(0, 2).map((path: string, i: number) => ({ path,
          kind: i ? 'risky' : 'broken', stamp: `mock|${path}`, reason: i ? 'A Blueprint mod installed before the last game update.' : 'None of the 3 game files it replaces exist in this game version.' })) : []
        })()
        return args?.judged ? { verdicts: list, judged: args?.modPaths ?? [] } : list
      }
      // VFX-named mods stand in for the VFX type, and UI-named ones for the UI mods group
      case 'xtra_vfx_mods': return { problems: [], all: data.mods.map((m: any) => ({ ...m, category: /vfx/i.test(m.path) ? 'VFX' : /(^|[^a-z])ui([^a-z]|$)/i.test(m.path) ? 'UI' : 'Mesh' })), mods: data.mods.filter((m: any) => /vfx|(^|[^a-z])ui([^a-z]|$)/i.test(m.path) && !/_BROKEN(_\d+)?_P\./i.test(m.path)).map((m: any) => ({
        ...(/vfx/i.test(m.path) ? {} : { materials: true, ui: true }), path: m.path, utoc: m.utoc_path || m.path.replace(/\.(pak|bak_repak)$/i, '.utoc'), enabled: m.enabled, hero: m.character_name ?? null, modified: m.modified_date ?? 0,
        name: m.custom_name || m.path.split(/[\\/]/).pop().replace(/\.[^.]+$/, '').replace(/(_\d+)?_P$/i, '') })) }
      case 'xtra_made_mods': return []
      case 'xtra_vfx_outcomes': return Object.fromEntries((args?.modPaths ?? []).filter((p: string) => mockOutcomes()[stemKey(p)]).map((p: string) => [p, mockOutcomes()[stemKey(p)]]))
      case 'xtra_vfx_outcome': { const all = mockOutcomes(); if (args?.status) all[stemKey(args.modPath)] = { status: args.status, error: args.error ?? '', next: args.next ?? '' }; else delete all[stemKey(String(args?.modPath))]; localStorage.setItem('mock.vfxOutcomes', JSON.stringify(all)); return null }
      // the mock USMAP is 3939753: localStorage 'mock.usmapBehind' = '1' puts the game a build ahead of it, so updates wait
      case 'xtra_game_build': return { updated: MOCK_GAME_UPDATED, generation: String(MOCK_GAME_UPDATED), cl: localStorage.getItem('mock.usmapBehind') === '1' ? 3962284 : 3939753 }
      // with mock.usmapBehind, mods whose name has 'wait' in it use files the patch changed
      case 'xtra_vfx_usmap_wait': return localStorage.getItem('mock.usmapBehind') === '1' && /wait/i.test(String(args?.modPath ?? '')) ? { usmap: 3939753, game: 3962284, changed: 3 } : null
      case 'xtra_usmap_waiting': return { waiting: localStorage.getItem('mock.usmapBehind') === '1', fetched: false }
      // the file picker returns two fake paks and a folder pick a fake folder; install adds the paks and reports done
      case 'plugin:dialog|open':
        if (args?.options?.directory) return 'C:\\Users\\you\\Downloads\\Folder'
        if (localStorage.getItem('mock.pick')) return JSON.parse(localStorage.getItem('mock.pick')!) // a JSON list of paths
        return ['C:/Fake/Drop/Alpha_Skin_9999999_P.pak', 'C:/Fake/Drop/Beta_Icons_9999999_P.pak']
      // localStorage 'mock.dropType' sets the dropped mods' type; 'mock.dropRaw' = '1' drops a raw pak with no uassets
      case 'parse_dropped_files': {
        const raw = localStorage.getItem('mock.dropRaw') === '1'
        return (args?.paths ?? []).map((path: string) => ({ path, mod_name: path.split('/').pop(), mod_type: raw ? 'Audio' : localStorage.getItem('mock.dropType') || 'Black Panther - Texture',
          is_dir: false, contains_uassets: !raw, contains_raw_assets: false, auto_to_repak: false, file_size: 1048576 }))
      }
      // 'mock.dropOld' = '1': every dropped mod needs an update
      case 'xtra_drop_verdicts': return localStorage.getItem('mock.dropOld') === '1'
        ? (args?.paths ?? []).map((p: string) => ({ from: p, name: p.split('/').pop(), verdict: { path: p, kind: 'vfx', reason: 'Its materials are from an older game version.' } })) : []
      case 'xtra_drop_stop': return null
      // 'mock.changed' = '1': the archive changed under the install window, once
      case 'install_mods': {
        if (localStorage.getItem('mock.changed') === '1') { localStorage.removeItem('mock.changed'); throw `[changed] ${args.mods[0].path.split('/').pop()} changed while the Install window was open, so nothing was installed.` }
        const done: { index: number; name: string; source: string; outputPath: string }[] = []
        for (const [index, m] of (args?.mods ?? []).entries()) {
          if (m.enabled === false) continue // left out of an archive: the real backend skips it too
          const back = held.findIndex(x => baseName(x.path) === baseName(m.path ?? m.mod_name ?? ''))
          if (back >= 0) { // a snapshot mod held back by mock.fresh returns, on
            const old = held.splice(back, 1)[0], at = old.path.replace(/\.(bak_repak|pak_disabled)$/i, '.pak')
            data.mods.push({ ...old, path: at, enabled: true, modified_date: Date.now() / 1000 })
            data.details[at] ??= data.details[old.path]
            done.push({ index, name: m.mod_name, source: m.path, outputPath: at })
            continue
          }
          const path = `${data.gamePath}\\${normalizeModBaseName(m.customName || m.mod_name)}.pak`
          done.push({ index, name: m.mod_name, source: m.path, outputPath: path })
          if (!data.mods.some((x: any) => x.path === path)) data.mods.push({ ...data.mods[0], path, enabled: true, modified_date: Date.now() / 1000 })
          data.details[path] ??= { ...data.details[data.mods[0].path], mod_name: path.split('\\').pop()?.replace(/\.pak$/, '') } // details open for it
        }
        if (mock.__mockSame) setTimeout(() => emit('xtra_install_same', [{ name: 'Dropped mod', path: data.mods[0].path }]), 200)
        if (slow()) [20, 45, 70, 90, 100].forEach((p, i) => setTimeout(() => emit('install_progress', p), slow() * 0.3 * (i + 1)))
        setTimeout(() => emit('install_complete', { failed: [], done, all_failed: false, request: args?.request }), 300 + slow() * 1.6) // the install's own id, as main_tauri.rs sends it
        return null
      }
      // repakxtra: window.__mockDupes lists duplicates, __mockLocked refuses a toggle, __mockCollision takes a rename's name, __mockSame reports installed
      case 'xtra_find_duplicates': {
        if (!mock.__mockDupes) return wait(0.4).then(() => [])
        const p = data.mods.map((m: any) => m.path)
        return wait(0.4).then(() => [p.slice(0, 2), p.slice(2, 5)].filter((s: string[]) => s.length > 1))
      }
      case 'rename_mod': { // same folder, priority suffix and extension, new name
        const mod = data.mods.find((m: any) => m.path === args?.modPath)
        if (!mod) throw 'Mod not found'
        if (mock.__mockCollision && !args?.mode) throw `[collision] A mod named ${args.newName} is already there.`
        if (args?.mode === 'keep_both') args = { ...args, newName: `${args.newName} (1)` }
        const [, dir, , tail] = mod.path.match(/^(.*[\\/])(.*?)((_\d+_P)?(\.pak)?(\.bak_repak|\.pak_disabled)?)$/)
        mod.path = `${dir}${args.newName}${tail}`
        return mod.path
      }
      case 'toggle_mod': {
        if (mock.__mockGameRunning && /ProjectGalacta/.test(args?.modPath)) throw '[game_running] Marvel Rivals is running. Close it first.'
        if (/ProjectGalacta/.test(args?.modPath)) { mockGalacta.disabled = !mockGalacta.disabled; return null }
        if (mock.__mockLocked && String(args?.modPath).includes(mock.__mockLocked)) throw '[locked] Another program is using this mod file. If the game just closed, wait a few seconds, then try again.'
        if (mock.__toggleFail && String(args?.modPath).includes(mock.__toggleFail)) throw 'The file is in use' // window.__toggleFail = part of a path
        if (mock.__repakXOpen) throw 'Repak X is open too. Close it to change mods in repakxtra: both apps change the same files.' // window.__repakXOpen = true
        if (mock.__mockGameRunning && mock.__mockLoaded?.some((x: string) => String(args?.modPath).includes(x))) throw `[loaded] The game has ${String(args?.modPath).split(/[\\/]/).pop()} loaded. Press F7 in the game to unload its mods, or close the game. Nothing was changed.`
        const mod = data.mods.find((m: any) => m.path === args?.modPath)
        if (mod) mod.enabled = !mod.enabled
        if (mod && args?.confirmedPath) {
          mod.path = flippedPath(mod.path)
          return { path: mod.path, enabled: mod.enabled }
        }
        return mod?.enabled ?? null
      }
      // window.__soundNames fills sound slots; localStorage 'mock.soundsLong' gives every slot a very long file name
      case 'sound_bank_clashes': return mock.__bankClash ? [{ mods: args?.on.slice(0, mock.__bankClash), merge: args?.on.slice(0, mock.__bankClash) }] : [] // window.__bankClash = how many mods share a bank
      case 'xtra_file_stamp': return { size: 1, modified: 1, volume: 1, file: '1', parts: [null, null, null] }
      case 'sounds_installed': return data.mods.map((m: { path: string }) => m.path)
      case 'sounds_state': {
        const long = localStorage.getItem('mock.soundsLong') ? Object.fromEntries(soundSlots.slots.map(sl => [sl.id, 'an extremely long file name for a sound someone downloaded from a site that names everything verbosely.wav'])) : {}
        const names = { ...long, ...(mock.__soundNames ?? {}) }
        return { names, edits: mock.__soundEdits ?? {}, seconds: Object.fromEntries(Object.keys(names).map(id => [id, Number(mock.__soundSeconds) || 1.5])), can_play_original: !mock.__soundNoKit } // window.__soundNoKit: no preview kit
      }
      case 'xtra_clear_shader_cache': return 'Removed 3 temporary shader files.'
      case 'sounds_saved': { const name = mock.__soundNames?.[args.slot]; return name ? [name, mock.__soundEdits?.[args.slot] ?? null] : null }
      case 'sounds_set': return null
      case 'sounds_edit': mock.__soundEdits = { ...mock.__soundEdits, [args.slot]: args.edit }; if (!args.edit) delete mock.__soundEdits[args.slot]; return null
      // a slot's tone plays after window.__soundWait ms (700 by default), so the line's shimmer shows first, and the merge plan has three banks
      case 'sound_merge_plan': {
        const mods = (args?.paths ?? []) as string[]
        const bank = (key: string, n: number, stream = -1) => ({ key, sounds: Array.from({ length: n }, (_, k) => ({
          id: 330000 + k * 17 + key.length, has: mods.map((_m, i) => i).filter(i => !(k % 4 === 3 && i === mods.length - 1 && mods.length > 2)), pick: 0, stream: k === stream ? key.replace('.bnk', '.wem') : null })) }) // every 4th sound is not changed by the last mod (three or more mods)
        return { mods, banks: [bank('Marvel/Content/WwiseAudio/Media/1011001.bnk', 5, 1), bank('Marvel/Content/WwiseAudio/Media/1033002.bnk', 3), bank('Marvel/Content/WwiseAudio/Media/Common.bnk', 2)], only_one: 4, skipped: [], notes: [], shared_files: 3 }
      }
      case 'sound_merge_make': return new Promise(r => setTimeout(() => r({ path: 'C:\\mods\\Merged_9999999_P.pak', turn_off: [] }), 1200))
      case 'sound_merge_play': case 'sounds_source': case 'sounds_get': case 'sounds_original': return new Promise(r => setTimeout(() => {
        const rate = 48000, n = rate * (Number(mock.__soundSeconds) || 1.5), wav = new DataView(new ArrayBuffer(44 + n * 2))
        const text = (o: number, t: string) => [...t].forEach((ch, i) => wav.setUint8(o + i, ch.charCodeAt(0)))
        text(0, 'RIFF'); wav.setUint32(4, 36 + n * 2, true); text(8, 'WAVEfmt '); wav.setUint32(16, 16, true); wav.setUint16(20, 1, true); wav.setUint16(22, 1, true)
        wav.setUint32(24, rate, true); wav.setUint32(28, rate * 2, true); wav.setUint16(32, 2, true); wav.setUint16(34, 16, true); text(36, 'data'); wav.setUint32(40, n * 2, true)
        for (let i = 0; i < n; i++) wav.setInt16(44 + i * 2, Math.sin(i / rate * 2 * Math.PI * 660) * 3000 * (1 - i / n), true)
        r(wav.buffer)
      }, mock.__soundWait ?? 700))
      case 'sounds_clear': if (mock.__soundNames) delete mock.__soundNames[args.slot]; if (mock.__soundEdits) delete mock.__soundEdits[args.slot]; return null
      case 'sounds_match': return new Promise(r => setTimeout(() => r({ db: 4.5, short: false }), 700))
      case 'sounds_folder': return []
      case 'sounds_make': return new Promise(r => setTimeout(() => r(`C:\\Users\\you\\AppData\\Roaming\\repakxtra\\sounds\\out\\${args?.name?.trim() || 'Custom sounds'}_9999999_P.pak`), 1500))
      default: {
        const vfx = mockVfx(cmd, args) // the Mod Updater window's commands
        if (vfx !== undefined) return vfx
        console.debug('[mockBackend] unhandled', cmd, args)
        return null
      }
    }
  }, { shouldMockEvents: true })
  // mockIPC drops the request options, so the Mod Updater's raw JSON writes (their path is in a header) are answered here
  const internals = (window as any).__TAURI_INTERNALS__, mocked = internals.invoke
  internals.invoke = (cmd: string, args: any, options: any) => {
    if (cmd === 'plugin:event|emit_to') return mocked('plugin:event|emit', args, options) // mockIPC knows no targets
    if (cmd !== 'vfx_write_json_file') return mocked(cmd, args, options)
    mock.__calls[cmd] = (mock.__calls[cmd] ?? 0) + 1
    vfxFiles.set(decodeURIComponent(options?.headers?.path ?? ''), new TextDecoder().decode(args))
    return Promise.resolve(null)
  }
}

// the VFX Updater mock is a fake run with materials, Niagara systems and one missing; 'mock.vfxFail' fails mods whose name holds a part given (parts split by |, a ! before one fails it for good)
const vfxFiles = new Map<string, string>()
/** kept Mod Updater outcomes by mod path (xtra_broken.rs Outcome); 'mock.vfxStale' marks mods with older Niagara systems */
const stemKey = (p: string) => p.replace(/\.[^.\/]+$/, '').toLowerCase()
const mockOutcomes = (): Record<string, { status: string; error: string; next: string }> => { try { return JSON.parse(localStorage.getItem('mock.vfxOutcomes') || '{}') } catch { return {} } }
const waitsFirst = new Set<string>() // with mock.usmapBehind, every fourth mod waits, the same ones after an update
const mockPlaced = new Set<string>() // updated this session, so no longer flagged
const mockStale = (path: string) => Boolean(localStorage.getItem('mock.vfxStale')) && path.replace(/\.[^.\\/]+$/, '').length % 2 === 0
const vfxStep = () => new Promise(r => setTimeout(r, mock.__vfxStep ?? 400))
const vfxEntry = (name: string, v: number) => ({ Name: '0', Value: [{ Name: 'ParameterInfo', Value: [{ Name: 'Name', Value: name }] },
  { Name: 'ParameterValue', StructType: 'LinearColor', Value: [{ Name: 'ParameterValue', Value: { R: v, G: v / 2, B: 1, A: 1 } }] }] })
const vfxJson = (game: boolean, i: number) => JSON.stringify({ NameMap: [], Imports: [{ ObjectName: 'MaterialInstanceConstant', ClassName: 'Class', OuterIndex: -2 }, { ObjectName: '/Script/Engine', ClassName: 'Package', OuterIndex: 0 }],
  Exports: [{ ObjectName: `MI_${i}`, ClassIndex: -1, Data: [{ Name: 'VectorParameterValues', Value: [vfxEntry('Glow_Color', game ? 1 : 0.2), ...(game && i === 3 ? [] : [vfxEntry('Rim_Tint', game ? 0.5 : 0.9)])] }] }] })
const vfxAssets = (dir: string) => [
  ...Array.from({ length: 24 }, (_, i) => `${dir}/Marvel/Content/Marvel/VFX/Materials/Characters/1026/MI_1026_Glow_${String(i).padStart(2, '0')}.uasset`),
  ...Array.from({ length: 6 }, (_, i) => `${dir}/Marvel/Content/Marvel/VFX/Particles/NS_1026_Burst_${i}.uasset`),
  ...(localStorage.getItem('mock.vfxUnreadable') ? [`${dir}/Marvel/Content/Marvel/VFX/Materials/Characters/1026/MI_1026_Broken.uasset`] : []),
  `${dir}/Marvel/Content/Marvel/VFX/Materials/Characters/1026/MI_1026_ModOwn.uasset`]
let vfxLock: { token: string; window: string; name?: string | null } | null = null
const VFX_USMAP = 'C:\\Users\\you\\AppData\\Roaming\\repakxtra\\usmap\\5.3.2-3939753+++depot_marvel+S10.5_release-Marvel.usmap'
function mockVfx(cmd: string, args: any): unknown {
  const dirOf = (k: string) => `C:/Temp/xvfx/${k}`
  switch (cmd) {
    case 'vfx_get_settings': return { usmapPath: VFX_USMAP }
    // the run lock (xtra_vfx.rs): one window in the browser, so a holder and a change event are enough
    case 'xtra_vfx_claim':
      if (vfxLock && vfxLock.token !== args.token) return false
      vfxLock = { token: args.token, window: 'main', name: args.name ?? null }; emit('vfx_lock_changed', vfxLock); return true
    case 'xtra_vfx_page_loaded': case 'xtra_vfx_active': return null
    case 'xtra_vfx_release': if (vfxLock?.token === args.token) vfxLock = null; emit('vfx_lock_changed', vfxLock); return null
    case 'xtra_vfx_lock': return vfxLock
    case 'xtra_vfx_stale': return mockStale(String(args.modPath)) ? (args.files as string[]).filter(f => /NS_/.test(f)) : []
    case 'xtra_vfx_old_layout': return []
    // repakxtra: rebuilt files read back whole, and turning off says it did (the mock's files stay as they are)
    case 'xtra_vfx_verify': return []
    case 'xtra_vfx_names': return !args.namesOnly
    case 'xtra_vfx_snapshot': case 'xtra_vfx_installed_as': case 'xtra_vfx_put_in': return String(args.modPath)
    case 'xtra_vfx_verify_names': return
    case 'xtra_vfx_export': return `${args.outputBase}.utoc`
    case 'xtra_vfx_check_bundle': return null
    case 'xtra_moved_count': return { value: 0, unread: [] }
    case 'xtra_safe_off_kept': return null
    case 'xtra_vfx_merge_tables': return (args?.files ?? []).map((file: string) => ({ file, carried: 2, added: 1, kept: 0 }))
    case 'xtra_vfx_classes': return null
    case 'xtra_vfx_pak_half': return []
    case 'xtra_vfx_stamp': return null
    case 'xtra_layout_moves': return { newest: { build: 3984769, from: 3962284, structs: ['MaterialInstanceBasePropertyOverrides', 'MassSummonedPawnBase'] }, notHandled: ['MassSummonedPawnBase'] }
    case 'xtra_safe_off_allow': return null
    case 'xtra_vfx_turn_on': return args?.snapshot
    case 'xtra_vfx_turn_off': return /\.pak$/i.test(String(args?.modPath ?? '')) ? String(args.modPath).replace(/\.pak$/i, '.bak_repak') : null
    // repakxtra: materials in an older layout (xtra_mi_layout.rs): mock.relayout = 'rewrote', 'failed' or 'error'
    case 'xtra_vfx_relayout': {
      const m = localStorage.getItem('mock.relayout')
      if (m === 'error') throw new Error('UAssetTool could not read the materials')
      return { files: m === 'rewrote' ? (args?.files ?? []).slice(0, 2) : [], failed: m === 'failed' ? (args?.files ?? []).slice(0, 1) : [], unread: [], untold: [], complete: true, oldBuild: m ? 3962284 : null }
    }
    case 'xtra_vfx_layout_scan': return 0
    case 'xtra_layout_scan': return 0
    case 'xtra_own_code': return { updates: data.settings.fastScans !== false, scans: data.settings.fastScans !== false, fallback: data.settings.toolFallback !== false }
    case 'xtra_vfx_source': return String(args.modPath)
    case 'xtra_skin_table_hero': return null
    case 'xtra_ko_portrait': return null
    case 'xtra_ko_export': return null
    case 'xtra_ko_mod_hero': return null
    case 'xtra_ko_heroes': return [...new Map(characters.filter(c => Number(c.id) < 4000).map(c => [c.id, { id: c.id, name: c.name, widget: `Marvel/Content/Marvel/UI/Blueprints/Battle/Custom/${c.id}/WBP_Battle_Kill_${c.id}` }])).values()].sort((a, b) => a.name.toLowerCase().localeCompare(b.name.toLowerCase())) // xtra_ko.rs sorts by name
    // the mock's USMAP is older than its game: Niagara files stay left out, as in a real run before a matching USMAP
    case 'xtra_vfx_niagara': return { ready: false, why: 'The USMAP is older than the game', files: [] }
    case 'vfx_save_settings': return null
    case 'vfx_check_usmap_update': return vfxStep().then(() => ({ updated: false, upToDate: true, skipped: false, localPath: VFX_USMAP,
      filename: '5.3.2-3939753+++depot_marvel+S10.5_release-Marvel.usmap', version: 'S10.5_release', buildNumber: 3939753, commitDate: '2026-10-16', message: 'USMAP is up to date' }))
    case 'vfx_usmap_exists': return true
    case 'xtra_vfx_run_done': return null
    case 'xtra_vfx_warm': return null
    case 'xtra_tool_warm': return null
    case 'xtra_vfx_dirs': return { modExtract: dirOf('mod_extract'), modJson: dirOf('mod_json'), editedJson: dirOf('edited_json'), finalUassets: dirOf('final'), stage: dirOf('stage'),
      vanillaExtract: dirOf('vanilla_extract'), vanillaJson: dirOf('vanilla_json'), vanillaIndex: dirOf('vanilla/index.json') }
    case 'vfx_extract_mod_assets':
      return vfxStep().then(() => {
        const fail = localStorage.getItem('mock.vfxFail')
        const hit = fail?.split('|').find(f => String(args?.modPath).includes(f.replace('!', '')))
        if (hit?.startsWith('!')) throw 'Missing package name'
        if (hit) throw '[VFX] Extract mod assets failed: Failed to read container: the .utoc is not an IoStore container'
        return vfxAssets(args.outputDir)
      })
    case 'xtra_vfx_detect': return vfxStep().then(() => {
      emit('vfx_progress', { stage: 'Reading asset types', step: 1, current: args.paths.length, total: args.paths.length, message: `Read ${args.paths.length} of ${args.paths.length} asset types` })
      return Object.fromEntries(args.paths.map((p: string) => [p, /Broken/.test(p) ? { kind: 'other', class: null, error: 'Unversioned properties cannot be serialized without valid mappings' }
        : { kind: 'material_instance', class: 'MaterialInstanceConstant', error: null }]))
    })
    case 'vfx_copy_uasset_files': return []
    case 'vfx_read_json_file': { // the file's bytes, like the real command
      const text = (): string => {
        if (vfxFiles.has(args.path)) return vfxFiles.get(args.path)!
        if (/index\.json$/.test(args.path)) throw 'Failed to read JSON file: not found'
        const i = Number(args.path.match(/_(\d+)\.json$/)?.[1] ?? 0)
        return vfxJson(args.path.includes('vanilla_json'), i)
      }
      return new TextEncoder().encode(text()).buffer
    }
    case 'xtra_vfx_mod_json':
    case 'vfx_convert_uassets_to_json': return vfxStep().then(() => {
      const list = (vfxFiles.get(`${args.inputDir ?? args.modExtract}/uasset_list.txt`) ?? '').split('\n').filter(Boolean)
      const names = list.length ? list : vfxAssets('').map(p => p.slice(1).replace(/\.uasset$/, '')).filter(p => !/NS_|Broken|ModOwn/.test(p))
      return names.map(n => `${args.outputDir}/${n}.json`)
    })
    case 'vfx_extract_vanilla_assets': return vfxStep().then(() => {
      const found = args.filterPatterns.filter((p: string) => !/ModOwn/.test(p))
      vfxFiles.set(`${args.outputDir}/uasset_list.txt`, found.join('\n'))
      return found.map((p: string) => `${args.outputDir}/${p}.uasset`)
    })
    case 'vfx_convert_json_to_uassets': return vfxStep().then(() => vfxAssets(args.outputDir))
    case 'vfx_pack_to_iostore': return vfxStep().then(() => `${args.outputBase}.utoc`)
    // localStorage 'mock.refused': game, loaded, or backup refuses a Mod Updater run before it starts, mid the place step
    case 'xtra_vfx_ready': case 'xtra_vfx_place': {
      const how = localStorage.getItem('mock.refused')
      const why = { game: ['game_running', 'Marvel Rivals is running. Close it, then try again. Nothing was changed.'], loaded: ['loaded', 'The game has Lime loaded. Press F7 in the game to unload its mods, or close the game. Nothing was changed.'],
        backup: ['', 'A backup or a storage cleanup is running. Wait for it to finish before changing mods.'] }[how === 'mid' ? 'game' : how ?? '']
      if (why && cmd === 'xtra_vfx_place') throw `[refused] ${why[1]}`
      if (why && how !== 'mid') throw why[0] ? `[${why[0]}] ${why[1]}` : why[1]
      if (cmd === 'xtra_vfx_ready') return null
      const dir = String(args.source).replace(/[\\/][^\\/]*$/, ''), stem = String(args.source).split(/[\\/]/).pop()!.replace(/\.utoc$/i, '')
      const [, base, prio = ''] = stem.match(/^(.*?)((?:_\d+)?_P)?$/i) ?? [stem, stem]
      mockPlaced.add(stemKey(String(args.source)))
      const keep = args.keepName !== false, partial = Boolean(args.partial)
      const source = `${dir}\\${stem}.pak`
      if (partial) return { fixedSnapshot: 'placed', originalSnapshot: 'kept', fixed: `${dir}\\${base}_PARTIAL${prio}.pak`, source, original: `${dir}\\${base}_ORIGINAL${prio}.bak_repak`, turnedOff: true, replaced: false, trashed: false }
      const fixed = keep ? `${dir}\\${stem}.pak` : `${dir}\\${base}_UPDATED_9999999_P.pak`
      return { fixedSnapshot: 'placed', originalSnapshot: 'kept', fixed, source, original: `${dir}\\${keep ? `${base}_BROKEN${prio}` : stem}.bak_repak`, turnedOff: Boolean(args.turnOffOriginal || args.trashOriginal), replaced: false, trashed: Boolean(args.trashOriginal) }
    }
    default: return undefined
  }
}
