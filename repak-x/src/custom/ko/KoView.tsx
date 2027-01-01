// repakxtra: loaded when its view first opens: most launches never open it
import { useState } from 'react'
import type { KoEditorProps } from './KoEditor'
import { KoEditor } from '../laterScreens'
import { useView } from '../loadoutStore'

export default function KoView(p: KoEditorProps) {
  const shown = useView() === 'ko'
  const [seen, setSeen] = useState(shown)
  if (shown && !seen) setSeen(true)
  return seen ? <KoEditor {...p} /> : null
}
