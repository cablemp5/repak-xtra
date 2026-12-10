// repakxtra: a dev or test copy asks the backend for its green or amber taskbar icon; the stable copy does nothing
import { invoke } from '@tauri-apps/api/core'
import { BUILD } from './version'

if (BUILD && typeof window !== 'undefined' && '__TAURI_INTERNALS__' in window) {
  invoke('xtra_buildmark_tint').catch(e => console.warn('[buildMark] Could not color the taskbar icon:', e))
}
