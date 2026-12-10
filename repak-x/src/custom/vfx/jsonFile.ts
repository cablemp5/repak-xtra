// The Mod Updater's JSON files cross the bridge as raw bytes: decoded and parsed once here, written as the bytes of the text.
import { invoke } from '@tauri-apps/api/core'

/** the file's text (a BOM is dropped by the decoder, and by the backend before it) */
export const readJsonText = async (path: string): Promise<string> => new TextDecoder().decode(await invoke<ArrayBuffer>('vfx_read_json_file', { path }))

export const readJsonFile = async <T = any>(path: string): Promise<T> => JSON.parse(await readJsonText(path))

/** the text as the request's raw body, its path in a header (the same way as the KO preview) */
export const writeJsonText = (path: string, text: string): Promise<void> =>
  invoke<void>('vfx_write_json_file', new TextEncoder().encode(text), { headers: { path: encodeURIComponent(path) } })
