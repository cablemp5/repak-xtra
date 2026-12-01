// repakxtra: delete_mod moves files to a trash folder (src/xtra_trash.rs), one folder per deletion named by
// its trash id; this toast puts exactly those deletions back.
import { invoke } from '@tauri-apps/api/core'
import type { useAlert } from '../components/AlertHandler'
import { isModLoader, nameKey as displayName } from './loadoutStore'
import { gameClosed, runOp } from './opDialogs'
import { RECENTLY_DELETED, showInLibrary } from './showInLibrary'

export type TrashedMod = { id: string; path: string }

/** Restored, with the way to the mods in the Library (no paths: no button. Keep both gave them names only the backend knows). */
export function restored(alert: ReturnType<typeof useAlert>, what: string, from: string[]) {
  const paths = from.filter(p => !isModLoader(p)) // the Library never lists a loader
  const id = alert.success('Restored', what, paths.length
    ? { action: { label: paths.length === 1 ? 'Show it' : 'Show them', onClick: () => { alert.dismissAlert(id); showInLibrary(paths) } } } : undefined)
}

/** `blocked` is read on click, so a game start (or bypass change) after the delete still counts. `label` names what was
 *  deleted when it is not mods by path (a folder: its files' deletions, path unused). `stayed` says what did not go. */
export function offerUndoDelete(alert: ReturnType<typeof useAlert>, entries: TrashedMod[], reload: () => Promise<unknown>, blocked: () => boolean, label?: string, stayed?: string | null) {
  if (entries.length === 0) return
  const what = label ?? (entries.length === 1 ? displayName(entries[0].path) : `${entries.length} mods`)
  const id = alert.info(`Deleted ${what}`, `${stayed ? `${stayed}. The rest is kept` : 'Kept'} for 7 days in`, {
    link: RECENTLY_DELETED,
    duration: 10000,
    action: {
      label: 'Undo',
      onClick: async () => {
        if (blocked() && !(await gameClosed('put it back'))) return // the shared dialog waits for the game to close
        alert.dismissAlert(id)
        try {
          // a mod of that name installed since: Keep both or Replace (the shared dialog, xtra_trash.rs restore_from)
          let answer: string | undefined
          if (await runOp('put it back', mode => { answer = mode; return invoke('restore_trashed_mods', { ids: entries.map(e => e.id), mode }) })) restored(alert, what, answer === 'keep_both' ? [] : entries.map(e => e.path).filter(Boolean))
        } catch (e) {
          alert.error('Undo incomplete', String(e))
        }
        await reload()
      },
    },
  })
}
