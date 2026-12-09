import { useState, useEffect, useMemo, useRef } from 'react'
import { useHoverTextReveal } from '../hooks/useHoverTextReveal'
import { invoke } from '@tauri-apps/api/core'
import HoverTip from '../custom/HoverTip' // repakxtra: in place of MUI's Tooltip
import { ArrowLeftRight, ListTree, Tag } from 'lucide-react' // repakxtra: one icon set
import FileTree from './FileTree'
import { formatFileSize } from '../utils/format'
import { detectHeroesWithData } from '../utils/heroes'
import { FALLBACK_HERO_ID, resolveHeroImage, useHeroImages } from '../utils/heroImages'
import './ModDetailsPanel.css'
import { ModPreview } from '../custom/previews' // repakxtra
import { MergedPackNote } from '../custom/MergeSounds' // repakxtra
import { ModName } from '../custom/modName' // repakxtra
import { NexusSourceLine } from '../custom/nexusSource' // repakxtra
import { heroLabel } from '../custom/silhouettes' // repakxtra
import { TypeHint, useTypeHint } from '../custom/typeHints' // repakxtra
import { WhyButton } from '../custom/WhyNotWorking' // repakxtra
import { UpdateNoticeAction } from '../custom/UpdateNoticeAction' // repakxtra
import { ModLinks } from '../custom/ModLinks' // repakxtra
import { modBase } from '../custom/loadoutIdentity' // repakxtra

type CharacterDataEntry = {
  name: string
  id: string
}

type ModRecord = {
  path: string
  custom_name?: string
  folder_id?: string | null
  custom_tags?: string[]
}

type ModDetailsData = {
  mod_path?: string
  files?: string[]
  file_count?: number
  total_size?: number
  mod_type?: string
  category?: string
  character_name?: string
  additional_categories?: string[]
  has_blueprint?: boolean
  is_iostore?: boolean
  is_encrypted?: boolean
  is_hybrid?: boolean
  files_partial?: boolean // repakxtra: `files` is only what the Library reads
  [key: string]: any
}

type ModDetailsPanelProps = {
  mod: ModRecord | null
  initialDetails?: ModDetailsData | null
  onClose?: () => void
  characterData?: CharacterDataEntry[]
  onUpdateMod?: () => void
  onShowInAssetExplorer?: () => void
  onNarrow?: (to: { folder?: string; hero?: string; tag?: string }) => void // repakxtra: the Library shows only that folder, hero, or tag
}

export default function ModDetailsPanel({ mod, initialDetails, onClose, characterData = [], onUpdateMod, onShowInAssetExplorer, onNarrow }: ModDetailsPanelProps) {
  // Repaint when the synced hero portraits finish loading.
  useHeroImages()
  const [details, setDetails] = useState<ModDetailsData | null>(initialDetails || null)
  const typeHint = useTypeHint(details?.category) // repakxtra: type badge tooltip
  const [loading, setLoading] = useState(!initialDetails)
  const [error, setError] = useState<string | null>(null)
  // repakxtra: the mod whose whole file list is showing (its name without the on/off extension, which a toggle changes)
  const fullFor = useRef<string | null>(null)
  const sameMod = modBase

  useEffect(() => {
    let cancelled = false

    const loadDetails = async () => {
      if (!mod) return

      setError(null)

      // Check if we already have details for this mod
      const preloaded = initialDetails && (initialDetails.mod_path === mod.path || !initialDetails.mod_path)
      if (preloaded) {
        // a reload (a toggle, a rename) hands over the Library's partial copy: the whole list on show stays until the new one lands
        if (!initialDetails.files_partial || fullFor.current !== sameMod(mod.path)) setDetails(initialDetails)
        setLoading(false)
        // repakxtra: the Library holds only part of the file list (xtra_library_files.rs): the whole one is fetched below,
        // without the loading state, while the rest shows
        if (!initialDetails.files_partial) return
      }

      // Need to fetch details
      try {
        if (!preloaded) setLoading(true)
        setError(null)
        console.log('Loading details for:', mod.path)
        const modDetails = await invoke<ModDetailsData>('get_mod_details', {
          modPath: mod.path,
          fullFiles: true // repakxtra
        })

        // Check if this request is still relevant
        if (cancelled) {
          console.log('Request cancelled, ignoring result for:', mod.path)
          return
        }

        console.log('Received details:', modDetails)
        setDetails(modDetails)
        fullFor.current = modDetails.files_partial ? null : sameMod(mod.path) // repakxtra
      } catch (err) {
        if (cancelled) return
        console.error('Failed to load mod details:', err)
        setError(err instanceof Error ? err.message : String(err))
      } finally {
        if (!cancelled) {
          setLoading(false)
        }
      }
    }

    loadDetails()

    // Cleanup: cancel pending request when mod changes
    return () => {
      cancelled = true
    }
  }, [mod, initialDetails])

  const heroesList = useMemo(() => {
    if (details && details.files && characterData.length > 0) {
      return detectHeroesWithData(details.files, characterData)
    }
    return []
  }, [details, characterData])

  const additionalBadges = useMemo(() => {
    if (!details) return []

    const badges = new Set<string>()

    // 1. Use explicit field if available
    if (details.additional_categories && Array.isArray(details.additional_categories)) {
      details.additional_categories.forEach((c: string) => badges.add(c))
    }

    // 2. Fallback: Parse from mod_type string
    // Format: "Name - Category [Add1, Add2]"
    if (details.mod_type) {
      const match = details.mod_type.match(/\[(.*?)\]/)
      if (match && match[1]) {
        match[1].split(',').forEach((s: string) => badges.add(s.trim()))
      }
    }

    // 3. Explicit check from backend flag (fixing issue where it might be missing from string)
    if (details.has_blueprint && details.category !== 'Blueprint') {
      badges.add('Blueprint')
    }

    return Array.from(badges)
  }, [details])

  const titleReveal = useHoverTextReveal<HTMLHeadingElement, HTMLSpanElement>()

  // Reset if the selected mod changes while the timer/animation is active
  useEffect(() => {
    titleReveal.reset()
  }, [mod?.path])

  if (!mod) return null

  const rawName = mod.custom_name || mod.path.split(/[/\\]/).pop() || mod.path
  const nameWithoutExt = modBase(rawName) // repakxtra
  const suffixMatch = nameWithoutExt.match(/(_\d+_P)$/i)
  const cleanName = suffixMatch ? nameWithoutExt.slice(0, -suffixMatch[0].length) : nameWithoutExt

  return (
    <div className="details-panel">
      <div className="details-header">
        <h2
          className={`mod-title ${titleReveal.revealStyle ? 'is-scrolling' : ''}`}
          ref={titleReveal.containerRef}
          style={titleReveal.revealStyle}
          onMouseEnter={titleReveal.onMouseEnter}
          onMouseLeave={titleReveal.onMouseLeave}
        >
          <span className="mod-title-text" ref={titleReveal.innerRef} title={cleanName}>
            <ModName name={cleanName} />{/* repakxtra: slug, tags and version, like the list */}
          </span>
        </h2>
        {onUpdateMod && (
          <button
            className="header-action-btn"
            onClick={onUpdateMod}
            title="Replace this mod's file with another .pak"
            style={{ marginLeft: 'auto', flexShrink: 0 }}
          >
            <ArrowLeftRight size="1em" /> Replace file…
          </button>
        )}
      </div>

      <div className="details-body">
        <ModPreview path={mod.path} categories={[details?.category, ...(details?.additional_categories ?? [])]} />
        <MergedPackNote path={mod.path} />{/* repakxtra: a merged sound pack, with Change picks */}
        {loading ? (
          <div className="loading-state">Loading mod details...</div>
        ) : error ? (
          <div className="error-state">
            <h3>Could not load details</h3>
            <p>{error}</p>
            <p className="error-path">Mod path: {mod.path}</p>
          </div>
        ) : details ? (
          <>
            <div className="detail-section">
              <h3>Type & Character</h3>
              <div className="badges-container">
                {details.character_name && (
                  <button type="button" className="character-badge ml-badge" title={`Show only ${heroLabel(details.character_name)} mods`} onClick={() => onNarrow?.({ hero: details.character_name })}>{/* repakxtra: a link */}
                    {getHeroImage(details.character_name, characterData, details.character_id) && (
                      <img src={getHeroImage(details.character_name, characterData, details.character_id)} alt="" />
                    )}
                    {heroLabel(details.character_name)}{/* repakxtra: no bracketed game name */}
                  </button>
                )}
                {details.mod_type?.startsWith('Multiple Heroes') && (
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
                    <div className="character-badge multi-hero">
                      {details.mod_type?.split(' - ')[0] || 'Multiple Heroes'}
                    </div>
                  </HoverTip>
                )}
                <div className={`category-badge ${details.category ? details.category.toLowerCase().replace(/\s+/g, '-') + '-badge' : ''}`} title={typeHint ?? 'Mod Type'}>
                  {details.category || 'Unknown'}
                </div>
                {/* Render additional categories (Blueprint, Text) */}
                {additionalBadges.map(cat => (
                  <div
                    key={cat}
                    className={`additional-badge ${cat.toLowerCase().replace(/\s+/g, '-')}-badge`}
                    title={`Contains ${cat}`}
                  >
                    {cat}
                  </div>
                ))}
              </div>
              <TypeHint category={details.category} />{/* repakxtra */}
            </div>

            <div className="detail-section">
              <h3>Information</h3>
              <div className="badges-group" style={{ display: 'flex', gap: '8px', marginBottom: '12px', flexWrap: 'wrap' }}>
                {(details.is_iostore || details.is_hybrid || details.is_encrypted) && (
                  <div style={{ display: 'flex', gap: '0' }}>
                    {details.is_iostore && (
                      <div className="iostore-badge" style={{ borderTopRightRadius: details.is_hybrid || details.is_encrypted ? '0' : '4px', borderBottomRightRadius: details.is_hybrid || details.is_encrypted ? '0' : '4px' }}>IoStore bundle</div>
                    )}
                    {details.is_hybrid && (
                      <div className="hybrid-badge" style={{
                        display: 'inline-flex',
                        alignItems: 'center',
                        justifyContent: 'center',
                        padding: '0.4rem 0.75rem',
                        borderTopLeftRadius: details.is_iostore ? '0' : '4px',
                        borderBottomLeftRadius: details.is_iostore ? '0' : '4px',
                        borderTopRightRadius: details.is_encrypted ? '0' : '4px',
                        borderBottomRightRadius: details.is_encrypted ? '0' : '4px',
                        fontWeight: 600,
                        fontSize: '0.85rem',
                        background: 'rgba(76, 175, 80, 0.15)',
                        color: '#4CAF50',
                        border: '1px solid rgba(76, 175, 80, 0.35)',
                        borderLeft: details.is_iostore ? 'none' : '1px solid rgba(76, 175, 80, 0.35)'
                      }} title="Contains both IoStore assets and Legacy PAK raw assets">Hybrid</div>
                    )}
                    {details.is_encrypted && (
                      <div className="encrypted-badge" style={{
                        display: 'inline-flex',
                        alignItems: 'center',
                        justifyContent: 'center',
                        padding: '0.4rem 0.75rem',
                        borderTopLeftRadius: details.is_iostore || details.is_hybrid ? '0' : '4px',
                        borderBottomLeftRadius: details.is_iostore || details.is_hybrid ? '0' : '4px',
                        borderTopRightRadius: '4px',
                        borderBottomRightRadius: '4px',
                        fontWeight: 600,
                        fontSize: '0.85rem',
                        background: 'rgba(59, 130, 246, 0.15)',
                        color: '#60a5fa',
                        border: '1px solid rgba(59, 130, 246, 0.35)',
                        borderLeft: details.is_iostore || details.is_hybrid ? 'none' : '1px solid rgba(59, 130, 246, 0.35)'
                      }} title="Encrypted. The game's Season 11 check reports it, and Project Galacta skips it. The Mod Updater decrypts it.">Encrypted</div>
                    )}
                  </div>
                )}
                {/* No UAssets badge - show if mod has no .uasset files (but not for IoStore bundles) */}
                {!details.is_iostore && (details.file_count ?? details.files?.length ?? 0) > 0 && !details.files?.some(f => f.toLowerCase().endsWith('.uasset')) && ( /* repakxtra: file_count, the Library's partial list keeps any .uasset */
                  <div className="no-uassets-badge" title="This mod contains no UAsset files" style={{ padding: '0.4rem 0.75rem', display: 'inline-block' }}>Raw Assets</div>
                )}
              </div>
              <div className="detail-item">
                <span className="detail-label">Assets Count:</span>
                <span className="detail-value">{details.file_count?.toLocaleString() /* repakxtra */}</span>
              </div>
              <div className="detail-item">
                <span className="detail-label">Size:</span>
                <span className="detail-value">{formatFileSize(details.total_size ?? 0)}</span>
              </div>
              {mod.folder_id && (
                <div className="detail-item ml-row">
                  <span className="detail-label">Folder:</span>
                  <span className="detail-value"><button type="button" className="su-link ml-name" title="Show this folder in the Library" onClick={() => onNarrow?.({ folder: mod.folder_id! })}>{mod.folder_id}</button></span>{/* repakxtra: a link */}
                </div>
              )}
              <ModLinks path={mod.path} />{/* repakxtra: its loadouts and conflicts */}
              <NexusSourceLine path={mod.path} />{/* repakxtra: Nexus source */}
              <WhyButton path={mod.path} name={cleanName} />{/* repakxtra */}
              <UpdateNoticeAction key={mod.path} path={mod.path} variant="panel" />{/* repakxtra: dismiss this mod's notices, or show them again */}
            </div>

            {mod.custom_tags && mod.custom_tags.length > 0 && (
              <div className="detail-section">
                <h3>Tags</h3>
                <div className="tags-list">
                  {mod.custom_tags.map((tag, idx) => (
                    <button key={idx} type="button" className="tag ml-badge" title={`Show only mods tagged ${tag}`} onClick={() => onNarrow?.({ tag })}>{/* repakxtra: a link */}
                      <Tag size="1em" />
                      {tag}
                    </button>
                  ))}
                </div>
              </div>
            )}

            <div className="detail-section">
              <div className="detail-section-header">
                <h3>File Contents ({(details.file_count ?? 0).toLocaleString()} {details.file_count === 1 ? 'file' : 'files'})</h3>{/* repakxtra: 1,284 files, 1 file */}
                <div style={{ display: 'flex', gap: '8px', alignItems: 'center' }}>
                  <button
                    className="copy-paths-btn"
                    disabled={details.files_partial /* repakxtra: until the whole list is here */}
                    onClick={(e) => {
                      const allPaths = (details.files || [])
                        .map(p => p.replace(/^\/Game\//i, ''))
                        .join('\n')
                      navigator.clipboard.writeText(allPaths).then(() => {
                        // Show feedback
                        const btn = e.currentTarget
                        const original = btn.textContent
                        btn.textContent = 'Copied'
                        setTimeout(() => { btn.textContent = original }, 1500)
                      })
                    }}
                    title="Copy all file paths to clipboard"
                  >
                    Copy Paths
                  </button>
                  {onShowInAssetExplorer && (
                    <button
                      className="copy-paths-btn icon-only"
                      onClick={onShowInAssetExplorer}
                      title="Show in Asset Explorer"
                    >
                      <ListTree size="1em" />
                    </button>
                  )}
                </div>
              </div>
              <div className="file-list-container" style={{ border: '1px solid var(--panel-border)', borderRadius: '4px', background: 'var(--bg-darker)' }}>
                {details.files_partial ? null : <FileTree files={details.files} />}{/* repakxtra: until the whole list is here */}
              </div>
            </div>
          </>
        ) : null}
      </div>
    </div>
  )
}

// Portraits come from the synced cache (see utils/heroImages), falling back to
// the 9999 placeholder for unknown/multiple heroes, same as the mods list.
function getHeroImage(heroName?: string | null, characterData: CharacterDataEntry[] = [], characterId?: string | null): string | undefined {
  return resolveHeroImage(heroName, characterData, characterId, FALLBACK_HERO_ID)
}
