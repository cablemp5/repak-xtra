import { useCallback, useEffect, useRef, useState } from 'react'
import { useStableCallback } from './useStableCallback'

/** Calls `fn` once `ms` have passed without another call; nothing runs after the component is gone. */
export function useDebouncedCallback<Args extends unknown[]>(fn: (...args: Args) => void, ms: number) {
  const latest = useStableCallback(fn)
  const timer = useRef(0)
  useEffect(() => () => clearTimeout(timer.current), [])
  return useCallback((...args: Args) => {
    clearTimeout(timer.current)
    timer.current = window.setTimeout(() => latest(...args), ms)
  }, [latest, ms])
}

/** `value`, once it has stayed the same for `ms`. */
export function useDebounce<T>(value: T, ms: number) {
  const [settled, setSettled] = useState(value)
  useEffect(() => {
    const t = setTimeout(() => setSettled(value), ms)
    return () => clearTimeout(t)
  }, [value, ms])
  return settled
}
