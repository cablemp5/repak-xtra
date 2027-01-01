// repakxtra: the closed Mod Details panel keeps nothing mounted, so selecting rows reads no files for a panel nobody sees
import { useState } from 'react'

export const PANEL_CLOSED = '100%'
/** Whether the panel is empty: only once its closing slide has ended, never while it is open. */
export const asleepAfter = (asleep: boolean, open: boolean, slidTo?: unknown) => !open && (asleep || slidTo === PANEL_CLOSED)

/** [asleep, call with where each finished slide ended] */
export function usePanelSleep(open: boolean): [boolean, (slidTo: unknown) => void] {
  const [saved, setAsleep] = useState(true)
  const asleep = asleepAfter(saved, open)
  if (asleep !== saved) setAsleep(asleep)
  return [asleep, slidTo => setAsleep(was => asleepAfter(was, open, slidTo))]
}

if (import.meta.env.DEV) {
  console.assert(asleepAfter(true, false), 'panelSleep: empty until first opened')
  const opened = asleepAfter(true, true)
  console.assert(!opened, 'panelSleep: awake from the moment it opens')
  const closing = asleepAfter(opened, false)
  console.assert(!closing, 'panelSleep: its contents stay through the closing slide')
  console.assert(!asleepAfter(closing, false, '0%'), 'panelSleep: an opening slide cut short does not empty it')
  console.assert(asleepAfter(closing, false, PANEL_CLOSED), 'panelSleep: empty once closed')
  console.assert(!asleepAfter(closing, true, PANEL_CLOSED), 'panelSleep: opened again before the closing slide reported, it stays')
}
