import { type ComponentProps, type ComponentType, lazy, Suspense, useEffect, useState } from 'react'

/** A lazy part that answers at once when its code is already here: React holds back 300 ms what it saw loading. */
export function held<T extends ComponentType<any>>(load: () => Promise<{ default: T }>) {
  let code: { default: T } | undefined
  const get = () => load().then(loaded => (code = loaded))
  const Part = lazy(() => code ? { then: (done: (code: unknown) => void) => done(code) } as unknown as ReturnType<typeof load> : get())
  return { Part, get }
}

const rest: (() => Promise<unknown>)[] = []
/** Code the main window needs only after a click: it loads once the Library shows, so the click finds it here. */
export const soon = (get: () => Promise<unknown>) => { rest.push(get) }
/** One after another, so a click in between never waits for all of them. */
export const loadRest = async () => { for (const get of rest.splice(0)) await get().catch(() => {}) }

export function later<T extends ComponentType<any>>(load: () => Promise<{ default: T }>) {
  const { Part, get } = held(load)
  soon(get)
  const Later = (p: ComponentProps<T>) => <Suspense fallback={null}><Part {...p} /></Suspense>
  return Object.assign(Later, { get })
}

/** The first event of this name, for a part that mounts when it is first asked for and listens itself from then on. */
export function useFirstEvent(name: string, mounted = false) {
  const [first, setFirst] = useState<Event | null>(null)
  const done = mounted || Boolean(first)
  useEffect(() => {
    if (done) return
    window.addEventListener(name, setFirst)
    return () => window.removeEventListener(name, setFirst)
  }, [name, done])
  return first
}
