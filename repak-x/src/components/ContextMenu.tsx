import React, { useState, useEffect, useRef, useLayoutEffect } from 'react'
import { invoke } from '@tauri-apps/api/core'
import { Trash2 } from 'lucide-react' // repakxtra
import './ContextMenu.css'
import { holdKeys } from '../custom/holdKeys' // repakxtra
import { useMenuKeys } from '../custom/menuKeys' // repakxtra
import { openWhy } from '../custom/WhyNotWorking' // repakxtra
import { UpdateNoticeAction } from '../custom/UpdateNoticeAction' // repakxtra

type ModRecord = {
  path: string
  custom_name?: string
  enabled?: boolean
  is_iostore?: boolean
  utoc_path?: string
}

type FolderRecord = {
  id: string
  name: string
  is_root?: boolean
}

type ContextMenuProps = {
  x: number
  y: number
  mod?: ModRecord | null
  folder?: FolderRecord | null
  onClose: () => void
  onAssignTag: (tag: string) => void
  onNewTag: (callback: (tag: string) => void) => void
  onMoveTo: (folderId: string | null) => void
  onMoveFolderTo?: (newParentId: string | null) => void
  /** `moveMods` asks the caller to move the acted-on mods into the new folder */
  onCreateFolder: (options?: { moveFolderId?: string; parentId?: string; moveMods?: boolean }) => void
  folders: FolderRecord[]
  onDelete: () => void
  onToggle: () => void
  onRename: () => void
  onRenameFolder: () => void
  onCheckConflicts?: () => void
  onShowInLibrary?: () => void // repakxtra: a loadout page's row
  loadoutMenu?: (close: () => void) => React.ReactNode // repakxtra: Add to loadout submenu
  onUpdateMod?: () => void
  onSendToVfxUpdater?: (mod: ModRecord) => void
  onUpdateVfx?: () => void // repakxtra: a VFX mod, updated in place (custom/vfx/quick.ts)
  onCheckVfx?: () => void // repakxtra: Check for VFX update (custom/vfx/quick.ts)
  onOpenInKo?: () => void // repakxtra: a KO prompt mod, its colors opened in the KO Editor (custom/ko/openMod.ts)
  onShowInAssetExplorer?: (mod: ModRecord) => void
  onExtractAssets?: (mod: ModRecord) => void
  allTags: string[]
  onDeleteTag?: (tag: string) => void
  gamePath?: string
  holdToDelete?: boolean
  /** How many mods the action affects, when the clicked mod is part of a selection */
  selectionCount?: number
}

const ContextMenu = ({ x, y, mod, folder, onClose, onAssignTag, onNewTag, onMoveTo, onMoveFolderTo, onCreateFolder, folders, onDelete, onToggle, onRename, onRenameFolder, onCheckConflicts, onShowInLibrary, loadoutMenu, onUpdateMod, onSendToVfxUpdater, onUpdateVfx, onCheckVfx, onOpenInKo, onShowInAssetExplorer, onExtractAssets, allTags, onDeleteTag, gamePath, holdToDelete = true, selectionCount = 0 }: ContextMenuProps) => {
  const [isDeleting, setIsDeleting] = useState(false)
  const deleteTimeoutRef = useRef<ReturnType<typeof setTimeout> | null>(null)
  const menuRef = useRef<HTMLDivElement | null>(null)
  const [adjustedPos, setAdjustedPos] = useState({ x, y })

  useEffect(() => {
    const handleClickOutside = () => {
      onClose()
    }
    // repakxtra: Esc closes the menu (and only the menu: the Library's Esc would clear the selection)
    const handleEscape = (e: KeyboardEvent) => { if (e.key === 'Escape') { e.stopPropagation(); onClose() } }
    window.addEventListener('click', handleClickOutside)
    window.addEventListener('keydown', handleEscape, true)
    return () => { window.removeEventListener('click', handleClickOutside); window.removeEventListener('keydown', handleEscape, true) }
  }, [onClose])

  useEffect(() => {
    return () => {
      if (deleteTimeoutRef.current) clearTimeout(deleteTimeoutRef.current)
    }
  }, [])

  // Adjust position to prevent menu from going off-screen.
  //
  // This measures synchronously inside useLayoutEffect, and deliberately does
  // NOT defer to requestAnimationFrame: a setState made from an rAF callback is
  // processed in a later task, so the browser paints the unclamped position
  // first and the menu visibly jumps a frame later. Setting state here instead
  // is flushed before paint, so the menu's first paint is already in place.
  //
  // No need to reset to {x, y} before measuring either -- only the menu's width
  // and height are read, and neither depends on where it is currently placed.
  useLayoutEffect(() => {
    if (!menuRef.current) return

    const menuRect = menuRef.current.getBoundingClientRect()
    const viewportHeight = window.innerHeight
    const viewportWidth = window.innerWidth

    let newY = y
    let newX = x

    // If menu would go below viewport, flip it to open above cursor
    if (y + menuRect.height > viewportHeight - 10) {
      newY = y - menuRect.height
    }

    // If menu would go off right edge, shift it left
    if (x + menuRect.width > viewportWidth - 10) {
      newX = viewportWidth - menuRect.width - 10
    }

    // Ensure menu doesn't go above or to left of viewport
    newY = Math.max(10, newY)
    newX = Math.max(10, newX)

    setAdjustedPos(prev => (prev.x === newX && prev.y === newY ? prev : { x: newX, y: newY }))
  }, [x, y])

  const handleDeleteDown = (e: React.SyntheticEvent) => {
    e.preventDefault()
    e.stopPropagation()
    if (!holdToDelete) return // repakxtra: without hold, Delete acts on click (release, Enter or Space), see deleteProps
    setIsDeleting(true)
    deleteTimeoutRef.current = setTimeout(() => {
      onDelete()
      onClose()
    }, 2000)
  }

  const handleDeleteUp = (e?: React.SyntheticEvent) => {
    e?.preventDefault()
    e?.stopPropagation()
    setIsDeleting(false)
    if (deleteTimeoutRef.current) clearTimeout(deleteTimeoutRef.current)
  }

  // repakxtra: the Delete item's handlers, shared by the folder and mod menus
  const deleteProps = {
    onPointerDown: handleDeleteDown, // pointer events, so a pen holds too
    onPointerUp: handleDeleteUp,
    onPointerLeave: handleDeleteUp,
    onPointerCancel: handleDeleteUp,
    onClick: () => { if (!holdToDelete) { onDelete(); onClose() } },
    ...(holdToDelete ? holdKeys(true, handleDeleteDown, handleDeleteUp) : {}), // without hold, the menu's Enter clicks it
  }

  const handleRenameClick = (e: React.MouseEvent) => {
    e.stopPropagation()
    onRename()
    onClose()
  }

  // Re-position a submenu when it would otherwise clip the viewport. The
  // submenu is normally anchored at `top: -4px; left: 100%`. On enter we
  // measure it and switch to bottom-anchored / right-anchored placement if
  // needed. Runs on every enter so it stays correct when the parent menu
  // is opened in different spots.
  const handleSubmenuEnter = (e: React.MouseEvent<HTMLDivElement>) => placeSubmenu(e.currentTarget)
  const placeSubmenu = (trigger: HTMLElement) => { // repakxtra: also called by the keyboard (custom/menuKeys.ts)
    const submenu = trigger.querySelector<HTMLElement>(':scope > .submenu')
    if (!submenu) return

    // Reset prior overrides so the measurement reflects the default anchor.
    submenu.style.top = ''
    submenu.style.bottom = ''
    submenu.style.left = ''
    submenu.style.right = ''
    submenu.style.maxHeight = ''
    submenu.style.overflowY = ''

    // Measured synchronously for the same reason as the root menu: deferring to
    // rAF lets the browser paint the clipped placement once before we correct
    // it. getBoundingClientRect() forces a style + layout flush, so the reset
    // above and the :hover rule that reveals the submenu are both applied by
    // the time we read, and the overrides below land before the next paint.
    const triggerRect = trigger.getBoundingClientRect()
    const subRect = submenu.getBoundingClientRect()
    const vw = window.innerWidth
    const vh = window.innerHeight
    const margin = 10

    // Vertical: flip up if bottom edge clips
    if (subRect.bottom > vh - margin) {
      const spaceAbove = triggerRect.bottom - margin
      const spaceBelow = vh - triggerRect.top - margin
      if (spaceAbove > spaceBelow) {
        submenu.style.top = 'auto'
        submenu.style.bottom = '-4px'
        if (subRect.height > spaceAbove) {
          submenu.style.maxHeight = `${spaceAbove}px`
          submenu.style.overflowY = 'auto'
        }
      } else {
        // Not enough room above either; cap height and scroll downward.
        submenu.style.maxHeight = `${spaceBelow}px`
        submenu.style.overflowY = 'auto'
      }
    }

    // Horizontal: flip left if right edge clips
    const projectedRight = triggerRect.right + subRect.width
    if (projectedRight > vw - margin) {
      submenu.style.left = 'auto'
      submenu.style.right = '100%'
    }
  }

  const onMenuKeyDown = useMenuKeys(menuRef, onClose, placeSubmenu) // repakxtra

  if (folder && folder.is_root) {
    // The root folder can't be renamed, moved, or deleted, so it only gets
    // the two actions that make sense for it.
    return (
      <div ref={menuRef} className="context-menu" style={{ top: adjustedPos.y, left: adjustedPos.x }} onClick={(e) => e.stopPropagation()} onKeyDown={onMenuKeyDown}>
        <div className="context-menu-header">{folder.name}</div>
        <div className="context-menu-item" onClick={async () => {
          try {
            // Root's id is its own folder name, which gamePath already ends with -
            // so gamePath itself is the root's path.
            await invoke('open_in_explorer', { path: gamePath || folder.id });
          } catch (e) {
            console.error('Failed to open folder in explorer:', e);
          }
          onClose();
        }}>
          Open in Explorer
        </div>
        <div className="context-menu-item" onClick={async () => {
          onClose();
          try {
            await invoke('copy_to_clipboard', { text: gamePath || folder.id });
          } catch (e) {
            console.error('Failed to copy folder path:', e);
          }
        }}>
          Copy Path
        </div>
      </div>
    )
  }

  if (folder) {
    // Compute the candidate destination parents:
    //   - the folder itself
    //   - any descendants (id starts with "<folder.id>/")
    //   - the folder's current parent (would be a no-op move)
    // are excluded.
    const rootFolder = folders.find(f => f.is_root)
    const currentParentId: string | null = folder.id.includes('/')
      ? folder.id.substring(0, folder.id.lastIndexOf('/'))
      : null
    const moveCandidates = folders.filter(f => {
      if (f.is_root) return false
      if (f.id === folder.id) return false
      if (f.id.startsWith(`${folder.id}/`)) return false
      if (f.id === currentParentId) return false
      return true
    })
    const canMoveToRoot = currentParentId !== null

    return (
      <div ref={menuRef} className="context-menu" style={{ top: adjustedPos.y, left: adjustedPos.x }} onClick={(e) => e.stopPropagation()} onKeyDown={onMenuKeyDown}>
        <div className="context-menu-header">{folder.name}</div>
        <div className="context-menu-item" onClick={async () => {
          try {
            // Construct full folder path from gamePath + folder.id
            const separator = gamePath?.includes('\\') ? '\\' : '/';
            const fullPath = gamePath && folder.id ? `${gamePath}${separator}${folder.id}` : folder.id;
            await invoke('open_in_explorer', { path: fullPath });
          } catch (e) {
            console.error('Failed to open folder in explorer:', e);
          }
          onClose();
        }}>
          Open in Explorer
        </div>
        <div className="context-menu-item" onClick={async () => {
          onClose();
          try {
            // Construct full folder path from gamePath + folder.id
            const separator = gamePath?.includes('\\') ? '\\' : '/';
            const fullPath = gamePath && folder.id ? `${gamePath}${separator}${folder.id}` : folder.id;
            await invoke('copy_to_clipboard', { text: fullPath });
          } catch (e) {
            console.error('Failed to copy folder path:', e);
          }
        }}>
          Copy Path
        </div>
        <div className="context-menu-separator" />
        <div className="context-menu-item" onClick={() => { onCreateFolder({ parentId: folder.id }); onClose(); }}>
          + New folder
        </div>

        {onMoveFolderTo && (
          <div className="context-menu-item submenu-trigger" onMouseEnter={handleSubmenuEnter}>
            Move to
            <div className="submenu">
              {canMoveToRoot && (
                <div className="context-menu-item" onClick={() => { onMoveFolderTo(null); onClose(); }}>
                  Root ({rootFolder?.name || '~mods'})
                </div>
              )}
              <div className="context-menu-item" onClick={() => { onCreateFolder({ moveFolderId: folder.id }); onClose(); }}>
                + New folder
              </div>
              {moveCandidates.length > 0 && (
                <>
                  <div className="context-menu-separator" />
                  <div className="scrollable-menu-list" style={{ maxHeight: '300px', overflowY: 'auto', paddingRight: '4px' }}>
                    {moveCandidates.map(f => (
                      <div key={f.id} className="context-menu-item" onClick={() => { onMoveFolderTo(f.id); onClose(); }}>
                        {f.id}
                      </div>
                    ))}
                  </div>
                </>
              )}
              {moveCandidates.length === 0 && !canMoveToRoot && (
                <div className="context-menu-item" style={{ opacity: 0.5, cursor: 'default' }}>
                  No valid destinations
                </div>
              )}
            </div>
          </div>
        )}

        <div className="context-menu-item" onClick={(e) => {
          e.stopPropagation();
          onRenameFolder();
          onClose();
        }}>
          Rename Folder
        </div>
        <div className="context-menu-separator" />
        <div
          className={`context-menu-item danger ${isDeleting ? 'holding' : ''}`}
          {...deleteProps}
        >
          <div className="danger-bg" />
          <span style={{ position: 'relative', zIndex: 2 }}>{!holdToDelete ? 'Delete Folder' : isDeleting ? 'Hold to delete…' : 'Delete Folder (Hold 2s)'}</span><Trash2 size={14} className="context-menu-trash" aria-hidden="true" />{/* repakxtra */}
        </div>
      </div>
    )
  }

  if (!mod) return null

  return (
    <div ref={menuRef} className="context-menu" style={{ top: adjustedPos.y, left: adjustedPos.x }} onClick={(e) => e.stopPropagation()} onKeyDown={onMenuKeyDown}>
      <div className="context-menu-header">{mod.custom_name || mod.path.split(/[/\\]/).pop()}</div>

      {/* repakxtra: about seven rows in four groups (Hick's law, Miller's law, Chunking). The everyday actions open the
          menu and Delete closes it, apart from the rest (Serial Position Effect). Everything else keeps its place under
          one word, Troubleshoot or More (Tesler's law: the system carries the complexity, not the top level). */}
      <div className="context-menu-item" onClick={() => { onToggle(); onClose(); }}>
        {mod.enabled ? 'Turn off' : 'Turn on'}{/* repakxtra: On/Off, as on the switches */}
      </div>
      <div className="context-menu-item" onClick={handleRenameClick}>
        Rename
      </div>
      {onShowInLibrary && <div className="context-menu-item" onClick={() => { onShowInLibrary(); onClose(); }}>Show in Library</div>}{/* repakxtra */}
      {onUpdateVfx && <div className="context-menu-item" onClick={() => { onUpdateVfx(); onClose(); }}>Update mod</div>}{/* repakxtra */}
      {onOpenInKo && <div className="context-menu-item" onClick={() => { onOpenInKo(); onClose(); }}>Open in KO Editor</div>}{/* repakxtra */}
      <div className="context-menu-separator" />
      {/* repakxtra: the three "put it somewhere" submenus side by side (Law of Proximity, Law of Similarity), loadouts first */}
      {loadoutMenu && (
        <div className="context-menu-item submenu-trigger" onMouseEnter={handleSubmenuEnter}>
          {selectionCount > 1 ? `Add ${selectionCount} mods to loadout` : 'Add to loadout'}
          <div className="submenu">{loadoutMenu(onClose)}</div>
        </div>
      )}
      <div className="context-menu-item submenu-trigger" onMouseEnter={handleSubmenuEnter}>
        {selectionCount > 1 ? `Move ${selectionCount} mods to` : 'Move to'}
        {/* Same order as the folder submenu above: root first, then New Folder,
            then the list. It used to trail the root entry after the list. */}
        <div className="submenu">
          <div className="context-menu-item" onClick={() => { onMoveTo(null); onClose(); }}>
            Root ({folders.find(f => f.is_root)?.name || '~mods'})
          </div>
          {/* Inside "Move to...", creating a folder must also perform the move */}
          <div className="context-menu-item" onClick={() => { onCreateFolder({ moveMods: true }); onClose(); }}>
            + New folder
          </div>
          {folders.some(f => !f.is_root) && <div className="context-menu-separator" />}{/* repakxtra: no line under an empty list */}
          <div className="scrollable-menu-list" style={{ maxHeight: '300px', overflowY: 'auto', paddingRight: '4px' }}>
            {folders.filter(f => !f.is_root).map(f => (
              <div key={f.id} className="context-menu-item" onClick={() => { onMoveTo(f.id); onClose(); }}>
                {f.name}
              </div>
            ))}
          </div>
        </div>
      </div>
      <div className="context-menu-item submenu-trigger tag-submenu" onMouseEnter={handleSubmenuEnter}>{/* repakxtra: class, hidden with Hide tag features */}
        Assign tag
        <div className="submenu">
          <div className="context-menu-item" onClick={() => {
            onNewTag((tag) => {
              if (tag) onAssignTag(tag);
            });
            onClose();
          }}>
            + New tag
          </div>
          {allTags && allTags.length > 0 && <div className="context-menu-separator" />}
          {allTags && allTags.map(tag => (
            <div key={tag} className="context-menu-item" onClick={() => { onAssignTag(tag); onClose(); }}>
              <span className="context-menu-item-label">{tag}</span>
              {onDeleteTag && (
                <button
                  className="context-menu-item-delete"
                  onClick={(e) => {
                    e.stopPropagation()
                    onDeleteTag(tag)
                    onClose()
                  }}
                  title={`Delete "${tag}" tag`}
                  aria-label={`Delete "${tag}" tag`}
                >
                  ×
                </button>
              )}
            </div>
          ))}
        </div>
      </div>
      <div className="context-menu-separator" />
      {/* repakxtra: "what is wrong with it" in one place (Law of Common Region), named by the question the player has */}
      <div className="context-menu-item submenu-trigger" onMouseEnter={handleSubmenuEnter}>
        Troubleshoot
        <div className="submenu">
          {/* repakxtra: the player's question first (Serial Position Effect), then the two Check items as a pair (Law of Similarity) */}
          {selectionCount <= 1 && <div className="context-menu-item" onClick={() => { openWhy(mod.path, mod.custom_name); onClose(); }}>Why isn't it working?</div>}
          <div className="context-menu-item" onClick={() => { if (onCheckConflicts) onCheckConflicts(); onClose(); }}>
            Check conflicts
          </div>
          {onCheckVfx && <div className="context-menu-item" onClick={() => { onCheckVfx(); onClose(); }}>Check for update</div>}
        </div>
      </div>
      {/* repakxtra: this mod's notices dismissed, or shown again (custom/UpdateNoticeAction.tsx) */}
      {selectionCount <= 1 && <UpdateNoticeAction key={mod.path} path={mod.path} variant="menu" onDone={onClose} />}
      {/* repakxtra: the file actions under the word every other app uses (Jakob's law), the mod makers' tools as its last
          group so players skip them as a block (Pareto principle), never a third level (no cascade to steer through) */}
      <div className="context-menu-item submenu-trigger" onMouseEnter={handleSubmenuEnter}>
        More
        <div className="submenu">
          <div className="context-menu-item" onClick={async () => {
            try {
              await invoke('open_in_explorer', { path: mod.path });
            } catch (e) {
              console.error('Failed to open in explorer:', e);
            }
            onClose();
          }}>
            Open in Explorer
          </div>
          <div className="context-menu-item" onClick={async () => {
            try {
              await invoke('copy_to_clipboard', { text: mod.path });
            } catch (e) {
              console.error('Failed to copy path:', e);
            }
            onClose();
          }}>
            Copy Path
          </div>
          <div className="context-menu-separator" />
          <div className="context-menu-item" onClick={() => { if (onUpdateMod) onUpdateMod(); onClose(); }}>
            Replace file
          </div>
          <div className="context-menu-separator" />
          {onSendToVfxUpdater && ( // repakxtra: never on a screen shake or FOV slider mod (App.tsx, quick.ts canSendToUpdater)
            <div className="context-menu-item" onClick={() => { onSendToVfxUpdater(mod); onClose(); }}>
              Send to Mod Updater
            </div>
          )}
          {onShowInAssetExplorer && (
            <div className="context-menu-item" onClick={() => { onShowInAssetExplorer(mod); onClose(); }}>
              {selectionCount > 1 ? `Show ${selectionCount} mods in Asset Explorer` : 'Show in Asset Explorer'}
            </div>
          )}
          <div className="context-menu-item" onClick={() => {
            if (onExtractAssets) onExtractAssets(mod);
            onClose();
          }}>
            Extract Assets
          </div>
        </div>
      </div>
      <div className="context-menu-separator" />
      <div
        className={`context-menu-item danger ${isDeleting ? 'holding' : ''}`}
        {...deleteProps}
      >
        <div className="danger-bg" />
        <span style={{ position: 'relative', zIndex: 2 }}>{!holdToDelete ? 'Delete' : isDeleting ? 'Hold to delete…' : 'Delete (Hold 2s)'}</span><Trash2 size={14} className="context-menu-trash" aria-hidden="true" />{/* repakxtra */}
      </div>
    </div>
  )
}

export default ContextMenu
