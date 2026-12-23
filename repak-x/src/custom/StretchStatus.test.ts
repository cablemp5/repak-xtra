import { stretchSetup } from './StretchStatus'

if (import.meta.env.DEV) {
  console.assert(stretchSetup(undefined, false, true) === null && stretchSetup({ on: true }, false, true) === null, 'a ready or missing HUD says nothing')
  console.assert(stretchSetup({ on: false }, true, true) === 'building' && stretchSetup({ on: true, error: 'disk full' }, true, true) === 'building', 'a first build and a retry both show as building')
  console.assert(stretchSetup({ on: true, error: 'disk full' }, false, true) === 'failed', 'a failed build stays visible')
  console.assert(stretchSetup({ on: false, error: 'disk full' }, false, true) === null && stretchSetup({ on: true, error: 'in use' }, false, false) === null, 'no setup warning once the HUD is off or not needed')
}
