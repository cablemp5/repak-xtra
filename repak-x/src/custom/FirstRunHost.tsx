import { type ComponentProps, useEffect, useState } from 'react'
import { firstLaunch } from './firstLaunch'
import { useFirstEvent } from './later'
import { FirstRun } from './laterScreens'
import { upgradePreviewRenderer } from './uiPrefs'

/** The welcome on a first launch, or Setup's First-time setup when it is asked for. */
export default function FirstRunHost(p: Omit<ComponentProps<typeof FirstRun>, 'again'>) {
  const [first] = useState(firstLaunch)
  const again = useFirstEvent('repakxtra-first-run', first)
  useEffect(() => { if (!firstLaunch()) void upgradePreviewRenderer() }, [])
  return first || again ? <FirstRun {...p} again={Boolean(again)} /> : null
}
