// repakxtra: the Mod Updater changes mod files only through its own commands, which ask its one door (xtra_never_touch.rs
// guarded). A generic mod command (rename, switch, delete, move, restore, install) invoked from its code would skip that
// door, so it fails here. Run by run-asserts.mjs.
import { readdirSync, readFileSync } from 'node:fs'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import assert from 'node:assert/strict'

const GENERIC = ['rename_mod', 'toggle_mod', 'xtra_toggle', 'xtra_toggle_mods', 'delete_mod', 'xtra_trash', 'restore_trashed_mods', 'set_mod_priority', 'move_folder', 'rename_folder', 'delete_folder', 'install_mods', 'xtra_install_paks']

/** The generic mod commands `source` invokes: invoke('name' ...) or invoke<T>('name' ...), comments left out. Pure. */
export const genericCalls = source => {
  const code = source.replace(/\/\*[\s\S]*?\*\//g, '').replace(/(^|[^:])\/\/.*$/gm, '$1')
  return [...code.matchAll(/\binvoke\s*(?:<[^>]*>)?\s*\(\s*['"`]([a-z_]+)['"`]/g)].map(m => m[1]).filter(c => GENERIC.includes(c))
}

assert.deepEqual(genericCalls(`await invoke<string>('rename_mod', { modPath })`), ['rename_mod'], 'a typed call is seen')
assert.deepEqual(genericCalls(`// invoke('toggle_mod')\nawait invoke('xtra_vfx_turn_on', {})`), [], 'a comment and the updater\'s own command are not')

const dir = join(dirname(fileURLToPath(import.meta.url)), '..', 'src', 'custom', 'vfx')
const found = readdirSync(dir).filter(f => /\.(ts|tsx)$/.test(f)).flatMap(f => genericCalls(readFileSync(join(dir, f), 'utf8')).map(c => `${f}: ${c}`))
assert.deepEqual(found, [], 'the Mod Updater invokes a generic mod command, which skips its door')
