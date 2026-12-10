// repakxtra: tells the backend the main window rendered once; an update waits for it, and its old files come back if it never comes
import { useEffect } from 'react'
import { invoke } from '@tauri-apps/api/core'

export default function StartedOk() {
  useEffect(() => {
    if ('__TAURI_INTERNALS__' in window) invoke('xtra_started_ok').catch(e => console.warn('[startedOk]', e))
  }, [])
  return null
}
