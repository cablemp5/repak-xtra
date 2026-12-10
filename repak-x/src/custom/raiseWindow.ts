// repakxtra: out of minimized first, since a focus alone leaves a minimized window where it is; needs the unminimize permission
import type { Window } from '@tauri-apps/api/window'

export async function raiseWindow(w: Pick<Window, 'show' | 'unminimize' | 'setFocus'>) {
  await w.show().catch(e => console.warn('[window] show', e)) // windows open hidden until xtra_opacity.rs shows them
  await w.unminimize().catch(e => console.warn('[window] unminimize', e))
  await w.setFocus()
}
