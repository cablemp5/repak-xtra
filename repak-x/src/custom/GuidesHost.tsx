import { useFirstEvent } from './later'
import { Guides } from './laterScreens'

export default function GuidesHost({ hasMods }: { hasMods: boolean }) {
  const asked = useFirstEvent('repakxtra-guides')
  return asked ? <Guides asked={asked} hasMods={hasMods} /> : null
}
