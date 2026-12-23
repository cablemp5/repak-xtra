import { useState, useEffect, useRef, useCallback, useMemo, useSyncExternalStore, lazy, Suspense } from 'react'
import type { ComponentProps } from 'react'
import type { ChangeEvent } from 'react'
import type { UnlistenFn } from '@tauri-apps/api/event'
import { invoke } from '@tauri-apps/api/core'
import { open } from '@tauri-apps/plugin-dialog'
import { listen } from '@tauri-apps/api/event'
import { motion, AnimatePresence } from 'framer-motion'
import { useDebouncedCallback } from 'use-debounce'
import { ArrowUpDown, Atom, Check, FolderInput, FolderPlus, Grid3x3, Layers, LayoutGrid, List, ListTree, LoaderCircle, PanelRight, Play, RefreshCw, Search, Settings, Tag, ToggleLeft, ToggleRight, Toolbox, Trash2, TriangleAlert, X } from 'lucide-react' // repakxtra: one icon set
import Checkbox from './components/ui/Checkbox'
import ModDetailsPanel from './components/ModDetailsPanel'
import ModsList from './components/ModsList'
// repakxtra: FileTree now only renders inside ModDetailsPanel
import FolderTree from './components/FolderTree'
import ContextMenu from './components/ContextMenu'
import LogDrawer from './components/LogDrawer'
import DropZoneOverlay from './components/DropZoneOverlay'
import InputPromptModal from './components/InputPromptModal'
import UpdateModModal from './custom/UpdateModDialog' // repakxtra: the app's own Update mod dialog
// repakxtra: repakxtra's own update and What's new dialogs (custom/UpdateDialogs.tsx), same props
import { UpdateModal as UpdateAppModal, WhatsNewModal as ChangelogModal } from './custom/UpdateDialogs'
import PromiseTransitionLoader from './components/PromiseTransitionLoader'
import { AuroraText } from './components/ui/AuroraText'
import { AlertProvider, useAlert } from './components/AlertHandler'
import { type SettingsPage, modId, showInLibrary, useScreenLinks } from './custom/showInLibrary' // repakxtra
import { offerUndoDelete, type TrashedMod } from './custom/undoDelete'
import { DELETE_EVENT, DELETED_EVENT, deleteAction, type DeleteMessage } from './custom/vfx/handoff' // repakxtra: the Mod Updater's Failed Delete
import { checkUnreadable } from './custom/unreadable' // repakxtra
import { holdKeys } from './custom/holdKeys' // repakxtra
import InstallButton from './custom/InstallButton' // repakxtra
import { Num } from './custom/motion' // repakxtra
import ModStateFilter, { matchesState, type ModState } from './custom/ModStateFilter'
import './custom/keyboardClickables'
import { cue } from './custom/sounds' // repakxtra: direct keyboard actions share the click cues
import { dialogOpen, hoveredMod } from './custom/hotkeys' // repakxtra: extra shortcuts
import { useOpacityKeys } from './custom/WindowOpacity' // repakxtra
import { confirmOpen, modalOpen, topModal } from './custom/dialogFocus' // repakxtra: one "a dialog is open" contract for every shortcut
import './custom/fpsMeter' // repakxtra: F3 frame rate counter
import './custom/selectionScroll' // repakxtra: the clicked row stays put when the selection bar opens
import { focusRow, relink, rowElement, useLibraryFocus } from './custom/libraryFocus' // repakxtra: keyboard focus follows the viewed mod
import FilterPanel, { filterScope } from './custom/FilterPanel'
import LoadoutHotkeys, { AddToLoadoutField, LoadoutMenuItems } from './custom/Loadouts'
import LoadoutsScreen, { ViewTabs } from './custom/LoadoutsScreen'
import KoEditor from './custom/ko/KoView' // repakxtra: the KO Editor view, its code loaded when it first opens
import SoundsScreen, { type SoundStamp } from './custom/SoundsScreen' // repakxtra: the Sounds tab, a sound mod maker
import ViewModeMenu from './custom/ViewModeMenu' // repakxtra: view buttons folded into one when narrow
import { loadoutable, modKey, nameKey, renameModKey, setView, syncLoadoutKeys, useLoadoutIndex } from './custom/loadoutStore'
import { flippedPath, modBase, modStem, modsRoot, rowName, setModsRoot } from './custom/loadoutIdentity' // repakxtra
import { acceptRename, changeRows, type ConfirmedToggle, dropRows, isPending, movedPath, moveFolderTree, renamedPath, markListing, setRowHooks, settleRow, someStayed, specialPath, underFolder, withPending } from './custom/optimisticRows' // repakxtra
import { GalactaNotice, lockNarrowed, refreshLock, useLock } from './custom/galactaLock' // repakxtra: Galacta Mode
import { OpDialogs, gameClosed, opKind, opText, retryAfter, runOp, silentRefusal } from './custom/opDialogs' // repakxtra: game open, file in use, name taken

// repakxtra: a quick install asks when the game or another program holds a file, and nothing installed never reads as installed
const quickInstall = async (args: Record<string, unknown>) => {
  const r = await runOp('install this mod', () => invoke<number>('quick_organize', args), { modes: false })
  if (!r) throw new Error('Install cancelled. Nothing was changed')
  if (!r.value) throw new Error('Nothing was installed')
  return r.value
}
import { TagsToggle, useReleaseLook, useTagsOff, useUiPref } from './custom/uiPrefs'
import { closeMatches, directMatch } from './custom/smartSearch' // repakxtra
import { useConflictCount, useConflictWatch } from './custom/conflicts' // repakxtra: red conflict dot and badges
import { useSoundBankToast } from './custom/soundBanks' // repakxtra
import { rescanVerdicts, resumeScan, useBrokenVersion, useBrokenWatch } from './custom/brokenMods' // repakxtra: Broken and May crash badges
import { MergeSoundsButton, MergeSoundsHost } from './custom/MergeSounds' // repakxtra
import { useSafetyWatch } from './custom/safetyScan' // repakxtra
import { WhyNotWorking } from './custom/WhyNotWorking' // repakxtra
import { scanGame, useScanProgress } from './custom/scanProgress' // repakxtra
import { useGamePoll } from './custom/gamePoll' // repakxtra
import { useSavedList } from './custom/savedList' // repakxtra
import ScanStatus from './custom/ScanStatus' // repakxtra
import StretchStatus from './custom/StretchStatus' // repakxtra
import { useGameUpdateWatch } from './custom/gameUpdate' // repakxtra
import { useUsmapWatch } from './custom/usmapWatch' // repakxtra
import { raiseWindow } from './custom/raiseWindow' // repakxtra: a minimized window comes back too
import { VFX_WINDOW_FAILED, fixInVfxWindow, openVfxWindow } from './custom/vfx/handoff' // repakxtra: the Mod Updater window
import VfxNotice, { VfxDot } from './custom/vfx/VfxNotice' // repakxtra: the game updated, VFX mods to fix
import { blockedReason, showKeptOff } from './custom/safeOff' // repakxtra: mods turned off because they can crash stay off
import { canUpdateVfx, checkVfxModInPlace, updateVfxModInPlace } from './custom/vfx/quick' // repakxtra: Update VFX in the right-click menu
import { checkKoMod, forgetKoMods, knownKoMod, openInKoEditor } from './custom/ko/openMod' // repakxtra: Open in KO Editor in the right-click menu
import { revealSection, setSection, toggleGroup, useLibrarySections } from './custom/librarySections' // repakxtra: the Library's mods under their loadouts
import { PREF_TOGGLED, type PrefToggled, fewerPopups, liteOn, newDefaultsOnce, prefOn, setPref } from './custom/uiPrefs' // repakxtra
import { reportSource } from './custom/setupReport' // repakxtra: Copy setup report reads the live list
import { oneAtATime } from './custom/oneAtATime' // repakxtra
import { discardInstallPreview, finishInstallLoadout, sameRow, takeInstallLoadout, type InstallTicket, type SameMod } from './custom/installLoadout'
import SetupButton from './custom/SetupPanel'
import { LIBRARY_BACK, SETTINGS_BACK } from './custom/backupApp' // repakxtra
import { openInstallSetup, type Install, type Launcher } from './custom/InstallPicker' // repakxtra
import { REPAKXTRA_VERSION, latestRelease, versionTag } from './custom/version'
import { stretchChoice, supportsStretch } from './custom/StretchSetting'
import { useStretchToasts } from './custom/stretchToasts'
import { installedReleaseNotes } from './custom/releaseNotes'
import { APP_NAME } from './custom/edition'
import FirstRun, { firstLaunch, waitForSetup } from './custom/FirstRun' // repakxtra: first-launch setup
import { installDroppedKit } from './custom/previewKit'
import { refreshPreviewsAfterRename, warmPreviews, warmPreviewsWhenIdle } from './custom/previews' // repakxtra: reload preview cache after a Special (!) rename
import { useGlobalTooltips } from './hooks/useGlobalTooltips'
import { useAprilFools } from './hooks/useAprilFools'
import Switch from './components/ui/Switch'
import NumberInput from './components/ui/NumberInput'
import characterDataStatic from './data/character_data.json'
import { initHeroImages } from './utils/heroImages'
import {
  clearLogs,
  getLogEntries,
  initLogBridge,
  subscribeToLogs,
  uiLog
} from './utils/uiLog'
import { useStableCallback } from './hooks/useStableCallback'
import './App.css'
import './styles/theme.css'
import './styles/Badges.css'
import './styles/Fonts.css'
import './styles/GlobalTooltips.css'
import ModularLogo from './components/ui/ModularLogo'
import HeroFilterDropdown from './components/HeroFilterDropdown'
import CustomDropdown from './components/CustomDropdown'
import ShortcutsHelpModal from './components/ShortcutsHelpModal'
import { Guides } from './custom/Guides'

// Utility functions
import { toTagArray } from './utils/tags'
import { detectHeroes } from './utils/heroes'
import { formatFileSize } from './utils/format'
import { countModsInPaths, getAdditionalCategories } from './utils/mods'

const ACCENT_COLORS_MAP: Record<string, string> = {
  red: '#be1c1c',
  blue: '#4a9eff',
  purple: '#9c27b0',
  green: '#4CAF50',
  orange: '#ff9800',
  pink: '#FF96BC'
};

const AURORA_PALETTES: Record<string, string[]> = {
  '#be1c1c': ['#be1c1c', '#ff9800', '#ffcc00', '#ff6b35'], // Repak Red: warm fire tones
  '#4a9eff': ['#4a9eff', '#a855f7', '#ff6b9d', '#38bdf8'], // Blue: cool to pink
  '#9c27b0': ['#9c27b0', '#e91e63', '#00bcd4', '#7c3aed'], // Purple: vibrant mix
  '#4CAF50': ['#4CAF50', '#8bc34a', '#00e676', '#e91e63'], // Green: nature with pop
  '#ff9800': ['#ff9800', '#ff5722', '#ffc107', '#4a9eff'], // Orange: sunset vibes
  '#FF96BC': ['#FF96BC', '#f472b6', '#c084fc', '#fda4af'], // Pink: soft pastel tones
};

const ASSET_EXPLORER_FOCUS_MOD_KEY = 'repakx:assetExplorer:focusModPath'

import TitleBar from './components/TitleBar'

import InstallModPanel from './custom/InstallPanel' // repakxtra: the install dialog redesigned around saving a loadout
import { folderCounts } from './custom/folderCounts' // repakxtra
import GalactaMods from './custom/GalactaMods' // repakxtra
const SettingsPanel = lazy(() => import('./components/SettingsPanel')) // repakxtra: loaded when Settings first opens
import CreditsPanel from './components/CreditsPanel'
import ToolsPanel from './components/ToolsPanel'
import Wordmark from './custom/Wordmark' // repakxtra: the logo
import { plural } from './custom/modName' // repakxtra: "1 mod", "3 mods"
import { inLine, takeTurn, whenIdle } from './custom/modOpLine' // repakxtra: installs and updates run one at a time
import { discordBusy, discordGame, discordLibrary, discordResend } from './custom/discordStatus' // repakxtra: the Discord profile line
import ConflictsPanel from './custom/ConflictsPanel' // repakxtra: in place of Repak X's ClashPanel (grouped, in words)
import { namesMore } from './custom/crashTimeline' // repakxtra
import { keepThisOne, setModsBlocked } from './custom/keepOne' // repakxtra: Use only this one
import { NEXUS_TYPE, followRelinks, recordSourceAs, recordSources, renameSource, sourceOf, useNexusScan, useNexusSources } from './custom/nexusSource' // repakxtra: Nexus source
import { stageOffFiles } from './custom/offFiles' // repakxtra: .pak.off files
import CrashSuspects, { crashSummary, previousCrashes, withSuspects } from './custom/CrashSuspects' // repakxtra: crash suspects
import { fitHeader } from './custom/fit' // repakxtra: header buttons fall back to icons when their names do not fit
import { crashOfTest } from './custom/crashBisect' // repakxtra: a crash test shows its own crash note
import { refreshBuiltins, revealBuiltin, stretchHudBusy, stretchHudSettled, toggleBuiltin, useBuiltins, watchBuiltins } from './custom/BuiltinMods' // repakxtra: built-in mods
import { isBuiltin, useBuiltinRows } from './custom/builtinRows'

type ModRecord = {
  path: string
  utoc_path?: string
  mod_name?: string
  custom_name?: string
  customName?: string
  custom_tags?: string[]
  folder_id?: string | null
  enabled?: boolean
  priority?: number
  mod_type?: string
  modified_date?: number
  files_stamp?: string
  [key: string]: any
}

type FolderRecord = {
  id: string
  name: string
  depth?: number
  is_root?: boolean
  [key: string]: any
}

type ClashRecord = {
  file_path: string
  mod_paths: string[]
}

type PanelState = {
  settings: boolean
  tools: boolean
  credits: boolean
  install: boolean
  clash: boolean
  shortcuts: boolean
}

type UpdateInfo = {
  latest?: string
  url?: string
  asset_url?: string
  asset_name?: string
  changelog?: string
  [key: string]: any
}

type UpdateDownloadProgress = {
  percentage?: number
  status?: string
  [key: string]: any
}

type ContextMenuState = {
  x: number
  y: number
  mod?: ModRecord | null
  folder?: FolderRecord | null
  fromLoadout?: boolean // repakxtra: opened on a loadout page's row: acts on that mod only, never the Library's selection
  rename?: () => void // repakxtra: that row's own rename (the Library's list is not on screen)
  koWait?: boolean // repakxtra: not mounted while its KO check runs, so Open in KO Editor never pops in
  ko?: boolean // repakxtra: the check's answer, kept for this menu (a reload clears the cache while it is open)
}

type NewFolderPromptState = { paths: string[]; moveFolderId?: string; parentId?: string; moveModPaths?: string[] }
type NewTagPromptState = { callback: (tag: string) => void }
type NewFolderFromInstallState = { callback: (name: string) => void }
type RenameFolderPromptState = { folderId: string; currentName: string }

type UpdateModState = {
  isOpen: boolean
  mod: ModRecord | null
  newSourcePath: string | null
  obfuscatePreference: boolean | null
}

type CharacterDataEntry = {
  name: string
  id: string
  skinid?: string
  skin_name?: string
  [key: string]: any
}

type ViewMode = 'grid' | 'compact' | 'list' | 'list-compact'

/** Payload of the `hero_sync_progress` event (see hero_assets.rs). */
type HeroSyncProgressEvent = {
  current: number
  total: number
  percent: number
  message: string
  done: boolean
}

type DroppedModParse = {
  is_dir?: boolean
  contains_uassets?: boolean
  contains_raw_assets?: boolean
  [key: string]: any
}

type SingleModConflict = {
  conflicting_mod_path: string
  overlapping_files: string[]
  [key: string]: any
}

type InstallModPayload = ModRecord & {
  customName?: string
  selectedTags?: string[]
  hybrid?: boolean
  loadouts?: string[] // repakxtra: the loadouts the install card adds it to
}

type AppSettings = {
  theme: string
  accentColor: string
  viewMode: string
  hideSuffix: boolean
  autoOpenDetails: boolean
  showHeroIcons: boolean
  showHeroBg: boolean
  showModType: boolean
  showExperimental: boolean
  enableDrp: boolean
  parallelProcessing: boolean
  autoCheckUpdates: boolean
  holdToDelete: boolean
  showSubfolderMods: boolean
  bypassGameRunningLock: boolean
  galactaMode: boolean // repakxtra
  allowModOverwrite: boolean
  launcherType: 'steam' | 'epic' | 'loadingbay'
  enableAnimations: boolean
  windowOpacity: number // repakxtra
}

/** repakxtra: fades the static splash (index.html) out once, whichever comes first: the mod list or the 3 s fallback. */
const hideSplash = () => {
  const splash = document.getElementById('splash-screen')
  if (!splash || splash.dataset.hiding) return
  splash.dataset.hiding = '1'
  splash.style.transition = 'opacity 0.3s ease-out'
  splash.style.opacity = '0'
  setTimeout(() => splash.remove(), 300)
}

// repakxtra: the drawer reads the log itself, so a new log line re-renders the drawer, not the whole window
function LiveLogDrawer(props: Omit<ComponentProps<typeof LogDrawer>, 'logs'>) {
  const logs = useSyncExternalStore(subscribeToLogs, getLogEntries)
  return <LogDrawer {...props} logs={logs} />
}

// repakxtra: the order localeCompare gives, without building a collator per comparison
const nameCollator = new Intl.Collator()

function App() {
  const isAprilFools = useAprilFools();
  const [hideSuffix, setHideSuffix] = useState(true); // repakxtra: on by default
  const [autoOpenDetails, setAutoOpenDetails] = useState(false); // repakxtra: off by default
  const [showHeroIcons, setShowHeroIcons] = useState(true);
  const [showHeroBg, setShowHeroBg] = useState(true);
  const [showModType, setShowModType] = useState(true);
  const [showExperimental, setShowExperimental] = useState(false);
  const [showSubfolderMods, setShowSubfolderMods] = useState(true);
  const [autoCheckUpdates, setAutoCheckUpdates] = useState(true);
  const [isCheckingUpdates, setIsCheckingUpdates] = useState(false);
  const [enableDrp, setEnableDrp] = useState(false);
  const [parallelProcessing, setParallelProcessing] = useState(false);
  const [holdToDelete, setHoldToDelete] = useState(false); // repakxtra: off by default
  const [bypassGameRunningLock, setBypassGameRunningLock] = useState(false);
  const [galactaMode, setGalactaMode] = useState(false); // repakxtra: only what the game has loaded is locked (xtra_lock.rs)
  const [allowModOverwrite, setAllowModOverwrite] = useState(false);
  const [launcherType, setLauncherType] = useState<'steam' | 'epic' | 'loadingbay'>('steam');
  const [enableAnimations, setEnableAnimations] = useState(true);
  const [windowOpacity, setWindowOpacity] = useState(100); // repakxtra
  // CSS gates animations on [data-animations="off"]
  useEffect(() => {
    document.documentElement.setAttribute('data-animations', enableAnimations ? 'on' : 'off');
  }, [enableAnimations]);
  const [theme, setTheme] = useState('dark');
  const [accentColor, setAccentColor] = useState('#4a9eff');
  const [sortBy, setSortBy] = useState<'name' | 'modified' | 'enabled'>('modified'); // repakxtra: newest first
  const [modState, setModState] = useState<ModState>('all');
  const [sortDirection, setSortDirection] = useState<'asc' | 'desc'>('desc');

  // Update system state
  const [updateInfo, setUpdateInfo] = useState<UpdateInfo | null>(null); // { latest, url, asset_url, asset_name }
  const [updateDownloadProgress, setUpdateDownloadProgress] = useState<UpdateDownloadProgress | null>(null); // { percentage, status }
  const [downloadedUpdatePath, setDownloadedUpdatePath] = useState<string | null>(null);
  const [showUpdateModal, setShowUpdateModal] = useState(false);
  const [showChangelogModal, setShowChangelogModal] = useState(false);
  const [changelogContent, setChangelogContent] = useState('');
  const [changelogVersion, setChangelogVersion] = useState(REPAKXTRA_VERSION); // repakxtra: the version the shown notes belong to

  // Panel visibility state - grouped for cleaner management
  const [panels, setPanels] = useState<PanelState>({
    settings: false,
    tools: false,
    credits: false,
    install: false,
    clash: false,
    shortcuts: false
  });

  const panelsRef = useRef<PanelState>(panels);
  useEffect(() => {
    panelsRef.current = panels;
  }, [panels]);

  // Helper to open/close a specific panel
  const setPanel = (panelName: keyof PanelState, isOpen: boolean) => {
    if (panelName === 'clash' && !isOpen) {
      clashScopeModPath.current = null
    }
    setPanels(prev => ({ ...prev, [panelName]: isOpen }));
  };

  const [gamePath, setGamePath] = useState('')
  const [gamePathLoaded, setGamePathLoaded] = useState(false) // repakxtra: '' while loading is not "no folder": first-run setup waits for it
  const [foundGamePath, setFoundGamePath] = useState<string | null>(null) // repakxtra: Auto-detect's find, asked before it replaces a saved folder
  useEffect(() => setModsRoot(gamePath), [gamePath]) // repakxtra: loadout member keys are relative to the mods folder
  const [mods, setMods] = useState<ModRecord[]>([])
  const saved = useSavedList(hideSplash) // repakxtra: only the live list feeds scans, actions and shortcuts
  // repakxtra: the listing on screen, while no row was changed since (a switch or a delete changes its row at once)
  const shownList = useRef<ModRecord[] | null>(null)
  const [folders, setFolders] = useState<FolderRecord[]>([])
  const [loading, setLoading] = useState(false)
  const [status, setStatus] = useState('')
  const [gameRunning, setGameRunning] = useState(false)
  const [version, setVersion] = useState('')
  const [selectedMod, setSelectedMod] = useState<ModRecord | null>(null)
  const [leftPanelWidth, setLeftPanelWidth] = useState(100) // percentage
  const [lastPanelWidth, setLastPanelWidth] = useState(70) // to restore after collapse (default 30% right panel)
  const [isRightPanelOpen, setIsRightPanelOpen] = useState(false)
  const [isResizing, setIsResizing] = useState(false)
  // True once the details panel has finished sliding in
  const [isPanelSettled, setIsPanelSettled] = useState(false)
  const [filtersHeight, setFiltersHeight] = useState<number | null>(null)
  const [isFiltersResizing, setIsFiltersResizing] = useState(false)
  const [selectedMods, setSelectedMods] = useState<Set<string>>(new Set())
  // repakxtra: file actions use this set without the built-in rows; only Enable and Disable reach a built-in, through its own switch
  const selectedFiles = useMemo(() => new Set([...selectedMods].filter(p => !isBuiltin(p))), [selectedMods])
  // repakxtra: the selection bar keeps its last count while it fades out, instead of rolling to 0
  const lastSelectionCount = useRef(0)
  if (selectedMods.size > 0) lastSelectionCount.current = selectedMods.size
  const [showBulkActions, setShowBulkActions] = useState(false)
  const [newTagInput, setNewTagInput] = useState('')
  const [allTags, setAllTags] = useState<string[]>([])
  const [filterTag, setFilterTag] = useState('')
  const tagsOff = useTagsOff() // repakxtra: Hide tag features
  useEffect(() => { if (tagsOff) setFilterTag('') }, [tagsOff]) // repakxtra: no hidden tag filter left on
  useEffect(warmPreviewsWhenIdle, []) // repakxtra: the preview reader gets ready at launch, the shaders once the app is idle
  const [filterType, setFilterType] = useState('')
  const [modDetails, setModDetails] = useState<Record<string, any>>({}) // { [path]: ModDetails }
  // Latest details for callbacks with stale closures (e.g. the file watcher's loadMods)
  const modDetailsRef = useRef(modDetails)
  modDetailsRef.current = modDetails
  // `modified_date:file_size` each mod had when its details were fetched
  const modDetailsSigRef = useRef<Record<string, string>>({})
  const toggleReloadRef = useRef<ReturnType<typeof setTimeout> | null>(null) // repakxtra: a toggle's reload if no watcher event comes
  const confirmedToggle = useRef<ConfirmedToggle | null>(null)
  const commitModDetails = (next: Record<string, any>) => {
    modDetailsRef.current = next
    setModDetails(next)
  }
  // Project Galacta mod found directly in the base game's Paks folder (outside ~mods), if any
  const [externalGalactaMod, setExternalGalactaMod] = useState<{ path: string; enabled: boolean } | null>(null)
  const [detailsLoading, setDetailsLoading] = useState(false)
  const [selectedCharacters, setSelectedCharacters] = useState<Set<string>>(new Set()) // values: character_name, '__generic', '__multi'
  const [selectedCategories, setSelectedCategories] = useState<Set<string>>(new Set()) // category strings
  const [availableCharacters, setAvailableCharacters] = useState<any[]>([])
  const [availableCategories, setAvailableCategories] = useState<string[]>([])
  const [filtersReadFor, setFiltersReadFor] = useState<string | null>(null) // repakxtra: the mods folder whose first details pass ended, so Filters stop showing skeleton rows for it
  const [showCharacterFilters, setShowCharacterFilters] = useState(false)
  const [showTypeFilters, setShowTypeFilters] = useState(false)

  // Search state with debounce
  const [searchQuery, setSearchQuery] = useState('') // Actual filter query (debounced)
  const [localSearch, setLocalSearch] = useState('') // Input value (immediate)

  const debouncedSetSearch = useDebouncedCallback((value: string) => {
    setSearchQuery(value)
  }, 300)

  const handleSearchChange = (e: ChangeEvent<HTMLInputElement>) => {
    const value = e.target.value
    setLocalSearch(value)
    debouncedSetSearch(value)
  }

  const [expandedFolders, setExpandedFolders] = useState<Set<string>>(new Set())
  const [modsToInstall, setModsToInstall] = useState<any[]>([])
  const [koBuilt, setKoBuilt] = useState<string[]>([]) // repakxtra: the files the KO Editor just built (its install card does not offer a preview for them)
  useEffect(() => { if (!panels.install) setKoBuilt([]) }, [panels.install]) // gone with the card, so a later drop of the same file ticks it again
  // Mirror of the log bus (see utils/uiLog.ts). The bus owns the entries so any
  // component can log without prop drilling; App only re-renders the drawer.
  const [modLoadingProgress, setModLoadingProgress] = useState(0) // 0-100 for progress, -1 for indeterminate
  const [isModsLoading, setIsModsLoading] = useState(false) // Track if mods are being loaded
  // Non-null only while hero portraits are downloading (see 'hero_sync_progress')
  const [heroSyncProgress, setHeroSyncProgress] = useState<{ percent: number; message: string } | null>(null)
  const [selectedFolderId, setSelectedFolderId] = useState('all')
  const [viewMode, setViewMode] = useState<ViewMode>('list') // 'grid', 'compact', 'list'
  const [contextMenu, setContextMenu] = useState<ContextMenuState | null>(null) // { x, y, mod }
  const [isLogDrawerOpen, setIsLogDrawerOpen] = useState(false)
  useConflictWatch(mods) // repakxtra
  useBrokenWatch(mods, () => detailsPass.current) // repakxtra
  useSafetyWatch(mods) // repakxtra: Ban risk badges (custom/safetyScan.tsx)
  useNexusScan(mods) // repakxtra: Nexus sources for mods installed before they were recorded, once
  const brokenVersion = useBrokenVersion() // repakxtra: the Broken filter re-runs when the verdicts land
  const nexusSources = useNexusSources() // repakxtra: and the Nexus type filter when a source is recorded
  const conflictCount = useConflictCount() // repakxtra
  reportSource.get = () => ({ mods, modDetails, launcherType, gamePath }) // repakxtra: setup report
  // repakxtra: drops every folder, hero, type, tag and search filter, but keeps checked mods and the viewed mod
  const showAll = () => {
    setSelectedFolderId('all'); setSelectedCharacters(new Set()); setSelectedCategories(new Set()); setFilterTag('')
    setLocalSearch(''); debouncedSetSearch(''); setSearchQuery('')
    let list = document.querySelector<HTMLElement>('.center-panel .mod-list-grid')
    while (list && list.scrollHeight <= list.clientHeight) list = list.parentElement
    list?.scrollTo({ top: 0 })
    if (document.activeElement?.matches('.lib-show-all:focus-visible')) searchInputRef.current?.focus() // the button goes away with what it reset
  }
  useEffect(() => { // repakxtra: P, I, B and Shift+C flip a show/hide setting: said in a toast, since the change can be out of view
    const said = (e: Event) => {
      if (fewerPopups()) return // the sound said it (uiPrefs.tsx togglePref)
      const { key, name, on } = (e as CustomEvent<PrefToggled>).detail
      const clean = key.startsWith('clean-')
      const id = alert.info(`${name} ${clean || key === 'header-icons' ? (on ? 'on' : 'off') : on ? 'shown' : 'hidden'}`, clean ? 'Change card styles in Settings > Previews.' : 'The same switch is in Settings > Library.', { duration: 4000, action: { label: 'Undo', onClick: () => { alert.dismissAlert(id); setPref(key, !on) } } }) // back to before this press, whatever came after
    }
    window.addEventListener(PREF_TOGGLED, said)
    return () => window.removeEventListener(PREF_TOGGLED, said)
  }, []) // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => { // repakxtra: a preview failure toast's Open logs
    const open = () => setIsLogDrawerOpen(true)
    window.addEventListener('repakxtra-open-logs', open)
    return () => window.removeEventListener('repakxtra-open-logs', open)
  }, [])

  const [clashes, setClashes] = useState<ClashRecord[]>([])
  const [launchSuccess, setLaunchSuccess] = useState(false)
  const [launchWaiting, setLaunchWaiting] = useState(false)
  const [characterData, setCharacterData] = useState<CharacterDataEntry[]>(characterDataStatic as CharacterDataEntry[])
  useEffect(() => discordLibrary(mods, modDetails, characterData), [mods, modDetails, characterData]) // repakxtra: count the enabled rows on screen
  const { list: builtinList, busy: builtinBusy } = useBuiltins() // repakxtra: built-in mods, listed in the Library
  const [isDragging, setIsDragging] = useState(false)
  const [renamingModPath, setRenamingModPath] = useState<string | null>(null) // Track which mod should start inline renaming
  const [newFolderPrompt, setNewFolderPrompt] = useState<NewFolderPromptState | null>(null) // {paths: []} when prompting for new folder name
  const [newTagPrompt, setNewTagPrompt] = useState<NewTagPromptState | null>(null) // { callback: (tag) => void } when prompting for new tag name
  const [newFolderFromInstall, setNewFolderFromInstall] = useState<NewFolderFromInstallState | null>(null) // { callback: (name) => void } when prompting for new folder from install panel
  const [renameFolderPrompt, setRenameFolderPrompt] = useState<RenameFolderPromptState | null>(null) // { folderId, currentName } when prompting for folder rename
  const [deleteTagConfirm, setDeleteTagConfirm] = useState<{ tag: string; modCount: number } | null>(null)

  // Update Mod State
  const [updateModState, setUpdateModState] = useState<UpdateModState>({
    isOpen: false,
    mod: null,
    newSourcePath: null,
    obfuscatePreference: null
  })
  const [promiseLoaderCount, setPromiseLoaderCount] = useState(0)
  const [promiseLoaderMessage, setPromiseLoaderMessage] = useState('Working...')

  const dropTargetFolderRef = useRef<string | null>(null)
  // repakxtra: a ref, not state, so a drop in the same frame as the last drag-over reads the target before a re-render
  const pickDropTarget = (folder: string | null) => { dropTargetFolderRef.current = folder }
  const searchInputRef = useRef<HTMLInputElement | null>(null)
  const modsGridRef = useRef<HTMLDivElement | null>(null)
  const gameRunningRef = useRef(false)
  const bypassRef = useRef(false); bypassRef.current = bypassGameRunningLock // repakxtra: live game lock for Undo toasts
  const undoBlocked = () => gameRunningRef.current && !bypassRef.current && !lockNarrowed() // repakxtra
  // repakxtra: every mod is locked while the game runs. With Galacta Mode's list read, the backend locks the loaded ones
  const lockMode = useLock().mode
  const gameLocked = gameRunning && !bypassGameRunningLock && lockMode !== 'loaded'
  setModsBlocked(undoBlocked) // repakxtra: the same guard for Setup's Ban risk and Why isn't it working? (refs keep it live)
  // repakxtra: rows change on click (custom/optimisticRows.ts); a row's details follow its new path, and a listing out may predate the change
  const moveDetails = (from: string, to: string) => {
    if (!modDetailsRef.current[from]) return
    const { [from]: d, ...rest } = modDetailsRef.current
    commitModDetails({ ...rest, [to]: d && d.mod_path ? { ...d, mod_path: to } : d })
    modDetailsSigRef.current[to] = modDetailsSigRef.current[from]
  }
  setRowHooks({ rows: f => { shownList.current = newestListing.current = null; setMods(prev => f(prev) as ModRecord[]) }, move: moveDetails })
  const lastSelectedModIndex = useRef<number | null>(null) // For Shift+click range selection
  const lastSelectedRow = useRef<{ path: string; section?: string } | null>(null) // repakxtra: that row in the loadout sections
  const filteredModsRef = useRef<ModRecord[]>([]) // Keep in sync with filteredMods for selection handler
  const sameMods = useRef<SameMod[]>([]) // repakxtra: this install's mods left out as already installed (xtra_install_same)
  const loadModsSeq = useRef(0) // repakxtra: the newest loadMods call, so a slow older one cannot overwrite it
  const loadsRunning = useRef(0) // repakxtra: loads still at work: the last one to end clears the loading state
  // repakxtra: the mods folder is listed one call at a time (oneAtATime.ts); each caller handles a failed listing itself
  const [listModsOnce] = useState(() => oneAtATime(() => invoke<ModRecord[]>('get_pak_files')))
  const newestListing = useRef<Promise<ModRecord[]> | null>(null)
  const listMods = () => { const listing = listModsOnce(); listing.catch(() => {}); markListing(listing); return (newestListing.current = listing) } // repakxtra: marked, so a change made since stays on it
  // repakxtra: one listing per install, keyed by its id; again re-lists when tags changed since, as the listing carries them
  const installListing = useRef<{ request: string; listed: Promise<ModRecord[]> } | null>(null)
  const listAfterInstall = (request?: string, again = false) => {
    const had = installListing.current
    if (request && !again && had?.request === request) return had.listed
    const listed = listMods()
    if (request) installListing.current = { request, listed }
    return listed
  }
  const clashScopeModPath = useRef<string | null>(null) // null = global clashes, path = single-mod scope
  const safeRefreshTimerRef = useRef<ReturnType<typeof setTimeout> | null>(null)
  const filtersResizeRef = useRef({ startY: 0, startHeight: 0 })

  const showPromiseTransitionLoader = (message: string) => {
    console.debug('[PromiseTransitionLoader] show', { message })
    setPromiseLoaderMessage(message)
    setPromiseLoaderCount(prev => prev + 1)
  }

  const hidePromiseTransitionLoader = () => {
    setPromiseLoaderCount(prev => {
      const next = Math.max(0, prev - 1)
      console.debug('[PromiseTransitionLoader] hide', { previous: prev, next })
      return next
    })
  }

  const withPromiseTransitionLoader = async <T,>(message: string, work: () => Promise<T>): Promise<T> => {
    showPromiseTransitionLoader(message)
    try {
      return await work()
    } finally {
      hidePromiseTransitionLoader()
    }
  }

  const scheduleSafeModsRefresh = (reason: string, delayMs = 450) => {
    if (safeRefreshTimerRef.current) {
      clearTimeout(safeRefreshTimerRef.current)
    }

    safeRefreshTimerRef.current = setTimeout(async () => {
      console.debug('[SafeModsRefresh] Running delayed refresh', { reason, delayMs })
      try {
        const refreshedMods = await loadMods()
        console.debug('[SafeModsRefresh] Delayed refresh complete', {
          reason,
          refreshedModsCount: refreshedMods.length
        })
      } catch (error) {
        console.error('[SafeModsRefresh] Delayed refresh failed', { reason, error })
      } finally {
        safeRefreshTimerRef.current = null
      }
    }, delayMs)
  }

  useEffect(() => {
    return () => {
      if (safeRefreshTimerRef.current) {
        clearTimeout(safeRefreshTimerRef.current)
        safeRefreshTimerRef.current = null
      }
    }
  }, [])

  // Bulk delete state
  const [isDeletingBulk, setIsDeletingBulk] = useState(false)
  const deleteBulkTimeoutRef = useRef<ReturnType<typeof setTimeout> | null>(null)


  const alert = useAlert();
  useSoundBankToast(mods, gamePath, alert) // repakxtra: a sound mod came on whose bank another one uses
  useStretchToasts(alert)
  useScanProgress() // repakxtra: the background mod checks' progress line
  useGameUpdateWatch(alert, isModsLoading, mods.length, () => { showAll(); setModState('broken') }) // repakxtra: game update notice
  useUsmapWatch() // repakxtra: checks and built-ins again once this game build's USMAP is out

  // repakxtra: the VFX Updater window (custom/vfx/), a mod handed over when given
  useEffect(() => { // repakxtra: the Mod Updater window failing to open, from any button that opens it
    const failed = (e: Event) => alert.error('Mod Updater did not open', String((e as CustomEvent).detail), { action: { label: 'Try again', onClick: () => { void openVfxWindow() } } })
    window.addEventListener(VFX_WINDOW_FAILED, failed)
    return () => window.removeEventListener(VFX_WINDOW_FAILED, failed)
  }, [])
  const openVfxUpdaterWindow = (modPath?: string | null) =>
    fixInVfxWindow(modPath ? [modPath] : [], false).catch(e => { console.error('[VFX] Window error:', e); alert.error('Mod Updater did not open', String(e), { action: { label: 'Try again', onClick: () => openVfxUpdaterWindow(modPath) } }) }) // repakxtra: said, not only logged

  const openAssetExplorerWindow = async () => {
    try {
      const { WebviewWindow } = await import('@tauri-apps/api/webviewWindow')
      const existing = await WebviewWindow.getByLabel('asset-explorer')
      if (existing) {
        await raiseWindow(existing) // repakxtra
        return
      }

      const explorerWindow = new WebviewWindow('asset-explorer', {
        url: '/asset-explorer',
        title: `${APP_NAME} - Asset Explorer`,
        width: 1320,
        height: 820,
        minWidth: 900,
        minHeight: 560,
        center: true,
        resizable: true,
        decorations: false,
        visible: false, // repakxtra: shown once it has the Window opacity (xtra_opacity.rs)
      })

      explorerWindow.once('tauri://error', (e) => {
        console.error('[AssetExplorer] Failed to create window:', e)
        alert.error('Asset Explorer did not open', String(e.payload ?? e), { action: { label: 'Try again', onClick: () => { void openAssetExplorerWindow() } } }) // repakxtra
      })
    } catch (e) {
      console.error('[AssetExplorer] Window error:', e)
      alert.error('Asset Explorer did not open', String(e), { action: { label: 'Try again', onClick: () => { void openAssetExplorerWindow() } } }) // repakxtra
    }
  }

  // Opens the explorer filtered to the given mods. A window that is already up
  // gets an event; a cold start reads the prefill key, since it cannot listen yet.
  const handleShowInAssetExplorer = async (modPaths: string[]) => {
    if (modPaths.length === 0) return

    try {
      const { WebviewWindow } = await import('@tauri-apps/api/webviewWindow')
      const existing = await WebviewWindow.getByLabel('asset-explorer')
      if (existing) {
        const { emitTo } = await import('@tauri-apps/api/event')
        await emitTo('asset-explorer', 'main:show-mod-assets', { modPaths })
        await raiseWindow(existing) // repakxtra
        return
      }
    } catch (e) {
      console.error('[AssetExplorer] Failed to focus mods:', e)
    }

    localStorage.setItem(ASSET_EXPLORER_FOCUS_MOD_KEY, JSON.stringify(modPaths))
    await openAssetExplorerWindow()
  }

  const handleSendToVfxUpdater = async (mod: ModRecord | null) => {
    if (!mod) return

    const utocPath = typeof mod.utoc_path === 'string' && mod.utoc_path.length > 0
      ? mod.utoc_path
      : null

    if (!utocPath) {
      alert.warning('No .utoc file', 'This mod has no .utoc file for the Mod Updater to read.')
      return
    }

    await openVfxUpdaterWindow(mod.path)
  }

  // Global tooltips - replaces native browser tooltips with styled ones
  useGlobalTooltips();

  // Unified file drop handler function
  const installOpen = useRef(false); installOpen.current = panels.install // repakxtra: read by the drop listener's old closure
  const handleFileDrop = async (paths: string[], asMods = false) => {
    if (!paths || paths.length === 0) return
    // repakxtra: the drop's Quick Organize folder is read before the first await, so a later drag cannot change it
    const targetFolder = dropTargetFolderRef.current
    pickDropTarget(null)
    // repakxtra: decided before the first await, since the first-run drop listener may end its page meanwhile
    if (!asMods && await installDroppedKit(paths, alert, installOpen.current)) return
    paths = await stageOffFiles(paths) // repakxtra: .pak.off sets install like .pak
    console.log('Dropped items:', paths)

    // repakxtra: a dropped archive's loader copy is skipped; Setup alone installs and updates the loader

    // Check if we should quick-organize to a folder (read at the top, before the awaits)
    if (targetFolder) {
      // Special case: user dropped on "New Folder" target
      if (targetFolder === '__NEW_FOLDER__') {
        // Show the custom folder name prompt modal
        setNewFolderPrompt({ paths })
        return
      }

      // Check if any dropped items are folders with uassets that need proper processing
      try {
        const modsData = await invoke('parse_dropped_files', { paths }) as DroppedModParse[]
        invoke('forget_unpacked_archives').catch(() => undefined) // repakxtra: quick organize unpacks on its own, the drop's unpacked archives go
        const hasFolderWithUassets = modsData.some((mod: DroppedModParse) =>
          mod.is_dir === true && mod.contains_uassets !== false
        )

        if (hasFolderWithUassets) {
          // Cancel quick-organize and show alert
          alert.warning(
            'Folder mods cannot be quick-organized',
            'Folder mods with UAssets need to be processed. Drop them on the Install Mods area.',
            { duration: 8000 }
          )
          return
        }
      } catch (parseError) {
        console.error('Parse error during quick organize check:', parseError)
        // If parsing fails, we still try quick organize (might be simple PAK files)
      }

      // Quick organize: directly install to the folder without showing install panel
      console.log('Quick organizing to folder:', targetFolder)

      const pathCount = paths.length
      const pathsCopy = [...paths]
      const folderName = targetFolder

      // Start progress bar (indeterminate since quick_organize doesn't report progress)
      setIsModsLoading(true)
      setModLoadingProgress(-1)

      // Use promise toast for loading state and result
      alert.promise(
        (async () => {
          try {
            await quickInstall({ paths: pathsCopy, targetFolder: folderName })
            await loadMods()
            await loadFolders()
            setStatus(`Installed ${plural(pathCount, 'item')} to ${folderName}`)

            // Show warning after success if game is running
            if (gameRunningRef.current) {
              alert.warning(
                'Game running',
                'Mods installed, but changes will only take effect after restarting the game.',
                { duration: 8000 }
              )
            }

            return { count: countModsInPaths(pathsCopy), folder: folderName }
          } finally {
            setIsModsLoading(false)
            setModLoadingProgress(0)
          }
        })(),
        {
          loading: {
            title: 'Quick installing',
            description: `Copying ${plural(pathCount, 'file')} to "${folderName}"...`
          },
          success: (result) => ({
            title: 'Installation complete',
            description: `Installed ${plural(result.count, 'mod')} to "${result.folder}"`
          }),
          error: (err) => ({
            title: 'Installation failed',
            description: String(err)
          })
        }
      )

      return
    }

    try {
      setStatus('Processing dropped items...')
      const modsData = await invoke('parse_dropped_files', { paths }) as DroppedModParse[]
      if (!modsData || modsData.length === 0) {
        setStatus('No installable mods found in dropped items')
        return
      }
      setStatus(`Found ${modsData.length} mod(s) in the dropped items`) // repakxtra: "Processing..." stayed after the install was cancelled

      // repakxtra: raw paks (audio, config) open the same install dialog as every other drop, loadouts included. The old
      // Quick Copy overlay stood here. Their rows install as plain copies (no repak, legacy), see InstallPanel's initialSetting
      // Normal drop: show install panel
      if (panelsRef.current.install) {
        setModsToInstall(prev => [...prev, ...modsData])
      } else {
        setModsToInstall(modsData)
        setPanel('install', true)
      }
    } catch (error) {
      console.error('Parse error:', error)
      setStatus(`Error parsing dropped items: ${error}`)
      alert.error('Could not read the dropped files', String(error)) // repakxtra: a toast, not only the log bar's status line
    }
  }
  const handleMergeHybrid = async (path1: string, path2: string) => {
    try {
      const mergedModsData = await invoke('merge_mods_for_hybrid', { path1, path2 }) as DroppedModParse[]
      if (mergedModsData && mergedModsData.length > 0) {
        setModsToInstall(mergedModsData)
      }
    } catch (error) {
      console.error('Failed to merge mods:', error)
      setStatus(`Error merging hybrid mods: ${error}`)
      alert.error('Could not merge the mods', String(error)) // repakxtra: a toast, not only the log bar's status line
    }
  }


  const conflictsAt = useRef<string | null>(null) // repakxtra: the mod Check conflicts opens at (a Conflict badge)
  const handleCheckClashes = async (at?: string) => {
    try {
      await withPromiseTransitionLoader('Checking conflicts...', async () => {
        console.debug('[Conflicts] Starting global conflict check')
        setStatus('Checking for clashes...')
        clashScopeModPath.current = null
        conflictsAt.current = at ?? null // repakxtra
        const result = await invoke('check_mod_clashes') as any
        setClashes(result)
        setPanel('clash', true)
        setStatus(`Found ${result.length} ${result.length === 1 ? 'clash' : 'clashes'}`) // repakxtra: one clash, not 1 clashes
        console.debug('[Conflicts] Global conflict check completed', { count: Array.isArray(result) ? result.length : 0 })
      })
    } catch (error) {
      setStatus('Error checking clashes: ' + error)
      alert.error('Conflict check failed', String(error)) // repakxtra: a toast, not only the log bar's status line
      uiLog.error('Conflicts', `Conflict check failed: ${error}`)
    }
  }

  // repakxtra: the start-up check retries at 8, 25, 60 and 180 s, and a found update is never hidden by a later check
  const foundUpdate = useRef<any>(null)
  const checkingUpdate = useRef(false)
  const handleCheckForUpdates = async (silent = false, attempt = 0) => {
    if (foundUpdate.current) {
      if (!silent) {
        setUpdateInfo(foundUpdate.current);
        setShowUpdateModal(true);
      }
      return;
    }
    if (checkingUpdate.current) return;
    checkingUpdate.current = true;
    setIsCheckingUpdates(true);
    try {
      const result = await invoke('check_for_updates') as any;
      if (result) {
        foundUpdate.current = result;
        setUpdateInfo(result);
        // repakxtra: with Install updates automatically on, the start-up check downloads silently; the restart stays the player's click
        if (silent && prefOn('auto-update') && result.asset_url && result.asset_name) {
          try {
            const path = await invoke<string>('download_update', { assetUrl: result.asset_url, assetName: result.asset_name });
            setDownloadedUpdatePath(path);
            alert.info(`${APP_NAME} v${result.latest} is ready`, 'Restart to finish the update.', { duration: 0, action: { label: 'Restart now', onClick: () => { void invoke('apply_update', { downloadedPath: path }).catch(e => alert.error('Update failed', String(e))) } } });
            return;
          } catch (error) {
            uiLog.warn('Update', `Automatic download failed: ${error}`); // the dialog then, where Download can be tried again
            setUpdateDownloadProgress(null); // not its half-filled bar: the dialog shows Download update again
          }
        }
        setShowUpdateModal(true);
        console.debug('[Updates] Update available, opening UpdateAppModal', { latest: result.latest });
      } else if (!silent) {
        alert.success('Up to date', 'You are running the latest version.');
      }
    } catch (error) {
      uiLog.warn('Update', `Update check failed: ${error}`);
      const retry = [8, 25, 60, 180][attempt]
      if (silent && retry) setTimeout(() => { void handleCheckForUpdates(true, attempt + 1) }, retry * 1000)
      if (!silent) {
        alert.error('Update check failed', String(error));
      }
    } finally {
      checkingUpdate.current = false;
      setIsCheckingUpdates(false);
    }
  };

  const handleViewChangelog = async () => {
    try {
      console.debug('[Changelog] Manual changelog open requested from settings');
      const release = await latestRelease(); // repakxtra: repakxtra's own newest release, not upstream's
      if (!release) {
        alert.error('Changelog unavailable', 'Could not fetch latest changelog right now.');
        return;
      }
      const releaseBody = String(release?.body || '').trim();

      if (!releaseBody) {
        alert.info('No changelog', 'No changelog content was found for the latest release.');
        return;
      }

      setChangelogContent(releaseBody);
      setChangelogVersion(release.tag_name); // repakxtra
      setShowChangelogModal(true);
      console.debug('[Changelog] Opened changelog modal from settings', {
        bodyLength: releaseBody.length,
        tag: release?.tag_name
      });
    } catch (error) {
      console.error('[Changelog] Failed to open latest changelog from settings:', error);
      alert.error('Changelog failed', String(error));
    }
  };

  const handleDownloadUpdate = async () => {
    if (!updateInfo?.asset_url || !updateInfo?.asset_name) {
      // No direct download available, open release page
      if (updateInfo?.url) {
        const { open: openUrl } = await import('@tauri-apps/plugin-shell');
        await openUrl(updateInfo.url);
      }
      return;
    }

    try {
      const path = await invoke('download_update', {
        assetUrl: updateInfo.asset_url,
        assetName: updateInfo.asset_name
      }) as string;
      setDownloadedUpdatePath(path);
    } catch (error) {
      console.error('Download failed:', error);
      alert.error('Download failed', String(error));
    }
  };

  const handleApplyUpdate = async () => {
    if (!downloadedUpdatePath) return;

    try {
      console.debug('[Updates] Applying update and handing off to backend auto-exit flow', { downloadedUpdatePath });
      await invoke('apply_update', { downloadedPath: downloadedUpdatePath });
    } catch (error) {
      console.error('Apply update failed:', error);
      alert.error('Update failed', String(error));
    }
  };

  const handleCancelUpdate = async () => {
    // repakxtra: a finished download survives closing the dialog, since the auto-update toast and Check now point at it
    if (downloadedUpdatePath) { setShowUpdateModal(false); return }
    try {
      await invoke('cancel_update_download');
    } catch (e) {
      console.warn('Cancel cleanup failed:', e);
    }
    setUpdateInfo(null);
    setUpdateDownloadProgress(null);
    setDownloadedUpdatePath(null);
    setShowUpdateModal(false);
  };

  const handleCheckSingleModClashes = async (mod: ModRecord) => {
    try {
      await withPromiseTransitionLoader('Checking conflicts...', async () => {
        console.debug('[Conflicts] Starting single-mod conflict check', { modPath: mod.path })
        setStatus(`Checking conflicts for ${mod.customName || mod.mod_name || 'mod'}...`)
        clashScopeModPath.current = mod.path
        conflictsAt.current = null // repakxtra
        const conflicts = await invoke('check_single_mod_conflicts', { modPath: mod.path }) as SingleModConflict[]

        // Transform SingleModConflict objects to ModClash format for the ClashPanel
        // Backend SingleModConflict: { conflicting_mod_path, conflicting_mod_name, overlapping_files, ... }
        // Frontend ModClash expected: { file_path, mod_paths: [path1, path2] }

        const fileMap = new Map<string, Set<string>>() // file_path -> Set(mod_paths)

        if (conflicts && conflicts.length > 0) {
          conflicts.forEach((conflict: SingleModConflict) => {
            conflict.overlapping_files.forEach((file: string) => {
              if (!fileMap.has(file)) {
                fileMap.set(file, new Set())
              }
              const fileMods = fileMap.get(file)
              if (!fileMods) return
              // Add both the checked mod and the conflicting mod
              fileMods.add(mod.path)
              fileMods.add(conflict.conflicting_mod_path)
            })
          })
        }

        const transformedClashes: ClashRecord[] = Array.from(fileMap.entries()).map(([file_path, modPathsSet]) => ({
          file_path,
          mod_paths: Array.from(modPathsSet)
        }))

        setClashes(transformedClashes)
        setPanel('clash', true)
        setStatus(`Found ${transformedClashes.length} conflicts for this mod`)
        console.debug('[Conflicts] Single-mod conflict check completed', {
          modPath: mod.path,
          count: transformedClashes.length
        })
      })
    } catch (error) {
      setStatus('Error checking mod conflicts: ' + error)
      alert.error('Conflict check failed', String(error)) // repakxtra: a toast, not only the log bar's status line
      console.error('[Conflicts] Single-mod conflict check failed:', error)
    }
  }

  // repakxtra: priority 1 is _9999999_P (0 is Unranked); special sets or clears only the leading !
  const handleSetPriority = async (modPath: string, priority: number, special?: boolean, onMoved?: (to: string) => void) => {
    if (gameLocked && !(await gameClosed('change its priority'))) return // repakxtra: waits for the game to close, then goes on (custom/opDialogs.tsx)
    // repakxtra: the row shows the new priority (and Special) on click, and goes back on a Cancel or a failure (custom/optimisticRows.ts)
    const shown = special === undefined ? modPath : specialPath(modPath, special)
    const row = changeRows(mods, [{ path: modPath, set: { priority, ...(shown !== modPath ? { path: shown } : {}) } }])
    let settled = false
    try {
      const changed = await runOp('change its priority', () => invoke<string>('set_mod_priority', { modPath, priority, special }), { modes: false }) // repakxtra: game open or file in use asks
      if (!changed) { row.undo(); alert.error('Priority not changed', 'It stays as it was.'); return } // repakxtra
      if (changed.value) settleRow(row.applied[0]?.at ?? modPath, changed.value, { priority }) // repakxtra: the file's real new name
      row.done(); settled = true
      if (changed.value) setSelectedMod(now => (now && now.path === modPath ? { ...now, path: changed.value, priority } : now)) // the details panel follows
      if (changed.value && changed.value !== modPath) {
        onMoved?.(changed.value)
        if (clashScopeModPath.current && modId(clashScopeModPath.current) === modId(modPath)) clashScopeModPath.current = changed.value
        const oldKey = nameKey(modPath), newKey = nameKey(changed.value)
        renameSource(oldKey, newKey) // repakxtra: its Nexus source follows a ! change
        if (oldKey !== newKey) refreshPreviewsAfterRename(oldKey, newKey) // repakxtra: preview images follow on disk, refresh cache
      }
      setStatus(special !== undefined ? `Special (!) turned ${special ? 'on' : 'off'}` : priority ? `Priority set to ${priority}` : 'Priority set to Unranked')
      // repakxtra: the folder watcher's event reloads the list; the details panel followed the new file name above

      // Refresh clash list if panel is open
      if (panels.clash) {
        if (clashScopeModPath.current) {
          // repakxtra: the scoped mod by its own path (kept through a rename above), never by its name alone
          const scopeId = modId(clashScopeModPath.current)
          const freshMods = await invoke('get_pak_files') as any
          const scopeMod = freshMods.find((m: ModRecord) => modId(m.path) === scopeId)
          if (scopeMod) {
            await handleCheckSingleModClashes(scopeMod)
          }
        } else {
          const result = await invoke('check_mod_clashes') as any
          setClashes(result)
        }
      }
    } catch (error) {
      if (!settled) row.undo() // repakxtra: not after the change went through (a clash refresh failed)
      setStatus('Error setting priority: ' + error)
      alert.error('Priority not changed', String(error)) // repakxtra: a toast, not only the log bar's status line
    }
  }

  const handleSetParallelProcessing = async (enabled: boolean) => {
    try {
      // Optimistically update UI
      setParallelProcessing(enabled);

      // Try to call backend
      await invoke('set_parallel_processing', { enabled });

      setStatus(enabled ? 'Higher CPU and memory use on' : 'Higher CPU and memory use off'); // repakxtra: the setting's own name
    } catch (error) {
      console.warn('Backend command for parallel processing failed (expected):', error);
      // We don't revert state here because this is a placeholder feature on frontend
      // and backend might not exist yet. We keep the UI toggle working.
    }
  };

  const handleModSelect = (mod: ModRecord) => {
    if (isBuiltin(mod.path)) { revealBuiltin(mod.builtin); return } // repakxtra: customized on Home
    const isViewed = selectedMod?.path === mod.path
    setSelectedMod(mod)
    if (!autoOpenDetails) return
    if (!isRightPanelOpen) {
      // repakxtra: opening at once moved the row under the second click, so renaming needed a third click
      window.setTimeout(() => {
        if (document.querySelector('.mod-rename-input')) return
        setLeftPanelWidth(lastPanelWidth > 60 ? lastPanelWidth : 70)
        setIsRightPanelOpen(true)
      }, 260)
    } else if (isViewed) {
      // Clicking the card already on show closes the panel again
      setLastPanelWidth(leftPanelWidth)
      setLeftPanelWidth(100)
      setIsRightPanelOpen(false)
    }
  }

  // Double-clicking an asset in the Asset Explorer window selects the mod it
  // came from here. Active filters are cleared first: landing on a selection
  // the list is currently filtering out would look like nothing happened.
  useEffect(() => {
    let unlisten: (() => void) | null = null
    let cancelled = false

    listen('asset-explorer:reveal-mod', (event: any) => {
      const modPath = event?.payload?.modPath
      if (typeof modPath !== 'string') return

      showInLibrary([modPath]) // repakxtra: the one jump (jumpToMods), which finds a mod switched since too
      if (!isRightPanelOpen) {
        setLeftPanelWidth(lastPanelWidth > 60 ? lastPanelWidth : 70)
        setIsRightPanelOpen(true)
      }
      setStatus(`Selected ${modPath.split(/[/\\]/).pop()}`)
    }).then(fn => {
      if (cancelled) fn()
      else unlisten = fn
    })

    return () => {
      cancelled = true
      if (unlisten) unlisten()
    }
  }, [isRightPanelOpen, lastPanelWidth])

  useEffect(() => forgetKoMods(), [mods]) // repakxtra: a reread mods folder (Replace file, an install) is checked for KO mods again

  const handleContextMenu = (e: React.MouseEvent, mod: ModRecord) => {
    if (isBuiltin(mod.path)) { e.preventDefault(); return } // repakxtra: no file actions on a built-in
    e.preventDefault()
    // repakxtra: Shift+F10 or the Menu key (not a right click) opens it under the row's name
    const row = e.button !== 2 ? e.currentTarget.getBoundingClientRect() : null
    const koWait = knownKoMod(mod.path) === undefined // repakxtra: a KO prompt mod gets Open in KO Editor
    setContextMenu({
      x: row ? row.left + 16 : e.clientX,
      y: row ? row.top + Math.min(row.height, 40) : e.clientY,
      mod,
      koWait,
      ko: knownKoMod(mod.path)
    })
    // reading the mod's file list takes milliseconds: the menu shows at most 150 ms later, the row only from the next open then
    if (!koWait) return
    // the menu's own Esc and outside click are not there yet: these stand in for them while it waits
    const cancel = (ev: Event) => {
      if (ev instanceof KeyboardEvent) { if (ev.key !== 'Escape') return; ev.stopPropagation() }
      off(); setContextMenu(c => (c?.mod?.path === mod.path && c.koWait ? null : c))
    }
    const off = () => { window.removeEventListener('keydown', cancel, true); window.removeEventListener('pointerdown', cancel, true) }
    window.addEventListener('keydown', cancel, true); window.addEventListener('pointerdown', cancel, true)
    void Promise.race([checkKoMod(mod.path), new Promise<undefined>(r => setTimeout(r, 150))]) // the answer itself: a reload may clear the cache meanwhile
      .then(ko => { off(); setContextMenu(c => (c?.mod?.path === mod.path && c.koWait ? { ...c, koWait: false, ko } : c)) })
  }

  const handleFolderContextMenu = (e: React.MouseEvent, folder: FolderRecord) => {
    e.preventDefault()
    setContextMenu({
      x: e.clientX,
      y: e.clientY,
      folder
    })
  }

  // repakxtra: a loadout row's menu acts on that row alone, whatever is selected in the Library
  const menuSelection = contextMenu?.fromLoadout ? new Set<string>() : selectedFiles
  const closeContextMenu = () => {
    setContextMenu(null)
  }

  // The details panel holds its own copy of the record, so a mod that leaves the list —
  // bulk delete, a folder delete, or a deletion on disk — has to be dropped explicitly.
  // Skipped mid-load: toggle and rename change a mod's path and re-point the panel
  // themselves, and the list is briefly out of step with the selection while they do.
  useEffect(() => {
    if (isModsLoading || !selectedMod) return
    if (mods.some(m => m.path === selectedMod.path)) return
    if (isPending(selectedMod.path)) return // repakxtra: its row changed on click; the handler moves the panel once the file has
    // A toggle renames the file; follow it instead of dropping the panel
    const toggled = mods.find(m => m.path === flippedPath(selectedMod.path)) ?? mods.find(m => modBase(m.path) === modBase(selectedMod.path)) // repakxtra
    setSelectedMod(toggled ?? null)
  }, [mods, selectedMod, isModsLoading])

  // Bulk Delete Handlers
  const warnBuiltinDelete = () => alert.warning('Built-in mods are not deleted', 'Turn them off with their switch instead.')
  const handleBulkDelete = async () => {
    if (selectedFiles.size === 0) { // repakxtra: only built-ins checked: they are turned off, never deleted
      if (selectedMods.size) warnBuiltinDelete()
      return
    }
    if (gameLocked && !(await gameClosed(`delete ${plural(selectedFiles.size, 'mod')}`))) return // repakxtra: waits for the game to close, then goes on (custom/opDialogs.tsx)

    // repakxtra: the rows go on click, and one that was not deleted (a failure, or Cancel) comes back (custom/optimisticRows.ts)
    const modPaths = Array.from(selectedFiles)
    const gone = dropRows(mods, modPaths)
    const checked = selectedMods, viewed = selectedMod
    setSelectedMods(new Set())
    if (viewed && modPaths.includes(viewed.path)) setSelectedMod(null)
    let deletedPaths: TrashedMod[] = []
    try {
      setStatus(`Deleting ${selectedFiles.size} mods...`)

      let deletedCount = 0
      deletedPaths = [] // repakxtra: one trash id per deletion
      let errors: string[] = []

      for (const path of modPaths) {
        try {
          // Find mod details to check if it's a folder mod or regular file
          // If we don't have details, try delete_mod anyway
          const trashId = crypto.randomUUID() // repakxtra
          if (!(await runOp('delete this mod', () => invoke('delete_mod', { path: path, trashId }), { modes: false }))) break // repakxtra: game open or file in use asks, Cancel stops the rest
          deletedCount++
          deletedPaths.push({ id: trashId, path }) // repakxtra
        } catch (e) {
          console.error(`Failed to delete ${path}:`, e)
          errors.push(path)
        }
      }

      if (errors.length > 0) {
        alert.warning(
          'Not every mod was deleted',
          `Deleted ${plural(deletedCount, 'mod')}. ${plural(errors.length, 'mod')} could not be deleted.`
        )
      }
      offerUndoDelete(alert, deletedPaths, loadMods, undoBlocked) // repakxtra
      // repakxtra: the folder watcher's event reloads the list
      void loadFolders()
    } catch (e) {
      console.error('Bulk delete failed:', e)
      setStatus('Bulk delete failed: ' + e)
      alert.error('Mods not deleted', String(e))
    } finally {
      // repakxtra: the ones still there come back, checked as they were
      const done = new Set(deletedPaths.map(d => d.path))
      const kept = modPaths.filter(p => !done.has(p))
      gone.undo(p => !done.has(p))
      gone.done()
      if (kept.length) {
        setSelectedMods(prev => new Set([...prev, ...kept.filter(p => checked.has(p))]))
        if (viewed && kept.includes(viewed.path)) setSelectedMod(now => now ?? viewed)
      }
    }
  }

  const handleBulkDeleteDown = (e: React.PointerEvent<HTMLElement> | React.KeyboardEvent<HTMLElement>) => {
    e.preventDefault()
    e.stopPropagation()
    if (!holdToDelete) return // repakxtra: without hold, Delete acts on click (release, Enter or Space)
    setIsDeletingBulk(true)
    deleteBulkTimeoutRef.current = setTimeout(() => {
      handleBulkDelete()
      setIsDeletingBulk(false)
    }, 2000)
  }

  const handleBulkDeleteUp = (e?: React.SyntheticEvent) => {
    e?.preventDefault()
    e?.stopPropagation()
    setIsDeletingBulk(false)
    if (deleteBulkTimeoutRef.current) clearTimeout(deleteBulkTimeoutRef.current)
  }

  const handleBulkToggle = async (enable: boolean) => {
    if (selectedMods.size === 0) return
    if (gameLocked && !(await gameClosed(`turn ${enable ? 'on' : 'off'} ${plural(selectedMods.size, 'mod')}`))) return // repakxtra: waits for the game to close, then goes on (custom/opDialogs.tsx)
    const targetMods = mods.filter(m => selectedMods.has(m.path) && m.enabled !== enable)
    // repakxtra: checked built-ins switch alongside the mods, not after them, since a build takes a while
    const builtinTargets = builtinList.filter(b => selectedMods.has(b.path) && b.on !== enable && !builtinBusy.has(b.id))
    // after the mods: a selection the game refuses switches nothing, built-ins included
    const switchBuiltins = () => void (async () => { for (const b of builtinTargets) await toggleBuiltin(b.id, enable, alert) })()
    if (targetMods.length === 0) { switchBuiltins(); return }

    // repakxtra: the rows switch on click and the checked rows follow them; what did not switch goes back (custom/optimisticRows.ts)
    const to = new Map(targetMods.map(m => [m.path, flippedPath(m.path)] as const))
    const flip = changeRows(mods, targetMods.map(m => ({ path: m.path, set: { path: to.get(m.path)!, enabled: enable } })))
    const follow = (paths: Map<string, string>) => setSelectedMods(prev => new Set([...prev].map(p => paths.get(p) ?? p)))
    follow(to)
    const back = new Set<string>() // the old paths of rows put back
    const putBack = (paths: string[]) => {
      const b = paths.filter(p => to.has(p) && !back.has(p))
      if (!b.length) return
      b.forEach(p => back.add(p))
      flip.undo(p => b.includes(p))
      follow(new Map(b.map(p => [to.get(p)!, p] as const)))
    }
    // the details panel follows a switched mod once its file is there
    const panelFollows = () => setSelectedMod(now => (now && to.has(now.path) && !back.has(now.path) ? { ...now, path: to.get(now.path)!, enabled: enable } : now))

    try {
      setStatus(`${enable ? 'Enabling' : 'Disabling'} ${targetMods.length} mods...`)
      let count = 0
      const keptOff: { path: string; reason: string }[] = [] // repakxtra

      // repakxtra: the selection switches whole: one mod the game has loaded refuses all of it, before any file moves
      let refused = '' // a refusal the backend sends no toast for (a backup running, Repak X open): one notice says it
      let builtinsSent = false
      let left = targetMods.map(m => m.path)
      while (left.length) {
        const sent = left
        try {
          const r = await runOp(`turn ${enable ? 'on' : 'off'} ${plural(sent.length, 'mod')}`, () => invoke<{ path: string; error: string }[]>('xtra_toggle_mods', { modPaths: sent, also: builtinsSent ? [] : builtinTargets.map(b => b.path) }), { modes: false }) // game open or a mod loaded asks, Cancel changes nothing
          left = []
          if (!r) { putBack(sent); refused ||= 'Cancelled.'; break }
          if (!builtinsSent) { builtinsSent = true; switchBuiltins() }
          count += sent.length - r.value.length
          const failedNow = new Set(r.value.map(f => f.path))
          flip.settleSkipped(p => sent.includes(p) && !failedNow.has(p)) // a row that could not move at the start (the other copy was there)
          for (const { path, error } of r.value) {
            const why = blockedReason(error) // turned off because it can crash the game
            if (why) keptOff.push({ path, reason: why })
            else { console.error(`Failed to toggle ${path}:`, error); uiLog.error('Mods', `Could not turn ${enable ? 'on' : 'off'} ${nameKey(path)}: ${error}`) }
          }
          // a file another program holds: asked for those, Retry sends just them again (their rows stay switched meanwhile)
          const held = r.value.filter(f => opKind(f.error))
          if (held.length && await retryAfter(held[0].error, `turn ${enable ? 'on' : 'off'} this mod`)) left = held.map(f => f.path)
          putBack(r.value.map(f => f.path).filter(p => !left.includes(p)))
        } catch (e) {
          left = []
          refused = opText(e)
          putBack(sent)
        }
      }
      flip.done()
      panelFollows()
      showKeptOff(alert, keptOff, loadMods) // repakxtra
      // repakxtra: a refusal is said once with how far it got (any other failure had the backend's own toast, and Logs)
      if (refused) alert.error(`Turned ${enable ? 'on' : 'off'} ${count} of ${plural(targetMods.length, 'mod')}`, `${refused} The rest were not changed.`)

      setStatus(`Turned ${enable ? 'on' : 'off'} ${count} of ${plural(targetMods.length, 'mod')}.`)
      // repakxtra: the folder watcher's event does the one reload. Only a listing knows a mod the game loaded meanwhile
      // (it stayed switched), or where an older X.pak.pak came on (xtra_bundle.rs flipped)
      if (someStayed(refused) || [...to.keys()].some(p => !back.has(p) && /\.pak\.bak_repak$/i.test(p))) void loadMods()
      if (toggleReloadRef.current) clearTimeout(toggleReloadRef.current)
      toggleReloadRef.current = setTimeout(() => { toggleReloadRef.current = null; void loadMods() }, 3000)
    } catch (e) {
      flip.done()
      void loadMods() // repakxtra: an unexpected failure part way: the files say which switched
      console.error('Bulk toggle failed:', e)
      setStatus('Bulk toggle failed: ' + e)
      alert.error('Mods not switched', String(e))
    }
  }

  const handleExtractAssets = async (mod: ModRecord) => {
    try {
      const destFolder = await open({
        directory: true,
        multiple: false,
        title: 'Select destination folder for extracted assets'
      })
      if (!destFolder) return

      let modPath = mod.path
      if (mod.is_iostore && mod.utoc_path) {
        modPath = mod.utoc_path
      }

      setStatus('Extracting assets...')
      setModLoadingProgress(-1)
      setIsModsLoading(true)

      const unlistenProgress = await listen('extraction_progress', (event: any) => {
        const p = event.payload
        if (p.status === 'extracting') {
          setStatus(`Extracting assets: ${p.current_file}`)
        }
      })

      try {
        const fileCount = await invoke('extract_mod_assets', {
          modPath,
          destPath: destFolder
        })
        alert.success('Extraction complete', `Extracted ${fileCount} assets.`)
        setStatus(`Extracted ${fileCount} assets`)

        const modName = modStem(modPath.split(/[/\\]/).pop() || '')
        await invoke('open_in_explorer', { path: `${destFolder}\\${modName}` })
      } finally {
        unlistenProgress()
        setIsModsLoading(false)
        setModLoadingProgress(0)
      }
    } catch (e) {
      console.error('Failed to extract assets:', e)
      alert.error('Extraction failed', String(e))
      setStatus('Extraction failed')
      setIsModsLoading(false)
      setModLoadingProgress(0)
    }
  }

  // Update Mod Handlers
  const handleInitiateUpdate = async (mod: ModRecord | null) => {
    if (!mod) return

    try {
      console.debug('[UpdateMod] Opening source picker', { modPath: mod.path })
      const selected = await open({
        multiple: false,
        filters: [{
          name: 'Mod files',
          extensions: ['pak', 'zip', 'rar', '7z']
        }]
      })

      if (selected) {
        // No persisted global obfuscate preference exists; default to false
        // (same behavior as the Install panel). The modal lets the user override.
        setUpdateModState({
          isOpen: true,
          mod: mod,
          newSourcePath: selected,
          obfuscatePreference: false
        })
        console.debug('[UpdateMod] Update modal opened', { modPath: mod.path, selectedPath: selected })
      }
    } catch (e) {
      console.error('Failed to select update file:', e)
      alert.error('Selection failed', `Could not open file picker: ${e}`)
    }
  }

  // repakxtra: `direct` is a Nexus one-click update (custom/nexus.tsx), with no file picker or dialog
  const handleConfirmUpdate = async (preserveName: boolean, obfuscate: boolean, direct?: { mod: ModRecord; newSourcePath: string; expect?: SoundStamp }) => {
    const { mod, newSourcePath } = direct ?? updateModState
    if (!mod || !newSourcePath) return

    // Close modal first
    setUpdateModState(prev => ({ ...prev, isOpen: false }))

    // repakxtra: an install or update still running: this one waits its turn, its own toast says so (custom/modOpLine.ts)
    const waiting = inLine() > 0 ? alert.showAlert({ color: 'default', title: 'Updating mod', description: `${mod.custom_name || nameKey(mod.path)}, waiting for the one before`, isLoading: true, duration: 0 }) : -1
    await takeTurn(async () => {
    if (waiting >= 0) alert.dismissAlert(waiting)
    try {
      setStatus(`Updating ${mod.custom_name || 'mod'}...`)
      discordBusy('Updating a mod') // repakxtra
      setModLoadingProgress(-1)
      setIsModsLoading(true)

      const updated = await runOp('update this mod', () => invoke<{ new_mod_path: string }>('update_mod', { // repakxtra: game open or the mod loaded asks
        oldModPath: mod.path,
        newModSource: newSourcePath,
        preserveName: preserveName,
        obfuscate: obfuscate,
        expect: direct?.expect ?? null,
      }), { modes: false })
      if (!updated) return
      const result = updated.value

      console.log('Update result:', result)

      // repakxtra: loadouts and Nexus source move to the new name before the reload, so the old key never reads as deleted
      renameModKey(modKey(mod.path), modKey(result.new_mod_path))
      renameSource(nameKey(mod.path), nameKey(result.new_mod_path))
      await recordSourceAs(newSourcePath, [nameKey(result.new_mod_path)]) // a newer Nexus download: its version now

      // Refresh data
      await loadMods()

      // repakxtra: the details follow the update to its new path rather than closing
      if (selectedMod && selectedMod.path === mod.path && result.new_mod_path !== mod.path) setSelectedMod({ ...selectedMod, path: result.new_mod_path })

      console.debug('[UpdateMod] Completed update flow; relying on backend named success toast')

    } catch (e) {
      uiLog.error('Mods', `Could not update ${mod.custom_name || 'mod'}: ${e}`)
      alert.error('Update failed', String(e))
    } finally {
      whenIdle(() => { setIsModsLoading(false); setModLoadingProgress(0); discordBusy(null) }) // another one in line keeps the bar
    }
    })
  }

  // Bridge the log drawer to the backend. Kept in its own effect and mounted
  // first so the Rust-side startup banner and character/hero checks - which run
  // before the webview exists - are replayed into the drawer rather than lost.
  useEffect(() => {
    let unlistenBridge: (() => void) | null = null
    let cancelled = false

    initLogBridge()
      .then((unlisten) => {
        if (cancelled) unlisten()
        else unlistenBridge = unlisten
      })
      .catch(err => console.error('Failed to attach the log bridge:', err))

    return () => {
      cancelled = true
      unlistenBridge?.()
    }
  }, [])

  const showLoadedCount = (rows: ModRecord[]) => {
    const listed = rows.filter((m: ModRecord) => loadoutable(modKey(m.path))).length
    setStatus(`Loaded ${listed} mod${listed === 1 ? '' : 's'}`)
  }
  const knownSwitch = useStableCallback((rename?: string[]) => {
    const change = confirmedToggle.current
    confirmedToggle.current = null
    if (loadsRunning.current || !acceptRename(change, rename, mods, loadModsSeq.current)) return false
    installListing.current = null // never replay an earlier install's cached list over this switch
    saved.finish(mods)
    showLoadedCount(mods)
    return true
  })

  // StrictMode double-invokes mount effects in development. The listeners in
  // the effect below must re-register on the second pass (their cleanup tore
  // them down), but the one-shot startup work must not: it was running two full
  // disk scans, two GitHub round-trips and duplicating every startup line in
  // the log drawer.
  const startupRanRef = useRef(false)

  useEffect(() => {
    const isFirstRun = !startupRanRef.current
    startupRanRef.current = true

    if (isFirstRun) {
      loadInitialData().then(() => {
        watchBuiltins() // repakxtra: rebuild built-in mods made for an older game build, now and while open
        invoke('get_app_settings')
          .then((settings: any) => {
            if (settings.enableDrp) {
              invoke('discord_connect')
                .then(discordResend)
                .catch(console.warn);
            }
          })
          .catch(console.warn);
      });
      loadTags()
    }

    // Listen for install progress
    const unlisten = listen('install_progress', (event: any) => {
      const progress = Math.round(event.payload)
      setStatus(`Installing... ${progress}%`)
      setModLoadingProgress(progress)
      setIsModsLoading(true)
    })

    // repakxtra: an install from the Library that was already installed (xtra_dupes.rs): the copy there stays, Show it selects it
    const unlistenSame = listen('xtra_install_same', (event: any) => stableShowSame(event.payload))
    const unlistenComplete = listen('install_complete', (event: any) => {
      // repakxtra: install_complete also ends a failed install, so its own result toast says how it went
      if (!event.payload?.failed?.length && !event.payload?.all_failed) { uiLog.success('Install', 'Installation complete'); setStatus('Installation complete') }
      whenIdle(() => { setIsModsLoading(false); setModLoadingProgress(0) }) // repakxtra: the next one in line keeps the bar
      void showMods(listAfterInstall(event.payload?.request)) // repakxtra: the listing the install flow's own step reads too
    })


    // Hero portrait downloads report into the same drawer progress bar.
    // Only fires when there is something to fetch (first run, or a hero added
    // to rivals-resources), so a normal startup emits nothing at all.
    const unlistenHeroSync = listen('hero_sync_progress', (event: any) => {
      const { percent, message, done } = event.payload as HeroSyncProgressEvent
      if (done) {
        setStatus(message)
        setHeroSyncProgress(null)
      } else {
        setHeroSyncProgress({ percent, message })
      }
    })

    // Refresh mod list when character data is updated
    const unlistenCharUpdate = listen('character_data_updated', async () => {
      try {
        const data = await invoke('get_character_data') as any
        setCharacterData(data)
      } catch (err) {
        uiLog.error('CharDB', `Could not refresh the character database: ${err}`)
      }
      loadMods()
    })

    // Listen for directory changes (new folders, deleted folders, etc.)
    const unlistenDirChanged = listen<{ rename?: string[] } | null>('mods_dir_changed', event => {
      if (toggleReloadRef.current) { clearTimeout(toggleReloadRef.current); toggleReloadRef.current = null } // repakxtra: this is a toggle's one reload
      if (knownSwitch(event.payload?.rename)) return
      loadMods()
      loadFolders()
    })

    // Listen for general toast notifications from Rust backend
    const unlistenToast = listen('toast_notification', (event: any) => {
      const { type, title, description, duration } = event.payload

      // Map Rust type to AlertHandler method
      const showAlertByType = {
        'danger': () => alert.error(title, description, { duration: duration ?? 5000 }),
        'warning': () => alert.warning(title, description, { duration: duration ?? 5000 }),
        'success': () => alert.success(title, description, { duration: duration ?? 5000 }),
        'primary': () => alert.info(title, description, { duration: duration ?? 5000 }),
        'default': () => alert.showAlert({ color: 'default', title, description, duration: duration ?? 5000 })
      }

      const toastType = typeof type === 'string' && type in showAlertByType
        ? (type as keyof typeof showAlertByType)
        : 'default'
      const showFn = showAlertByType[toastType]
      showFn()
    })

    // Listen for game crash notifications
    const unlistenCrash = listen('game_crash_detected', async (event: any) => {
      const payload = event.payload
      if (await crashOfTest(payload.crash_folder)) return // repakxtra: Find the crashing mod asked about this crash itself

      // Show persistent error toast for crashes
      const crashId: number = alert.crash(payload.title, await crashSummary(payload), {
        action: withSuspects({
          label: 'View log',
          onClick: () => {
            // Appended, not assigned. Replacing the entries threw away the
            // install and startup history that explains the crash.
            uiLog.error('Crash', `Type: ${payload.crash_type || 'Unknown'}`)
            uiLog.error('Crash', `Error: ${payload.error_message || 'N/A'}`)
            uiLog.error('Crash', `Asset: ${payload.asset_path || 'N/A'}`)
            uiLog.error('Crash', `Mesh crash: ${payload.is_mesh_crash ? 'yes' : 'no'}`)
            uiLog.debug('Crash', `Full payload: ${JSON.stringify(payload)}`)
            setIsLogDrawerOpen(true)
            alert.info('Crash details', 'Report opened in Log Drawer.')
          }
        }, payload, () => alert.dismissAlert(crashId)) // repakxtra: See suspects closes this toast as its dialog opens
      })

      // Log detailed crash info to console for debugging
      console.error('Game Crash Detected:', {
        crashType: payload.crash_type,
        assetPath: payload.asset_path,
        details: payload.details,
        isMeshCrash: payload.is_mesh_crash,
        crashFolder: payload.crash_folder
      })
    })

    // Check for crashes from previous game sessions
    if (isFirstRun) {
      invoke<{ crash_folder?: string } | null>('check_for_previous_crash').then(c => { if (c?.crash_folder) previousCrashes.add(c.crash_folder) }).catch(err => { // repakxtra: its suspects are the mods on now
        uiLog.error('Crash', `Could not check for previous crashes: ${err}`)
      })
    }

    // Listen for Tauri drag-drop event
    const unlistenDragDrop = listen('tauri://drag-drop', (event: any) => {
      if (document.documentElement.dataset.view === 'sounds' && !modalOpen()) return // repakxtra: the Sounds tab takes its own drops, a dialog over it gets them
      const files = event.payload.paths || event.payload
      setIsDragging(false)
      handleFileDrop(files).finally(() => window.dispatchEvent(new Event('repakxtra-drop-done'))) // repakxtra: the first-launch flow comes back when no install panel opened
    })

    // Listen for Tauri file-drop event
    const unlistenFileDrop = listen('tauri://file-drop', (event: any) => {
      const files = event.payload.paths || event.payload
      setIsDragging(false)
      handleFileDrop(files)
    })

    // Add dragover event to prevent default browser behavior
    const preventDefault = (e: DragEvent) => {
      e.preventDefault()
      e.stopPropagation()
    }

    document.addEventListener('dragover', preventDefault)
    document.addEventListener('drop', preventDefault)

    return () => {
      // Cleanup listeners
      unlisten.then(f => f())
      unlistenComplete.then(f => f())
      unlistenSame.then(f => f()) // repakxtra
      unlistenCharUpdate.then(f => f())
      unlistenDragDrop.then(f => f())
      unlistenFileDrop.then(f => f())
      unlistenDirChanged.then(f => f())
      unlistenToast.then(f => f())
      unlistenCrash.then(f => f())
      unlistenHeroSync.then(f => f())
      document.removeEventListener('dragover', preventDefault)
      document.removeEventListener('drop', preventDefault)
    }
  }, [])

  // Listen for update events
  useEffect(() => {
    // repakxtra: only check_for_updates sends this event, and its own handler decides whether the dialog opens
    const unlistenUpdateAvailable = listen('update_available', (event: any) => {
      console.log('Update available:', event.payload);
    });

    const unlistenUpdateProgress = listen('update_download_progress', (event: any) => {
      setUpdateDownloadProgress(event.payload);
    });

    const unlistenUpdateDownloaded = listen('update_downloaded', (event: any) => {
      console.log('Update downloaded:', event.payload);
      setDownloadedUpdatePath(event.payload.path);
    });

    const unlistenUpdateReady = listen('update_ready_to_apply', () => {
      console.debug('[Updates] Backend reported update ready; waiting for auto-exit/app shutdown');
    });

    return () => {
      unlistenUpdateAvailable.then(f => f());
      unlistenUpdateProgress.then(f => f());
      unlistenUpdateDownloaded.then(f => f());
      unlistenUpdateReady.then(f => f());
    };
  }, [])

  // Tauri drag hover detection - use Tauri's events instead of browser events
  useEffect(() => {
    // Listen for Tauri drag-enter event (when files first enter the window)
    const unlistenDragEnter = listen('tauri://drag-enter', () => {
      console.log('Tauri drag-enter detected')
      pickDropTarget(null) // repakxtra: a new drag starts with no folder, never the last (cancelled) drag's
      if (!panelsRef.current.install && (document.documentElement.dataset.view !== 'sounds' || modalOpen())) { // repakxtra: no install overlay over the Sounds tab
        setIsDragging(true)
      }
    })

    // Listen for Tauri drag-leave event (when files leave the window)
    const unlistenDragLeave = listen('tauri://drag-leave', () => {
      console.log('Tauri drag-leave detected')
      pickDropTarget(null) // repakxtra: Add files after a drag that left the window must not use its folder
      setIsDragging(false)
    })

    // Also reset on drag-cancelled
    const unlistenDragCancelled = listen('tauri://drag-cancelled', () => {
      console.log('Tauri drag-cancelled detected')
      setIsDragging(false)
    })

    return () => {
      unlistenDragEnter.then(f => f())
      unlistenDragLeave.then(f => f())
      unlistenDragCancelled.then(f => f())
    }
  }, [])

  // Keep gameRunning ref in sync for event listener closures
  useEffect(() => {
    gameRunningRef.current = gameRunning
  }, [gameRunning])

  const poll = useGamePoll(processOnly => checkGame(processOnly)) // repakxtra: startup, launch and visibility share one check

  const loadInitialData = async () => {
    try {
      const path = await invoke('get_game_path').catch(e => { setGamePathLoaded(true); throw e }) as any
      setModsRoot(path) // repakxtra
      setGamePath(path)
      setGamePathLoaded(true)
      const startLibrary = () => {
        const listed = listMods()
        return { listed, loading: showMods(listed) }
      }
      // A saved path can belong to a player who still needs to finish setup.
      const ready = path && !firstLaunch()
      if (ready && !shownList.current) saved.show()
      const early = ready ? startLibrary() : null
      const characters = Promise.allSettled([invoke('get_character_data')])
      const xver = REPAKXTRA_VERSION // repakxtra: the changelog after an update is repakxtra's own (its version and releases)

      // Check if we just updated — show changelog if version changed.
      //
      // The version is recorded BEFORE the changelog is shown, and the changelog
      // only shows if that record verifiably stuck. The previous order wrote it
      // last, so anything that stopped the write — a throwing localStorage
      // (quota, disabled storage, locked profile) or an exception earlier in
      // loadInitialData — left the old version stored and re-showed the
      // changelog on every launch, forever. Failing closed costs at most one
      // missed changelog, which is still reachable from Settings.
      // The marker lives on disk (config_dir/repakxtra/repakxtra_last_seen_version.txt), not
      // in localStorage. localStorage did not survive restarts for at least one
      // user, which re-armed this check on every launch; the on-disk config the
      // rest of the app uses persists for them.
      const readLastSeen = async (): Promise<string> => {
        try {
          return String(await invoke('get_last_seen_version') || '')
        } catch (e) {
          console.warn('[Changelog] Could not read last seen version:', e)
          return ''
        }
      }

      const recordSeenVersion = async (value: string): Promise<boolean> => {
        try {
          return await invoke('set_last_seen_version', { version: value }) as boolean
        } catch (e) {
          console.warn('[Changelog] Could not record seen version:', e)
          return false
        }
      }

      const [ver, previous] = await Promise.all([invoke<string>('get_app_version'), readLastSeen()])
      setVersion(ver)
      let lastSeen = previous

      // One-time migration: adopt the old localStorage value so existing users
      // are not shown the changelog again for a version they already saw.
      if (!lastSeen) {
        try {
          const legacy = localStorage.getItem('lastSeenVersion')
          if (legacy) {
            lastSeen = legacy
            console.debug('[Changelog] Migrated lastSeenVersion from localStorage', { legacy })
          }
        } catch {
          /* storage unavailable - treat as first run */
        }
      }

      const normalizedVersion = String(xver || '').replace(/^v/, '')
      const versionRecorded = normalizedVersion ? await recordSeenVersion(xver) : false

      if (versionRecorded && lastSeen && lastSeen !== xver) {
        console.debug('[Changelog] Version change detected', { lastSeen, currentVersion: xver, normalizedVersion })
        // repakxtra: in the background with a 10 s cap, so a slow or unreachable network never holds up the mod list
        void (async () => { try {
          const releaseBody = await installedReleaseNotes(normalizedVersion, undefined, (url, init) => fetch(url, { ...init, signal: AbortSignal.timeout(10000) }))

          if (releaseBody) {
            uiLog.info('Changelog', `Updated from v${lastSeen} to ${xver} - showing changelog`)
            setChangelogContent(releaseBody)
            setChangelogVersion(xver) // repakxtra
            setShowChangelogModal(true)
            console.debug('[Changelog] Showing changelog modal', {
              version: xver,
              bodyLength: releaseBody.length
            })
          } else {
            console.warn('[Changelog] No changelog body found for updated version', {
              lastSeen,
              currentVersion: xver,
              normalizedVersion
            })
          }
        } catch (err) {
          uiLog.warn('Changelog', `Could not fetch the changelog for this version: ${err}`)
        } })()
      } else {
        console.debug('[Changelog] Skipping changelog check on startup', {
          reason: !normalizedVersion
            ? 'no_app_version'
            : !versionRecorded
              ? 'version_could_not_be_recorded'
              : !lastSeen
                ? 'first_install_or_no_last_seen'
                : 'version_unchanged',
          lastSeen,
          currentVersion: xver,
          versionRecorded
        })
      }

      // Fetch character data from backend (up-to-date from GitHub sync)
      try {
        const [result] = await characters
        if (result.status === 'rejected') throw result.reason
        const charData = result.value as any
        setCharacterData(charData)
        uiLog.debug('CharDB', `Loaded ${plural(charData?.length ?? 0, 'character skin')}`)
      } catch (charErr) {
        uiLog.error('CharDB', `Could not load the character database: ${charErr}`)
      }

      // Hero portraits live in rivals-resources and are cached in appdata.
      // Not awaited: the cached set paints on its own once loaded, and a slow
      // or unreachable GitHub must never hold up the mods list.
      void initHeroImages()

      // repakxtra: avoid reading an empty path or scanning a saved library under the welcome screen.
      requestAnimationFrame(hideSplash)
      if (!path) { setFiltersReadFor(modsRoot()); return 0 }
      await waitForSetup()
      const { listed, loading } = early ?? startLibrary()
      // repakxtra: folders, the game check and the folder watcher wait for the mod list only, not every mod's details
      await listed.catch(() => {})
      await Promise.all([loadFolders(), poll.check()])

      // Fire and forget: each command logs its own status, and neither result
      // is needed here.
      void invoke('get_sig_bypasser_status').catch(() => { })
      void invoke('get_skip_launcher_status').catch(() => { })

      // Start the file watcher
      await invoke('start_file_watcher')
      const first = await loading
      return (shownList.current ?? first).length // repakxtra: the list on screen, when the folder changed during the reads
    } catch (error) {
      uiLog.error('Startup', `Startup failed partway through: ${error}`)
      setFiltersReadFor(modsRoot()) // repakxtra: no skeleton rows left up when the list was never asked for
      return 0
    }
  }

  const loadMods = (): Promise<ModRecord[]> => showMods(listMods())
  // repakxtra: takes a listing and reads its details; apart from loadMods, so an install need not wait for the details
  const showMods = async (listing: Promise<ModRecord[]>): Promise<ModRecord[]> => {
    // repakxtra: only the newest load may set the list, or a slow older scan puts back a list from before an install
    const mine = ++loadModsSeq.current
    loadsRunning.current++ // repakxtra
    try {
      console.log('Loading mods...')
      setIsModsLoading(true)
      setModLoadingProgress(-1) // Indeterminate while fetching list
      setStatus('Loading mods...')

      // repakxtra: the listing was its own get_pak_files; and what other installs of the game hold (null: not known)
      const modList = await listing as any
      // after the scan, which reads them; of another folder (one picked meanwhile) they say nothing about this list
      const held = await invoke<[string, string[]] | null>('xtra_other_install_keys').catch(() => null)
      const away = held && (!modsRoot() || held[0] === modsRoot()) ? held[1] : null
      if (mine !== loadModsSeq.current) return modList as ModRecord[] // a newer load is on its way, with the newer list
      syncLoadoutKeys(modList, away) // repakxtra: loadout members follow moved mods and old saves migrate, before the list shows
      followRelinks(modList, away) // repakxtra: and Nexus sources follow mods renamed outside the app
      shownList.current = modList // repakxtra
      saved.finish(modList) // repakxtra: retire the preview even when the folder is empty
      setMods(withPending(modList, listing)) // repakxtra: a switch or rename still out stays on the rows (custom/optimisticRows.ts)
      requestAnimationFrame(hideSplash) // repakxtra: after the list paints
      setStatus(`Loading details for ${plural(modList.length, 'mod')}...`)

      // Also check the base game's Paks folder for Project Galacta, in case it
      // was dropped there instead of into ~mods. Fire-and-forget: it shouldn't
      // block the mods list from loading.
      invoke('find_project_galacta_in_paks')
        .then((match: any) => setExternalGalactaMod(match || null))
        .catch(() => setExternalGalactaMod(null))

      // After loading mods, refresh details for each (with progress tracking)
      await preloadModDetails(modList)

      if (mine !== loadModsSeq.current) return modList as ModRecord[] // repakxtra: a newer load took over: its status stands

      // repakxtra: leaves the Galacta loader out of the All count. shortcut: matched by pak name, so a renamed loader counts
      showLoadedCount(modList)
      return modList as ModRecord[]
    } catch (error) {
      uiLog.error('Mods', `Could not load the mod list: ${error}`)
      setStatus('Error loading mods: ' + error)
      alert.error('Could not load mods', String(error)) // repakxtra: a toast, not only the log bar's status line
      // repakxtra: no skeleton rows waiting on a list that will not come, and no filters left from a list read before
      if (mine === loadModsSeq.current) { setAvailableCharacters([]); setAvailableCategories([]); setFiltersReadFor(modsRoot()) }
      if (mine === loadModsSeq.current) saved.finish() // repakxtra: never leave saved rows after a failed read
      return []
    } finally {
      if (--loadsRunning.current === 0) { // repakxtra: not while another load is still at work
        setIsModsLoading(false)
        setModLoadingProgress(0)
      }
    }
  }

  // Preload details for all mods using the new Mod Detection API
  // repakxtra: one details pass at a time. Two side by side read 8 paks at once and each new pak twice, and the older
  // could finish last and put back details of mods the newer list no longer has (the folder watcher now runs while a
  // launch reads details). A newer list's pass takes over: the older stops after the reads it has out and shows
  // nothing more, and the newer gets what was read so far from the backend's cache in one call
  const detailsPass = useRef<Promise<void>>(Promise.resolve())
  const detailsAsked = useRef(0)
  const preloadModDetails = (modList: ModRecord[]) => {
    const mine = ++detailsAsked.current
    // repakxtra: a pass that ends after a folder switch, or while a newer listing is coming, never ends the loading rows
    const root = modsRoot(), seq = loadModsSeq.current
    const markRead = () => { if (root === modsRoot() && seq === loadModsSeq.current) setFiltersReadFor(root) }
    const turn = () => readModDetails(modList, () => mine === detailsAsked.current && root === modsRoot() && seq === loadModsSeq.current, markRead)
    return (detailsPass.current = detailsPass.current.then(turn, turn))
  }
  const readModDetails = async (modList: ModRecord[], newest: () => boolean, markRead: () => void) => {
    if (!newest()) return
    if (!Array.isArray(modList) || modList.length === 0) {
      setAvailableCharacters([])
      setAvailableCategories([])
      markRead() // repakxtra
      return
    }

    try {
      setDetailsLoading(true)
      const existing = modDetailsRef.current

      // A toggle renames .pak <-> .bak_repak; reuse the old path's details
      // instead of refetching so the hero doesn't flicker
      const stemOf = modBase // repakxtra
      const currentPaths = new Set(modList.map(m => m.path))
      const orphanedByStem = new Map<string, string>()
      for (const p of Object.keys(existing)) {
        if (!currentPaths.has(p)) orphanedByStem.set(stemOf(p), p)
      }
      const carried: Record<string, any> = {}
      const sigOf = (m: ModRecord) => `${m.modified_date ?? 0}:${m.file_size ?? 0}${m.files_stamp ?? ''}`
      const sigs = modDetailsSigRef.current
      for (const m of modList) {
        if (existing[m.path]) continue
        const oldPath = orphanedByStem.get(stemOf(m.path))
        if (oldPath && sigs[oldPath] === sigOf(m)) {
          carried[m.path] = existing[oldPath]
          sigs[m.path] = sigs[oldPath]
        }
      }
      // Drop mods that are gone so they stop counting toward the hero filter
      const stalePaths = Object.keys(existing).filter(p => !currentPaths.has(p))
      for (const m of modList) if (existing[m.path] && sigs[m.path] !== sigOf(m)) stalePaths.push(m.path)
      const changed = stalePaths.length > 0 || Object.keys(carried).length > 0
      const base = changed ? { ...existing, ...carried } : existing
      for (const p of stalePaths) {
        delete base[p]
        delete sigs[p]
      }
      if (changed) commitModDetails(base)

      // Details are keyed by path, so a mod replaced in place (same filename) would
      // keep showing the old version's contents - refetch when the file changed.
      const modsToFetch = modList.filter(m => !base[m.path])
      const pathsToFetch = modsToFetch.map(m => m.path)

      if (pathsToFetch.length === 0) {
        // Already have details; recompute filters source lists
        recomputeFilterSources(modList, base)
        setModLoadingProgress(100)
        return
      }

      // Track progress as details are loaded
      let completedCount = 0
      const totalCount = pathsToFetch.length
      setModLoadingProgress(0)

      // repakxtra: cached details come back in one call, the rest four at a time, so a big first read keeps the disk free
      const cached = await invoke<Record<string, unknown>>('get_cached_mod_details', { modPaths: pathsToFetch }).catch(() => ({} as Record<string, unknown>))
      if (!newest()) return // repakxtra
      const missing: ModRecord[] = []
      const batch: [ModRecord, unknown][] = []
      const publish = (partial: boolean) => {
        const map = batch.length ? { ...modDetailsRef.current } : modDetailsRef.current
        for (const [m, value] of batch) {
          map[m.path] = value
          sigs[m.path] = sigOf(m)
        }
        if (batch.length) commitModDetails(map)
        recomputeFilterSources(modList, map, partial)
        if (partial) markRead()
        batch.length = 0
      }
      for (const m of modsToFetch) {
        if (!cached[m.path]) { missing.push(m); continue }
        batch.push([m, cached[m.path]])
      }
      completedCount = batch.length
      setModLoadingProgress(Math.round((completedCount / totalCount) * 100))
      if (missing.length && (completedCount || modsToFetch.length < modList.length)) publish(true)
      let next = 0
      let last = performance.now()
      await Promise.all(Array.from({ length: Math.min(4, missing.length) }, async () => {
        while (next < missing.length && newest()) { // repakxtra
          const m = missing[next++]
          const value = await invoke('get_mod_details', { modPath: m.path }).catch(() => null)
          if (!newest()) return
          completedCount++
          if (value) {
            batch.push([m, value])
            if (completedCount < totalCount && (completedCount === 1 || performance.now() - last >= 200)) {
              publish(true)
              last = performance.now()
            }
          }
          setModLoadingProgress(Math.round((completedCount / totalCount) * 100))
        }
      }))

      if (!newest()) return // repakxtra
      publish(false)
    } catch (e) {
      console.error('Failed to preload mod details:', e)
    } finally {
      setDetailsLoading(false)
      if (newest()) markRead() // repakxtra
      void checkUnreadable(alert, path => stableDeleteMod(path)) // repakxtra: mods skipped because they closed the app
    }
  }

  const recomputeFilterSources = (modList: ModRecord[], detailsMap: Record<string, any>, partial = false) => {
    const charSet = new Set<string>()
    let hasMulti = false
    modList.forEach(m => {
      const d = detailsMap[m.path]
      if (!d) return

      // Add single-character mods
      if (d.character_name && !d.character_name.startsWith('Multiple Heroes')) {
        charSet.add(d.character_name)
      }

      // For Multiple Heroes mods, extract individual character names from files
      if (typeof d.mod_type === 'string' && d.mod_type.startsWith('Multiple Heroes')) {
        hasMulti = true
        // Extract individual heroes from the mod's file list
        if (d.files && Array.isArray(d.files)) {
          const heroes = detectHeroes(d.files)
          heroes.forEach(h => charSet.add(h))
        }
      }
    })
    const catSet = new Set<string>()
    modList.forEach(m => {
      const d = detailsMap[m.path]
      if (!d) return
      if (d.category) catSet.add(d.category)
      const adds = getAdditionalCategories(d)
      adds.forEach((cat: string) => catSet.add(cat))
    })
    setAvailableCharacters(Array.from(charSet).sort((a, b) => a.localeCompare(b)))
    setAvailableCategories(Array.from(catSet).sort((a, b) => a.localeCompare(b)))
    if (partial) return // A selected hero or category may still be in the unread files.
    // Keep multi-selections if still valid; otherwise prune invalids
    const validChars = new Set<string>(charSet)
    setSelectedCharacters(prev => {
      const next = new Set<string>()
      for (const v of prev) {
        if (v === '__generic' || v === '__multi' || validChars.has(v)) next.add(v)
      }
      return next
    })
    const validCats = new Set<string>(catSet)
    setSelectedCategories(prev => {
      const next = new Set<string>()
      for (const v of prev) {
        if (validCats.has(v) || v === NEXUS_TYPE) next.add(v) // repakxtra: Nexus is a filter, not a detected type
      }
      return next
    })
  }

  const tagRead = useRef(0)
  const pendingTags = useRef(new Map<string, number>())
  const beginTag = (tag: string) => {
    const pending = pendingTags.current
    pending.set(tag, (pending.get(tag) ?? 0) + 1)
    setAllTags(prev => prev.includes(tag) ? prev : [...prev, tag].sort())
    return () => {
      const left = (pending.get(tag) ?? 1) - 1
      if (left) pending.set(tag, left)
      else pending.delete(tag)
    }
  }
  const loadTags = async () => {
    const turn = ++tagRead.current
    try {
      const tags = await invoke<string[]>('get_all_tags')
      if (turn !== tagRead.current) return
      const visible = pendingTags.current.size ? [...new Set([...tags, ...pendingTags.current.keys()])].sort() : tags
      setAllTags(visible)
      setFilterTag(t => t && !visible.includes(t) ? '' : t)
    } catch (error) {
      console.error('Error loading tags:', error)
    }
  }

  const loadFolders = async () => {
    try {
      const folderList = await invoke('get_folders') as any
      setFolders(folderList)
    } catch (error) {
      console.error('Failed to load folders:', error)
    }
  }

  const checkGame = async (processOnly: boolean) => {
    try {
      const running = await invoke<boolean>('check_game_running')
      if (processOnly && !running) return false
      setGameRunning(running)
      if (scanGame(Boolean(running))) void resumeScan() // repakxtra: the scan the game stopped goes on once it closes
      discordGame(Boolean(running)) // repakxtra
      void refreshLock(Boolean(running)) // repakxtra
      // A crash can end between sightings, and its report can arrive later. Check every five seconds while closed.
      if (!running) void invoke('check_for_previous_crash').catch(() => {})
      return Boolean(running) // repakxtra: the first sighting ends the launch window
    } catch (error) {
      console.error('Failed to check game status:', error)
    }
  }

  // repakxtra: a game under Loading Bay's games folder picks that launcher; Steam and Epic are never picked by themselves
  const launcherFor = (path: string) => {
    if (/[\\/]Loading Bay Games[\\/]/i.test(path) && launcherType !== 'loadingbay') void saveAllSettings({ launcherType: 'loadingbay' })
  }

  // repakxtra: returns the install's mod paths: null when they could not be listed, undefined when not switched to
  const pickInstall = async (i: Install): Promise<string[] | null | undefined> => {
    try {
      const { path } = await invoke<{ path: string }>('auto_detect_game_path', { paks: i.paks })
      setFoundGamePath(null)
      setSelectedFolderId('all') // the other install's folders are gone from the list
      setModsRoot(path) // now, not after the next render: the list asked for below is that folder's
      setGamePath(path)
      void refreshBuiltins() // repakxtra: each install has its own built-in files
      if (launcherType !== i.launcher) void saveAllSettings({ launcherType: i.launcher })
      setStatus('Game path set: ' + path)
      // nothing of the other install stays on screen to act on: a folder's name would mean this install's
      setFolders([]); setMods([]); shownList.current = null; setSelectedMod(null); setSelectedMods(new Set())
      const listing = listMods()
      void showMods(listing) // not waited for: it reads every mod's details, and the folder is already the new one
      await loadFolders()
      return await listing.then(l => l.map(m => m.path), () => null)
    } catch (error) {
      setStatus('Error setting game path: ' + error)
      alert.error('Game folder not set', String(error))
      return undefined
    }
  }

  const handleAutoDetect = async (quiet = false, replace = false) => {
    try {
      setLoading(true)
      // repakxtra: a saved folder that still exists stays and a found one is only offered; several installs pick nothing here
      const { path, found, several, launcher } = await invoke<{ path: string; found?: string; several?: boolean; launcher?: Launcher }>('auto_detect_game_path', { replace })
      setModsRoot(path)
      setGamePath(path)
      void refreshBuiltins() // repakxtra: each install has its own built-in files
      setFoundGamePath(found && !quiet ? found : null)
      if (several && !quiet) alert.info('Marvel Rivals is installed more than once', 'Pick the install mods go in on the Game install card in Setup.', {
        action: { label: 'Open Setup', onClick: () => { setPanel('settings', false); openInstallSetup() } },
      })
      if (found || several) return
      // a first folder in an Epic or Loading Bay install: Launch would start Steam's
      if (!gamePath && launcher && launcher !== 'steam' && launcher !== launcherType) void saveAllSettings({ launcherType: launcher })
      else launcherFor(path)
      setStatus('Game path detected: ' + path)
      await loadMods()
      await loadFolders()
      return path
    } catch (error) {
      setStatus('Failed to auto-detect: ' + error)
      if (!quiet) alert.error('Game not found', String(error)) // repakxtra: first-launch setup asks quietly and shows its own "Not found yet"
    } finally {
      setLoading(false)
    }
  }

  const applyGamePath = async (selected: string) => {
    try {
      const stored = await invoke<string>('set_game_path', { path: selected }) // repakxtra: the game folder means its ~mods
      setModsRoot(stored) // repakxtra: now, not after the next render
      setGamePath(stored)
      void refreshBuiltins() // repakxtra: each install has its own built-in files
      launcherFor(stored)
      uiLog.info('GamePath', `Mods folder set to ${stored}`)
      setStatus('Game path set: ' + stored)
      await loadMods()
      await loadFolders()
      // repakxtra: a folder with no game files next to it is kept (a mods folder can live anywhere), but said
      const build = await invoke<{ updated: number }>('xtra_game_build').catch(() => null)
      if (build && !build.updated) alert.warning('Not the game folder?', 'No Marvel Rivals files were found with this folder, so mods put here may not load.', { action: { label: 'Choose again', onClick: () => { void handleBrowseGamePath() } } })
      return build && !build.updated ? undefined : stored
    } catch (error) {
      setStatus('Error setting game path: ' + error)
      alert.error('Game folder not set', String(error)) // repakxtra: a toast, not only the log bar's status line
      throw error
    }
  }

  const handleBrowseGamePath = async () => {
    try {
      const selected = await open({
        directory: true,
        multiple: false,
        title: 'Select the Marvel Rivals install folder'
      })

      if (selected && typeof selected === 'string') return await applyGamePath(selected)
    } catch (error) {
      setStatus('Error setting game path: ' + error)
      alert.error('Game folder not set', String(error)) // repakxtra: a toast, not only the log bar's status line
    }
  }

  const handleInstallModClick = async () => {
    try {
      const selected = await open({
        multiple: true,
        filters: [{
          name: 'PAK files',
          extensions: ['pak']
        }],
        title: 'Select mods to install'
      })

      if (selected && selected.length > 0) {
        const paths = Array.isArray(selected) ? selected : [selected]
        const modsData = await invoke('parse_dropped_files', { paths }) as any
        setModsToInstall(modsData)
        setPanel('install', true)
      }
    } catch (error) {
      setStatus('Error selecting mods: ' + error)
      alert.error('Could not open the files', String(error)) // repakxtra: a toast, not only the log bar's status line
    }
  }

  const handleDevInstallPanel = () => {
    const categories = ['Skin', 'Audio', 'UI', 'VFX', 'Mesh', 'Texture']
    const additionalCats = ['Blueprint', 'Text', '']

    const getRandomMod = (i: number) => {
      const randomChar = characterData[Math.floor(Math.random() * characterData.length)].name
      const randomCat = categories[Math.floor(Math.random() * categories.length)]
      const randomAdd = additionalCats[Math.floor(Math.random() * additionalCats.length)]

      let modType = `${randomChar} - ${randomCat}`
      if (randomAdd) {
        modType += ` [${randomAdd}]`
      }

      return {
        path: `C:\\Fake\\Path\\Mod${i}.pak`,
        mod_name: `Mod${i}.pak`,
        file_size: Math.floor(Math.random() * 1024 * 1024 * 50),
        mod_type: modType,
        auto_fix_mesh: Math.random() > 0.5,
        auto_to_repak: Math.random() > 0.5
      }
    }

    setModsToInstall([getRandomMod(1), getRandomMod(2), getRandomMod(3)])
    setPanel('install', true)
  }

  const handleDeleteMod = async (modPath: string) => {
    if (gameLocked && !(await gameClosed('delete this mod'))) return false // repakxtra: waits for the game to close, then goes on (custom/opDialogs.tsx)
    // No confirmation prompt needed here, the hold-to-delete button handles the intent

    try {
      // Pass the real path: delete_mod resolves the associated IoStore files itself, and
      // rewriting .bak_repak to .pak deleted the enabled copy when both exist.
      const trashId = crypto.randomUUID() // repakxtra
      if (!(await runOp('delete this mod', () => invoke('delete_mod', { path: modPath, trashId }), { modes: false }))) return false // repakxtra: game open or file in use asks
      // repakxtra: close the row's gap when deletion succeeds, without waiting for the library rescan.
      shownList.current = newestListing.current = null // repakxtra: a listing still out may have read this row before the change
      setMods(current => current.filter(mod => mod.path !== modPath))
      setSelectedMods(current => { const next = new Set(current); next.delete(modPath); return next })
      setStatus('Mod deleted')
      offerUndoDelete(alert, [{ id: trashId, path: modPath }], loadMods, undoBlocked) // repakxtra

      // Clear selection if the deleted mod was selected
      setSelectedMod(current => current?.path === modPath ? null : current)

      void loadMods()
      return true
    } catch (error) {
      setStatus('Error deleting mod: ' + error)
      if (silentRefusal(error)) alert.error('Mod not deleted', opText(error)) // repakxtra: the backend toasts every other failure
      return false
    }
  }

  // repakxtra: each path gets its own Recently deleted entry under one Undo; Cancel in a game-open dialog stops the rest
  const deleteMany = async (paths: string[], op: string, gameOp: string, label: (n: number) => string) => {
    if (gameLocked && !(await gameClosed(gameOp))) return []
    const done: TrashedMod[] = []
    for (const path of paths) {
      const trashId = crypto.randomUUID()
      try { if (await runOp(op, () => invoke('delete_mod', { path, trashId }), { modes: false })) done.push({ id: trashId, path }); else break } catch (e) { alert.error('Mod not deleted', opText(e)); break }
    }
    offerUndoDelete(alert, done, loadMods, undoBlocked, done.length === 1 ? undefined : label(done.length))
    await loadMods()
    return done.map(d => d.path)
  }
  const stableDeleteMany = useStableCallback(deleteMany)
  // the Mod Updater's Failed Delete comes here (the updater never deletes itself), and hears which went
  useEffect(() => {
    let active: string | undefined
    let last: string | undefined
    const un = listen<DeleteMessage>(DELETE_EVENT, async e => {
      const paths = deleteAction(e.payload, active, last)
      if (paths === 'wait') return
      const { id } = e.payload
      let gone: string[] | undefined
      if (paths !== 'check') {
        active = id
        try { gone = await stableDeleteMany(paths, 'delete this mod', paths.length === 1 ? 'delete this mod' : 'delete these mods', n => `${n} mods`) }
        catch (error) { console.warn('Mod Updater delete interrupted', error) }
        finally { last = id; active = undefined }
      }
      const { emitTo } = await import('@tauri-apps/api/event')
      await emitTo('vfx-updater', DELETED_EVENT, { id, paths: gone } satisfies DeleteMessage).catch(e => console.warn('Mod Updater delete reply failed', e))
    })
    return () => { void un.then(f => f()) }
  }, [])

  const togglingModsRef = useRef<Set<string>>(new Set())
  const handleToggleMod = async (modPath: string) => {
    if (gameLocked && !(await gameClosed('switch this mod'))) return // repakxtra: waits for the game to close, then goes on (custom/opDialogs.tsx)
    if (isBuiltin(modPath)) { // repakxtra: the built-in's own switch (it rebuilds or removes its files), one change at a time
      const b = builtinList.find(x => x.path.toLowerCase() === modPath.replace(/\.bak_repak$/i, '.pak').toLowerCase())
      if (b && !builtinBusy.has(b.id)) await toggleBuiltin(b.id, !b.on, alert)
      return
    }
    // A toggle renames the file, so a second click before the list has reloaded
    // would send the old path. Keyed by stem, which survives the rename.
    const toggleKey = modBase(modPath) // repakxtra
    if (togglingModsRef.current.has(toggleKey)) return
    togglingModsRef.current.add(toggleKey)
    // repakxtra: the row switches on click; a refusal, a Cancel, or a failure puts it back (custom/optimisticRows.ts)
    const was = mods.find(m => m.path === modPath)
    const on = !(was ? was.enabled !== false : /\.pak$/i.test(modPath))
    const listing = loadModsSeq.current
    const flip = changeRows(mods, [{ path: modPath, set: { path: flippedPath(modPath), enabled: on } }])
    const putBack = () => flip.undo()
    try {
      const toggled = await runOp('switch this mod', () => invoke<{ enabled: boolean; path: string }>('toggle_mod', { modPath, confirmedPath: true }), { modes: false })
      if (!toggled) { putBack(); alert.error('Mod not switched', 'It stays as it was.'); return } // repakxtra: Cancel in the dialog: the row went back, the toast says why
      const { path: newPath, enabled } = toggled.value
      setStatus(enabled ? 'Mod enabled' : 'Mod disabled')
      settleRow(flip.applied[0]?.at ?? modPath, newPath, { enabled })
      flip.done()
      setSelectedMod(now => (now && now.path === modPath ? { ...now, path: newPath, enabled } : now))
      confirmedToggle.current = flip.applied.length && enabled === on ? { from: modPath, path: newPath, enabled, listing, retire: flip.retire } : null
      if (toggleReloadRef.current) clearTimeout(toggleReloadRef.current)
      toggleReloadRef.current = setTimeout(() => { confirmedToggle.current = null; toggleReloadRef.current = null; void loadMods() }, 3000)
      return true
    } catch (error) {
      putBack()
      void loadMods() // a missing or externally moved file must also recover when there is no watcher event
      const why = blockedReason(error) // repakxtra: turned off because it can crash the game
      if (why) showKeptOff(alert, [{ path: modPath, reason: why }], loadMods)
      else { setStatus('Error toggling mod: ' + error); if (silentRefusal(error)) alert.error('Mod not switched', opText(error)) } // repakxtra: the backend toasts every other failure
    } finally {
      togglingModsRef.current.delete(toggleKey)
    }
  }

  const handleCreateFolder = (options?: { moveFolderId?: string; parentId?: string; moveModPaths?: string[] }) => {
    setNewFolderPrompt({
      paths: [],
      moveFolderId: options?.moveFolderId,
      parentId: options?.parentId,
      moveModPaths: options?.moveModPaths
    })
  }

  // Create a folder and return its ID (for use by overlay components)
  const handleCreateFolderAndReturn = async (name: string) => {
    if (!name) throw new Error('Folder name is required')

    try {
      await invoke('create_folder', { name })
      await loadFolders()
      setStatus('Folder created')
      // The folder ID is just the folder name
      return name
    } catch (error) {
      setStatus('Error creating folder: ' + error)
      throw error
    }
  }

  // Handle new folder prompt confirmation (from drop zone or manual creation)
  const handleNewFolderConfirm = async (folderName: string) => {
    if (!newFolderPrompt) return

    const paths = newFolderPrompt.paths || []
    const moveFolderId = newFolderPrompt.moveFolderId
    const parentId = newFolderPrompt.parentId
    const moveModPaths = newFolderPrompt.moveModPaths || []
    const pathCount = paths.length
    const pathsCopy = [...paths]

    // Check specific to quick organize flow
    const isQuickOrganize = pathCount > 0
    const isMoveAfterCreate = !!moveFolderId
    // "Move to... > New Folder" on mods: create the folder, then move them in
    const isMoveModsAfterCreate = moveModPaths.length > 0

    let finalFolderName = folderName
    if (parentId) {
      const parentFolder = folders.find(f => f.id === parentId)
      if (parentFolder && !parentFolder.is_root) {
        finalFolderName = `${parentId}/${folderName}`
      }
    }

    if ((isMoveAfterCreate || isMoveModsAfterCreate) && gameLocked) {
      setNewFolderPrompt(null)
      if (!(await gameClosed(isMoveModsAfterCreate ? 'move mods' : 'move this folder'))) return // repakxtra: waits for the game to close, then goes on (custom/opDialogs.tsx)
    }

    setNewFolderPrompt(null) // Close the modal

    // Start progress bar (indeterminate)
    // Only show full loading UI if we are doing a quick organize (installing files)
    // For simple folder creation, we can just use the status bar, or a lighter loader
    if (isQuickOrganize) {
      setIsModsLoading(true)
      setModLoadingProgress(-1)
    }

    // Use promise toast for loading state and result
    alert.promise(
      (async () => {
        try {
          // Create the folder first
          await invoke('create_folder', { name: finalFolderName })
          await loadFolders()

          if (isMoveAfterCreate && moveFolderId) {
            const moved = await runOp('move this folder', () => invoke<string>('move_folder', { id: moveFolderId, newParentId: finalFolderName }), { modes: false }) // repakxtra: game open or a mod loaded asks
            if (!moved) return { folder: finalFolderName, movedFolderId: null, isInstall: false, isMove: false } // cancelled: the new folder stays, nothing moved
            const newId = moved.value
            if (selectedFolderId === moveFolderId) {
              setSelectedFolderId(newId)
            }
            await loadFolders()
            await loadMods()
            setStatus(`Folder moved to "${newId}"`)

            return { folder: finalFolderName, movedFolderId: moveFolderId, isInstall: false, isMove: true }
          }

          if (isMoveModsAfterCreate) {
            // The details panel and the selection both key off the old paths,
            // which stop existing the moment the mods are reassigned.
            if (selectedMod && moveModPaths.includes(selectedMod.path)) {
              setSelectedMod(null)
            }

            const gone = new Set<string>()
            for (const modPath of moveModPaths) {
              if (!(await moveMod(modPath, finalFolderName, 'move mods', gone))) break // repakxtra: game open, file in use, or name taken asks
            }

            setSelectedMods(prev => {
              const next = new Set(prev)
              moveModPaths.forEach(p => next.delete(p))
              return next.size === prev.size ? prev : next
            })

            await loadMods()
            await loadFolders()
            setStatus(`Moved ${plural(moveModPaths.length, 'mod')} to "${finalFolderName}"`)

            return {
              folder: finalFolderName,
              count: moveModPaths.length,
              isInstall: false,
              isMove: false,
              isMoveMods: true
            }
          }

          if (isQuickOrganize) {
            // Then quick organize to the new folder
            await quickInstall({ paths: pathsCopy, targetFolder: folderName })
            await loadMods()
            await loadFolders()
            setStatus(`Installed ${plural(pathCount, 'item')} to "${folderName}"`)

            return { count: countModsInPaths(pathsCopy), folder: folderName, isInstall: true, isMove: false }
          } else {
            setStatus(`Folder "${folderName}" created`)
            return { folder: folderName, isInstall: false, isMove: false }
          }
        } finally {
          setIsModsLoading(false)
          setModLoadingProgress(0)
        }
      })(),
      {
        loading: {
          title: isQuickOrganize
            ? 'Creating folder & installing'
            : isMoveModsAfterCreate
              ? 'Creating folder & moving'
              : 'Creating folder',
          description: isQuickOrganize
            ? `Creating "${folderName}" and copying ${plural(pathCount, 'file')}...`
            : isMoveModsAfterCreate
              ? `Creating "${folderName}" and moving ${plural(moveModPaths.length, 'mod')}...`
              : `Creating folder "${folderName}"...`
        },
        success: (result) => ({
          title: result.isInstall
            ? 'Installation complete'
            : result.isMove
              ? 'Folder moved'
              : result.isMoveMods
                ? 'Mods moved'
                : 'Folder created',
          description: result.isInstall
            ? `Created folder and installed ${plural(result.count, 'mod')}`
            : result.isMove
              ? `Created "${result.folder}" and moved "${result.movedFolderId}" into it`
              : result.isMoveMods
                ? `Created "${result.folder}" and moved ${plural(result.count, 'mod')} into it`
                : `Successfully created "${result.folder}"`
        }),
        error: (err) => ({
          title: 'Operation failed',
          description: String(err)
        })
      }
    )
  }

  const handleDeleteFolder = async (folderId: string) => {
    // No confirmation prompt needed here, the hold-to-delete button handles the intent
    // repakxtra: the folder, its subfolders, and its mods go on click, and come back on a Cancel or a failure (custom/optimisticRows.ts)
    const inside = (id?: string | null) => Boolean(id) && (id === folderId || id!.startsWith(folderId + '/'))
    const removed = folders.flatMap((f, i) => (inside(f.id) ? [{ f, i }] : []))
    const name = folders.find(f => f.id === folderId)?.name ?? folderId.split('/').pop()
    setFolders(prev => prev.filter(f => !inside(f.id)))
    const gone = dropRows(mods, mods.filter(m => inside(m.folder_id)).map(m => m.path))
    let over = false
    const putBack = () => {
      if (over) return // it went through: something after it failed
      over = true
      gone.undo()
      setFolders(prev => {
        const next = [...prev]
        for (const { f, i } of removed) if (!next.some(x => x.id === f.id)) next.splice(Math.min(i, next.length), 0, f)
        return next
      })
    }
    try {
      const deleted = await runOp('delete this folder', () => invoke<{ ids: string[]; stayed: string | null } | null>('delete_folder', { id: folderId }), { modes: false }) // repakxtra: game open, a mod loaded, or a file in use asks
      if (!deleted) { putBack(); alert.error('Folder not deleted', 'It stays as it was.'); return } // repakxtra
      const { ids: trashIds = [], stayed } = deleted.value ?? {} // repakxtra: stayed says what keeps the folder (a file that arrived meanwhile)
      over = true
      gone.done()
      if (stayed) { void loadFolders(); void loadMods() } // repakxtra: only the files know what stayed
      if (selectedFolderId === folderId && !stayed) {
        setSelectedFolderId('all')
      }

      // The folder (and any subfolders/mods inside it) was deleted from disk.
      // If the mod currently shown in the details panel lived in it, its files
      // are now gone too, so close the panel instead of letting it error out
      // trying to reload details for a path that no longer exists.
      if (inside(selectedMod?.folder_id)) {
        setSelectedMod(null)
      }

      // Also drop any bulk-selected mods that lived in the deleted folder,
      // otherwise the selection toolbar keeps referencing now-gone paths.
      const deletedPaths = new Set(gone.dropped.map(d => d.row.path))
      if (deletedPaths.size > 0) {
        setSelectedMods(prev => {
          const next = new Set(prev)
          deletedPaths.forEach(p => next.delete(p))
          return next
        })
      }

      setStatus(stayed ?? 'Folder deleted') // repakxtra: the folder watcher's event reloads the list
      // repakxtra: Undo puts its mods (and so the folder) back, as for mods
      if (stayed && !trashIds.length) alert.warning('Folder not deleted', `${stayed}.`)
      offerUndoDelete(alert, trashIds.map(id => ({ id, path: '' })), async () => { await loadFolders(); await loadMods() }, undoBlocked, stayed ? `what was in ${name}` : `folder ${name}`, stayed)
    } catch (error) {
      putBack() // repakxtra
      setStatus('Error deleting folder: ' + error)
      if (silentRefusal(error)) alert.error('Folder not deleted', opText(error)) // repakxtra: the backend toasts every other failure
    }
  }

  const handleRenameFolder = (folderId: string, currentName: string) => {
    setRenameFolderPrompt({ folderId, currentName })
  }

  // repakxtra: a folder renamed or moved shows there at once with its mods, and goes back on a Cancel or a failure (custom/optimisticRows.ts)
  const moveFolderNow = (oldId: string, newId: string) => {
    const rootId = folders.find(f => f.is_root)?.id ?? ''
    const rel = (id: string) => (id === rootId ? null : id)
    if (folders.some(f => f.id.toLowerCase() === newId.toLowerCase())) return null // a folder is there already: the backend says no, and putting back would take that one too
    const viewed = selectedFolderId
    const under = (id: string) => underFolder(id, oldId, newId)
    // the folder entries this change made, so putting back touches only those (a folder reload since leaves it alone)
    const after = moveFolderTree(folders, oldId, newId, rootId)
    const fwd = new Map(folders.flatMap((f, i) => (after[i] !== f ? [[f, after[i]] as const] : [])))
    const back = new Map([...fwd].map(([a, b]) => [b, a] as const))
    setFolders(prev => prev.map(f => fwd.get(f) ?? f))
    let over = false
    const rows = changeRows(mods, mods.flatMap(m => {
      const id = under(m.folder_id ?? '')
      if (id === null) return []
      const path = movedPath(m.path, rel(m.folder_id!), id)
      return [{ path: m.path, set: { folder_id: id, ...(path && path !== m.path ? { path } : {}) } }]
    }))
    if (under(viewed) !== null) setSelectedFolderId(under(viewed)!)
    return {
      done: (realId: string) => {
        over = true
        rows.done()
        if (realId !== newId) { void loadFolders(); void loadMods() } // the backend picked another name: the files say which
      },
      undo: () => {
        if (over) return // it went through: something after it failed
        over = true
        setFolders(prev => prev.map(f => back.get(f) ?? f))
        rows.undo()
        setSelectedFolderId(now => (now === under(viewed) ? viewed : now))
      },
    }
  }
  const parentOf = (id: string) => (id.includes('/') ? id.slice(0, id.lastIndexOf('/')) : null)

  const handleMoveFolder = async (folderId: string, newParentId: string | null) => {
    if (gameLocked && !(await gameClosed('move this folder'))) return // repakxtra: waits for the game to close, then goes on (custom/opDialogs.tsx)
    const rootId = folders.find(f => f.is_root)?.id
    const leaf = folderId.split('/').pop() ?? folderId
    const shown = !newParentId || newParentId === rootId ? leaf : `${newParentId}/${leaf}`
    const moving = shown !== folderId && !shown.startsWith(folderId + '/') ? moveFolderNow(folderId, shown) : null // repakxtra: never into itself (the backend says no)
    try {
      const moved = await runOp('move this folder', () => invoke<string>('move_folder', { id: folderId, newParentId }), { modes: false }) // repakxtra: game open or a mod loaded asks
      if (!moved) { moving?.undo(); alert.error('Folder not moved', 'It stays where it was.'); return } // repakxtra
      const newId = moved.value
      moving?.done(newId)
      if (selectedFolderId === folderId || selectedFolderId === shown) {
        setSelectedFolderId(newId)
      }
      void loadFolders() // repakxtra: the folder watcher's event reloads the list
      setStatus(`Folder moved to "${newId}"`)
    } catch (error) {
      moving?.undo() // repakxtra
      setStatus('Error moving folder: ' + error)
      if (silentRefusal(error)) alert.error('Folder not moved', opText(error)) // repakxtra: the backend toasts every other failure
    }
  }

  const handleRenameFolderConfirm = async (newName: string) => {
    if (!renameFolderPrompt) return
    const { folderId } = renameFolderPrompt
    setRenameFolderPrompt(null)
    const parent = parentOf(folderId)
    const shown = parent ? `${parent}/${newName}` : newName
    const renaming = newName && !/[\\/]/.test(newName) && shown !== folderId ? moveFolderNow(folderId, shown) : null // repakxtra: shows at once

    try {
      const renamed = await runOp('rename this folder', () => invoke<string>('rename_folder', { id: folderId, newName: newName }), { modes: false }) // repakxtra: game open or a mod loaded asks
      if (!renamed) { renaming?.undo(); alert.error('Folder not renamed', 'It keeps its name.'); return } // repakxtra
      const newId = renamed.value
      renaming?.done(newId)
      if (selectedFolderId === folderId || selectedFolderId === shown) {
        setSelectedFolderId(newId)
      }
      void loadFolders() // repakxtra: the folder watcher's event reloads the list
      setStatus(`Folder renamed to "${newName}"`)
    } catch (error) {
      renaming?.undo() // repakxtra
      setStatus('Error renaming folder: ' + error)
      if (silentRefusal(error)) alert.error('Folder not renamed', opText(error)) // repakxtra: the backend toasts every other failure
    }
  }

  const handleToggleModSelection = (mod: ModRecord, e?: MouseEvent | React.MouseEvent) => {
    const currentList = filteredModsRef.current
    // repakxtra: in loadout sections a range goes by the rows shown, since a fold moved every row under the clicked one
    const section = sections ? (e?.target as Element | null)?.closest?.<HTMLElement>('[data-section]')?.dataset.section ?? sections.sectionOf(mod.path) : undefined
    const clickedIndex = sections ? sections.rowAt(mod.path, section) : currentList.findIndex(m => m.path === mod.path)
    if (sections && lastSelectedModIndex.current !== null) {
      const from = lastSelectedRow.current
      const now = from && (sections.rows.find(m => m.path === from.path) ?? sections.rows.find(m => modBase(m.path) === modBase(from.path)))
      const row = now ? sections.rowAt(now.path, from.section) : -1
      lastSelectedModIndex.current = row < 0 ? null : row // folded away: no range from it
    }

    // Shift+Ctrl+click: deselect range from last selected index to clicked index
    if (e?.shiftKey && e?.ctrlKey && lastSelectedModIndex.current !== null && clickedIndex !== -1) {
      const start = Math.min(lastSelectedModIndex.current, clickedIndex)
      const end = Math.max(lastSelectedModIndex.current, clickedIndex)
      const newSelected = new Set(selectedMods)
      for (let i = start; i <= end; i++) {
        newSelected.delete(currentList[i].path)
      }
      setSelectedMods(newSelected)
      return
    }

    // Shift+click: range selection from last selected index to clicked index
    if (e?.shiftKey && lastSelectedModIndex.current !== null && clickedIndex !== -1) {
      const start = Math.min(lastSelectedModIndex.current, clickedIndex)
      const end = Math.max(lastSelectedModIndex.current, clickedIndex)
      const newSelected = new Set(selectedMods)
      for (let i = start; i <= end; i++) {
        newSelected.add(currentList[i].path)
      }
      setSelectedMods(newSelected)
      return
    }

    // Normal toggle (Ctrl+click or checkbox click)
    const newSelected = new Set(selectedMods)
    if (newSelected.has(mod.path)) {
      newSelected.delete(mod.path)
    } else {
      newSelected.add(mod.path)
    }
    setSelectedMods(newSelected)

    // Track last selected index for future Shift+click
    if (clickedIndex !== -1) {
      lastSelectedModIndex.current = clickedIndex
      lastSelectedRow.current = { path: mod.path, section } // repakxtra
    }
  }

  const handleSelectAll = () => {
    setSelectedMods(new Set(mods.map(m => m.path)))
  }

  const selectGroup = useCallback((paths: string[]) => setSelectedMods(prev => toggleGroup(prev, paths)), []) // repakxtra: a loadout heading's Select all

  const handleDeselectAll = () => {
    setSelectedMods(new Set())
  }

  // repakxtra: loadouts and the Nexus source follow a move at once; `moved` counts mods already moved in this batch
  const moveMod = async (modPath: string, folderId: string | null, what: string, moved = new Set<string>()) => {
    const r = await runOp(what, mode => invoke<string>('assign_mod_to_folder', { modPath, folderId, mode }))
    if (r) {
      moved.add(modPath)
      const from = modKey(modPath) // a second copy here can have it too (another priority, on and off): that one stays in its loadouts
      renameModKey(from, modKey(r.value), true, mods.some(m => !moved.has(m.path) && modKey(m.path) === from))
      if (nameKey(r.value) !== nameKey(modPath)) renameSource(nameKey(modPath), nameKey(r.value))
    }
    return r
  }

  const handleAssignToFolder = async (folderId: string | null) => {
    if (gameLocked && !(await gameClosed('move mods'))) return // repakxtra: waits for the game to close, then goes on (custom/opDialogs.tsx)

    if (selectedFiles.size === 0) {
      setStatus('No mods selected')
      return
    }

    // Check if folderId corresponds to the root folder (depth 0)
    // If so, pass null to backend to move to root
    const targetFolder = folders.find(f => f.id === folderId)
    const effectiveFolderId = (targetFolder && targetFolder.depth === 0) ? null : folderId

    // Clear the mod details panel to prevent stale reference crashes
    setSelectedMod(null)

    let moved = 0 // repakxtra: what really moved, after a Cancel or a failure too
    const gone = new Set<string>()
    // repakxtra: the rows move on click; one that did not move goes back (custom/optimisticRows.ts)
    const rows = changeRows(mods, mods.filter(m => selectedFiles.has(m.path)).map(m => moveChange(m, effectiveFolderId)))
    const shownAt = new Map(rows.applied.map(a => [a.from, a.at] as const))
    try {
      for (const modPath of selectedFiles) {
        const r = await moveMod(modPath, effectiveFolderId, 'move mods', gone) // repakxtra: game open, file in use, or name taken asks
        if (!r) break
        settleRow(shownAt.get(modPath) ?? modPath, r.value, { folder_id: effectiveFolderId ?? folders.find(f => f.is_root)?.id ?? null }) // repakxtra: Keep both adds a number
        moved++
      }
      setStatus(moved === selectedFiles.size ? `Moved ${plural(moved, 'mod')} to the folder` : `Moved ${moved} of ${plural(selectedFiles.size, 'mod')}. The rest stayed where they were.`)
      if (moved < selectedFiles.size) alert.error(moved ? `Moved ${moved} of ${plural(selectedFiles.size, 'mod')}` : 'Mods not moved', moved ? 'The rest stayed where they were.' : 'They stayed where they were.') // repakxtra: Cancel in the dialog, the rows went back
      setSelectedMods(new Set())
      void loadFolders() // repakxtra: the folder watcher's event reloads the list
    } catch (error) {
      setStatus(`Error: ${error}`)
      setSelectedMods(new Set()) // repakxtra: the ones that moved have new paths
      void loadFolders()
      // repakxtra: one notice says a refusal and how far a batch got, since the backend toast names only the failed one
      if (silentRefusal(error)) alert.error(moved ? `Moved ${moved} of ${plural(selectedFiles.size, 'mod')}` : 'Mods not moved', `${opText(error)} The rest stayed where they were.`)
      else if (moved) alert.warning(`Moved ${moved} of ${plural(selectedFiles.size, 'mod')}`, 'The rest stayed where they were.')
    } finally {
      rows.undo(p => !gone.has(p)) // repakxtra
      rows.done()
    }
  }

  // repakxtra: where a move puts a row, its folder and its file under that folder (custom/optimisticRows.ts); null: the mods folder
  const moveChange = (m: ModRecord, folderId: string | null) => {
    const rootId = folders.find(f => f.is_root)?.id ?? null
    const rel = (id?: string | null) => (!id || id === rootId ? null : id)
    const path = movedPath(m.path, rel(m.folder_id), rel(folderId))
    return { path: m.path, set: { folder_id: folderId ?? rootId, ...(path && path !== m.path ? { path } : {}) } }
  }

  const handleMoveSingleMod = async (modPath: string, folderId: string | null) => {
    if (gameLocked && !(await gameClosed('move mods'))) return // repakxtra: waits for the game to close, then goes on (custom/opDialogs.tsx)

    // Check if folderId corresponds to the root folder (depth 0)
    const targetFolder = folders.find(f => f.id === folderId)
    const effectiveFolderId = (targetFolder && targetFolder.depth === 0) ? null : folderId

    // Clear the mod details panel if the moved mod was selected
    if (selectedMod && selectedMod.path === modPath) {
      setSelectedMod(null)
    }

    // repakxtra: the row moves on click, and back on a Cancel or a failure (custom/optimisticRows.ts)
    const m = mods.find(x => x.path === modPath)
    const row = changeRows(mods, m ? [moveChange(m, effectiveFolderId)] : [])
    let settled = false
    try {
      const r = await moveMod(modPath, effectiveFolderId, 'move this mod') // repakxtra: game open, file in use, or name taken asks
      if (!r) { row.undo(); alert.error('Mod not moved', 'It stays where it was.'); return } // repakxtra
      settleRow(row.applied[0]?.at ?? modPath, r.value, { folder_id: effectiveFolderId ?? folders.find(f => f.is_root)?.id ?? null }) // repakxtra: Keep both adds a number
      row.done(); settled = true
      setStatus('Mod moved to folder')
      // The mod's path changed, so any selection entry for the old location is
      // now dangling. Drop it rather than leave the toolbar acting on a file
      // that is no longer there.
      setSelectedMods(prev => {
        if (!prev.has(modPath)) return prev
        const next = new Set(prev)
        next.delete(modPath)
        return next
      })
      void loadFolders() // repakxtra: the folder watcher's event reloads the list
    } catch (error) {
      if (!settled) row.undo() // repakxtra
      setStatus('Error moving mod: ' + error)
      if (silentRefusal(error)) alert.error('Mod not moved', opText(error)) // repakxtra: the backend toasts every other failure
    }
  }

  // repakxtra: a tag shows on the rows at once; a mod the backend could not tag loses it again, with a toast (custom/optimisticRows.ts)
  const tagRows = async (paths: string[], tag: string, add: boolean) => {
    const byPath = new Map(mods.map(m => [m.path, m.custom_tags]))
    const rows = changeRows(mods, paths.flatMap(path => {
      const tags: string[] = byPath.get(path) ?? []
      const has = tags.includes(tag)
      return add === has ? [] : [{ path, set: { custom_tags: add ? [...tags, tag].sort() : tags.filter(t => t !== tag) } }]
    }))
    const finishTag = add ? beginTag(tag) : undefined
    try {
      await invoke('change_mod_tags', { changes: paths.map(path => [path, [tag]]), add })
      return paths.length
    } catch (error) {
      rows.undo()
      setStatus(`Error ${add ? 'adding' : 'removing'} tag: ${error}`)
      alert.error(add ? 'Tag not added' : 'Tag not removed', String(error))
      void loadMods()
      return 0
    } finally {
      rows.done()
      finishTag?.()
      void loadTags()
    }
  }

  const handleAddTagToSingleMod = async (modPath: string, tag: string) => {
    if (await tagRows([modPath], tag, true)) setStatus(`Added tag "${tag}"`)
  }

  const handleAddCustomTag = async () => {
    const tag = newTagInput.trim()
    if (!tag || selectedFiles.size === 0) return
    setNewTagInput('')
    const done = await tagRows([...selectedFiles], tag, true)
    if (done) setStatus(`Added tag "${tag}" to ${plural(done, 'mod')}`)
  }

  const handleBulkAssignTag = async (tag: string) => {
    if (selectedFiles.size === 0) return
    const done = await tagRows([...selectedFiles], tag, true)
    if (done) setStatus(`Assigned tag "${tag}" to ${plural(done, 'mod')}`)
  }

  const handleBulkRemoveTag = async (tag: string) => {
    if (selectedFiles.size === 0) return
    const done = await tagRows([...selectedFiles], tag, false)
    if (done) setStatus(`Removed tag "${tag}" from ${plural(done, 'mod')}`)
  }

  // Keep the global tag list in sync when the Install panel creates a new tag
  const registerTagFromInstallPanel = (tag: string) => {
    const trimmed = (tag || '').trim()
    if (!trimmed) return
    setAllTags(prev => prev.includes(trimmed) ? prev : [...prev, trimmed].sort())
  }

  const handleDeleteTagFromCatalog = async (tag: string) => {
    const modCount = mods.filter(m => (m.custom_tags || []).includes(tag)).length
    if (modCount > 0) {
      setDeleteTagConfirm({ tag, modCount })
      return
    }
    await executeDeleteTag(tag)
  }

  // repakxtra: the tag leaves every row and the tag list at once, and comes back with a toast on a failure (custom/optimisticRows.ts)
  const executeDeleteTag = async (tag: string) => {
    const rows = changeRows(mods, mods.filter(m => m.custom_tags?.includes(tag)).map(m => ({ path: m.path, set: { custom_tags: m.custom_tags!.filter(t => t !== tag) } })))
    setAllTags(prev => prev.filter(t => t !== tag))
    try {
      await invoke('delete_tag_from_all_mods', { tag })
      setFilterTag(current => current === tag ? '' : current)
    } catch (error) {
      rows.undo()
      console.error('Error deleting tag:', error)
      alert.error('Tag not deleted', String(error))
    }
    rows.done()
    void loadTags()
  }

  const confirmDeleteTag = async () => {
    if (!deleteTagConfirm) return
    setDeleteTagConfirm(null)
    await executeDeleteTag(deleteTagConfirm.tag)
  }

  const handleRemoveTag = async (modPath: string, tag: string) => {
    if (await tagRows([modPath], tag, false)) setStatus(`Removed tag "${tag}"`) // repakxtra: off the row at once
  }

  // Rename a mod (calls backend to rename actual file)
  const handleRenameMod = async (modPath: string, newName: string) => {
    if (gameLocked && !(await gameClosed('rename this mod'))) return // repakxtra: waits for the game to close, then goes on (custom/opDialogs.tsx)

    // repakxtra: the row shows the new name on click; a Cancel or a failure puts the old one back (custom/optimisticRows.ts)
    const shown = renamedPath(modPath, newName)
    const row = changeRows(mods, shown === modPath ? [] : [{ path: modPath, set: { path: shown } }])
    let settled = false
    try {
      // repakxtra: file in use or name taken asks (Keep both, Replace) through the shared dialog
      const renamed = await runOp('rename this mod', mode => invoke<string>('rename_mod', { modPath, newName, mode }))
      if (!renamed) { row.undo(); alert.error('Mod not renamed', 'It keeps its name.'); return } // repakxtra
      const newPath = renamed.value
      settleRow(row.applied[0]?.at ?? modPath, newPath) // repakxtra: Keep both adds a number, Replace takes the other row's place
      row.done(); settled = true
      renameModKey(modKey(modPath), modKey(newPath), true) // repakxtra: loadouts follow the rename
      renameSource(nameKey(modPath), nameKey(newPath)) // repakxtra: so does its Nexus source
      setStatus(`Renamed to "${newName}"`)
      setSelectedMod(now => (now && now.path === modPath ? { ...now, path: newPath } : now)) // repakxtra: details read the new file; the folder watcher's event reloads the list
    } catch (error) {
      if (!settled) row.undo() // repakxtra
      setStatus(`Error renaming mod: ${error}`)
      console.error('Error renaming mod:', error)
      if (silentRefusal(error)) alert.error('Mod not renamed', opText(error)) // repakxtra: the backend toasts every other failure
    }
  }

  // Stable identities for every callback handed to a mod row.
  //
  // ModItem is memoized, but the handlers above are re-created on each App
  // render, so without this every row in the list re-renders whenever any App
  // state changes — including on each selection click.
  const stableModSelect = useStableCallback(handleModSelect)
  const stableToggleModSelection = useStableCallback(handleToggleModSelection)
  const stableToggleMod = useStableCallback(handleToggleMod)
  const stableDeleteMod = useStableCallback(handleDeleteMod)
  const stableRemoveTag = useStableCallback(handleRemoveTag)
  const stableSetPriority = useStableCallback(handleSetPriority)
  const stableContextMenu = useStableCallback(handleContextMenu)
  const stableRenameMod = useStableCallback(handleRenameMod)
  // repakxtra: "Already installed" (A1): one neutral toast for the batch, Show it opens the Library on those mods
  const list = (xs: string[]) => (xs.length < 3 ? xs.join(' and ') : `${xs.slice(0, -1).join(', ')}, and ${xs[xs.length - 1]}`)
  const stableShowSame = useStableCallback((items: SameMod[]) => {
    if (!items?.length) return
    sameMods.current.push(...items)
    const names = items.map(i => nameKey(i.path))
    const one = items.length === 1
    alert.info(one ? 'Already installed' : `${items.length} mods already installed`,
      one ? `Kept your copy of ${names[0]}.` : `Kept your copies of ${list(items.length > 3 ? [...names.slice(0, 3), `${items.length - 3} more`] : names)}.`,
      { action: { label: one ? 'Show it' : 'Show them', onClick: () => showInLibrary(items.map(i => i.path)) } })
  })
  const stableClearRenaming = useStableCallback(() => setRenamingModPath(null))
  const stableRenameBlocked = useStableCallback(() =>
    lockNarrowed() ? alert.warning('Mod loaded', 'The game has this mod loaded. The lock on its row says how to unload it.') // repakxtra: Galacta Mode
      : alert.warning('Game running', 'Close the game, then rename it again. Mods cannot be renamed while it is running.')
  )
  // repakxtra: a row's Delete while the game runs: the delete waits for the game to close (handleDeleteMod asks)
  const stableDeleteBlocked = useStableCallback((path?: string) => { if (path) void handleDeleteMod(path) })

  const handleResizeStart = (e: React.MouseEvent<HTMLDivElement>) => {
    setIsResizing(true)
    e.preventDefault()
  }

  const handleResizeMove = (e: MouseEvent) => {
    if (!isResizing) return

    const containerWidth = window.innerWidth
    const newLeftWidth = (e.clientX / containerWidth) * 100

    // Constrain right panel between 25% and 30% (left panel 70% - 75%)
    if (newLeftWidth >= 70 && newLeftWidth <= 75) {
      setLeftPanelWidth(newLeftWidth)
      if (isRightPanelOpen) {
        setLastPanelWidth(newLeftWidth)
      }
    }
  }

  const handleResizeEnd = () => {
    setIsResizing(false)
  }

  const handleFiltersResizeStart = (e: React.MouseEvent<HTMLDivElement>) => {
    setIsFiltersResizing(true)
    const filtersElement = e.currentTarget.previousElementSibling as HTMLElement
    filtersResizeRef.current = {
      startY: e.clientY,
      startHeight: filtersHeight !== null ? filtersHeight : (filtersElement?.offsetHeight || 200)
    }
    e.preventDefault()
  }

  const handleFiltersResizeMove = (e: MouseEvent) => {
    if (!isFiltersResizing) return
    const deltaY = e.clientY - filtersResizeRef.current.startY
    const newHeight = Math.max(50, Math.min(window.innerHeight - 200, filtersResizeRef.current.startHeight + deltaY))
    setFiltersHeight(newHeight)
  }

  const handleFiltersResizeEnd = () => {
    setIsFiltersResizing(false)
  }

  const toggleRightPanel = () => {
    if (isRightPanelOpen) {
      // Collapse
      setLastPanelWidth(leftPanelWidth)
      setLeftPanelWidth(100)
      setIsRightPanelOpen(false)
    } else {
      // Expand
      setLeftPanelWidth(lastPanelWidth)
      setIsRightPanelOpen(true)
    }
  }

  useEffect(() => {
    if (isResizing) {
      document.addEventListener('mousemove', handleResizeMove)
      document.addEventListener('mouseup', handleResizeEnd)
      return () => {
        document.removeEventListener('mousemove', handleResizeMove)
        document.removeEventListener('mouseup', handleResizeEnd)
      }
    }
  }, [isResizing])

  useEffect(() => {
    if (isFiltersResizing) {
      document.addEventListener('mousemove', handleFiltersResizeMove)
      document.addEventListener('mouseup', handleFiltersResizeEnd)
      return () => {
        document.removeEventListener('mousemove', handleFiltersResizeMove)
        document.removeEventListener('mouseup', handleFiltersResizeEnd)
      }
    }
  }, [isFiltersResizing])

  // The Project Galacta mod is identified by content (WBP_Galacta asset), not by
  // name or path, so it stays correctly detected across enable/disable renames.
  // If it isn't in ~mods, fall back to the external match from the base game's
  // Paks folder (see refreshExternalGalactaMod).
  // repakxtra: memoized (here and the lists below), so a keystroke, a progress tick or a log line no longer re-reads
  // every file of every mod and re-filters and re-sorts the whole library
  const projectGalactaMod = useMemo(() => mods.find(mod => {
    const files = modDetails[mod.path]?.files
    return Array.isArray(files) && files.some((f: string) => f.toLowerCase().includes('wbp_galacta'))
  }) || externalGalactaMod, [mods, modDetails, externalGalactaMod])

  // repakxtra: search matches every typed word in any order, or the exact phrase; close matches only when nothing matches
  const exactSearch = useUiPref('search-exact')
  useReleaseLook() // the version line drops "test build" while Release look is on
  const libraryName = (m: ModRecord) => { const { name, suffix } = rowName(m); return hideSuffix ? name : name + suffix } // the name a row shows
  const loadoutsByMod = useLoadoutIndex()
  const matchesLibrary = (m: ModRecord) => directMatch(libraryName(m), searchQuery, exactSearch)
    || directMatch(m.path.split(/[/\\]/).pop() ?? '', searchQuery, exactSearch)
    || loadoutsByMod.get(modKey(m.path))?.some(l => directMatch(l.name, searchQuery, exactSearch))
  // repakxtra: withSearch false keeps every other filter for close matches; `only` keeps just that one filter (unhide)
  const keepMod = useCallback((mod: ModRecord, withSearch: boolean, only?: 'tag' | 'heroes' | 'types') => {
    // Project Galacta is managed from its own Tools panel toggle, not the mods list
    if (projectGalactaMod && mod.path === projectGalactaMod.path) return false
    // repakxtra: the Project Galacta loader never shows in the Library, by name too (before its files are read). Setup manages it
    if (!loadoutable(modKey(mod.path))) return false

    // Search query
    if (searchQuery && withSearch && !matchesLibrary(mod)) return false

    const modTags = toTagArray(mod.custom_tags)

    if ((!only || only === 'tag') && filterTag && !modTags.includes(filterTag)) {
      return false
    }

    // New: Multi-select Character/Hero and Category filters using Mod Detection API
    const hasCharFilter = (!only || only === 'heroes') && selectedCharacters.size > 0
    const hasCatFilter = (!only || only === 'types') && selectedCategories.size > 0
    if (hasCharFilter || hasCatFilter) {
      const d = modDetails[mod.path]
      if (!d) return false // wait for details when filters active

      if (hasCatFilter) {
        const mainCatMatch = d.category && selectedCategories.has(d.category)
        const adds = getAdditionalCategories(d)
        const addCatMatch = adds.some((cat: string) => selectedCategories.has(cat))
        const nexusMatch = selectedCategories.has(NEXUS_TYPE) && Boolean(sourceOf(mod.path)) // repakxtra: the Nexus type filter
        if (!mainCatMatch && !addCatMatch && !nexusMatch) return false
      }

      if (hasCharFilter) {
        const isMulti = typeof d.mod_type === 'string' && d.mod_type.startsWith('Multiple Heroes')
        const isGeneric = !d.character_name && !isMulti

        let multiMatch = false
        if (isMulti && d.files) {
          const heroes = detectHeroes(d.files)
          multiMatch = heroes.some(h => selectedCharacters.has(h))
        }

        const match = (
          (d.character_name && selectedCharacters.has(d.character_name)) ||
          (isMulti && selectedCharacters.has('__multi')) ||
          (isGeneric && selectedCharacters.has('__generic')) ||
          multiMatch
        )
        if (!match) return false
      }
    }

    return true
  }, [projectGalactaMod, searchQuery, exactSearch, hideSuffix, filterTag, selectedCharacters, selectedCategories, modDetails, nexusSources, loadoutsByMod]) // eslint-disable-line react-hooks/exhaustive-deps
  const baseFilteredMods = useMemo(() => mods.filter(mod => keepMod(mod, true)), [mods, keepMod])

  // Apply folder filter to get final list for display
  const inFolder = useCallback((mod: ModRecord) => {
    if (selectedFolderId === 'all') return true

    if (showSubfolderMods) {
      // Match exact folder OR subfolder
      // e.g. if selected is "Category", match "Category" and "Category/Sub"
      return mod.folder_id === selectedFolderId ||
        (mod.folder_id && mod.folder_id.startsWith(selectedFolderId + '/'))
    } else {
      // Match exact folder only
      return mod.folder_id === selectedFolderId
    }
  }, [selectedFolderId, showSubfolderMods])
  const folderMods = useMemo(() => baseFilteredMods.filter(inFolder), [baseFilteredMods, inFolder])
  const isEncrypted = useCallback((p: string) => Boolean(modDetails[p]?.is_encrypted), [modDetails]) // repakxtra: the Encrypted tab
  const filteredMods = useMemo(() => {
    // repakxtra: each name lowercased once, not twice per comparison
    const names = new Map(folderMods.map(m => [m, (m.custom_name || m.path.split(/[/\\]/).pop() || '').toLowerCase()]))
    return folderMods.filter(matchesState(modState, isEncrypted)).sort((a, b) => {
      if (sortBy === 'enabled' && Boolean(a.enabled) !== Boolean(b.enabled)) return a.enabled ? -1 : 1
      if (sortBy === 'name' || sortBy === 'enabled') {
        const aName = names.get(a)!
        const bName = names.get(b)!
        return sortDirection === 'asc' ? nameCollator.compare(aName, bName) : nameCollator.compare(bName, aName)
      } else {
        const aTime = a.modified_date || 0
        const bTime = b.modified_date || 0
        return sortDirection === 'asc' ? aTime - bTime : bTime - aTime
      }
    })
  }, [folderMods, modState, isEncrypted, sortBy, sortDirection, brokenVersion])

  // repakxtra: the one jump to mods in the Library (custom/showInLibrary.ts). Filters clear only when they hide one of them
  const closeOver = useStableCallback(() => { setPanel('settings', false); setPanel('clash', false); setPanel('tools', false) })
  // only the filters that hide one of them
  const unhide = (list: ModRecord[]) => {
    if (!list.every(inFolder)) setSelectedFolderId('all')
    if (searchQuery && !list.every(matchesLibrary)) { setLocalSearch(''); debouncedSetSearch(''); setSearchQuery('') }
    if (!list.every(m => keepMod(m, false, 'heroes'))) setSelectedCharacters(new Set())
    if (!list.every(m => keepMod(m, false, 'types'))) setSelectedCategories(new Set())
    if (!list.every(m => keepMod(m, false, 'tag'))) setFilterTag('')
  }
  const jumpToMods = useStableCallback(async (paths: string[]) => {
    const full = (p: string) => p.replace(/\//g, '\\').toLowerCase()
    closeOver()
    setView('library')
    let list = mods
    // a file switched, restored, or renamed since: the list is read again before any copy of it under another ending counts
    if (!paths.every(p => list.some(m => full(m.path) === full(p)))) list = await loadMods()
    const found = [...new Set(paths.flatMap(p => list.find(m => full(m.path) === full(p)) ?? list.find(m => modId(m.path) === modId(p)) ?? []))]
    if (!found.length) { alert.warning('Not in the Library', `${paths.length === 1 ? `${nameKey(paths[0])} is` : 'These mods are'} no longer installed under that name.`); return }
    if (!found.every(m => shownMods.some(s => s.path === m.path))) { // close matches of a typo are on show too
      unhide(found)
      if (!found.every(matchesState(modState, isEncrypted))) setModState('all')
    }
    if (selectedMod && modId(selectedMod.path) === modId(found[0].path)) setSelectedMod(null) // the list scrolls only to a newly viewed mod
    found.forEach(m => revealSection(m.path))
    if (found.length > 1) setSelectedMods(new Set(found.map(m => m.path)))
    requestAnimationFrame(() => { setSelectedMod(found[0]); focusRow(found[0].path) })
  })
  const showConflictsAt = useStableCallback((path: string) => { void handleCheckClashes(path) })
  const [settingsPage, setSettingsPage] = useState<SettingsPage | null>(null)
  const openSettingsAt = useStableCallback((page: SettingsPage) => { closeOver(); setSettingsPage(page); setPanel('settings', true) })
  useEffect(() => { if (!panels.settings) setSettingsPage(null) }, [panels.settings]) // the header's button opens General again
  useScreenLinks(jumpToMods, showConflictsAt, closeOver, openSettingsAt)
  // the details panel's folder, hero, and tag: that filter, with the others cleared only when they would hide the mod itself
  const narrowTo = (mod: ModRecord) => ({ folder, hero, tag }: { folder?: string; hero?: string; tag?: string }) => {
    if (!shownMods.some(s => s.path === mod.path)) unhide([mod])
    if (folder) setSelectedFolderId(folder)
    if (hero) setSelectedCharacters(new Set([hero]))
    if (tag) setFilterTag(tag)
  }

  // repakxtra: built-in rows head the list unless a filter narrows it; search matches their names, On and Off their state
  const builtinRows = useBuiltinRows()
  const libraryMods = useMemo(() => selectedCharacters.size || selectedCategories.size || filterTag || selectedFolderId !== 'all' ? filteredMods
    : [...builtinRows.filter(r => directMatch(r.custom_name, searchQuery, exactSearch) && matchesState(modState, isEncrypted)(r as ModRecord)), ...filteredMods],
  [filteredMods, builtinRows, selectedCharacters, selectedCategories, filterTag, selectedFolderId, searchQuery, exactSearch, modState, isEncrypted, brokenVersion])
  // repakxtra: close matches show only when nothing matches as typed, never with Exact match, and never above real matches
  const builtinsListed = !(selectedCharacters.size || selectedCategories.size || filterTag || selectedFolderId !== 'all')
  const closePool = useMemo(() => (!searchQuery.trim() || exactSearch || folderMods.length || libraryMods.length
    || (builtinsListed && builtinRows.some(r => directMatch(r.custom_name, searchQuery))) ? null // a built-in one tab away matches too
    : closeMatches([...(builtinsListed ? builtinRows as ModRecord[] : []), ...mods.filter(m => keepMod(m, false) && inFolder(m))], m => [libraryName(m)], searchQuery, Infinity)),
  [searchQuery, exactSearch, folderMods.length, libraryMods.length, mods, keepMod, inFolder, builtinRows, builtinsListed])
  // the chosen tab's first 20 (the cap after the tab, so a match in it is never pushed out by others)
  const closeMods = useMemo(() => (closePool ?? []).filter(matchesState(modState, isEncrypted)).slice(0, 20), [closePool, modState, isEncrypted, brokenVersion])
  const shownMods = closeMods.length ? closeMods : libraryMods
  const builtinPaths = useMemo(() => new Set(builtinRows.map(r => r.path)), [builtinRows])
  const navMods = useMemo(() => (closeMods.length ? closeMods.filter(m => !builtinPaths.has(m.path)) : filteredMods), [closeMods, builtinPaths, filteredMods]) // the arrow keys walk the mods shown, never a built-in

  // Keep filteredModsRef in sync for Shift+click range selection (repakxtra: the rows shown, built-ins too)
  const sections = useLibrarySections(shownMods, searchQuery) // repakxtra: null while off
  const sectioned = Boolean(sections)
  useEffect(() => { lastSelectedModIndex.current = null }, [sectioned]) // repakxtra: rows of another list are no range
  filteredModsRef.current = sections ? sections.rows : shownMods
  useLibraryFocus(navMods, sectioned ? `${viewMode} sections` : viewMode, selectedMod?.path ?? null, setSelectedMod, sections && { ...sections, setSection }) // repakxtra: focus survives filters, sorts, deletes and view switches
  useEffect(() => { // repakxtra: checked and viewed mods follow their files after a change made elsewhere (Home), removed ones drop
    const paths = [...mods.map(m => m.path), ...builtinList.map(b => b.path)] // repakxtra: and the built-in rows
    setSelectedMods(prev => { const now = relink(prev, paths); return now ? new Set(now) : prev })
    setSelectedMod(prev => { const now = prev && relink([prev.path], paths); return now ? mods.find(m => m.path === now[0]) ?? null : prev })
  }, [mods])

  // Keyboard shortcuts handler (must be after filteredMods is defined)
  useEffect(() => {
    const handleKeyDown = (e: KeyboardEvent) => {
      const key = e.key.toLowerCase()
      const ctrl = e.ctrlKey
      const shift = e.shiftKey

      // Skip if typing in an input field (except Escape and Ctrl+F)
      const eventTarget = e.target
      const isInputActive = eventTarget instanceof HTMLElement &&
        (eventTarget.tagName === 'INPUT' || eventTarget.tagName === 'TEXTAREA')
      if (isInputActive && key !== 'escape' && !(ctrl && key === 'f')) return

      // F5 - Disable browser refresh
      if (key === 'f5') {
        e.preventDefault()
        return
      }
      // repakxtra: an IME word is no shortcut, and an open dialog passes only Esc and Ctrl+R to the Library's keys
      if (e.isComposing || confirmOpen() || (topModal() && key !== 'escape' && !(ctrl && key === 'r' && !shift))) return
      // Ctrl+R - Full React reinit
      else if (ctrl && key === 'r' && !shift) {
        e.preventDefault()
        cue('tap') // repakxtra
        window.location.reload()
      }
      // Ctrl+F - Focus search
      else if (ctrl && key === 'f') {
        e.preventDefault()
        if (searchInputRef.current) cue('select') // repakxtra
        searchInputRef.current?.focus()
      }
      // Ctrl+Shift+R - Refresh mods only
      else if (ctrl && shift && key === 'r') {
        e.preventDefault()
        cue('tap') // repakxtra
        alert.info('Mods refreshed', 'Refreshed mods list.')
        void loadMods().then(rescanVerdicts) // repakxtra: and every update check
      }
      // Ctrl+, - Settings
      else if (ctrl && key === ',') {
        e.preventDefault()
        if (!panels.settings) cue('open') // repakxtra
        setPanel('settings', true)
      }
      // Escape - Close panels or deselect
      else if (key === 'escape') {
        if (topModal()?.matches('.input-prompt-overlay')) return // repakxtra: a name prompt (over Install, say) closes only itself
        if (panels.shortcuts) setPanel('shortcuts', false)
        else if (panels.settings) setPanel('settings', false)
        else if (panels.tools) setPanel('tools', false)
        else if (panels.install) closeInstallPanel() // repakxtra: as Cancel
        else if (panels.clash) setPanel('clash', false)
        else if (modalOpen()) return // repakxtra: another dialog takes its own Esc, the Library behind it keeps its selection
        else if (selectedMod) setSelectedMod(null)
        else if (selectedMods.size > 0) setSelectedMods(new Set()) // repakxtra: Esc clears the selection, as F1 says
        if (panels.shortcuts || panels.settings || panels.tools || panels.install || panels.clash || selectedMod || selectedMods.size) cue('close') // repakxtra
      }
      else if (key !== 'f1' && (e.defaultPrevented || dialogOpen())) return // repakxtra: Home or a dialog is showing: the Library's selection keys below stay quiet
      // Ctrl+E - Toggle mod enabled/disabled
      else if (ctrl && key === 'e' && selectedMod) {
        e.preventDefault()
        if (!(gameLocked)) cue('toggle', { direction: selectedMod.enabled ? 'back' : 'forward' }) // repakxtra
        handleToggleMod(selectedMod.path)
      }
      // F2 - Rename mod
      else if (key === 'f2' && selectedMod) {
        e.preventDefault()
        if (gameLocked) {
          alert.warning(
            'Game running',
            'Close the game, then rename it again. Mods cannot be renamed while it is running.'
          )
          return
        }
        cue('tap', { emphasis: 'subtle' }) // repakxtra
        sections?.reveal(selectedMod.path) // repakxtra: a row folded away cannot be renamed
        setRenamingModPath(selectedMod.path)
      }
      // Enter - Open mod details
      else if (key === 'enter' && selectedMod && !isRightPanelOpen && !(e.target as Element).closest?.('.mod-type-badge')) { // repakxtra: a row's own tag buttons press themselves
        e.preventDefault()
        setLeftPanelWidth(lastPanelWidth > 60 ? lastPanelWidth : 70)
        cue('open') // repakxtra
        setIsRightPanelOpen(true)
      }
      // Arrow navigation
      else if (['arrowup', 'arrowdown', 'arrowleft', 'arrowright'].includes(key)) {
        if (navMods.length === 0) return
        e.preventDefault()
        if (sections) { // repakxtra: line by line, headings too (custom/librarySections.tsx)
          const grid = modsGridRef.current && getComputedStyle(modsGridRef.current)
          const cols = grid?.display === 'grid' ? grid.gridTemplateColumns.split(' ').filter(Boolean).length : 1
          sections.step(key, cols, selectedMod?.path ?? null, setSelectedMod)
          return
        }

        const currentIndex = selectedMod
          ? navMods.findIndex(m => m.path === selectedMod.path)
          : -1

        let newIndex = currentIndex

        if (viewMode === 'list' || viewMode === 'list-compact') {
          // List view: only up/down
          if (key === 'arrowup') newIndex = Math.max(0, currentIndex - 1)
          else if (key === 'arrowdown') newIndex = Math.min(navMods.length - 1, currentIndex + 1)
        } else {
          // Grid/Card view: all 4 directions
          // Calculate actual items per row by measuring the grid layout
          let itemsPerRow = 1
          const grid = modsGridRef.current
          if (grid) {
            const items = grid.querySelectorAll<HTMLElement>('.mod-card')
            if (items.length >= 2) {
              // Count how many items share the same top offset (are in the first row)
              const firstTop = items[0].offsetTop
              let count = 0
              for (const item of items) {
                if (item.offsetTop === firstTop) count++
                else break
              }
              itemsPerRow = Math.max(1, count)
            }
          }
          if (key === 'arrowup') newIndex = Math.max(0, currentIndex - itemsPerRow)
          else if (key === 'arrowdown') newIndex = Math.min(navMods.length - 1, currentIndex + itemsPerRow)
          else if (key === 'arrowleft') newIndex = Math.max(0, currentIndex - 1)
          else if (key === 'arrowright') newIndex = Math.min(navMods.length - 1, currentIndex + 1)
        }

        // repakxtra: focus moves with the viewed mod, so Enter and Space act on the row on show (custom/libraryFocus.ts)
        const next = navMods[newIndex] ?? navMods[0]
        if (next.path !== selectedMod?.path) { cue('select'); setSelectedMod(next) } // repakxtra
        focusRow(next.path)
      }
      // repakxtra: only the selection toolbar can delete several mods.
      else if (key === 'delete' && !e.repeat) {
        const hovered = hoveredMod()
        if (!hovered && selectedMods.size > 1) return
        const path = hovered ? hovered.modPath : selectedMods.values().next().value
          ?? (document.activeElement?.closest('.lib-head') ? undefined : selectedMod?.path)
        if (!path) return
        e.preventDefault()
        if (hovered?.builtin !== undefined || isBuiltin(path)) { warnBuiltinDelete(); return }
        cue('close', { emphasis: 'strong' })
        void handleDeleteMod(path)
      }
      // F1 - Show shortcuts help
      else if (key === 'f1') {
        e.preventDefault()
        if (!panels.shortcuts) cue('open') // repakxtra
        setPanel('shortcuts', true)
      }
    }

    window.addEventListener('keydown', handleKeyDown)
    return () => window.removeEventListener('keydown', handleKeyDown)
  }, [
    selectedMod, selectedMods, panels, viewMode,
    navMods, sections, isRightPanelOpen, lastPanelWidth
  ])

  // Keep the selected mod on screen. `block: 'nearest'` makes this a no-op when
  // the card is already visible, so clicking a mod never yanks the list - it
  // only moves for selections the user did not make by clicking: arrow-key
  // navigation, and reveals from the Asset Explorer window. Depends on
  // filteredMods because a reveal clears the filters first, and the card only
  // exists once that re-render has landed.
  // filteredMods changes every render, so only scroll once per selection (the
  // key ignores the toggle rename)
  const lastRevealedModRef = useRef<string | null>(null)
  useEffect(() => {
    if (!selectedMod) {
      lastRevealedModRef.current = null
      return
    }
    const grid = modsGridRef.current
    if (!grid) return

    const revealKey = modBase(selectedMod.path) // repakxtra
    if (lastRevealedModRef.current === revealKey) return

    const card = rowElement(grid, selectedMod.path, sections?.sectionOf(selectedMod.path)) // repakxtra
    // Not rendered yet (reveal cleared the filters): retry next render
    if (!card) return

    lastRevealedModRef.current = revealKey
    card.scrollIntoView({ block: 'nearest', inline: 'nearest' })
  }, [selectedMod, navMods, sections])

  // The list reflows when the details panel settles, which can push the
  // selected card out of view
  useEffect(() => {
    if (!isPanelSettled || !selectedMod) return
    if (!modsGridRef.current) return
    rowElement(modsGridRef.current, selectedMod.path, sections?.sectionOf(selectedMod.path)) // repakxtra
      ?.scrollIntoView({ block: 'nearest', inline: 'nearest' })
  }, [isPanelSettled])

  // repakxtra: the sidebar's folder counts in one pass (custom/folderCounts.ts), in place of an unused per-folder grouping
  const countsByFolder = useMemo(() => folderCounts(baseFilteredMods, showSubfolderMods), [baseFilteredMods, showSubfolderMods])

  const toggleFolder = (folderId: string) => {
    const newExpanded = new Set(expandedFolders)
    if (newExpanded.has(folderId)) {
      newExpanded.delete(folderId)
    } else {
      newExpanded.add(folderId)
    }
    setExpandedFolders(newExpanded)
  }


  /** Cancel and Esc on the install panel: it closes and the drop's unpacked archives go (xtra_unpacked.rs). */
  function closeInstallPanel() { setPanel('install', false); invoke('forget_unpacked_archives').catch(() => undefined) }
  const handleInstallMods = async (sent: InstallModPayload[], ticket: InstallTicket = takeInstallLoadout()) => { // repakxtra: its loadout choice, taken as Install is pressed
    const modsWithSettings = sent.filter(m => m.enabled !== false) // repakxtra: left-out archive mods go to the backend only, to be skipped
    setPanel('install', false)
    if (ticket.job?.preview) warmPreviews() // repakxtra: the reader mounts the game while the install runs
    // Deliberately not cleared: the startup diagnostics above are exactly the
    // context a failed install needs, and wiping them here meant a bug report
    // never contained them. The user can still clear the drawer by hand.
    uiLog.info('Install', `Installing ${plural(modsWithSettings.length, 'mod')}...`)

    discordBusy(`Installing ${plural(modsWithSettings.length, 'mod')}`) // repakxtra

    const modCount = modsWithSettings.length
    const waits = inLine() > 0 // repakxtra: another install or update runs, this one waits its turn (custom/modOpLine.ts)
    let ownTurn = !waits // its turn has come: only then does a progress event belong to it
    let sameSeen: SameMod[] | null = null // repakxtra: the left-out list as this install ended, before the next one clears the shared one
    const sameOf = (m: InstallModPayload) => sameRow(sameSeen ?? sameMods.current, modsWithSettings, m, sent.indexOf(m)) // repakxtra: left out as already installed
    const isNew = (m: InstallModPayload) => !sameOf(m)

    // Start progress bar (indeterminate until backend sends progress events)
    setIsModsLoading(true)
    setModLoadingProgress(-1)

    // Use promise toast for loading state and result
    // The backend spawns threads and returns immediately, so we need to wait
    // for the install_complete event to know when installation is actually done
    // repakxtra: the toast's bottom bar fills with the backend's percent (no percent text), and it closes when the files
    // are in: tags, loadouts and previews run after it
    let installToast = -1
    let ended = false // a late percent never lands on the finished toast
    const unlistenToastProgress = listen('install_progress', (event: any) => {
      const pct = Math.max(0, Math.min(100, Math.round(Number(event.payload) || 0)))
      if (installToast >= 0 && !ended && ownTurn) alert.updateToast(installToast, { progressValue: pct })
    })
    const request = `${Date.now()}-${Math.random().toString(36).slice(2)}` // repakxtra: install_complete names it
    const installed = takeTurn(async () => {
        sameMods.current = [] // repakxtra
        // Create a promise that resolves when install_complete event fires
        type Outcome = { name: string; source: string; requested?: string; whole?: boolean; index?: number; outputPath?: string } // repakxtra
        let stopWaiting = () => {}
        const installCompletePromise = new Promise<{ failed: Outcome[]; done?: Outcome[] }>((resolve, reject) => { // repakxtra: what failed in a partial install
          let unlistenComplete: UnlistenFn | null = null
          let unlistenError: UnlistenFn | null = null
          let unlistenRefused: UnlistenFn | null = null // repakxtra
          let timeoutId: ReturnType<typeof setTimeout> | null = null
          // repakxtra: a refused install (the command itself failed) never completes: its listeners and timer stop here
          stopWaiting = () => { if (timeoutId) clearTimeout(timeoutId); unlistenComplete?.(); unlistenError?.(); unlistenRefused?.() }

          // Set a reasonable timeout (10 minutes for large mods)
          timeoutId = setTimeout(() => {
            if (unlistenComplete) unlistenComplete()
            if (unlistenError) unlistenError()
            if (unlistenRefused) unlistenRefused() // repakxtra
            reject(new Error('Installation timed out after 10 minutes'))
          }, 10 * 60 * 1000)

          // Listen for success
          listen('install_complete', (event: any) => {
            if (event.payload?.request !== request) return // repakxtra: another install's, or a mod update's (it sends none)
            if (timeoutId) clearTimeout(timeoutId)
            if (unlistenComplete) unlistenComplete()
            if (unlistenError) unlistenError()
            if (unlistenRefused) unlistenRefused() // repakxtra
            if (event.payload?.all_failed) reject(new Error('Nothing was installed. Details are in Logs.')) // repakxtra: not only from the failure toast's title
            else resolve({ failed: Array.isArray(event.payload?.failed) ? event.payload.failed : [], done: Array.isArray(event.payload?.done) ? event.payload.done : undefined })
          }).then(unlisten => { unlistenComplete = unlisten })

          // repakxtra: a failure the shared dialog explains (game open, file in use) comes without a toast
          listen('xtra_op_refused', (event: any) => {
            if (event.payload?.title === 'Installation failed') {
              if (timeoutId) clearTimeout(timeoutId)
              if (unlistenComplete) unlistenComplete()
              if (unlistenError) unlistenError()
            if (unlistenRefused) unlistenRefused() // repakxtra
              reject(new Error(event.payload?.description || 'Installation failed'))
            }
          }).then(unlisten => { unlistenRefused = unlisten })

          // Listen for failure (from toast_events via toast_notification)
          listen('toast_notification', (event: any) => {
            // Check if this is an installation failure toast
            if (event.payload?.title === 'Installation failed') {
              if (timeoutId) clearTimeout(timeoutId)
              if (unlistenComplete) unlistenComplete()
              if (unlistenError) unlistenError()
            if (unlistenRefused) unlistenRefused() // repakxtra
              reject(new Error(event.payload?.description || 'Installation failed'))
            }
          }).then(unlisten => { unlistenError = unlisten })
        })

        // Start the installation (returns immediately since backend spawns threads)
        installCompletePromise.catch(() => {}) // repakxtra: when the command fails first, a later rejection here is not unhandled
        try { await invoke('install_mods', { mods: sent, request }) } catch (e) { stopWaiting(); throw e } // repakxtra: with the left-out ones, and this install's id

        // Wait for the actual installation to complete
        // repakxtra: a failed mod is known by the file or archive it came from (its output name may have changed: a
        // priority suffix, a number for Keep both). One that matches no row is still counted and named.
        const { failed: failedList, done: doneList } = await installCompletePromise
        sameSeen = [...sameMods.current]
        const pathKey = (p: string) => p.replace(/\\/g, '/').toLowerCase()
        const asked = (m: InstallModPayload) => m.customName || m.mod_name || ''
        const fresh = (doneList ?? []).flatMap(d => {
          const row = d.index == null ? undefined : sent[d.index]
          if (!row || row.enabled === false || !d.outputPath || pathKey(d.source) !== pathKey(row.path)) return []
          return [{ ...row, outputPath: d.outputPath, row }]
        })
        const outputs = new Set(fresh.map(m => m.row))
        const failed = modsWithSettings.filter(m => isNew(m) && !outputs.has(m))
        // the rows that failed, then any failed result that has no row of its own (an archive pak with no settings row)
        const failedNames = [...failed.map(m => asked(m) || nameKey(m.path)),
          ...failedList.filter(f => !failed.some(m => pathKey(m.path) === pathKey(f.source))).map(f => f.requested || f.name)]
        return { count: fresh.length, fresh, failed, failedNames } // repakxtra: without the ones already installed
      }, () => { // its turn: the toast says what it does now, and the Library's bar follows it
        ownTurn = true
        setIsModsLoading(true); setModLoadingProgress(-1)
        if (waits) alert.updateToast(installToast, { description: plural(modCount, 'mod') })
      }).finally(() => { ended = true; unlistenToastProgress.then(u => u()) })
    installToast = alert.promise(installed, {
        loading: {
          title: 'Installing mods',
          description: waits ? `${plural(modCount, 'mod')}, waiting for the one before` : plural(modCount, 'mod'),
          progressValue: 0,
        },
        success: (result) => result.failedNames.length ? { // repakxtra: a partial install is a warning that names what is missing
          color: 'warning',
          // a count only when every name is a row of the card, so the title and the names never disagree
          title: result.failed.length && result.failedNames.length === result.failed.length ? `Installed ${result.count} of ${plural(result.count + result.failed.length, 'mod')}` : 'Some mods not installed',
          description: `Not installed: ${namesMore(result.failedNames, result.failedNames.length, 3)}. Details are in Logs.`,
          progressValue: undefined,
        } : {
          title: 'Installation complete',
          description: result.count ? `Successfully installed ${plural(result.count, 'mod')}` : 'Nothing new. Every mod was already installed.', // repakxtra
          progressValue: undefined, // repakxtra: back to the auto-dismiss bar
        },
        error: (err) => ({
          title: 'Installation failed',
          description: opText(err instanceof Error ? err.message : err), // repakxtra: without the shared dialog's tag, as the backend's toast words it (one notice)
          progressValue: undefined,
        })
      })
    installed.then(async ({ fresh, failedNames }) => {
        const changes = fresh.flatMap(m => m.selectedTags?.length ? [[m.outputPath, m.selectedTags] as const] : [])
        let tagged = false
        let tagsFailed = 0
        const untagged = new Set<string>()
        if (changes.length) {
          try {
            await invoke('change_mod_tags', { changes, add: true })
            tagged = true
          } catch (e) {
            console.error('Failed to save install tags', e)
            for (const [path, tags] of changes) { tagsFailed += tags.length; untagged.add(path) }
          }
        }

        if (tagsFailed) alert.warning('Tags not added', `${plural(tagsFailed, 'tag')} could not be added to the new mods. Right-click a mod, then Assign tag, to add them.`,
          { action: { label: untagged.size === 1 ? 'Show it' : 'Show them', onClick: () => showInLibrary([...untagged]) } })
        // repakxtra: Save as a loadout, the copies already installed included
        const kept = modsWithSettings.flatMap(m => { const s = sameOf(m); return s ? [{ path: s.path, loadouts: m.loadouts }] : [] })
        const listed = listAfterInstall(request, tagged) // repakxtra: one listing for the loadout step and the reload below
        if (tagged) void showMods(listed) // repakxtra: a listing made for the tags, which nothing has shown yet
        if (fresh.length || kept.length) await finishInstallLoadout(fresh, alert, kept, listed, ticket)
        else discardInstallPreview(ticket)
        await recordSources(fresh) // repakxtra: Nexus source from the archive name

        // Reload in background so alert shows success immediately
        // repakxtra: no second walk while that listing is still the newest asked for and still the list on screen (a
        // mod switched meanwhile changes its row at once and lists later). A failed listing is tried again
        const list = await listed.catch(() => null)
        if (!list || newestListing.current !== listed || shownList.current !== list) void loadMods()
        loadFolders()
        loadTags()
        setStatus(failedNames.length ? `Installed ${plural(fresh.length, 'mod')}, ${failedNames.length} failed` : 'Mods installed') // repakxtra

        whenIdle(() => discordBusy(null)) // repakxtra

        // Show warning after success if game is running
        if (gameRunning) {
          alert.warning(
            'Game running',
            'Mods installed, but changes will only take effect after restarting the game.',
            { duration: 8000 }
          )
        }
    }, e => { // the failure is the toast's. repakxtra: game open or file in use also asks, and Retry installs again
      whenIdle(() => { setIsModsLoading(false); setModLoadingProgress(0); discordBusy(null) }) // repakxtra: a refused install never sends install_complete, so the bar and the Discord status stop here
      void retryAfter(e, 'install these mods').then(again => { if (again) void handleInstallMods(sent, ticket); else discardInstallPreview(ticket) })
    }).catch(e => console.error('[install] after the install', e))
  }

  const saveAllSettings = async (overrides: Partial<AppSettings>) => {
    // 1. Determine new values (merging overrides with current React state)
    const newTheme = overrides.theme !== undefined ? overrides.theme : theme;
    const newAccentColor = overrides.accentColor !== undefined ? overrides.accentColor : accentColor;
    const newViewMode = (overrides.viewMode !== undefined ? overrides.viewMode : viewMode) as ViewMode;
    const newHideSuffix = overrides.hideSuffix !== undefined ? overrides.hideSuffix : hideSuffix;
    const newAutoOpenDetails = overrides.autoOpenDetails !== undefined ? overrides.autoOpenDetails : autoOpenDetails;
    const newShowHeroIcons = overrides.showHeroIcons !== undefined ? overrides.showHeroIcons : showHeroIcons;
    const newShowHeroBg = overrides.showHeroBg !== undefined ? overrides.showHeroBg : showHeroBg;
    const newShowModType = overrides.showModType !== undefined ? overrides.showModType : showModType;
    const newShowExperimental = overrides.showExperimental !== undefined ? overrides.showExperimental : showExperimental;
    const newEnableDrp = overrides.enableDrp !== undefined ? overrides.enableDrp : enableDrp;
    const newParallelProcessing = overrides.parallelProcessing !== undefined ? overrides.parallelProcessing : parallelProcessing;
    const newAutoCheckUpdates = overrides.autoCheckUpdates !== undefined ? overrides.autoCheckUpdates : autoCheckUpdates;
    const newHoldToDelete = overrides.holdToDelete !== undefined ? overrides.holdToDelete : holdToDelete;
    const newShowSubfolderMods = overrides.showSubfolderMods !== undefined ? overrides.showSubfolderMods : showSubfolderMods;
    const newBypassGameRunningLock = overrides.bypassGameRunningLock !== undefined ? overrides.bypassGameRunningLock : bypassGameRunningLock;
    const newGalactaMode = overrides.galactaMode !== undefined ? overrides.galactaMode : galactaMode; // repakxtra
    const newAllowModOverwrite = overrides.allowModOverwrite !== undefined ? overrides.allowModOverwrite : allowModOverwrite;
    const newLauncherType = overrides.launcherType !== undefined ? overrides.launcherType : launcherType;
    const newEnableAnimations = overrides.enableAnimations !== undefined ? overrides.enableAnimations : enableAnimations;
    const newWindowOpacity = overrides.windowOpacity !== undefined ? overrides.windowOpacity : windowOpacity; // repakxtra

    // 2. Map newAccentColor from hex to the preset name if it is a hex value
    const accentName = Object.keys(ACCENT_COLORS_MAP).find(key => ACCENT_COLORS_MAP[key] === newAccentColor) || newAccentColor;

    // 3. Construct the payload for save_app_settings
    const payload: AppSettings = {
      theme: newTheme,
      accentColor: accentName,
      viewMode: newViewMode,
      hideSuffix: newHideSuffix,
      autoOpenDetails: newAutoOpenDetails,
      showHeroIcons: newShowHeroIcons,
      showHeroBg: newShowHeroBg,
      showModType: newShowModType,
      showExperimental: newShowExperimental,
      enableDrp: newEnableDrp,
      parallelProcessing: newParallelProcessing,
      autoCheckUpdates: newAutoCheckUpdates,
      holdToDelete: newHoldToDelete,
      showSubfolderMods: newShowSubfolderMods,
      bypassGameRunningLock: newBypassGameRunningLock,
      galactaMode: newGalactaMode, // repakxtra
      allowModOverwrite: newAllowModOverwrite,
      launcherType: newLauncherType,
      enableAnimations: newEnableAnimations,
      windowOpacity: newWindowOpacity, // repakxtra
    };

    // 4. Update React states immediately
    if (overrides.theme !== undefined) {
      setTheme(newTheme);
      document.documentElement.setAttribute('data-theme', newTheme);
    }
    if (overrides.accentColor !== undefined) {
      setAccentColor(newAccentColor);
      document.documentElement.style.setProperty('--accent-primary', newAccentColor);
      document.documentElement.style.setProperty('--accent-secondary', newAccentColor);
      const palette = AURORA_PALETTES[newAccentColor] || ['#be1c1c', '#ff9800', '#ffcc00', '#ff6b35'];
      document.documentElement.style.setProperty('--aurora-color-1', palette[0]);
      document.documentElement.style.setProperty('--aurora-color-2', palette[1]);
      document.documentElement.style.setProperty('--aurora-color-3', palette[2]);
      document.documentElement.style.setProperty('--aurora-color-4', palette[3]);
    }
    if (overrides.viewMode !== undefined) {
      setViewMode(newViewMode);
    }
    if (overrides.hideSuffix !== undefined) setHideSuffix(newHideSuffix);
    if (overrides.autoOpenDetails !== undefined) setAutoOpenDetails(newAutoOpenDetails);
    if (overrides.showHeroIcons !== undefined) setShowHeroIcons(newShowHeroIcons);
    if (overrides.showHeroBg !== undefined) setShowHeroBg(newShowHeroBg);
    if (overrides.showModType !== undefined) setShowModType(newShowModType);
    if (overrides.showExperimental !== undefined) setShowExperimental(newShowExperimental);
    if (overrides.enableDrp !== undefined) setEnableDrp(newEnableDrp);
    if (overrides.parallelProcessing !== undefined) setParallelProcessing(newParallelProcessing);
    if (overrides.autoCheckUpdates !== undefined) setAutoCheckUpdates(newAutoCheckUpdates);
    if (overrides.holdToDelete !== undefined) setHoldToDelete(newHoldToDelete);
    if (overrides.showSubfolderMods !== undefined) setShowSubfolderMods(newShowSubfolderMods);
    if (overrides.bypassGameRunningLock !== undefined) setBypassGameRunningLock(newBypassGameRunningLock);
    if (overrides.galactaMode !== undefined) setGalactaMode(newGalactaMode); // repakxtra
    if (overrides.allowModOverwrite !== undefined) setAllowModOverwrite(newAllowModOverwrite);
    if (overrides.launcherType !== undefined) setLauncherType(newLauncherType);
    if (overrides.enableAnimations !== undefined) setEnableAnimations(newEnableAnimations);
    if (overrides.windowOpacity !== undefined) setWindowOpacity(newWindowOpacity); // repakxtra

    // 5. Save to backend
    await invoke('save_app_settings', { settings: payload }).catch(console.warn);
    if (overrides.galactaMode !== undefined || overrides.bypassGameRunningLock !== undefined) void refreshLock(gameRunning) // repakxtra

    // 6. Handle side effects (DRP connection, theme, etc.)
    if (newEnableDrp && !enableDrp) {
      invoke('discord_connect')
        .then(discordResend)
        .catch(console.warn);
    } else if (!newEnableDrp && enableDrp) {
      invoke('discord_disconnect').catch(console.warn);
    }

    if (newEnableDrp) {
      invoke('discord_set_theme', { theme: accentName }).catch(console.warn);
    }

    if (overrides.parallelProcessing !== undefined && newParallelProcessing !== parallelProcessing) {
      handleSetParallelProcessing(newParallelProcessing);
    }

    if (newShowExperimental === false && newViewMode === 'list-compact') {
      setViewMode('list');
      await invoke('save_app_settings', { settings: { ...payload, viewMode: 'list' } }).catch(console.warn);
    }
  };

  const handleSaveSettings = async (settings: Partial<AppSettings>) => {
    await saveAllSettings(settings);
    setStatus('Settings saved');
  }
  const settingsBack = useStableCallback((s: Partial<AppSettings>) => { void saveAllSettings(s.accentColor ? { ...s, accentColor: ACCENT_COLORS_MAP[s.accentColor] ?? s.accentColor } : s) })
  const libraryBack = useStableCallback(() => { void loadMods(); void loadTags() })
  useEffect(() => { // repakxtra: a restored backup's settings, tags, and Nexus links
    const on = (e: Event) => settingsBack((e as CustomEvent<Partial<AppSettings>>).detail)
    window.addEventListener(SETTINGS_BACK, on)
    window.addEventListener(LIBRARY_BACK, libraryBack)
    return () => { window.removeEventListener(SETTINGS_BACK, on); window.removeEventListener(LIBRARY_BACK, libraryBack) }
  }, [settingsBack, libraryBack])
  useOpacityKeys(windowOpacity, percent => saveAllSettings({ windowOpacity: percent })) // repakxtra

  /** Guards the startup update check against StrictMode's replay (see above). */
  const updateCheckRanRef = useRef(false)

  // Add this effect to initialize theme and view settings
  useEffect(() => {
    // Load App Settings from backend state.json
    invoke('get_app_settings')
      .then((settings: any) => {
        settings = newDefaultsOnce(settings) // repakxtra: details on click and hold to delete start off, once for existing installs
        // Resolve hex code from accent preset name
        const hexAccent = ACCENT_COLORS_MAP[settings.accentColor] || ACCENT_COLORS_MAP['red'] || '#be1c1c';

        // 1. Apply Theme
        setTheme(settings.theme);
        document.documentElement.setAttribute('data-theme', settings.theme);

        // 2. Apply Accent
        setAccentColor(hexAccent);
        document.documentElement.style.setProperty('--accent-primary', hexAccent);
        document.documentElement.style.setProperty('--accent-secondary', hexAccent);
        const palette = AURORA_PALETTES[hexAccent] || ['#be1c1c', '#ff9800', '#ffcc00', '#ff6b35'];
        document.documentElement.style.setProperty('--aurora-color-1', palette[0]);
        document.documentElement.style.setProperty('--aurora-color-2', palette[1]);
        document.documentElement.style.setProperty('--aurora-color-3', palette[2]);
        document.documentElement.style.setProperty('--aurora-color-4', palette[3]);

        // 3. Apply ViewMode
        const parsedViewMode: ViewMode =
          settings.viewMode === 'grid' || settings.viewMode === 'compact'
            ? settings.viewMode
            : 'list'; // repakxtra: Compact list is no longer offered, a saved one opens as List
        setViewMode(parsedViewMode);

        // 4. Apply all other settings
        setHideSuffix(settings.hideSuffix);
        setAutoOpenDetails(settings.autoOpenDetails);
        setShowHeroIcons(settings.showHeroIcons);
        setShowHeroBg(settings.showHeroBg);
        setShowModType(settings.showModType);
        setShowExperimental(settings.showExperimental);
        setAutoCheckUpdates(settings.autoCheckUpdates);
        setParallelProcessing(settings.parallelProcessing);
        setHoldToDelete(settings.holdToDelete);
        setShowSubfolderMods(settings.showSubfolderMods);
        setBypassGameRunningLock(settings.bypassGameRunningLock);
        setGalactaMode(Boolean(settings.galactaMode)); // repakxtra
        setAllowModOverwrite(settings.allowModOverwrite);
        setEnableDrp(settings.enableDrp);
        if (settings.launcherType) setLauncherType(settings.launcherType);
        setEnableAnimations(settings.enableAnimations !== false);
        setWindowOpacity(settings.windowOpacity ?? 100); // repakxtra

        // 5. Run auto update check if enabled
        // Applying the settings above is idempotent, so it is safe under a
        // StrictMode replay; hitting the GitHub releases API is not.
        if (!updateCheckRanRef.current) {
          updateCheckRanRef.current = true;
          if (settings.autoCheckUpdates) {
            void handleCheckForUpdates(true);
          } else {
            uiLog.debug('Update', 'Startup update check is disabled in Settings');
          }
        }
      })
      .catch((err) => {
        uiLog.error('Startup', `Could not load app settings: ${err}`);
      });

  }, []);


  // Add these handlers
  const handleThemeChange = (newTheme: string) => {
    saveAllSettings({ theme: newTheme });
  };

  const handleAccentChange = (newAccent: string) => {
    saveAllSettings({ accentColor: newAccent });
  };

  const handleViewModeChange = (newMode: ViewMode) => {
    saveAllSettings({ viewMode: newMode });
  };

  const handleGuides = () => {
    setPanel('settings', false)
    window.dispatchEvent(new Event('repakxtra-guides'))
  }

  // Remove static splash screen
  // repakxtra: once the mod list is in (loadMods calls hideSplash), so the first screen is not a page of "Loading mods…"
  // under a fading splash. 3 s at most, for a slow or failed load.
  useEffect(() => {
    const t = setTimeout(hideSplash, 3000);
    return () => clearTimeout(t);
  }, []);

  return (
    <div className={`app${isAprilFools ? ' april-fools' : ''}`}>
      <TitleBar title={APP_NAME} />
      {panels.install && (
        <InstallModPanel
          characterData={characterData} // repakxtra: hero portraits for heroes newer than the bundled list
          mods={modsToInstall}
          installedMods={mods}
          koBuilt={koBuilt}
          allTags={allTags}
          folders={folders}
          currentFolderId={selectedFolderId}
          onCreateTag={registerTagFromInstallPanel}
          onDeleteTag={handleDeleteTagFromCatalog}
          onCreateFolder={handleCreateFolderAndReturn}
          onInstall={handleInstallMods}
          onCancel={closeInstallPanel} // repakxtra: the drop's unpacked archives go
          onNewTag={(callback) => setNewTagPrompt({ callback })}
          onNewFolder={(callback) => setNewFolderFromInstall({ callback })}
          onMergeHybrid={handleMergeHybrid}
        />
      )}

      {panels.clash && (
        <ConflictsPanel
          clashes={clashes}
          mods={mods}
          characterData={characterData}
          at={conflictsAt.current} /* repakxtra */
          scope={clashScopeModPath.current} /* repakxtra: a mod's own check lists only its hidden pairs */
          onSetPriority={handleSetPriority}
          onToggleMod={stableToggleMod}
          onKeep={(keep, others) => keepThisOne({ alert, isBlocked: undoBlocked, reload: loadMods }, keep, others)} /* repakxtra */
          onRemoveDuplicates={async paths => { await deleteMany(paths, 'remove this copy', 'remove the copies', n => `${n} duplicate copies`) }} /* repakxtra: Duplicates' copies, each its own Recently deleted entry, one Undo for all */
          onClose={() => setPanel('clash', false)}
        />
      )}

      <OpDialogs />{/* repakxtra: game open, file in use, and name taken, one dialog each */}
      <MergeSoundsHost onDone={() => { void loadMods() }} />{/* repakxtra: the Merge sounds window */}
      <CrashSuspects deps={{ alert, isBlocked: undoBlocked, reload: loadMods }} mods={mods} details={modDetails} heroes={characterData} />{/* repakxtra */}
      <WhyNotWorking alert={alert} onSetPriority={handleSetPriority} onToggle={stableToggleMod} />{/* repakxtra: Why isn't this mod working? Load on top renames through the Library's own priority change */}

      {panels.settings && (
        <Suspense fallback={null}><SettingsPanel
          page={settingsPage} /* repakxtra */
          settings={{ hideSuffix, autoOpenDetails, showHeroIcons, showHeroBg, showModType, showExperimental, enableDrp, parallelProcessing, autoCheckUpdates, holdToDelete, showSubfolderMods, bypassGameRunningLock, galactaMode, allowModOverwrite, launcherType, enableAnimations, windowOpacity }}
          onSave={handleSaveSettings}
          onClose={() => setPanel('settings', false)}
          theme={theme}
          setTheme={handleThemeChange}
          accentColor={accentColor}
          setAccentColor={handleAccentChange}
          gamePath={gamePath}
          foundGamePath={foundGamePath} onUseFoundGamePath={() => void handleAutoDetect(false, true)} onKeepGamePath={() => setFoundGamePath(null)}
          onAutoDetectGamePath={() => handleAutoDetect()}
          onBrowseGamePath={handleBrowseGamePath}
          onSetGamePath={async path => { await applyGamePath(path) }}
          isGamePathLoading={loading}
          setParallelProcessing={handleSetParallelProcessing}
          onCheckForUpdates={() => void handleCheckForUpdates(false)} /* repakxtra: the click event was read as silent */
          onViewChangelog={handleViewChangelog}
          isCheckingUpdates={isCheckingUpdates}
          onGuides={handleGuides}
          onOpenShortcuts={() => setPanel('shortcuts', true)}
          gameRunning={gameRunning}
        /></Suspense>
      )}

      {panels.credits && (
        <CreditsPanel
          onClose={() => setPanel('credits', false)}
          version={version}
        />
      )}

      {panels.tools && (
        <ToolsPanel
          onClose={() => setPanel('tools', false)}
          onOpenAssetExplorer={openAssetExplorerWindow}
          projectGalactaMod={projectGalactaMod}
          onToggleProjectGalacta={async () => {
            if (projectGalactaMod) await handleToggleMod(projectGalactaMod.path)
          }}
        />
      )}

      {/* Drop Zone Overlay */}
      <DropZoneOverlay
        isVisible={isDragging}
        folders={folders}
        isAprilFools={isAprilFools}
        onInstallDrop={() => {
          // Just signals intent - actual files come from Tauri event
          pickDropTarget(null)
        }}
        onQuickOrganizeDrop={(folderId) => {
          // Store the target folder for when Tauri fires the drop event
          pickDropTarget(folderId)
        }}
        onNewFolderDrop={() => {
          // Special marker to indicate we should prompt for new folder on drop
          pickDropTarget('__NEW_FOLDER__')
        }}
        onClose={() => setIsDragging(false)}
        onCreateFolder={handleCreateFolderAndReturn}
        currentFolderId={selectedFolderId} // repakxtra: a drop on the card itself goes to the folder being viewed
      />

      {/* New Folder Prompt Modal - for creating folders during drop */}
      {(() => {
        const promptPathCount = newFolderPrompt ? newFolderPrompt.paths.length : 0
        return (
          <InputPromptModal
            isOpen={!!newFolderPrompt}
            title={promptPathCount > 0 ? "New folder and install" : newFolderPrompt?.parentId ? `New folder in ${newFolderPrompt.parentId.split('/').pop()}` : "New folder"}
            placeholder="Enter folder name..."
            confirmText={promptPathCount > 0 ? "Create & Install" : "Create"}
            onConfirm={handleNewFolderConfirm}
            onCancel={() => {
              setNewFolderPrompt(null)
              setStatus('Folder creation cancelled')
            }}
          />
        )
      })()}

      <InputPromptModal
        isOpen={!!renameFolderPrompt}
        title="Rename folder"
        placeholder="Enter new folder name..."
        confirmText="Rename"
        initialValue={renameFolderPrompt?.currentName || ''}
        onConfirm={handleRenameFolderConfirm}
        onCancel={() => setRenameFolderPrompt(null)}
      />

      <InputPromptModal
        isOpen={!!newTagPrompt}
        title="New tag"
        placeholder="Enter tag name..."
        confirmText="Create"
        icon={<Tag size="1em" />}
        onConfirm={(tag) => {
          if (newTagPrompt?.callback) newTagPrompt.callback(tag)
          setNewTagPrompt(null)
        }}
        onCancel={() => setNewTagPrompt(null)}
      />

      <InputPromptModal
        isOpen={!!newFolderFromInstall}
        title="New folder"
        placeholder="Enter folder name..."
        confirmText="Create"
        onConfirm={(name) => {
          if (newFolderFromInstall?.callback) newFolderFromInstall.callback(name)
          setNewFolderFromInstall(null)
        }}
        onCancel={() => setNewFolderFromInstall(null)}
      />

      <InputPromptModal
        isOpen={!!deleteTagConfirm}
        mode="confirm"
        title="Delete tag"
        description={
          deleteTagConfirm
            ? `"${deleteTagConfirm.tag}" is applied to ${plural(deleteTagConfirm.modCount, 'mod')}. This will remove it from all mods.`
            : ''
        }
        confirmText="Delete"
        icon={<Tag size="1em" />}
        accentColor="#ef4444"
        onConfirm={confirmDeleteTag}
        onCancel={() => setDeleteTagConfirm(null)}
      />

      <UpdateModModal
        isOpen={updateModState.isOpen}
        onClose={() => setUpdateModState(prev => ({ ...prev, isOpen: false }))}
        onConfirm={handleConfirmUpdate}
        oldMod={updateModState.mod}
        newSourcePath={updateModState.newSourcePath}
        initialObfuscate={updateModState.obfuscatePreference}
      />

      <PromiseTransitionLoader
        isVisible={promiseLoaderCount > 0}
        message={promiseLoaderMessage}
      />

      <UpdateAppModal
        isOpen={showUpdateModal}
        updateInfo={updateInfo}
        downloadProgress={updateDownloadProgress}
        downloadedPath={downloadedUpdatePath}
        onDownload={handleDownloadUpdate}
        onApply={handleApplyUpdate}
        onOpenReleasePage={(url: string) => { import('@tauri-apps/plugin-shell').then(m => m.open(url)); }}
        onClose={handleCancelUpdate}
      />

      <ChangelogModal
        isOpen={showChangelogModal}
        version={changelogVersion} // repakxtra: not Repak X's version
        changelog={changelogContent}
        onClose={() => setShowChangelogModal(false)}
      />


      <header className="header" ref={fitHeader}>{/* repakxtra: fit.ts */}
        <div
          className="header-branding"
          data-tour="header-branding"
          onClick={() => setPanel('credits', true)}
          title="View credits"
        >
          <ModularLogo size={50} className="repak-icon" />
          <div className="header-title-group">
            <h1 className="font-logo"><Wordmark height={22} /></h1>{/* repakxtra: the logo */}
            <span className="version">{versionTag()}</span>{/* repakxtra */}
          </div>
        </div>
        <ViewTabs />{/* repakxtra: Home | Library */}
        <div className="header-actions-right">
          <ScanStatus />{/* repakxtra: the mod checks' progress, also once their toast is gone */}
          <StretchStatus launchWaiting={launchWaiting} gameRunning={gameRunning} alert={alert} />{/* repakxtra: the stretched resolution HUD being made, or why it was not */}
          <button
            className="btn-settings"
            data-tour="launch-btn"
            data-hotkey="Ctrl+G"
            data-launch={gameRunning ? 'running' : launchSuccess ? 'done' : launchWaiting ? 'waiting' : 'idle'}
            title={gameRunning ? "The game is running" : launchWaiting ? "Rivals starts once stretched resolution is set up" : "Launch Rivals"}
            style={{
              background: gameRunning
                ? 'rgba(255, 152, 0, 0.15)'
                : launchSuccess
                  ? 'rgba(76, 175, 80, 0.15)'
                  : 'rgba(74, 158, 255, 0.1)',
              color: gameRunning
                ? '#ff9800'
                : launchSuccess
                  ? '#4CAF50'
                  : '#4a9eff',
              border: gameRunning
                ? '1px solid rgba(255, 152, 0, 0.5)'
                : launchSuccess
                  ? '1px solid rgba(76, 175, 80, 0.5)'
                  : '1px solid rgba(74, 158, 255, 0.3)',
              cursor: gameRunning ? 'default' : 'pointer'
            }}
            onClick={async () => {
              if (gameRunning || launchSuccess || launchWaiting) return
              const stretch = () => supportsStretch() ? stretchChoice() : null
              try {
                // the HUD or the screen may still be on its way: a second click now would start both over
                const settled = stretchHudSettled()
                if (stretch() || stretchHudBusy()) setLaunchWaiting(true)
                await settled
                await invoke('launch_game', { stretch: stretch() }) // read again: the choice may change while this waits
                poll.launched() // repakxtra
                setStatus('Game launched')
                setLaunchSuccess(true)
                setTimeout(() => setLaunchSuccess(false), 3000)
              } catch (error) {
                setStatus('Error launching game: ' + error)
                alert.error('Game did not launch', String(error)) // repakxtra: a toast, not only the log bar's status line
              } finally {
                setLaunchWaiting(false)
              }
            }}
          >
            <AnimatePresence mode="wait">
              {gameRunning ? (
                <motion.span
                  key="running"
                  className="launch-button-content"
                  initial={{ opacity: 0, scale: 0.5 }}
                  animate={{ opacity: 1, scale: 1 }}
                  exit={{ opacity: 0, scale: 0.5 }}
                >
                  <span className="blink-icon"><TriangleAlert size="1em" /></span> <span className="hdr-label">Game running</span>{/* repakxtra: hdr-label, Icons only hides it */}
                </motion.span>
              ) : launchSuccess ? (
                <motion.span
                  key="success"
                  className="launch-button-content"
                  initial={{ opacity: 0, scale: 0.5 }}
                  animate={{ opacity: 1, scale: 1 }}
                  exit={{ opacity: 0, scale: 0.5 }}
                >
                  <Check size={20} /> <span className="hdr-label">Launched</span>
                </motion.span>
              ) : launchWaiting ? (
                <motion.span
                  key="waiting"
                  className="launch-button-content"
                  initial={{ opacity: 0, scale: 0.5 }}
                  animate={{ opacity: 1, scale: 1 }}
                  exit={{ opacity: 0, scale: 0.5 }}
                >
                  <LoaderCircle size={20} className="scan-status-spin" /> <span className="hdr-label">Launching after setup</span>
                </motion.span>
              ) : (
                <motion.span
                  key="play"
                  className="launch-button-content"
                  initial={{ opacity: 0, scale: 0.5 }}
                  animate={{ opacity: 1, scale: 1 }}
                  exit={{ opacity: 0, scale: 0.5 }}
                >
                  <Play size={20} /> <span className="hdr-label">Launch</span>
                </motion.span>
              )}
            </AnimatePresence>
          </button>

          {/* VFX Updater Button */}
          <button
            className="btn-settings btn-vfx"
            data-tour="vfx-updater-btn"
            data-hotkey="Ctrl+M"
            title="Open the Mod Updater"
            onClick={async () => {
              await openVfxUpdaterWindow()
            }}
          >
            <Atom size="1em" style={{ marginRight: '6px' }} />
            <span className="hdr-label">Mod Updater</span>{/* repakxtra: hdr-label, Icons only hides it */}
            <VfxDot mods={mods} />{/* repakxtra: VFX mods need an update */}
          </button>
          <GalactaMods />{/* repakxtra */}

          <SetupButton alert={alert} gamePath={gamePath} onPickInstall={pickInstall} />{/* repakxtra: signature bypass and Project Galacta */}
          <button
            onClick={() => setPanel('tools', true)}
            className="btn-settings"
            data-tour="tools-btn"
            data-hotkey="Ctrl+T"
            title="Tools"
            aria-label="Tools" // repakxtra: keeps its name when Icons only hides the label
          >
            <Toolbox size={16} /> <span className="hdr-label">Tools</span>{/* repakxtra: hdr-label, Icons only hides it */}
          </button>
          <button
            onClick={() => setPanel('settings', true)}
            className="btn-settings"
            data-tour="settings-btn"
            title="Settings"
            data-hotkey="Ctrl+,"
            aria-label="Settings" // repakxtra: icon only, named by its tooltip
          >
            <Settings size={20} />
          </button>
        </div>
      </header>

      <div className="container">
        <GalactaNotice on={galactaMode} running={gameRunning && !bypassGameRunningLock} mods={gamePath} />{/* repakxtra: what the game has loaded, and the key that unloads it */}
        <VfxNotice mods={mods} reload={loadMods} />{/* repakxtra: the game updated, VFX mods to fix */}
        {/* repakxtra: Home view (custom/LoadoutsScreen.tsx); the action bar and panels below are the Library */}
        <LoadoutsScreen
          mods={mods}
          modDetails={modDetails}
          scopeMods={folderMods}
          scopeLabel={[...selectedCharacters, ...selectedCategories].join(', ') || 'all mods'}
          blocked={gameLocked}
          isBlocked={undoBlocked} /* repakxtra: live game lock for Undo */
          reload={loadMods}
          alert={alert}
          onModContextMenu={(e, m, rename) => { handleContextMenu(e, m as ModRecord); setContextMenu(c => c && { ...c, fromLoadout: true, rename }) }} /* repakxtra: a loadout page's rows open the Library's menu, for that row */
        />
        <KoEditor alert={alert} blocked={gameLocked} onInstall={async path => {
          const parsed = await invoke<DroppedModParse[]>('parse_dropped_files', { paths: [path] })
          if (!parsed.length) throw new Error('The generated KO prompt could not be opened for installation.')
          setKoBuilt(parsed.map(m => m.path))
          setModsToInstall(parsed)
          setPanel('install', true)
        }} onReplace={(oldPath, path) => handleConfirmUpdate(true, false, { mod: mods.find(m => m.path === oldPath) ?? { path: oldPath }, newSourcePath: path })} />{/* repakxtra: KO Editor view */}
        <SoundsScreen alert={alert} blocked={gameLocked} mods={mods} folder={gamePath} onInstall={async path => {
          const parsed = await invoke<DroppedModParse[]>('parse_dropped_files', { paths: [path] })
          if (!parsed.length) throw new Error('The sound mod could not be opened for installation.')
          setModsToInstall(parsed)
          setPanel('install', true)
        }} onReplace={(oldPath, path, expect) => handleConfirmUpdate(true, false, { mod: { path: oldPath }, newSourcePath: path, expect })} />
        {/* repakxtra: Ctrl+1..9 switches pinned loadouts on every view (custom/Loadouts.tsx) */}
        <LoadoutHotkeys mods={mods} scopeMods={folderMods} scopeLabel="all mods" blocked={gameLocked}
          isBlocked={undoBlocked} reload={loadMods} alert={alert} modDetails={modDetails} />
        {/* Main Action Bar */}
        <div className="main-action-bar">
          <div className="search-wrapper" data-tour="search-bar">
            <Search size={24} className="search-icon-large" />
            <input
              ref={searchInputRef}
              type="text"
              placeholder="Search mods"
              aria-label="Search installed mods"
              value={localSearch}
              onChange={handleSearchChange}
              className="main-search-input"
            />
            {localSearch && (
              <button
                type="button"
                className="clear-search-btn"
                aria-label="Clear search"
                onClick={() => {
                  setLocalSearch('')
                  debouncedSetSearch('') // Clear immediately
                  setSearchQuery('')
                  searchInputRef.current?.focus()
                }}
              >
                <X size={20} />
              </button>
            )}
          </div>

          <div className="action-controls">
            <CustomDropdown
              options={[
                { value: 'name_asc', label: 'Name (A-Z)' },
                { value: 'name_desc', label: 'Name (Z-A)' },
                { value: 'modified_desc', label: 'Newest first' },
                { value: 'modified_asc', label: 'Oldest first' },
                { value: 'enabled_asc', label: 'Enabled first' },
              ]}
              value={`${sortBy}_${sortDirection}`}
              onChange={(val) => {
                const [newSortBy, newSortDir] = val.split('_');
                setSortBy(newSortBy as 'name' | 'modified' | 'enabled');
                setSortDirection(newSortDir as 'asc' | 'desc');
              }}
              placeholder="Sort By"
              icon={<ArrowUpDown size="1em" style={{ fontSize: '1.2rem', opacity: 1, color: 'var(--accent-primary)' }} />}
            />
            {!tagsOff && <CustomDropdown /* repakxtra: hidden with Hide tag features */
              options={[{ value: '', label: 'View all' }, ...allTags]}
              value={filterTag}
              onChange={setFilterTag}
              placeholder="All tags"
              icon={<Tag size="1em" style={{ fontSize: '1.2rem', opacity: 1, color: 'var(--accent-primary)' }} />}
              onAddNew={() => setNewTagPrompt({
                callback: async (tag) => {
                  const trimmed = tag.trim()
                  if (!trimmed) return
                  const finishTag = beginTag(trimmed)
                  try { await invoke('add_tag_to_catalog', { tag: trimmed }) }
                  catch (e) {
                    alert.error('Tag not added', String(e))
                  } finally {
                    finishTag()
                    void loadTags()
                  }
                }
              })}
              addNewLabel="+ New tag"
              onDeleteOption={handleDeleteTagFromCatalog}
            />}
            <TagsToggle tags={allTags} mods={mods} alert={alert} /* repakxtra: shown or hidden in words, Delete all tags */
              onChanged={async () => { setFilterTag(''); await loadMods(); await loadTags() }} />

            <InstallButton onAddFiles={handleFileDrop} onAddFolder={handleFileDrop} />{/* repakxtra: in place of PAK | Folder */}
          </div>
        </div>


        {!gamePath && (
          <div className="config-warning">
            <TriangleAlert size={18} style={{ flexShrink: 0 }} /> Game path not configured. <button onClick={() => openSettingsAt('general')} className="btn-link-warning">Configure in Settings</button>
          </div>
        )}

        {/* Main 3-Panel Layout */}
        <div className="main-panels" onMouseMove={(e) => handleResizeMove(e.nativeEvent)}>
          {/* Wrapper for Left Sidebar and Center Panel */}
          <motion.div
            className="content-wrapper"
            initial={false}
            animate={{ width: `${leftPanelWidth}%` }}
            transition={isResizing || !enableAnimations || liteOn() /* repakxtra: a width tween reflows the list every frame */ ? { duration: 0 } : { type: "tween", ease: "circOut", duration: 0.35 }}
          >
            {/* Left Sidebar - Folders */}
            <div className="left-sidebar" data-tour="folder-sidebar">
              {/* Filters Section */}
              <div
                className={`sidebar-filters${filtersHeight === null ? ' auto' : ''}`} /* repakxtra: until dragged, Filters and Folders share the column by content (theme.css) */
                data-tour="filters" /* repakxtra: the tour outlines the visible box, not the whole scrolled list */
                style={filtersHeight !== null ? { height: `${filtersHeight}px` } : { flex: '0 1 auto', minHeight: 156 /* repakxtra: the third section's heading in full */ }}
              >
                {/* repakxtra: redesigned filters (custom/FilterPanel.tsx) */}
                <FilterPanel
                  availableCharacters={availableCharacters}
                  availableCategories={availableCategories}
                  selectedCharacters={selectedCharacters}
                  selectedCategories={selectedCategories}
                  setSelectedCharacters={setSelectedCharacters}
                  setSelectedCategories={setSelectedCategories}
                  modDetails={modDetails}
                  characterData={characterData}
                  loading={!gamePathLoaded || (Boolean(gamePath) && filtersReadFor !== modsRoot()) /* repakxtra: skeleton rows until this folder's first read */}
                  loadingCount={mods.length}
                />
              </div>
              {/* Vertical Resize Handle */}
              <div
                className={`vertical-resizer ${isFiltersResizing ? 'resizing' : ''}`}
                onMouseDown={handleFiltersResizeStart}
              />
              <div className="sidebar-header">
                <h3>Folders</h3>
                <div className="sidebar-header-actions">
                  <button onClick={() => handleCreateFolder({ parentId: selectedFolderId !== 'all' ? selectedFolderId : undefined })} className="btn-icon" title="New folder">
                    <FolderPlus size={20} />
                  </button>
                </div>
              </div>
              <div className="folder-list">
                <FolderTree
                  folders={folders}
                  selectedFolderId={selectedFolderId}
                  onSelect={setSelectedFolderId}
                  onDelete={handleDeleteFolder}
                  onContextMenu={handleFolderContextMenu}
                  getCount={(id: string) => id === 'all' ? (saved.rows ?? baseFilteredMods).length : countsByFolder.get(id) ?? 0 /* repakxtra */}
                  hasFilters={selectedCharacters.size > 0 || selectedCategories.size > 0}
                />
              </div>
            </div>

            {/* Center Panel - Mod List */}
            <div className="center-panel" data-tour="mod-list" {...{ inert: Boolean(saved.rows) }}>{/* repakxtra: temporary rows take no input */}
              <div className="center-header">
                <div className="header-title">
                  <h2>
                    <span className="header-title-name">
                      {selectedFolderId === 'all' ? 'All mods' :
                        folders.find(f => f.id === selectedFolderId)?.name || 'Unknown folder'}
                    </span>
                    {/* repakxtra: say which filters narrow the list */}
                    {(selectedCharacters.size > 0 || selectedCategories.size > 0) && (
                      <span className="header-title-scope" title={filterScope(selectedCharacters, selectedCategories)}> · {filterScope(selectedCharacters, selectedCategories)}</span>
                    )}
                  </h2>
                  {(selectedFolderId !== 'all' || selectedCharacters.size > 0 || selectedCategories.size > 0 || filterTag || localSearch) && ( /* repakxtra: the deliberate reset */
                    <button type="button" className="btn-ghost lib-show-all" onClick={showAll}
                      title="Every mod again: all folders, no hero, type, or tag filter, no search. Checked mods stay checked">Show all</button>
                  )}
                  <ModStateFilter value={modState} onChange={setModState} mods={saved.rows ?? closePool ?? folderMods} encrypted={isEncrypted} searching={Boolean(searchQuery.trim())} />
                </div>
                <div className="header-actions" data-tour="header-actions">
                  {/* repakxtra: no Asset Explorer button and no dividers here: it opens from Tools, a mod's menu, and its details */}
                  <button onClick={() => handleCheckClashes()} className="btn-ghost btn-check-conflicts" data-hotkey="C"
                    title={conflictCount ? `${conflictCount === 1 ? 'A group of enabled mods conflicts' : `${conflictCount} groups of enabled mods conflict`}: check which` : 'Check for conflicts'}>
                    <Layers className="warning-icon" style={{ color: 'var(--accent-primary)', width: '18px', height: '18px' }} />
                    {/* repakxtra: the count chip says how many while there are any, even where the label folds away */}
                    <span className="btn-label">Check conflicts</span>
                    {conflictCount > 0 && <span className="mod-state-count hdr-count is-red conflict-count" aria-label={`${conflictCount} ${conflictCount === 1 ? 'conflict' : 'conflicts'}`}>{conflictCount}</span>}{/* repakxtra */}
                  </button>
                  <div className="view-switcher-slot">{/* repakxtra: holds one button's room, the views open over it on hover */}
                  <div className="view-switcher">
                    <button
                      onClick={() => handleViewModeChange('grid')}
                      className={`btn-icon-small ${viewMode === 'grid' ? 'active' : ''}`}
                      title="Grid view"
                    >
                      <LayoutGrid size={20} />
                    </button>
                    <button
                      onClick={() => handleViewModeChange('compact')}
                      className={`btn-icon-small ${viewMode === 'compact' ? 'active' : ''}`}
                      title="Compact grid view"
                    >
                      <Grid3x3 size={20} />
                    </button>
                    <button
                      onClick={() => handleViewModeChange('list')}
                      className={`btn-icon-small ${viewMode === 'list' ? 'active' : ''}`}
                      title="List view"
                    >
                      <List size={20} />
                    </button>
                  </div>
                  </div>
                  {/* repakxtra: the view buttons as one menu when the header is narrow (theme.css swaps them) */}
                  <ViewModeMenu value={viewMode} onChange={(m) => handleViewModeChange(m as typeof viewMode)} modes={[
                    { id: 'grid', label: 'Grid', icon: <LayoutGrid size={20} /> },
                    { id: 'compact', label: 'Compact grid', icon: <Grid3x3 size={20} /> },
                    { id: 'list', label: 'List', icon: <List size={20} /> },
                  ]} group={{ label: 'Group by loadout', icon: <ListTree size={20} />, on: sectioned, onToggle: () => setPref('library-sections', !sectioned) }} />
                  <button
                    onClick={toggleRightPanel}
                    className={`btn-ghost btn-square ${isRightPanelOpen ? 'active' : ''}`} /* repakxtra: lit while the details panel is open */
                    aria-pressed={isRightPanelOpen}
                    title={isRightPanelOpen ? "Collapse details" : "Expand details"}
                  >
                    <PanelRight size={20} style={{ transform: isRightPanelOpen ? 'none' : 'rotate(180deg)' }} />
                  </button>
                  <button onClick={() => { void loadMods().then(rescanVerdicts) }} className="btn-ghost btn-square" title="Refresh list" data-hotkey="Ctrl+Shift+R"> {/* repakxtra: and every update check */}
                    <RefreshCw size={20} />
                  </button>
                </div>
                </div>

              {/* Bulk Actions Toolbar */}
              <div className={`bulk-actions-toolbar ${selectedMods.size === 0 ? 'inactive' : ''}`}>
                <div className="selection-info">
                  <span className="bulk-count">Selected<span className="mod-state-count bulk-count-value"><Num id="bulk-count" value={(selectedMods.size || lastSelectionCount.current).toLocaleString()} /></span></span>{/* repakxtra: the filter tabs' count chip */}
                  <button onClick={() => {
                    const allPaths = filteredModsRef.current.map(m => m.path) // repakxtra: expanded rows only
                    setSelectedMods(new Set(allPaths))
                  }} className="btn-ghost" title="Select all mods in view">
                    <span className="bulk-label-full">Select all</span>
                    <span className="bulk-label-short">All</span>
                  </button>
                  <button onClick={handleDeselectAll} className="btn-ghost" title="Clear selection">Clear</button>
                </div>
                <div className="bulk-controls">
                  <div className="bulk-field" title="Move selected mods to a folder">
                    <CustomDropdown
                      icon={<FolderInput size="1em" style={{ fontSize: '1rem', opacity: 0.7 }} />}
                      options={[
                        { value: 'root', label: 'Root (~mods)' }, // Option to move back to root
                        ...folders.filter(f => f.name !== '~mods').map(f => ({ value: f.id, label: f.name }))
                      ]}
                      value="" // Always reset after selection locally handled by onChange logic below
                      onChange={(val) => {
                        if (!val) return
                        if (val === 'root') handleAssignToFolder(null) // Handle move to root
                        else handleAssignToFolder(val)
                      }}
                      placeholder="Move"
                      disabled={selectedFiles.size === 0}
                    />
                  </div>

                  {!tagsOff && <div className="bulk-field" title="Add or remove tags on selected mods">{/* repakxtra: hidden with Hide tag features */}
                    <CustomDropdown
                      icon={<Tag size="1em" style={{ fontSize: '1rem', opacity: 0.7 }} />}
                      options={allTags.map(t => {
                        const isApplied = mods.some(m => selectedMods.has(m.path) && toTagArray(m.custom_tags).includes(t));
                        return { value: t, label: t, showDelete: isApplied };
                      })}
                      value=""
                      onChange={(tag) => {
                        if (tag) handleBulkAssignTag(tag)
                      }}
                      onDeleteOption={(tag) => {
                        if (tag) handleBulkRemoveTag(tag)
                      }}
                      placeholder="Tags"
                      disabled={selectedFiles.size === 0}
                      onAddNew={() => setNewTagPrompt({
                        callback: async (tag) => {
                          const trimmed = tag.trim()
                          if (trimmed) await handleBulkAssignTag(trimmed)
                        }
                      })}
                      addNewLabel="+ New tag"
                      alwaysShowDeleteIcon={true}
                    />
                  </div>}

                  {/* repakxtra: add the selected mods to a loadout */}
                  <AddToLoadoutField paths={[...selectedFiles]} alert={alert} details={modDetails} />
                  <MergeSoundsButton paths={[...selectedFiles]} details={modDetails} />{/* repakxtra: two or more sound mods selected */}

                  {(() => {
                    const selMods = [...mods, ...builtinRows].filter(m => selectedMods.has(m.path)) // repakxtra: every checked mod, shown or filtered out, built-ins too
                    const enabledCount = selMods.filter(m => m.enabled).length
                    const disabledCount = selMods.length - enabledCount
                    const allEnabled = disabledCount === 0
                    const allDisabled = enabledCount === 0
                    return (
                      <div className="split-btn-group bulk-toggle-group">
                        <button
                          onClick={() => handleBulkToggle(true)}
                          className="btn-ghost left"
                          style={{ height: '100%', opacity: allEnabled ? 0.4 : 1 }}
                          disabled={selectedMods.size === 0 || allEnabled}
                          title={allEnabled ? 'All selected mods are already on' : `Turn on ${disabledCount} mod${disabledCount !== 1 ? 's' : ''} that ${disabledCount !== 1 ? 'are' : 'is'} off`}
                        >
                          <ToggleRight size={20} />
                          <span className="bulk-btn-label">Turn on</span>
                        </button>
                        <button
                          onClick={() => handleBulkToggle(false)}
                          className="btn-ghost right"
                          style={{ height: '100%', opacity: allDisabled ? 0.4 : 1 }}
                          disabled={selectedMods.size === 0 || allDisabled}
                          title={allDisabled ? 'All selected mods are already off' : `Turn off ${enabledCount} mod${enabledCount !== 1 ? 's' : ''} that ${enabledCount !== 1 ? 'are' : 'is'} on`}
                        >
                          <ToggleLeft size={20} style={{ opacity: 0.7 }} />
                          <span className="bulk-btn-label">Turn off</span>
                        </button>
                      </div>
                    )
                  })()}

                  <button
                    className={`danger btn-ghost bulk-delete ${isDeletingBulk ? 'holding' : ''}`} /* repakxtra: danger first, the red kind of button (.agent design checks group by it) */
                    onPointerDown={handleBulkDeleteDown} /* repakxtra: pointer events, so a pen holds too */
                    onPointerUp={handleBulkDeleteUp}
                    onPointerLeave={handleBulkDeleteUp}
                    onPointerCancel={handleBulkDeleteUp}
                    onClick={() => { if (!holdToDelete) handleBulkDelete() }}
                    {...holdKeys(holdToDelete, handleBulkDeleteDown, handleBulkDeleteUp)}
                    title={holdToDelete ? "Hold 2s to delete selected mods" : "Click to delete selected mods"}
                  >
                    <div className="danger-bg" />
                    <span style={{ position: 'relative', zIndex: 2, display: 'flex', alignItems: 'center', gap: '0.35rem' }}>
                      <Trash2 size="1rem" />
                      <span className="bulk-btn-label">Delete</span>
                    </span>
                  </button>
                </div>
              </div>

              {closeMods.length > 0 && <p className="lib-close-label">Close matches for “{searchQuery.trim()}”</p>}{/* repakxtra */}
              <span className="xtra-sr-only" aria-live="polite">{closeMods.length ? `No exact matches, ${closeMods.length} close ${closeMods.length === 1 ? 'match' : 'matches'}` : ''}</span>
              <ModsList
                key={saved.rows ? 'preview' : 'live'} // repakxtra: no gestures survive the switch
                mods={saved.rows ?? shownMods}
                sections={saved.rows ? null : sections} // repakxtra
                onSelectGroup={selectGroup}
                viewMode={viewMode}
                selectedMod={selectedMod}
                selectedMods={selectedMods}
                onSelect={stableModSelect}
                onToggleSelection={stableToggleModSelection}
                onToggleMod={stableToggleMod}
                onDeleteMod={stableDeleteMod}
                onRemoveTag={stableRemoveTag}
                onSetPriority={stableSetPriority}
                onContextMenu={stableContextMenu}
                hideSuffix={hideSuffix}
                showHeroIcons={showHeroIcons}
                showHeroBg={showHeroBg}
                showModType={showModType}
                modDetails={modDetails}
                characterData={characterData}
                onRename={stableRenameMod}
                onCheckConflicts={handleCheckSingleModClashes}
                renamingModPath={renamingModPath}
                onClearRenaming={stableClearRenaming}
                gridRef={modsGridRef}
                gameRunning={gameLocked}
                holdToDelete={holdToDelete}
                enableAnimations={enableAnimations}
                onDropToFolder={(path, folderId) => selectedFiles.has(path) ? handleAssignToFolder(folderId) : handleMoveSingleMod(path, folderId)} // repakxtra: a checked mod moves the selection, like the selection bar's Move
                dragCount={path => (isBuiltin(path) ? 0 : selectedFiles.has(path) ? selectedFiles.size : 1)}
                reflowKey={[searchQuery, exactSearch, closeMods.length > 0, modState, filterTag, selectedFolderId, [...selectedCharacters].join(), [...selectedCategories].join(), sectioned].join('|')} // repakxtra
                emptyState={/* repakxtra: name the reason the list is empty and offer the way back */
                  searchQuery ? (
                    <div className="empty-state">
                      <p>No mods match “{searchQuery}”.</p>
                      <button type="button" className="btn-ghost" onClick={() => { setLocalSearch(''); setSearchQuery('') }}>Clear search</button>
                    </div>
                  ) : (selectedCharacters.size || selectedCategories.size || filterTag || modState !== 'all') ? (
                    <div className="empty-state">
                      <p>No mods match these filters.</p>
                      <button type="button" className="btn-ghost" onClick={() => { setSelectedCharacters(new Set()); setSelectedCategories(new Set()); setFilterTag(''); setModState('all') }}>Clear filters</button>
                    </div>
                  ) : undefined}
                onRenameBlocked={stableRenameBlocked}
                onDeleteBlocked={stableDeleteBlocked}
                {...saved.actions} // repakxtra: even a programmatic click cannot act on a saved path
              />
            </div>
          </motion.div>

          {/* Details slot: slides in on the compositor (transform only),
              keeping its full width so its content never re-wraps mid-animation */}
          <motion.div
            className="right-panel-slot"
            style={{ width: `${100 - (isRightPanelOpen ? leftPanelWidth : lastPanelWidth)}%` }}
            initial={false}
            animate={{ x: isRightPanelOpen ? '0%' : '100%' }}
            transition={enableAnimations ? { type: "tween", ease: "circOut", duration: 0.35 } : { duration: 0 }}
            onAnimationComplete={() => setIsPanelSettled(isRightPanelOpen)}
          >
          {/* Resize Handle */}
          <div
            className="resize-handle"
            onMouseDown={handleResizeStart}
          />

          {/* Right Panel - Mod Details (Always Visible) */}
          <div className="right-panel">
            {selectedMod ? (
              <div className="mod-details-and-contents">
                <div className="mod-details-wrapper">
                  <ModDetailsPanel
                    mod={selectedMod}
                    initialDetails={modDetails[selectedMod.path]}
                    onClose={() => setSelectedMod(null)}
                    characterData={characterData}
                    onUpdateMod={() => handleInitiateUpdate(selectedMod)}
                    onShowInAssetExplorer={() => handleShowInAssetExplorer([selectedMod.path])}
                    onNarrow={narrowTo(selectedMod)} // repakxtra
                  />
                </div>
                {/* repakxtra: the second Contents tree is gone, ModDetailsPanel's File Contents already lists the same files */}
              </div>
            ) : (
              <div className="no-selection">
                <p>Select a mod to view details</p>
              </div>
            )}
          </div>
          </motion.div>
        </div>
      </div >

      <LiveLogDrawer
        // A running mod operation owns the bar; the hero download is background
        // work and only takes it over when nothing else is using it.
        status={!isModsLoading && heroSyncProgress ? heroSyncProgress.message : status}
        onClear={clearLogs}
        progress={!isModsLoading && heroSyncProgress ? heroSyncProgress.percent : modLoadingProgress}
        isLoading={isModsLoading || heroSyncProgress !== null}
        isOpen={isLogDrawerOpen}
        onToggle={() => setIsLogDrawerOpen(v => !v)}
      />

      {
        contextMenu && !contextMenu.koWait && ( /* repakxtra: koWait */
          <ContextMenu
            x={contextMenu.x}
            y={contextMenu.y}
            mod={contextMenu.mod}
            folder={contextMenu.folder}
            onClose={closeContextMenu}
            onAssignTag={(tag) => contextMenu.mod && handleAddTagToSingleMod(contextMenu.mod.path, tag)}
            onNewTag={(callback) => setNewTagPrompt({ callback })}
            onMoveTo={(folderId) => {
              if (!contextMenu.mod) return
              // Right-clicking a mod that is part of the current selection acts
              // on the whole selection, matching the bulk toolbar.
              if (menuSelection.has(contextMenu.mod.path)) {
                handleAssignToFolder(folderId)
              } else {
                handleMoveSingleMod(contextMenu.mod.path, folderId)
              }
            }}
            onMoveFolderTo={(newParentId) => contextMenu.folder && handleMoveFolder(contextMenu.folder.id, newParentId)}
            onCreateFolder={(options) => {
              // Resolve which mods the move applies to here, the same way
              // onMoveTo does, so the selection rule lives in one place.
              if (options?.moveMods && contextMenu.mod) {
                const targets = menuSelection.has(contextMenu.mod.path)
                  ? Array.from(menuSelection)
                  : [contextMenu.mod.path]
                handleCreateFolder({ moveModPaths: targets })
                return
              }
              handleCreateFolder(options)
            }}
            folders={folders}
            onDelete={() => {
              if (contextMenu.folder) {
                handleDeleteFolder(contextMenu.folder.id)
              } else if (contextMenu.mod) {
                handleDeleteMod(contextMenu.mod.path)
              }
            }}
            onToggle={() => contextMenu.mod && handleToggleMod(contextMenu.mod.path)}
            loadoutMenu={contextMenu.mod ? (close => ( /* repakxtra: the right-clicked mod, or the selection it belongs to */
              <LoadoutMenuItems alert={alert} close={close} details={modDetails}
                paths={menuSelection.has(contextMenu.mod!.path) ? [...menuSelection] : [contextMenu.mod!.path]} />)) : undefined}
            onRename={() => {
              if (contextMenu.mod) {
                if (gameLocked) {
                  alert.warning(
                    'Game running',
                    'Close the game, then rename it again. Mods cannot be renamed while it is running.'
                  )
                  return
                }
                if (contextMenu.rename) contextMenu.rename() // repakxtra: a loadout row renames in place
                else setRenamingModPath(contextMenu.mod.path)
              }
            }}
            onRenameFolder={() => {
              if (contextMenu.folder) {
                handleRenameFolder(contextMenu.folder.id, contextMenu.folder.name)
              }
            }}
            onShowInLibrary={contextMenu.fromLoadout && contextMenu.mod ? (m => () => showInLibrary([m.path]))(contextMenu.mod) : undefined /* repakxtra */}
            onCheckConflicts={() => contextMenu.mod && handleCheckSingleModClashes(contextMenu.mod)}
            onUpdateMod={() => contextMenu.mod && handleInitiateUpdate(contextMenu.mod)}
            onSendToVfxUpdater={() => contextMenu.mod && handleSendToVfxUpdater(contextMenu.mod)}
            onUpdateVfx={contextMenu.mod && canUpdateVfx(modDetails[contextMenu.mod.path], contextMenu.mod.path) ? (m => () => void updateVfxModInPlace(m, alert, loadMods))(contextMenu.mod) : undefined /* repakxtra */}
            onOpenInKo={contextMenu.mod && contextMenu.ko && !(menuSelection.has(contextMenu.mod.path) && menuSelection.size > 1) ? (path => () => openInKoEditor(path))(contextMenu.mod.path) : undefined /* repakxtra */}
            onCheckVfx={contextMenu.mod && canUpdateVfx(modDetails[contextMenu.mod.path], contextMenu.mod.path) ? (m => () => void checkVfxModInPlace(m, alert, loadMods))(contextMenu.mod) : undefined /* repakxtra */}
            onShowInAssetExplorer={() => {
              if (!contextMenu.mod) return
              // Same selection rule as onMoveTo: acting on a mod inside the
              // current selection acts on the whole selection.
              const targets = menuSelection.has(contextMenu.mod.path)
                ? Array.from(menuSelection)
                : [contextMenu.mod.path]
              handleShowInAssetExplorer(targets)
            }}
            onExtractAssets={handleExtractAssets}
            allTags={allTags}
            onDeleteTag={handleDeleteTagFromCatalog}
            gamePath={gamePath}
            holdToDelete={holdToDelete}
            selectionCount={contextMenu.mod && menuSelection.has(contextMenu.mod.path) ? menuSelection.size : 0}

          />
        )
      }

      <ShortcutsHelpModal
        isOpen={panels.shortcuts}
        onClose={() => setPanel('shortcuts', false)}
      />

      <Guides hasMods={mods.some(m => !isBuiltin(m.path) && loadoutable(modKey(m.path)))} />
      {gamePathLoaded && <FirstRun alert={alert} gamePath={gamePath} mods={mods} details={modDetails} installing={panels.install}
        onAutoDetect={() => handleAutoDetect(true)} onPickInstall={pickInstall} onBrowse={handleBrowseGamePath} onAddFiles={handleFileDrop} />}{/* repakxtra */}
    </div >
  )
}

// Wrap App with AlertProvider
function AppWithAlerts() {
  return (
    <AlertProvider>
      <App />
    </AlertProvider>
  );
}

export default AppWithAlerts
