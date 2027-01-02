import React, { useState, useEffect, useRef } from 'react';
import Checkbox from './ui/Checkbox'
import { WindowOpacitySection } from '../custom/WindowOpacity' // repakxtra
import { UiScaleSection, MotionSection, InstallingSection, HeaderButtonsSection, SearchSection, ModPrefs, WarningPrefs, SectionsPref, AutoUpdatePref, resetUiPrefs } from '../custom/uiPrefs' // repakxtra
import RecentlyDeleted from '../custom/RecentlyDeleted' // repakxtra: Settings > Recently deleted
import CrashReports from '../custom/CrashReports' // repakxtra: Settings > Crash reports
import { ArchiveRestore, BookOpen, Bug, FileText, Folder, FolderOpen, Gamepad2, GraduationCap, HardDrive, Keyboard, List, Palette, RefreshCw, RotateCcw, Settings, Settings2, TriangleAlert } from 'lucide-react' // repakxtra: one icon set, brand logos below stay
import { useDialogFocus } from '../custom/dialogFocus' // repakxtra
import { SettingsSearch, matches, matchesPage, pageKeywords, searchText, sectionMatches, useSettingsFilter } from '../custom/settingsSearch' // repakxtra: Settings search
import { NeedsGalacta, useNeedsGalacta } from '../custom/galactaLock' // repakxtra
import TailInput from './ui/TailInput'
import ConfirmRow from '../custom/ConfirmRow' // repakxtra: Auto-detect asks before it replaces a saved folder
import { FaDiscord, FaSteam } from "react-icons/fa"
import { SiEpicgames } from "react-icons/si"
import { LoadingBayIcon } from "../custom/icons/loadingBay" // repakxtra
import { BUILD, REPAKXTRA_VERSION } from '../custom/version' // repakxtra
import { EDITION } from '../custom/edition' // repakxtra
import CableDiscord, { RepakXDiscord } from '../custom/CableDiscord' // repakxtra: both servers as quiet cards
import CopySetupReport, { reportHint } from '../custom/CopySetupReport' // repakxtra: setup report for help channels
import AppFiles from '../custom/AppFiles' // repakxtra: Check app files and Repair
import StorageCleanup from '../custom/StorageCleanup' // repakxtra: Settings > Storage
import Support from '../custom/Support'
import { ShortcutSetting } from '../custom/shortcut' // repakxtra
import { CardAppearance, PreviewSettings } from '../custom/PreviewSettings'
import { APP_NAME } from '../custom/edition' // repakxtra
import { ownCode, TOOL_FALLBACK } from '../custom/ownCode' // repakxtra
import ShaderCache from '../custom/ShaderCache'
import StretchSetting, { supportsStretch } from '../custom/StretchSetting'
import './SettingsPanel.css'
import GameGroup from '../custom/GameGroup'
import { invoke } from '@tauri-apps/api/core'
import { useAlert } from './AlertHandler'
import { motion } from 'framer-motion'

const CATEGORIES = [
  { id: 'general', label: 'General', icon: Settings2 },
  { id: 'game', label: 'In-game', icon: Gamepad2 },
  { id: 'interface', label: 'Interface', icon: Palette },
  { id: 'library', label: 'Library', icon: List }, // repakxtra: Interface's mod and Library settings, its own page
  { id: 'storage', label: 'Storage', icon: HardDrive }, // repakxtra: its own page, by the other housekeeping pages
  { id: 'trash', label: 'Recently deleted', icon: ArchiveRestore }, // repakxtra
  { id: 'crashes', label: 'Crash reports', icon: Bug }, // repakxtra
  { id: 'help', label: 'Help & Community', icon: BookOpen }
] as const;

type CategoryId = typeof CATEGORIES[number]['id'];

type SettingsPayload = {
  hideSuffix: boolean;
  autoOpenDetails: boolean;
  showHeroIcons: boolean;
  showModType: boolean;
  showExperimental: boolean;
  autoCheckUpdates: boolean;
  parallelProcessing: boolean;
  enableDrp: boolean;
  holdToDelete: boolean;
  showSubfolderMods: boolean;
  bypassGameRunningLock: boolean;
  galactaMode: boolean; // repakxtra
  fastScans: boolean; // repakxtra
  toolFallback: boolean; // repakxtra
  allowModOverwrite: boolean;
  launcherType: 'steam' | 'epic' | 'loadingbay';
  enableAnimations: boolean;
  windowOpacity: number; // repakxtra: percent, 50 to 100
};

type SettingsPanelProps = {
  settings: Partial<SettingsPayload>;
  onSave: (settings: Partial<SettingsPayload>) => void | Promise<void>; // repakxtra: one changed setting at a time
  onClose: () => void;
  gamePath?: string;
  foundGamePath?: string | null; // repakxtra: what Auto-detect found while the saved folder still exists, asked before it replaces it
  onUseFoundGamePath?: () => void;
  onKeepGamePath?: () => void;
  onAutoDetectGamePath: () => void;
  onBrowseGamePath: () => void;
  onSetGamePath?: (path: string) => void | Promise<void>;
  isGamePathLoading: boolean;
  onCheckForUpdates: () => void;
  onViewChangelog: () => void;
  isCheckingUpdates: boolean;
  downloadPercent?: number | null; // the start-up check's download, which Check now waits on
  onGuides: () => void;
  onOpenShortcuts: () => void;
  gameRunning: boolean;
  page?: CategoryId | null; // repakxtra: the page it opens at (custom/showInLibrary.ts openSettings)
};


export default function SettingsPanel({ page, settings, onSave, onClose, gamePath, foundGamePath, onUseFoundGamePath, onKeepGamePath, onAutoDetectGamePath, onBrowseGamePath, onSetGamePath, isGamePathLoading, onCheckForUpdates, onViewChangelog, isCheckingUpdates, downloadPercent, onGuides, onOpenShortcuts, gameRunning }: SettingsPanelProps) {
  const alert = useAlert();
  const [activeCategory, setActiveCategory] = useState<CategoryId>(page ?? 'general');
  const focus = useDialogFocus(); // repakxtra
  const [query, setQuery] = useState(''); // repakxtra: Settings search, every page at once while it has text
  const searching = Boolean(query.trim());
  const contentRef = useRef<HTMLDivElement>(null);
  const [matchPages, setMatchPages] = useState<string[]>([]); // repakxtra: the pages a search found something on
  useSettingsFilter(contentRef, query, setMatchPages);
  // sidebar label matches take priority over body text (including unmounted pages like Recently deleted and Crash reports)
  const exactLabel = searching ? CATEGORIES.find(c => c.label.toLowerCase() === query.trim().toLowerCase())?.id : undefined;
  const labels = searching ? CATEGORIES.filter(c => matchesPage(c.id, c.label, query)).map(c => c.id) : [];
  const matchedPages = searching ? [...new Set([...(exactLabel ? [exactLabel] : []), ...labels, ...matchPages])] : [];
  const labelOnlyMatches = CATEGORIES.filter(c => matchedPages.includes(c.id) && !matchPages.includes(c.id));
  const shows = (id: CategoryId) => searching ? id !== 'trash' && id !== 'crashes' : activeCategory === id;
  const mark = (id: CategoryId) => searching && <span data-page={id} hidden />; // where a page starts, for the search
  const jump = useRef('')
  React.useLayoutEffect(() => {
    if (searching || !jump.current || !contentRef.current) return
    const term = jump.current
    jump.current = ''
    for (const section of contentRef.current.querySelectorAll<HTMLElement>('.setting-section')) {
      const { rows, hit } = sectionMatches(section, term)
      const row = rows.find(hit)
      if (!row && (rows.length || !hit(section))) continue
      const target = row ?? section
      const controls = Array.from(target.querySelectorAll<HTMLElement>('button:enabled, input:enabled, select:enabled'))
      const control = controls.find(el => matches(searchText(el), term)) ?? controls[0]
      control?.focus({ preventScroll: true })
      const destination = control ?? target
      destination.scrollIntoView({ block: 'nearest' })
      break
    }
  }, [searching, activeCategory])
  const openPage = (id: CategoryId) => { setActiveCategory(id); setQuery('') };
  useEffect(() => { if (page) openPage(page) }, [page]); // repakxtra: asked for while it is open
  const [hideSuffix, setHideSuffix] = useState(settings.hideSuffix || false);
  const [autoOpenDetails, setAutoOpenDetails] = useState(settings.autoOpenDetails || false);
  const [showHeroIcons, setShowHeroIcons] = useState(settings.showHeroIcons || false);
  const [showModType, setShowModType] = useState(settings.showModType || false);
  const [showExperimental, setShowExperimental] = useState(settings.showExperimental || false);
  const [autoCheckUpdates, setAutoCheckUpdates] = useState(settings.autoCheckUpdates || false);
  const [parallelProcessing, setLocalParallelProcessing] = useState(settings.parallelProcessing || false);
  const [holdToDelete, setHoldToDelete] = useState(settings.holdToDelete !== false);
  const [showSubfolderMods, setShowSubfolderMods] = useState(settings.showSubfolderMods !== false);
  const [bypassGameRunningLock, setBypassGameRunningLock] = useState(settings.bypassGameRunningLock || false);
  const [galactaMode, setGalactaMode] = useState(settings.galactaMode || false); // repakxtra
  const [fastScans, setFastScans] = useState(settings.fastScans !== false); // repakxtra
  const [toolFallback, setToolFallback] = useState(settings.toolFallback !== false); // repakxtra
  const [ownCodeOn, setOwnCodeOn] = useState(false); // repakxtra
  const askOwnCode = () => ownCode().then(c => setOwnCodeOn(c.updates || c.scans))
  useEffect(() => { void askOwnCode() }, []);
  const detectRef = useRef<HTMLButtonElement>(null) // repakxtra: the found-install ask points at it
  const needsGalacta = useNeedsGalacta(galactaMode, gamePath) // repakxtra
  const [allowModOverwrite, setAllowModOverwrite] = useState(settings.allowModOverwrite || false);
  const [enableDrp, setEnableDrp] = useState(settings.enableDrp !== false);
  const [launcherType, setLauncherType] = useState<'steam' | 'epic' | 'loadingbay'>(settings.launcherType || 'steam');
  const [enableAnimations, setEnableAnimations] = useState(settings.enableAnimations !== false);

  // repakxtra: every change applies and saves at once, like the rest of the app, so there is no Cancel or Save
  const live = <K extends keyof SettingsPayload>(key: K, set: (v: SettingsPayload[K]) => void) => (v: SettingsPayload[K]) => {
    set(v)
    const saved = onSave({ [key]: v } as Partial<SettingsPayload>)
    if (key === 'fastScans') void Promise.resolve(saved).then(askOwnCode)
  }

  // repakxtra: one Reset for the Interface and Library pages, at the end of Interface (it resets both)
  const resetSection = <ResetInterface onReset={() => {
    resetUiPrefs()
    const saved = onSave({ hideSuffix: true, autoOpenDetails: false, showHeroIcons: true, showModType: true,
      showSubfolderMods: true, enableAnimations: true, holdToDelete: false, bypassGameRunningLock: false, galactaMode: false, fastScans: true, toolFallback: true, allowModOverwrite: false, windowOpacity: 100 })
    void Promise.resolve(saved).then(askOwnCode)
    setHideSuffix(true); setAutoOpenDetails(false); setShowHeroIcons(true); setShowModType(true)
    setShowSubfolderMods(true); setEnableAnimations(true); setHoldToDelete(false); setBypassGameRunningLock(false); setGalactaMode(false); setFastScans(true); setToolFallback(true); setAllowModOverwrite(false)
  }} />

  // a save that failed puts these back in App, and the switches follow
  useEffect(() => {
    setHideSuffix(settings.hideSuffix || false); setAutoOpenDetails(settings.autoOpenDetails || false); setShowHeroIcons(settings.showHeroIcons || false); setShowModType(settings.showModType || false)
    setShowExperimental(settings.showExperimental || false); setAutoCheckUpdates(settings.autoCheckUpdates || false); setLocalParallelProcessing(settings.parallelProcessing || false); setEnableAnimations(settings.enableAnimations !== false)
  }, [settings.hideSuffix, settings.autoOpenDetails, settings.showHeroIcons, settings.showModType, settings.showExperimental, settings.autoCheckUpdates, settings.parallelProcessing, settings.enableAnimations])

  // Sync local state with props when opening/changing
  useEffect(() => {
    if (settings.enableDrp !== undefined) {
      setEnableDrp(settings.enableDrp);
    }
  }, [settings.enableDrp]);

  useEffect(() => {
    setHoldToDelete(settings.holdToDelete !== false);
  }, [settings.holdToDelete]);

  useEffect(() => {
    setShowSubfolderMods(settings.showSubfolderMods !== false);
  }, [settings.showSubfolderMods]);

  useEffect(() => {
    setBypassGameRunningLock(settings.bypassGameRunningLock || false);
  }, [settings.bypassGameRunningLock]);

  useEffect(() => {
    setGalactaMode(settings.galactaMode || false); // repakxtra
  }, [settings.galactaMode]);

  useEffect(() => {
    setFastScans(settings.fastScans !== false); // repakxtra
  }, [settings.fastScans]);

  useEffect(() => {
    setToolFallback(settings.toolFallback !== false); // repakxtra
  }, [settings.toolFallback]);

  useEffect(() => {
    setAllowModOverwrite(settings.allowModOverwrite || false);
  }, [settings.allowModOverwrite]);

  useEffect(() => {
    if (settings.launcherType) {
      setLauncherType(settings.launcherType);
    }
  }, [settings.launcherType]);

  return (
    <div className="modal-overlay" onClick={onClose}>
      <motion.div
        className="modal-content settings-modal settings-modal-split"
        role="dialog" aria-modal="true" aria-label="Settings"
        ref={focus.ref} onKeyDown={focus.onKeyDown} tabIndex={-1} // repakxtra: focus inside, Tab stays inside
        onClick={(e) => e.stopPropagation()}
        initial={{ opacity: 0, scale: 0.95 }}
        animate={{ opacity: 1, scale: 1 }}
        transition={{ duration: 0.15 }}
      >
        <div className="modal-header">
          <h2>
            <Settings size={20} aria-hidden="true" /> Settings
          </h2>
          <button className="modal-close" onClick={onClose} aria-label="Close">×</button>
        </div>

        <div className="settings-layout">
          <nav className="settings-sidebar" aria-label="Settings categories">
            <SettingsSearch value={query} onChange={setQuery} onEnter={() => { if (matchedPages[0]) { jump.current = exactLabel ? '' : query.trim(); openPage(matchedPages[0] as CategoryId) } }} />{/* repakxtra */}
            {CATEGORIES.map(({ id, label, icon: Icon }) => (
              <button
                key={id}
                type="button"
                className={`settings-nav-item ${activeCategory === id && !searching ? 'active' : ''}${searching && !matchedPages.includes(id) ? ' no-match' : ''}`}
                onClick={() => openPage(id)}
                aria-current={activeCategory === id && !searching ? 'page' : undefined}
              >
                <Icon size={16} className="settings-nav-icon" />
                <span>{label}</span>
              </button>
            ))}
          </nav>

          <div className="modal-body settings-content" key={searching ? 'search' : activeCategory} ref={contentRef}>
            {searching && labelOnlyMatches.map(({ id, label }) => (
              <div key={id} className="setting-section" data-search={id === 'trash' || id === 'crashes' ? pageKeywords[id] : undefined}>
                <h3>{label}</h3>
                <div className="setting-group">
                  <div><button type="button" className="action-btn" onClick={() => openPage(id)}>Open {label}</button></div>
                </div>
              </div>
            ))}
            {searching && <p className="settings-search-empty" hidden>No settings match “{query.trim()}”.</p>}
            {shows('general') && (
              <>
                {mark('general')}
                <div className="setting-section">
                  <h3>Mods folder</h3>
                  <div className="setting-group">
                    <p className="setting-hint">Where Rivals loads your mods.</p>
                    <div className="combined-input-group">
                      <TailInput
                        value={gamePath || ''}
                        placeholder="No game path set"
                        aria-label="Mods folder" // repakxtra: without it the path itself (its title) is the name
                        className="integrated-input"
                        onCommit={onSetGamePath}
                      />
                      <div className="input-actions">
                        <button
                          ref={detectRef}
                          onClick={onAutoDetectGamePath}
                          disabled={isGamePathLoading}
                          className="action-btn"
                          title="Find the game's mods folder"
                        >
                          {isGamePathLoading ? 'Detecting…' : 'Auto-detect'}
                        </button>
                        <button
                          onClick={onBrowseGamePath}
                          className="action-btn icon-only"
                          title="Browse for the folder" aria-label="Browse for the folder"
                        >
                          <Folder size={16} />
                        </button>
                        <button type="button" className="action-btn icon-only" disabled={!gamePath}
                          title="Open selected mods folder" aria-label="Open selected mods folder"
                          onClick={() => void invoke('open_in_explorer', { path: gamePath }).catch(e => alert.warning('Could not open mods folder', String(e)))}>
                          <FolderOpen size={16} />
                        </button>
                      </div>
                    </div>
                    {foundGamePath && <ConfirmRow danger={false} yes="Use it" busy={isGamePathLoading} onYes={() => onUseFoundGamePath?.()} onNo={() => onKeepGamePath?.()} anchor={detectRef}
                      text="Found another install. Use its mods folder instead?"
                      why={<>It is at <code title={foundGamePath}>{'…\\' + foundGamePath.replace(/[\\/]MarvelGame[\\/].*$/i, '').split(/[\\/]/).filter(Boolean).slice(-2).join('\\')}</code>.</>} />}{/* repakxtra */}
                  </div>
                </div>

                <div className="setting-section">
                  <h3>Launcher</h3>
                  <div className="setting-group">
                    <p className="setting-hint">Launch Rivals with</p>

                    <div className="segmented-control" style={{ maxWidth: '520px' }}>
                      <button
                        className={`segment-btn ${launcherType === 'steam' ? 'active' : ''}`} aria-pressed={launcherType === 'steam'}
                        onClick={() => live('launcherType', setLauncherType)('steam')}
                        title="Launch via Steam protocol"
                      >
                        <FaSteam size={18} /> Steam
                      </button>
                      <button
                        className={`segment-btn ${launcherType === 'epic' ? 'active' : ''}`} aria-pressed={launcherType === 'epic'}
                        onClick={() => live('launcherType', setLauncherType)('epic')}
                        title="Launch through the Epic Games Launcher"
                      >
                        <SiEpicgames size={16} /> Epic Games
                      </button>
                      <button
                        className={`segment-btn ${launcherType === 'loadingbay' ? 'active' : ''}`} aria-pressed={launcherType === 'loadingbay'}
                        onClick={() => live('launcherType', setLauncherType)('loadingbay')}
                        title="Launch the Loading Bay install with the game's own launcher"
                      >
                        <LoadingBayIcon size={16} /> Loading Bay
                      </button>
                    </div>
                  </div>
                </div>

                <div className="setting-section" data-search="faster processing speed">
                  <h3>Performance</h3>
                  <div className="setting-group">
                    <div className="setting-item">
                      <Checkbox
                        checked={parallelProcessing}
                        onChange={(checked: boolean) => live('parallelProcessing', setLocalParallelProcessing)(checked)}
                      >
                        <span>Use more CPU and memory</span>
                      </Checkbox>
                      <p className="setting-subtext">
                        Speeds up installs, conflict checks, and previews. Preview helpers can hold about 3 GB for five minutes.{/* repakxtra */}
                      </p>
                    </div>
                  </div>
                </div>

                <div className="setting-section">
                  <div className="xs-row is-head">
                    <div className="xs-text">
                      <h3>App updates</h3>
                      <span className="setting-subtext" role="status">Version {REPAKXTRA_VERSION}.</span>
                    </div>
                    <div className="xs-buttons">
                      <button type="button" onClick={onCheckForUpdates} disabled={isCheckingUpdates} className="action-btn" title="Check for updates now">
                        <RefreshCw size={16} className={isCheckingUpdates ? 'spin-animation' : ''} aria-hidden="true" />
                        {downloadPercent != null ? `Downloading ${downloadPercent}%` : isCheckingUpdates ? 'Checking…' : 'Check now'}
                      </button>
                      <button type="button" onClick={onViewChangelog} className="action-btn" title="View changelog">
                        <FileText size={16} aria-hidden="true" />
                        View changelog
                      </button>
                    </div>
                  </div>
                  {/* a release repakxtra installs every new version at start, so there is nothing to choose */}
                  {(BUILD || EDITION !== 'standard') && <div className="setting-group"><AutoUpdatePref check={autoCheckUpdates} setCheck={live('autoCheckUpdates', setAutoCheckUpdates)} /></div>}
                </div>

                <ShortcutSetting />{/* repakxtra: desktop shortcut */}

                <div className="setting-section" data-search="rich presence privacy">{/* repakxtra: Integrations, one setting, folded in here */}
                  <h3 className="setting-icon-label"><FaDiscord size={18} aria-hidden="true" />Discord</h3>
                  <div className="setting-group">
                    <div className="setting-item">
                      <Checkbox
                        checked={enableDrp}
                        onChange={(checked: boolean) => live('enableDrp', setEnableDrp)(checked)}
                      >
                        <span>Show activity on Discord</span>
                      </Checkbox>
                      <p className="setting-subtext">Shares your activity or counts of enabled mods and heroes. Mod names stay private.</p>
                    </div>
                  </div>
                </div>

              </>
            )}

            {shows('game') && <>
                {mark('game')}
                <GameGroup blocked={gameRunning} alert={alert} />
                {supportsStretch() && <StretchSetting gameRunning={gameRunning} alert={alert} />}
            </>}

            {shows('interface') && (
              <>
                {mark('interface')}
                <UiScaleSection />
                <WindowOpacitySection value={settings.windowOpacity ?? 100} />
                <CardAppearance />
                <HeaderButtonsSection />
                <MotionSection extra={
                  <div className="setting-item">
                    <Checkbox
                      checked={enableAnimations}
                      onChange={(checked: boolean) => live('enableAnimations', setEnableAnimations)(checked)}
                    >
                      <span>Animate panels and drop zones</span>
                    </Checkbox>
                  </div>
                } />
                {resetSection}
              </>
            )}

            {/* repakxtra: Library, split from Interface so neither page holds 26 switches */}
            {shows('library') && (
              <>
                {mark('library')}
                <div className="setting-section" data-search="library">
                  <h3>Mod list</h3>
                  <div className="setting-group">
                    <div className="setting-item">
                      <Checkbox checked={hideSuffix} onChange={(checked: boolean) => live('hideSuffix', setHideSuffix)(checked)}>
                        <span>Hide the file suffix in mod names (_9999999_P)</span>
                      </Checkbox>
                    </div>
                    <div className="setting-item">
                      <Checkbox checked={autoOpenDetails} onChange={(checked: boolean) => live('autoOpenDetails', setAutoOpenDetails)(checked)}>
                        <span>Open the details panel when you click a mod</span>
                      </Checkbox>
                    </div>
                    <div className="setting-item">
                      <Checkbox checked={showSubfolderMods} onChange={(checked: boolean) => live('showSubfolderMods', setShowSubfolderMods)(checked)}>
                        <span>Show mods from subfolders</span>
                      </Checkbox>
                      <p className="setting-subtext">Picking a folder also shows the mods in its subfolders.</p>
                    </div>
                    <SectionsPref />{/* repakxtra */}
                  </div>
                </div>
                <div className="setting-section">{/* repakxtra: every badge and tag on a mod, in one place */}
                  <h3>On each mod</h3>
                  <div className="setting-group">
                    <div className="setting-item">
                      <Checkbox checked={showHeroIcons} onChange={(checked: boolean) => live('showHeroIcons', setShowHeroIcons)(checked)}>
                        <span>Hero icon</span>
                      </Checkbox>
                    </div>
                    <div className="setting-item">
                      <Checkbox checked={showModType} onChange={(checked: boolean) => live('showModType', setShowModType)(checked)}>
                        <span>Mod type tag (Mesh, Texture, VFX…)</span>
                      </Checkbox>
                    </div>
                    <ModPrefs />
                  </div>
                </div>
                <WarningPrefs />{/* repakxtra */}

                <SearchSection />
                <PreviewSettings />
                <InstallingSection />
                <div className="setting-section">
                  <h3>Advanced</h3>
                  <div className="setting-group">
                    <div className="setting-item">
                      <Checkbox
                        checked={holdToDelete}
                        onChange={(checked: boolean) => live('holdToDelete', setHoldToDelete)(checked)}
                      >
                        <span>Hold to delete (2 s)</span>
                      </Checkbox>
                      <p className={`setting-subtext ${!holdToDelete ? 'is-danger' : ''}`}>
                        {!holdToDelete
                          ? 'Deletes happen on click. Deleted mods stay in Recently deleted for 7 days, and an Undo button appears after each delete.'
                          : 'Hold the delete button for 2 seconds to confirm deletion.'}
                      </p>
                    </div>
                    <div className="setting-item">
                      <Checkbox
                        checked={allowModOverwrite}
                        onChange={(checked: boolean) => live('allowModOverwrite', setAllowModOverwrite)(checked)}
                      >
                        <span>Allow overwriting mods with the same name</span>
                      </Checkbox>
                      <p className="setting-subtext">
                        {allowModOverwrite
                          ? 'Renaming, moving, or switching a mod onto a name that is taken replaces the mod there.'
                          : 'Off: renaming, moving, or switching a mod onto a name that is taken is blocked.'}
                      </p>
                      {allowModOverwrite && <p className="setting-warn"><TriangleAlert size={14} aria-hidden="true" />The replaced mod is deleted for good, with no confirmation.</p>}
                    </div>
                    <div className="setting-item">
                      <Checkbox
                        checked={bypassGameRunningLock}
                        onChange={(checked: boolean) => live('bypassGameRunningLock', setBypassGameRunningLock)(checked)}
                      >
                        <span>Allow mod changes while the game runs</span>
                      </Checkbox>
                      <p className="setting-subtext">
                        {bypassGameRunningLock
                          ? 'Renaming, moving, switching, deleting, and priority changes stay on while the game runs.'
                          : 'Off: mod changes wait until the game is closed.'}
                      </p>
                      {/* repakxtra: the risk as a warning line under the setting, the same look as other risky settings */}
                      {bypassGameRunningLock && <p className="setting-warn"><TriangleAlert size={14} aria-hidden="true" />A change can crash the game or not load until a restart.</p>}
                    </div>
                    {/* repakxtra: Galacta Mode (xtra_lock.rs). It says nothing while the setting above opens everything */}
                    <div className="setting-item">
                      <Checkbox
                        checked={galactaMode}
                        onChange={(checked: boolean) => live('galactaMode', setGalactaMode)(checked)}
                      >
                        <span>Galacta Mode</span>
                      </Checkbox>
                      <p className="setting-subtext">
                        {galactaMode && bypassGameRunningLock
                          ? 'On, but Allow mod changes while the game runs already opens every mod.'
                          : galactaMode && needsGalacta === null ? '\u00a0' /* not known yet: no claim that could turn over */
                          : galactaMode && needsGalacta
                            ? <NeedsGalacta before={onClose} />
                          : galactaMode
                            ? 'While the game runs, only the loader and the mods Project Galacta says it has loaded are locked (every mod until it says so, or with another loader on). Its toggle key in the game unloads those mods.'
                            : 'Off: every mod is locked while the game runs. On needs Project Galacta 1.6.0 or newer.'}
                      </p>
                    </div>
                    {/* repakxtra: the app's own scan, update, and preview code (xtra_switches.rs) */}
                    <div className="setting-item">
                      <Checkbox
                        checked={fastScans}
                        onChange={(checked: boolean) => live('fastScans', setFastScans)(checked)}
                      >
                        <span>Fast scans and updates</span>
                      </Checkbox>
                      <p className="setting-subtext">Turn this off to scan, update, and preview mods the older, slower way.</p>
                    </div>
                    {/* repakxtra: only while the app's own update or scan code runs, which is what it is about */}
                    {ownCodeOn && (
                      <div className="setting-item">
                        <Checkbox
                          checked={toolFallback}
                          onChange={(checked: boolean) => live('toolFallback', setToolFallback)(checked)}
                        >
                          <span>{TOOL_FALLBACK}</span>
                        </Checkbox>
                      </div>
                    )}
                  </div>
                </div>
              </>
            )}

            {shows('storage') && <>{mark('storage')}<StorageCleanup alert={alert} />{supportsStretch() && <ShaderCache blocked={gameRunning} alert={alert} />}</>}{/* repakxtra */}
            {shows('trash') && <RecentlyDeleted />}{/* repakxtra */}
            {shows('crashes') && <CrashReports />}{/* repakxtra */}

            {shows('help') && (
              <>
                {mark('help')}
                <div className="setting-section">
                  <h3>Help</h3>
                  <div className="setting-group">{/* repakxtra: a label, a gray note and a button per row, like the other sections */}
                    <div className="xs-row">
                      <div className="xs-text">
                        <span className="xs-label">Guides</span>
                        <span className="setting-subtext">Short demos for installing mods, previews, and tools.</span>
                      </div>
                      <button onClick={onGuides} className="action-btn" title="Open Guides">
                        <GraduationCap size={16} aria-hidden="true" /> Open Guides
                      </button>
                    </div>
                    <div className="xs-row">
                      <div className="xs-text">
                        <span className="xs-label">Keyboard shortcuts</span>
                        <span className="setting-subtext">Every shortcut in one list. F1 opens it from anywhere.</span>
                      </div>
                      <button onClick={onOpenShortcuts} className="action-btn" title="View keyboard shortcuts">
                        <Keyboard size={16} aria-hidden="true" /> Shortcuts
                      </button>
                    </div>
                    <div className="xs-row" data-search="copy setup report">
                      <div className="xs-text">
                        <span className="xs-label">Setup report</span>
                        <span className="setting-subtext">{reportHint}</span>
                      </div>
                      <CopySetupReport alert={alert} />
                    </div>
                  </div>
                </div>

                <div className="setting-section">
                  <h3>Troubleshooting</h3>
                  <div className="setting-group"><AppFiles alert={alert} /></div>
                </div>
                <div className="setting-section">
                  <h3>Community</h3>
                  <div className="setting-group">
                    <p className="setting-subtext xs-note">{/* repakxtra: one gray note like the other sections */}
                      For help, bug reports, or ideas, join a Discord server: cable's for {APP_NAME}, or Repak X's for the app it is built on.
                    </p>
                    <RepakXDiscord />
                    <CableDiscord />{/* repakxtra: the second server card, beside the Repak X server */}
                    <Support onError={error => alert.warning('Could not open link', error)} />
                  </div>
                </div>

              </>
            )}
          </div>
        </div>

        <div className="modal-footer settings-live-footer">{/* repakxtra: settings save as they change */}
          <span className="settings-live-note">Changes save as you make them.</span>
          <button type="button" onClick={onClose} className="btn-primary">Done</button>{/* repakxtra: the same blue Done as the other dialogs */}
        </div>
      </motion.div>
    </div>
  )
}

/** repakxtra: Reset, asked in the app's one in-place confirm (nothing else in Settings is undoable in one step). */
function ResetInterface({ onReset }: { onReset: () => void }) {
  const [sure, setSure] = useState(false)
  const btnRef = useRef<HTMLButtonElement>(null)
  const restoreFocus = useRef(false)
  useEffect(() => {
    if (!sure && restoreFocus.current) {
      restoreFocus.current = false
      btnRef.current?.focus()
    }
  }, [sure])
  const close = () => { restoreFocus.current = true; setSure(false) }
  return (
    <div className="setting-section">
      <div className="xs-row is-head">
        <div className="xs-text">
          <h3>Reset Interface and Library</h3>
          <span className="setting-subtext">Puts every setting on these two pages back to its default. Your mods and loadouts stay.</span>
        </div>
        <button ref={btnRef} type="button" className="action-btn settings-reset-btn" onClick={() => setSure(true)}><RotateCcw size={15} aria-hidden="true" /> Reset to defaults</button>
      </div>
      {sure && <ConfirmRow anchor={btnRef} text="Reset every Interface and Library setting?" yes="Reset" onYes={() => { onReset(); close() }} onNo={close} />}
    </div>
  )
}
