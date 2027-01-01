// repakxtra: a KO prompt mod from the editor's colors, built from the installed game's widget each time, never a stored older one
import { invoke } from '@tauri-apps/api/core'
import { readJsonFile, writeJsonText } from '../vfx/jsonFile'
import { type Asset, type Role, applyRole, linearOf } from './model'

export type KoStep = 'Writing the colors' | 'Rebuilding the widget' | 'Checking it' | 'Packing the mod'
export type KoBuild = { usmapPath: string; widgetJson: string; widgetRel: string; roles: Role[]; colors: Map<string, string>; name: string; step: (s: KoStep) => void }
export const readAsset = (path: string): Promise<Asset> => readJsonFile<Asset>(path)

/** The mod's file name from its name: letters, numbers, spaces as underscores. */
export const koStem = (name: string) => name.trim().replace(/[^A-Za-z0-9 _-]/g, '').split(/\s+/).join('_') || 'KO_prompt'

export async function buildKo(o: KoBuild): Promise<string> {
  o.step('Writing the colors')
  const stage = await invoke<string>('xtra_ko_stage')
  const asset = await readAsset(o.widgetJson)
  const stem = koStem(o.name)
  const paints = o.roles.flatMap(r => {
    const hex = o.colors.get(r.id)
    return hex ? r.sites.map(s => ({ export: s.exportIndex, object: asset.Exports[s.exportIndex]?.ObjectName ?? '', path: s.path, rgb: linearOf(hex) })) : []
  })
  if (!paints.length) throw new Error('No color was changed, so there is nothing to install.')
  // written straight into a copy of the game's widget and read back. Null: the steps below do it
  const direct = await invoke<string | null>('xtra_ko_export', { usmapPath: o.usmapPath, widget: o.widgetRel, paints, base: `${stage}/pack/${stem}` })
  if (direct) return direct
  // the editor may have opened the short JSON our own reader gives, and a widget can only be rebuilt from UAssetTool's
  const whole = await readAsset((await invoke<{ widgetJson: string }>('xtra_ko_load', { usmapPath: o.usmapPath, widget: o.widgetRel, whole: true })).widgetJson)
  let changed = 0
  for (const r of o.roles) {
    const hex = o.colors.get(r.id)
    if (hex) changed += applyRole(whole, r, linearOf(hex))
  }
  if (!changed) throw new Error('No color was changed, so there is nothing to install.')
  await writeJsonText(`${stage}/json/${o.widgetRel}.json`, JSON.stringify(whole))

  o.step('Rebuilding the widget')
  const built = await invoke<string[]>('vfx_convert_json_to_uassets', { usmapPath: o.usmapPath, inputDir: `${stage}/json`, outputDir: `${stage}/out` })
  if (!built.length) throw new Error('The widget could not be rebuilt. Check the game mappings in the Mod Updater, then try again.')

  // a widget that does not read back whole with today's USMAP would crash the game: it never goes in
  o.step('Checking it')
  const unread = await invoke<string[]>('xtra_vfx_verify', { usmapPath: o.usmapPath, dir: `${stage}/out`, rels: [o.widgetRel], jsonDir: `${stage}/json`, stageDir: stage })
  if (unread.length) throw new Error('The rebuilt widget does not read back with the game mappings, so it was not installed.')

  o.step('Packing the mod')
  const utoc = await invoke<string>('vfx_pack_to_iostore', { usmapPath: o.usmapPath, inputDir: `${stage}/out`, outputBase: `${stage}/pack/${stem}`, allowedAssets: [`${o.widgetRel}.uasset`] })

  return utoc.replace(/\.utoc$/i, '.pak')
}
