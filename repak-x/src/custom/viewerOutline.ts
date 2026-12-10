// repakxtra: Rotate in 3D's look switches (outline, rim light, lobby sounds), kept in this browser's storage; an open viewer follows them at once
const KEYS = { outline: 'repakxtra.viewerOutline', rim: 'repakxtra.viewerRim', sound: 'repakxtra.viewerSound' } as const
export const OUTLINE_EVENT = 'repakxtra:viewer-outline'
export type ViewerLook = { outline: boolean; rim: boolean; sound: boolean }
/** while false, both switches read as off whatever is stored, so no one keeps a look they cannot switch off */
export const LOOK_SWITCHES = false

export function viewerLook(): ViewerLook {
  const read = (k: string) => { try { return localStorage.getItem(k) } catch { return null } }
  return { outline: LOOK_SWITCHES && read(KEYS.outline) !== '0', rim: LOOK_SWITCHES && read(KEYS.rim) === '1', sound: read(KEYS.sound) === '1' }
}

export function setViewerLook(next: Partial<ViewerLook>) {
  for (const k of Object.keys(next) as (keyof ViewerLook)[]) {
    try { localStorage.setItem(KEYS[k], next[k] ? '1' : '0') } catch { /* storage blocked: the default stays */ }
  }
  window.dispatchEvent(new Event(OUTLINE_EVENT))
}

export const viewerOutlineOn = () => viewerLook().outline
export const setViewerOutline = (on: boolean) => setViewerLook({ outline: on })
