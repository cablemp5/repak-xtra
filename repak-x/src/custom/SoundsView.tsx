import { type ComponentProps, useState } from 'react'
import { SoundsScreen } from './laterScreens'
import { useView } from './loadoutStore'

/** Mounted on its first visit and then kept, so a sound being read is never lost. */
export default function SoundsView(p: ComponentProps<typeof SoundsScreen>) {
  const shown = useView() === 'sounds'
  const [seen, setSeen] = useState(shown)
  if (shown && !seen) setSeen(true)
  return seen ? <SoundsScreen {...p} /> : null
}
