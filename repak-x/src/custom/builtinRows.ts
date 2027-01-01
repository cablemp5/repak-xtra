// repakxtra: the built-in mods as Library rows: never selected, renamed, deleted, given a priority or put in loadouts
import { useEffect, useMemo } from 'react'
import { inSettings } from './builtinHome'
import { builtinAbout, loadBuiltins, useBuiltins } from './BuiltinMods'

/** one of this app's built-ins by path; another app's built-ins in that folder are ordinary Library mods */
export const isBuiltin = (path: string) => {
  const id = /[\\/]\.repakxtra-builtin[\\/]repakxtra-(.+?)_\d+_P\.[^.\\/]+$/i.exec(path)?.[1]
  return Boolean(id && builtinAbout(id))
}

/** The Library's rows for the built-ins, shaped like mod records. None for one switched in Settings. */
export function useBuiltinRows() {
  const { list } = useBuiltins()
  useEffect(() => { if (!list.length) void loadBuiltins() }, [list.length])
  return useMemo(() => list.filter(b => !inSettings(b.id)).map(b => ({
    path: b.path, custom_name: builtinAbout(b.id)?.name ?? b.id, enabled: b.on, file_size: b.size, priority: 0, builtin: b.id,
  })), [list])
}

if (import.meta.env.DEV) {
  console.assert(isBuiltin('C:/G/Paks/~mods/.repakxtra-builtin/repakxtra-skip-intro-movies_9999999_P.pak') && !isBuiltin('C:/G/Paks/~mods/a.pak')
    && !isBuiltin('C:/G/Paks/~mods/.repakxtra-builtin/repakxtra-some-thing_9999999_P.pak'), "built-in paths, another app's are ordinary mods")
}
