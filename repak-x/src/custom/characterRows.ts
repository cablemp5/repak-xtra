import { invoke } from '@tauri-apps/api/core'

export type CharacterRow = { id: string; name: string }
let asked: Promise<CharacterRow[]> | null = null
/** The live character list, asked for once per window. `fresh`: again, since it was just updated. */
export function characterRows(fresh = false) {
  if (asked && !fresh) return asked
  const now = asked = invoke<CharacterRow[]>('get_character_data')
  now.catch(() => { if (asked === now) asked = null }) // tried again by the next one to ask
  return now
}
