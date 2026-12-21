// repakxtra: one check at a time, including a launch or visibility change during a slow check
import { useEffect, useState } from 'react'
import { useStableCallback } from '../hooks/useStableCallback'

const PERIOD = 5000
const LAUNCH = 20000
const delay = (now: number, until: number) => now < until ? 500 : PERIOD

type ReadGame = (processOnly: boolean) => Promise<boolean | undefined>

export function gamePoll(read: ReadGame) {
  let timer: number | undefined
  let pending: Promise<void> | undefined
  let until = 0
  let nextCrash = 0
  let listening = false
  let again = false

  const schedule = () => {
    clearTimeout(timer)
    if (listening && !document.hidden && !pending) {
      const now = Date.now()
      // A launch can start partway through the five-second crash check period.
      const wait = until && nextCrash > now ? Math.min(delay(now, until), nextCrash - now) : delay(now, until)
      // oxlint-disable-next-line no-restricted-properties -- poll for game processes started outside the app too
      timer = window.setTimeout(check, again ? 0 : wait)
    }
  }
  const check = () => {
    if (pending) return pending
    clearTimeout(timer)
    again = false
    const now = Date.now()
    const processOnly = until > 0 && now < nextCrash
    pending = read(processOnly).then(running => {
      if (running || (!processOnly && now >= until)) until = 0
      if (running) nextCrash = 0
      else if (running === false && !processOnly) nextCrash = now + PERIOD
    }).finally(() => {
      pending = undefined
      schedule()
    })
    return pending
  }
  const visible = () => {
    clearTimeout(timer)
    if (!listening || document.hidden) return
    if (pending) again = true
    else void check()
  }
  const resume = () => { nextCrash = 0; visible() }
  return {
    check,
    launched() { until = Date.now() + LAUNCH; visible() },
    start() {
      listening = true
      schedule()
      document.addEventListener('visibilitychange', resume)
      return () => {
        listening = false
        clearTimeout(timer)
        document.removeEventListener('visibilitychange', resume)
      }
    },
  }
}

export function useGamePoll(read: ReadGame) {
  const latest = useStableCallback(read)
  const [poll] = useState(() => gamePoll(latest))
  useEffect(poll.start, [poll])
  return poll
}

if (import.meta.env.DEV) {
  console.assert(delay(0, 0) === PERIOD && delay(1, LAUNCH) === 500 && delay(LAUNCH, LAUNCH) === PERIOD, 'only a recent launch polls quickly')
}
