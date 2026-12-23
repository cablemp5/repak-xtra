import { stretchToasts } from './stretchToasts'

if (import.meta.env.DEV) {
  const run = (hud: boolean, play: (on: ReturnType<typeof stretchToasts>) => void) => {
    const up = new Map<number, string[]>()
    const skipped: number[] = []
    let next = 1
    const add = (color: string) => (title: string, text = '', options?: { action?: unknown }) => {
      up.set(next, [color, title, text])
      const action = options?.action as { onClick: () => void } | undefined
      action?.onClick()
      return next++
    }
    play(stretchToasts({ success: add('success'), info: add('info'), warning: add('warning'), dismissAlert: id => { up.delete(id) } } as Parameters<typeof stretchToasts>[0],
      () => hud, id => skipped.push(id)))
    return { toasts: [...up.values()], skipped }
  }
  const only = (toasts: string[][], color: string, title: string) => toasts.length === 1 && toasts[0]?.[0] === color && toasts[0]?.[1] === title

  console.assert(only(run(false, on => on['stretch-on']()).toasts, 'info', 'Screen stretched'), 'the screen changing is said')
  console.assert(only(run(false, on => { on['stretch-on'](); on['stretch-filled']() }).toasts, 'success', 'Stretched resolution is working'), 'working takes the place of stretched')
  console.assert(only(run(false, on => { on['stretch-on'](); on['stretch-filled'](); on['stretch-back'](true) }).toasts, 'success', 'Screen back to normal'), 'one toast is left after a game')
  console.assert(only(run(false, on => { on['stretch-on'](); on['stretch-back'](false) }).toasts, 'info', 'Screen back to normal'), 'a stretch that was called off is no success')
  const failed = run(false, on => { on['stretch-on'](); on['stretch-unavailable'](['Why.', true]) }).toasts
  console.assert(only(failed, 'warning', 'Stretch didn’t work, so your screen is back to normal') && failed[0]?.[2] === 'Why.', 'a failure says the screen is back, and why')
  console.assert(only(run(false, on => on['stretch-unavailable'](['Why.', false])).toasts, 'warning', 'Stretched resolution didn’t start'), 'the screen is called back only when it is')
  console.assert(run(false, on => on['stretch-declined']()).toasts.length === 0 && run(true, on => on['stretch-declined']()).toasts.length === 1, 'No is an answer, not a failure')
  const wait = run(false, on => { on['stretch-wait']([7, true]); on['stretch-wait']([7, false]); on['stretch-wait']([8, false]) })
  console.assert(wait.toasts.length === 0 && wait.skipped.join() === '7', 'waiting goes once Rivals opens, and Skip names its own launch')
}
