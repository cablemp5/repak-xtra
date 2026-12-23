// repakxtra: Rivals covers the app while it plays, so a stretched launch keeps one toast up to date instead of leaving a pile behind the game
import { useEffect } from 'react'
import { listen } from '@tauri-apps/api/event'
import { invoke } from '@tauri-apps/api/core'
import type { useAlert } from '../components/AlertHandler'
import { stretchHudOn } from './BuiltinMods'
import { supportsStretch } from './StretchSetting'

type Alert = Pick<ReturnType<typeof useAlert>, 'success' | 'info' | 'warning' | 'dismissAlert'>

/** A handler for each moment. `hudOn`: the HUD is fitted to stretch, so the menus look narrow without it. */
export function stretchToasts(alert: Alert, hudOn: () => boolean, skip: (id: number) => void) {
  let last: number | undefined
  const show = (toast: number) => { if (last !== undefined) alert.dismissAlert(last); last = toast }
  const waiting = new Map<number, number>()
  return {
    'stretch-on': () => show(alert.info('Screen stretched', 'It goes back to normal when you close Rivals.')),
    'stretch-filled': () => show(alert.success('Stretched resolution is working', 'Your screen goes back to normal when you close Rivals.')),
    'stretch-back': (played: boolean) => show(played
      ? alert.success('Screen back to normal', 'Rivals ran in stretched resolution.')
      : alert.info('Screen back to normal')),
    'stretch-unavailable': ([reason, back]: [string, boolean]) => show(alert.warning(
      back ? 'Stretch didn’t work, so your screen is back to normal' : 'Stretched resolution didn’t start',
      reason, { duration: 0 })),
    'stretch-declined': () => {
      if (hudOn()) show(alert.info('Menus stay narrower', 'The HUD is adjusted for stretch. Restart Rivals to stretch, or close it and turn stretched resolution off in Settings.'))
    },
    'stretch-wait': ([id, pending]: [number, boolean]) => {
      const toast = waiting.get(id)
      if (pending) {
        waiting.set(id, alert.info('Waiting for Rivals', 'Your screen goes back to normal if the game doesn’t open.', {
          duration: 90000, action: { label: 'Skip stretch', onClick: () => skip(id) },
        }))
      } else if (toast !== undefined) {
        alert.dismissAlert(toast)
        waiting.delete(id)
      }
    },
  }
}

export function useStretchToasts(alert: Alert) {
  useEffect(() => {
    if (!supportsStretch()) return
    const on = stretchToasts(alert, stretchHudOn, id => { void invoke('cancel_stretch', { id }) })
    const subscriptions = Object.entries(on).map(([moment, handle]) => listen(moment, ({ payload }) => (handle as (value: unknown) => void)(payload)))
    return () => { for (const subscription of subscriptions) void subscription.then(stop => stop()) }
  }, [alert])
}
