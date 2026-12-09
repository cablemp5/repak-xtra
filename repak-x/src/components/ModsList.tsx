import { LoadedLock, isLoaded, useLock } from '../custom/galactaLock' // repakxtra
import React, { useState, useRef, useEffect, memo } from 'react'
import { ModName } from '../custom/modName'
import { motion } from 'framer-motion'
import HoverTip from '../custom/HoverTip' // repakxtra: in place of MUI's Tooltip
import { RiDeleteBin2Fill } from 'react-icons/ri'
import { FaTag } from "react-icons/fa6"
import Checkbox from './ui/Checkbox'
import Switch from './ui/Switch'
import { PriorityControl } from '../custom/PriorityControl' // repakxtra
import { toTagArray } from '../utils/tags'
import { formatFileSize } from '../utils/format'
import { useClashPointed, useIsConflicting } from '../custom/conflicts' // repakxtra
import { ConflictBadge } from '../custom/ConflictBadge' // repakxtra
import { useVerdict } from '../custom/brokenMods' // repakxtra
import { VerdictBadge } from '../custom/VerdictBadge' // repakxtra
import { UnreadableBadge, useUnreadable } from '../custom/unreadable' // repakxtra
import { RiskBadge, useRisk } from '../custom/safetyScan' // repakxtra
import { isBuiltin } from '../custom/builtinRows' // repakxtra
import { BuiltinIcon, builtinReadiness, revealBuiltin, useBuiltins } from '../custom/BuiltinMods' // repakxtra
import { NexusTag } from '../custom/nexusSource' // repakxtra
import { LoadoutTag } from '../custom/LoadoutTag' // repakxtra
import { useVfxUpdating } from '../custom/vfx/quick' // repakxtra
import { Lock } from 'lucide-react' // repakxtra: the encrypted mark
import { detectHeroesWithData } from '../utils/heroes'
import { useHoverTextReveal } from '../hooks/useHoverTextReveal'
import { FALLBACK_HERO_ID, resolveHeroImage, useHeroImages } from '../utils/heroImages'
import { useUiPref } from '../custom/uiPrefs' // repakxtra: file sizes beside the type tag
import './ModsList.css'
import { useTypeHint } from '../custom/typeHints' // repakxtra
import { holdKeys } from '../custom/holdKeys' // repakxtra
import { heroLabel } from '../custom/silhouettes' // repakxtra
import { useRowWindow } from '../custom/virtualRows' // repakxtra: long lists mount only the rows near the viewport
import SwipeDelete from '../custom/SwipeDelete' // repakxtra: list rows swipe left to delete
import { useListReflow } from '../custom/listReflow' // repakxtra: slide rows into place after deletion or restoration
import { APP_NAME } from '../custom/edition' // repakxtra
import { useModDrag } from '../custom/modDrag' // repakxtra: drag mods onto a folder in the folder tree
import './ModDetailsPanel.css'
import { modBase, rowName } from '../custom/loadoutIdentity' // repakxtra
import { SectionHead, allPicked, touchSection, useShowItem, type Sections } from '../custom/librarySections' // repakxtra

type CharacterDataEntry = {
    name: string
    id: string
}

type ModRecord = {
    path: string
    custom_name?: string
    custom_tags?: string[]
    enabled?: boolean
    priority?: number
    file_size?: number
    [key: string]: any
}

type ViewMode = 'grid' | 'compact' | 'list' | 'list-compact'

type ModDetailsRecord = {
    character_name?: string
    category?: string
    mod_type?: string
    files?: string[]
    [key: string]: any
}

type ModItemProps = {
    mod: ModRecord
    /// Selection state is passed as booleans rather than the shared
    /// `selectedMod`/`selectedMods` values: those change identity on every
    /// click, which would invalidate `memo` for every row in the list instead
    /// of just the two whose appearance actually changed.
    isViewing: boolean
    isChecked: boolean
    handleToggleModSelection: (mod: ModRecord, event: React.MouseEvent) => void
    onSelect: (mod: ModRecord) => void
    handleToggleMod: (path: string) => void
    handleSetPriority: (path: string, priority: number, special?: boolean) => void
    handleDeleteMod: (path: string, permanent?: boolean) => Promise<boolean>
    handleRemoveTag: (path: string, tag: string) => void
    hideSuffix: boolean
    onContextMenu: (e: React.MouseEvent, mod: ModRecord) => void
    showHeroIcons: boolean
    showHeroBg: boolean
    showModType: boolean
    characterName?: string
    category?: string
    viewMode: ViewMode
    characterData: CharacterDataEntry[]
    onRename?: (path: string, nextName: string) => void
    shouldStartRenaming?: boolean
    onClearRenaming?: () => void
    gameRunning?: boolean
    onRenameBlocked?: () => void
    onDeleteBlocked?: (path?: string) => void // repakxtra: the path, so its delete can wait for the game to close
    modDetails?: ModDetailsRecord
    holdToDelete?: boolean
    animationsEnabled?: boolean
    section?: string // repakxtra: the loadout section this row is in (custom/librarySections.tsx)
}

type ModsListProps = {
    emptyState?: React.ReactNode // repakxtra: says why the list is empty and how to get mods back
    reflowKey?: string // repakxtra
    onDropToFolder?: (modPath: string, folderId: string) => void // repakxtra: a mod dropped on a folder (custom/modDrag.ts)
    dragCount?: (modPath: string) => number // repakxtra: how many mods a drag from this one moves, 0 for none
    mods: ModRecord[]
    sections?: Sections<ModRecord> | null // repakxtra: `mods` under their loadouts (custom/librarySections.tsx)
    onSelectGroup?: (paths: string[]) => void // repakxtra: a heading's Select all, which checks them or unchecks them when all are
    viewMode: ViewMode
    selectedMod: ModRecord | null
    selectedMods: Set<string>
    onSelect: (mod: ModRecord) => void
    onToggleSelection: (mod: ModRecord, event: React.MouseEvent) => void
    onToggleMod: (path: string) => void
    onDeleteMod: (path: string, permanent?: boolean) => Promise<boolean>
    onRemoveTag: (path: string, tag: string) => void
    onSetPriority: (path: string, priority: number, special?: boolean) => void
    onContextMenu: (e: React.MouseEvent, mod: ModRecord) => void
    hideSuffix: boolean
    showHeroIcons: boolean
    showHeroBg: boolean
    showModType: boolean
    modDetails: Record<string, ModDetailsRecord>
    characterData: CharacterDataEntry[]
    onRename?: (path: string, nextName: string) => void
    onCheckConflicts?: (mod: ModRecord) => void
    renamingModPath?: string | null
    onClearRenaming?: () => void
    gridRef?: React.Ref<HTMLDivElement>
    gameRunning?: boolean
    onRenameBlocked?: () => void
    onDeleteBlocked?: (path?: string) => void // repakxtra: the path, so its delete can wait for the game to close
    holdToDelete?: boolean
    enableAnimations?: boolean
}

// Get hero image by character ID, with name-based fallback.
// Portraits come from the synced cache (see utils/heroImages), so components
// calling this must also subscribe with useHeroImages() to repaint once the
// cache loads.
function getHeroImage(heroName?: string | null, characterData: CharacterDataEntry[] = [], characterId?: string | null): string | undefined {
    return resolveHeroImage(heroName, characterData, characterId, FALLBACK_HERO_ID)
}

// Mod Item Component - Memoized for virtualization performance
const ModItem = memo(function ModItem({
    mod,
    isViewing,
    isChecked,
    handleToggleModSelection,
    onSelect,
    handleToggleMod,
    handleSetPriority,
    handleDeleteMod,
    handleRemoveTag,
    hideSuffix,
    onContextMenu,
    showHeroIcons,
    showHeroBg,
    showModType,
    characterName,
    category,
    viewMode,
    characterData,
    onRename,
    shouldStartRenaming,
    onClearRenaming,
    gameRunning,
    onRenameBlocked,
    onDeleteBlocked,
    modDetails,
    holdToDelete = true,
    animationsEnabled = true,
    section
}: ModItemProps) {
    // Portraits load asynchronously from the synced cache; subscribing here
    // repaints the row when they arrive, which `memo` would otherwise skip.
    useHeroImages()
    const conflicting = useIsConflicting(mod.path) && mod.enabled !== false // repakxtra: red Conflict badge, mods that are on (custom/conflicts.ts)
    const clashPointed = useClashPointed(mod.path) && conflicting // repakxtra: it clashes with the mod whose Conflict badge is pointed at
    const verdict = useVerdict(mod.path) // repakxtra: Broken or May crash badge (custom/brokenMods.ts)
    const unreadable = useUnreadable(mod.path) // repakxtra: skipped, it closed the app (custom/unreadable.tsx)
    const risk = useRisk(mod.path) // repakxtra: Ban risk badge
    const vfxUpdating = useVfxUpdating(mod.path) // repakxtra: a right-click VFX update is working on it (custom/vfx/quick.ts)
    const builtin = isBuiltin(mod.path) // repakxtra: a built-in mod's row (custom/builtinRows.ts): no file actions
    const builtinState = useBuiltins()
    const builtinInfo = builtin ? builtinState.list.find(b => b.id === mod.builtin) : undefined
    const builtinBusy = builtinState.busy.has(mod.builtin) // repakxtra: the name shimmers during the operation
    const readiness = builtinInfo && !builtinInfo.on ? builtinReadiness(builtinInfo) : undefined
    // Busy also covers turning off or reusing a kept build. The last readiness snapshot may be stale.
    const builtinStatus = builtinBusy ? 'Working...' : readiness
    const [isDeleteHolding, setIsDeleteHolding] = useState(false)
    const [isLeaving, setIsLeaving] = useState(false)
    const nameReveal = useHoverTextReveal(animationsEnabled)
    const leaveTimersRef = useRef<ReturnType<typeof setTimeout>[]>([])
    const [isRenaming, setIsRenaming] = useState(false)
    const [renameValue, setRenameValue] = useState('')
    const holdTimeoutRef = useRef<ReturnType<typeof setTimeout> | null>(null)
    const renameInputRef = useRef<HTMLInputElement | null>(null)
    const rawName = mod.custom_name || mod.path.split(/[/\\]/).pop() || mod.path
    const { name: cleanName, suffix } = rowName(mod) // repakxtra: what the search reads too
    const shouldShowSuffix = !hideSuffix && suffix
    const tags = toTagArray(mod.custom_tags)
    const MAX_VISIBLE_TAGS = 3
    const visibleTags = tags.slice(0, MAX_VISIBLE_TAGS)
    const hiddenTags = tags.slice(MAX_VISIBLE_TAGS)

    useEffect(() => () => leaveTimersRef.current.forEach(clearTimeout), [])

    // Delay matches mod-card-leave in ModsList.css
    const requestDelete = (permanent: boolean) => {
        if (!animationsEnabled) {
            handleDeleteMod(mod.path, permanent)
            return
        }
        setIsLeaving(true)
        leaveTimersRef.current.push(
            setTimeout(() => handleDeleteMod(mod.path, permanent), 260),
            // Restore the card if the delete failed
            setTimeout(() => setIsLeaving(false), 2500)
        )
    }

    const startDeleteHold = (e: React.PointerEvent<HTMLButtonElement> | React.KeyboardEvent<HTMLElement>) => {
        e.stopPropagation()
        if (!holdToDelete) return // repakxtra: without hold, Delete acts on click (release, Enter or Space), see clickDelete
        if (gameRunning) {
            onDeleteBlocked?.(mod.path)
            return
        }
        const shouldPermanentDelete = e.shiftKey
        setIsDeleteHolding(true)
        holdTimeoutRef.current = setTimeout(() => {
            requestDelete(shouldPermanentDelete)
            setIsDeleteHolding(false)
        }, 2000)
    }

    const cancelDeleteHold = (e?: React.SyntheticEvent) => {
        e?.stopPropagation()
        if (holdTimeoutRef.current) {
            clearTimeout(holdTimeoutRef.current)
            holdTimeoutRef.current = null
        }
        setIsDeleteHolding(false)
    }

    // repakxtra: a click fires on release, so a press can still slide off, and Enter or Space fire it too
    const clickDelete = (e: React.MouseEvent<HTMLButtonElement>) => {
        e.stopPropagation()
        if (holdToDelete) return
        if (gameRunning) {
            onDeleteBlocked?.(mod.path)
            return
        }
        requestDelete(e.shiftKey)
    }

    // Inline rename handlers
    const startRename = (e?: React.MouseEvent) => {
        e?.stopPropagation()
        if (gameRunning) {
            onRenameBlocked?.()
            return
        }
        setRenameValue(cleanName)
        setIsRenaming(true)
    }

    const handleRenameSubmit = () => {
        const trimmed = renameValue.trim()
        if (trimmed && trimmed !== cleanName && onRename) {
            onRename(mod.path, trimmed)
        }
        setIsRenaming(false)
        setRenameValue('')
    }

    const handleRenameCancel = () => {
        setIsRenaming(false)
        setRenameValue('')
    }

    const handleRenameKeyDown = (e: React.KeyboardEvent<HTMLInputElement>) => {
        e.stopPropagation()
        if (e.key === 'Enter') {
            e.preventDefault()
            handleRenameSubmit()
        } else if (e.key === 'Escape') {
            e.preventDefault()
            handleRenameCancel()
        }
    }

    // Focus and select input when renaming starts
    useEffect(() => {
        if (isRenaming && renameInputRef.current) {
            renameInputRef.current.focus()
            renameInputRef.current.select()
        }
    }, [isRenaming])

    // Watch for external trigger to start renaming (from context menu)
    useEffect(() => {
        if (shouldStartRenaming) {
            setRenameValue(cleanName)
            setIsRenaming(true)
            // Clear the external trigger
            if (onClearRenaming) onClearRenaming()
        }
    }, [shouldStartRenaming])

    // Get hero image for background/badge (only if either icons or bg are enabled)
    const heroImage = (showHeroIcons || showHeroBg) && !builtin ? getHeroImage(characterName, characterData, modDetails?.character_id) : null
    const isCardView = viewMode === 'grid' || viewMode === 'compact'
    const showSize = useUiPref('mod-size') // repakxtra
    const typeHint = useTypeHint(category) // repakxtra: badge tooltip for Audio
    const sizeTag = showSize && <span className="mod-size-tag">{formatFileSize(mod.file_size ?? 0)}</span> // repakxtra

    // Detect heroes for multi-hero mods - check both characterName and mod_type
    const isMultiHero = (
        (characterName && characterName.toLowerCase().includes('multiple')) ||
        (modDetails?.mod_type && typeof modDetails.mod_type === 'string' && modDetails.mod_type.startsWith('Multiple Heroes'))
    )
    const heroesList = isMultiHero && modDetails?.files && Array.isArray(modDetails.files)
        ? detectHeroesWithData(modDetails.files, characterData)
        : []

    const card = (
        <div
            className={`mod-card ${isChecked ? 'selected' : ''} ${isViewing ? 'viewing' : ''} ${heroImage && showHeroBg ? 'has-hero-bg' : ''} ${mod.enabled === false ? 'mod-disabled' : ''} ${isLeaving ? 'mod-leaving' : ''}${clashPointed ? ' is-clash' : ''}`}
            // Lets the app scroll a specific mod into view without threading a
            // ref per card (see the reveal effect in App.tsx).
            data-mod-path={mod.path}
            data-section={section} // repakxtra
            data-builtin={builtin ? '' : undefined} // repakxtra: never moved by a drag (custom/modDrag.ts)
            onContextMenu={(e) => onContextMenu(e, mod)}
        >
            {/* Blurred hero background for all views */}
            {heroImage && showHeroBg && (
                <div
                    className="mod-card-hero-bg"
                    style={{ backgroundImage: `url(${heroImage})` }}
                />
            )}
            <div className="mod-main-row">
                <div className="mod-checkbox-wrapper">
                    <Checkbox
                        checked={isChecked}
                        onChange={(checked, e) => {
                            e?.stopPropagation()
                            handleToggleModSelection(mod, e)
                        }}
                        size="sm"
                        radius="sm"
                        color="primary"
                        className="mod-checkbox"
                        aria-label={`Select ${cleanName}`}
                    />
                </div>
                {builtin && (viewMode === 'list' || viewMode === 'list-compact') && <BuiltinIcon id={mod.builtin} />}{/* repakxtra */}
                {/* Hero icon before name in list view */}
                {heroImage && showHeroIcons && (viewMode === 'list' || viewMode === 'list-compact') && (
                    isMultiHero && heroesList.length > 0 ? (
                        <HoverTip
                            className="multi-hero-tooltip"
                            placement="bottom"
                            content={
                                <div className="heroes-list">
                                    {heroesList.map(name => (
                                        <span key={name} className="tag hero-tag">
                                            {getHeroImage(name, characterData) && (
                                                <img src={getHeroImage(name, characterData)} alt="" />
                                            )}
                                            {name}
                                        </span>
                                    ))}
                                </div>
                            }
                        >
                            <img src={heroImage} alt="" className="mod-hero-icon-inline" />
                        </HoverTip>
                    ) : (
                        <img
                            src={heroImage}
                            alt=""
                            className="mod-hero-icon-inline"
                            title={characterName ? heroLabel(characterName) /* repakxtra */ : 'Unknown hero'}
                        />
                    )
                )}
                {isRenaming ? (
                    <div className="mod-rename-wrapper" onClick={(e) => e.stopPropagation()}>
                        <input
                            ref={renameInputRef}
                            type="text"
                            className="mod-rename-input"
                            value={renameValue}
                            onChange={(e) => setRenameValue(e.target.value)}
                            onKeyDown={handleRenameKeyDown}
                            onBlur={handleRenameSubmit}
                        />
                        {shouldShowSuffix && <span className="mod-rename-suffix">{suffix}</span>}
                    </div>
                ) : (
                    <button
                        type="button"
                        className="mod-name-button"
                        onClick={(e) => {
                            if (e.shiftKey) {
                                handleToggleModSelection(mod, e)
                            } else if (e.ctrlKey || e.metaKey) {
                                handleToggleModSelection(mod, e)
                            } else if (e.detail <= 1) {
                                // The second click of a rename double-click must not
                                // toggle the details panel back
                                onSelect(mod)
                            }
                        }}
                        onDoubleClick={builtin ? undefined : startRename}
                        onMouseEnter={nameReveal.onMouseEnter}
                        onMouseLeave={nameReveal.onMouseLeave}
                        // repakxtra: a renamed mod's tooltip names its file, so two mods renamed alike still tell apart
                        title={builtin ? `${rawName}: open it on Home to change it` : `${rawName} (double-click to rename)${mod.custom_name ? `\nFile: ${mod.path.split(/[/\\]/).pop()}` : ''}`}
                    >
                        <span
                            ref={nameReveal.containerRef}
                            className={`mod-name-text ${nameReveal.revealStyle ? 'is-scrolling' : ''}`}
                            style={nameReveal.revealStyle}
                        >
                            <span ref={nameReveal.innerRef} className="mod-name-inner">
                                {/* repakxtra: slug + tags + version chip (custom/modName.tsx) */}
                                {vfxUpdating || builtinBusy ? <span className="t-shimmer"><ModName name={cleanName} /></span> : <ModName name={cleanName} />}{/* repakxtra: a right-click VFX update shimmers it */}
                                {shouldShowSuffix && <span className="mod-name-suffix">{suffix}</span>}
                            </span>
                        </span>
                    </button>
                )}
            </div>

            {/* Hero icon + Mod Type Badge + Tags row */}
            {((heroImage && showHeroIcons && isCardView) || (showModType && category) || tags.length > 0 || conflicting || showSize || builtin || verdict || unreadable || modDetails?.is_encrypted /* repakxtra */) ? (
                <div className="mod-tags-row">
                    {heroImage && showHeroIcons && isCardView && (
                        isMultiHero && heroesList.length > 0 ? (
                            <HoverTip
                                className="multi-hero-tooltip"
                                placement="bottom"
                                content={
                                    <div className="heroes-list">
                                        {heroesList.map(name => (
                                            <span key={name} className="tag hero-tag">
                                                {getHeroImage(name, characterData) && (
                                                    <img src={getHeroImage(name, characterData)} alt="" />
                                                )}
                                                {name}
                                            </span>
                                        ))}
                                    </div>
                                }
                            >
                                <img src={heroImage} alt="" className="mod-hero-icon-badge" />
                            </HoverTip>
                        ) : (
                            <img src={heroImage} alt="" className="mod-hero-icon-badge" title={characterName ? heroLabel(characterName) /* repakxtra */ : 'Unknown hero'} />
                        )
                    )}
                    {/* Type badge at start for card views */}
                    {isCardView && sizeTag}
                    {showModType && category && isCardView && (
                        <span className={`mod-type-badge category-badge ${category.toLowerCase().replace(/\s+/g, '-')}-badge`} title={typeHint}>
                            {category}
                        </span>
                    )}
                    {visibleTags.map(tag => (
                        <span key={tag} className="tag">
                            <FaTag />
                            {tag}
                            <button
                                type="button"
                                className="tag-remove"
                                aria-label={`Remove ${tag}`}
                                onClick={(e) => {
                                    e.stopPropagation()
                                    handleRemoveTag(mod.path, tag)
                                }}
                                style={{ background: 'none', border: 'none', color: 'inherit', marginLeft: 4, cursor: 'pointer', fontSize: 13 }}
                            >
                                ×
                            </button>
                        </span>
                    ))}
                    {hiddenTags.length > 0 && (
                        <HoverTip
                            className="tags-tooltip"
                            placement="top"
                            content={
                                <div className="tags-tooltip-content">
                                    {hiddenTags.map(tag => (
                                        <span key={tag}>{tag}</span>
                                    ))}
                                </div>
                            }
                        >
                            <span className="tag extra-tags-badge" style={{ cursor: 'help' }}>
                                +{hiddenTags.length}
                            </span>
                        </HoverTip>
                    )}
                    {/* Type badge at end for list view */}
                    {!isCardView && sizeTag}
                    {/* repakxtra: on, and clashing with another enabled mod (same priority, same files), right of the file size */}
                    {conflicting && <ConflictBadge path={mod.path} />}
                    {verdict && <VerdictBadge path={mod.path} verdict={verdict} />}
                    {unreadable && <UnreadableBadge path={mod.path} name={mod.custom_name} />}{/* repakxtra */}
                    {risk && <RiskBadge path={mod.path} risk={risk} name={mod.custom_name} />}
                    {builtin && (
                        <button type="button" className="mod-type-badge builtin-badge" title={`Made by ${APP_NAME} from your game files. Open it on Home to change it`}
                            onClick={(e) => { e.stopPropagation(); revealBuiltin(mod.builtin) }}>Built-in</button>
                    )}
                    {builtinStatus && <span className="bi-status" title={builtinStatus}><span>{builtinStatus}</span></span>}
                    <NexusTag path={mod.path} />{/* repakxtra: installed from Nexus Mods (custom/nexusSource.tsx), right of the file size */}
                    {modDetails?.is_encrypted && <span className="mod-type-badge mod-lock" title="Encrypted. The game's Season 11 check reports it, and Project Galacta skips it. The Mod Updater decrypts it."><Lock size={9} aria-hidden="true" />Encrypted</span>}{/* repakxtra: Settings > On each mod hides it */}
                    {!builtin && <LoadoutTag path={mod.path} except={section} />}{/* repakxtra: the loadouts it is in (custom/LoadoutTag.tsx) */}
                    {/* repakxtra: Project Galacta compatible mods (xtra_classify.rs) */}
                    {typeof modDetails?.mod_type === 'string' && /\[[^\]]*Project Galacta[^\]]*\]$/.test(modDetails.mod_type) && (
                        <span className="mod-type-badge pg-badge" title="Project Galacta compatible: pick it per skin in the Galacta Companion App"><i className="tag-logo pg-logo" aria-hidden="true" />Galacta</span>
                    )}
                    {showModType && category && !isCardView && (
                        <span className={`mod-type-badge category-badge ${category.toLowerCase().replace(/\s+/g, '-')}-badge`} title={typeHint}>
                            {category}
                        </span>
                    )}
                </div>
            ) : null}

            <div className="mod-actions-row">
                <span className="mod-size">{formatFileSize(mod.file_size ?? 0)}</span>
                <div className="actions-right">
                    {!builtin && <PriorityControl path={mod.path} priority={mod.priority} disabled={gameRunning}
                        onChange={(p, special) => handleSetPriority(mod.path, p, special)} />}{/* repakxtra: 1 to 7, Unranked, and Special (!) */}
                    <LoadedLock path={mod.path} />{/* repakxtra: the game has it loaded */}
                    <div className="mod-switch-wrapper" onClick={(e) => e.stopPropagation()} >
                        <Switch title={builtinBusy ? builtinStatus : mod.enabled ? 'Turn off' : readiness ?? 'Turn on'}
                            aria-label={builtinBusy ? cleanName : mod.enabled ? `Turn ${cleanName} off` : `Turn ${cleanName} on`}
                            size="sm"
                            color="primary"
                            checked={mod.enabled}
                            isDisabled={builtinBusy /* repakxtra: a busy built-in takes no second switch */}
                            onChange={(_, event) => {
                                event?.stopPropagation()
                                handleToggleMod(mod.path)
                            }}
                            className="mod-switch"
                        />
                    </div>
                    {!builtin && <button
                        className={`hold-delete ${isDeleteHolding ? 'holding' : ''}`}
                        onPointerDown={startDeleteHold} /* repakxtra: pointer events (mouse, pen and touch) in place of mouse + touch */
                        onPointerUp={cancelDeleteHold}
                        onPointerLeave={cancelDeleteHold}
                        onPointerCancel={cancelDeleteHold}
                        onClick={clickDelete}
                        {...holdKeys(holdToDelete, startDeleteHold, cancelDeleteHold)}
                        aria-label={holdToDelete ? `Hold to delete ${cleanName}` : `Delete ${cleanName}`}
                        title={holdToDelete ? "Hold 2s to delete" : "Click to delete"}
                    >
                        <RiDeleteBin2Fill size={18} />
                    </button>}
                </div>
            </div>
        </div>
    )
    // repakxtra: preserve the existing deletion guard, exit animation, and Undo.
    return isCardView || builtin ? card : <SwipeDelete label={cleanName} disabled={Boolean(gameRunning || isRenaming || isLeaving)} animated={animationsEnabled}
        hold={holdToDelete} onDelete={() => handleDeleteMod(mod.path, false)}>{card}</SwipeDelete>
})

/**
 * ModsList Component
 * Renders the grid/list of mods with virtualized rendering for list view
 */
export default function ModsList({
    mods,
    viewMode,
    selectedMod,
    selectedMods,
    onSelect,
    onToggleSelection,
    onToggleMod,
    onDeleteMod,
    onRemoveTag,
    onSetPriority,
    onContextMenu,
    hideSuffix,
    showHeroIcons,
    showHeroBg,
    showModType,
    modDetails,
    characterData,
    onRename,
    onCheckConflicts,
    renamingModPath,
    onClearRenaming,
    gridRef,
    gameRunning,
    onRenameBlocked,
    onDeleteBlocked,
    holdToDelete,
    reflowKey, // repakxtra: search, filter, and folder, so hiding rows never plays the delete motion
    enableAnimations = true,
    emptyState,
    onDropToFolder,
    dragCount,
    sections = null,
    onSelectGroup
}: ModsListProps) {
    const lock = useLock() // repakxtra
    const drag = useModDrag((path, folderId) => onDropToFolder?.(path, folderId), path => (onDropToFolder ? dragCount?.(path) ?? 1 : 0)) // repakxtra
    // Stem key: a toggle renames the file but must not remount the card. An enabled
    // and a disabled copy of one mod share a stem though, and duplicate keys leave
    // ghost cards behind that no refresh removes - the later copy keys on its path.
    const seenStems = new Set<string>()
    const keyOf = (path: string, section = '') => {
        const stem = section + modBase(path) // repakxtra
        if (seenStems.has(stem)) return section + path
        seenStems.add(stem)
        return stem
    }
    // repakxtra: keys over the whole list (a slice must not change them), and the mounted slice (custom/virtualRows.ts).
    // A row being renamed or with a field in use (rename, priority) stays mounted while scrolled away.
    const items = sections?.items
    const keys = items ? items.map(it => (it.head ? `head:${it.section}` : keyOf(it.mod.path, `${it.section}:`))) : mods.map(m => keyOf(m.path))
    const wrapRef = useRef<HTMLDivElement>(null)
    const [editing, setEditing] = useState<string | null>(null)
    const indexOf = (path?: string | null) => (sections ? sections.itemAt(path) : path ? mods.findIndex(m => m.path === path) : -1)
    const win = useRowWindow(wrapRef, items ? items.length : mods.length, viewMode, indexOf(selectedMod?.path), selectedMod?.path ?? '', [indexOf(renamingModPath), indexOf(document.activeElement?.tagName === 'INPUT' ? editing : null)], sections?.heads)
    useListReflow(wrapRef, items ? items.map(it => `${it.section}\n${it.mod?.path ?? ''}`) : mods.map(mod => mod.path), viewMode, enableAnimations, reflowKey,
        items ? items.filter(it => it.head?.open).map(it => it.section).join() : null) // repakxtra
    useShowItem(win.show) // repakxtra
    const row = (mod: ModRecord, key: string, section?: string) => {
        const details = modDetails?.[mod.path]
        return (
            <ModItem
                key={key}
                section={section}
                mod={mod}
                isViewing={selectedMod?.path === mod.path}
                isChecked={selectedMods.has(mod.path)}
                onSelect={onSelect}
                handleToggleModSelection={onToggleSelection}
                handleToggleMod={onToggleMod}
                handleDeleteMod={onDeleteMod}
                handleRemoveTag={onRemoveTag}
                handleSetPriority={onSetPriority}
                onContextMenu={onContextMenu}
                hideSuffix={hideSuffix}
                showHeroIcons={showHeroIcons}
                showHeroBg={showHeroBg}
                showModType={showModType}
                characterName={details?.character_name}
                category={details?.category}
                viewMode={viewMode}
                characterData={characterData}
                onRename={onRename}
                shouldStartRenaming={renamingModPath === mod.path && (!sections || sections.sectionOf(mod.path) === section)}
                onClearRenaming={onClearRenaming}
                gameRunning={gameRunning || isLoaded(mod.path, lock) /* repakxtra: Galacta Mode */}
                onRenameBlocked={onRenameBlocked}
                onDeleteBlocked={onDeleteBlocked}
                holdToDelete={holdToDelete}
                animationsEnabled={enableAnimations}
                modDetails={details}
            />
        )
    }

    return (
        <div className="mods-list-wrapper" ref={wrapRef} {...drag}
            onPointerDownCapture={sections ? e => touchSection(e.target) : undefined} // repakxtra: which row of a mod the user means
            onFocusCapture={e => { if (sections) touchSection(e.target); const t = e.target as HTMLElement; const next = t.tagName === 'INPUT' ? t.closest('.mod-card')?.getAttribute('data-mod-path') ?? null : null; if (next !== editing) setEditing(next) }}>
            <div
                key={viewMode}
                ref={gridRef}
                className={`mod-list-grid view-${viewMode} ${mods.length === 0 ? 'empty' : ''}${selectedMods.size ? ' has-selection' : ''}`}
                style={{ overflowY: 'auto', height: '100%' }}
                // repakxtra: a wheel past the end bounces the list (theme.css lib-end-bounce), so the end reads as the end
                onWheel={e => { const g = e.currentTarget; if (e.deltaY > 0 && g.scrollTop + g.clientHeight >= g.scrollHeight - 1 && document.documentElement.dataset.motion !== 'off') g.classList.add('is-end-bounce') }}
                onAnimationEnd={e => { if (e.target === e.currentTarget) e.currentTarget.classList.remove('is-end-bounce') }}
            >
                {mods.length === 0 ? (
                    emptyState ?? (
                        <div className="empty-state">
                            <p>No mods found in this folder.</p>
                        </div>
                    )
                ) : (<>
                    {win.top > 0 && <div className="mod-list-spacer" aria-hidden="true" style={{ height: win.top }} />}
                    {items ? items.slice(win.start, win.end).map((it, i) => (it.head
                        ? <SectionHead key={keys[win.start + i]} head={it.head} picked={allPicked(sections!.members(it.head.id), selectedMods)} onFold={sections!.fold} onPick={id => onSelectGroup?.(sections!.members(id))} />
                        : row(it.mod, keys[win.start + i], it.section)))
                        : mods.slice(win.start, win.end).map((mod, i) => row(mod, keys[win.start + i]))}
                    {win.bottom > 0 && <div className="mod-list-spacer" aria-hidden="true" style={{ height: win.bottom }} />}
                    {/* repakxtra: only built-in rows and no filter: the library itself is empty */}
                    {!emptyState && mods.every(m => isBuiltin(m.path)) && (
                        <div className="empty-state">
                            <p>No mods installed yet. Drag .pak files or archives here, or use Install.</p>
                        </div>
                    )}
                </>)}
            </div>
        </div>
    )
}
