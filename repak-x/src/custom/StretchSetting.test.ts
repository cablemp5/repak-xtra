import { choices, hudFollows, partialSupport, stretchChoice, stretchKey } from './StretchSetting'

if (import.meta.env.DEV) {
  const store = (value: string | null) => ({ getItem: (key: string) => key === stretchKey() ? value : null })
  console.assert(hudFollows(false, true, false) === true && hudFollows(true, false, false) === false, 'the HUD part follows stretch')
  console.assert(hudFollows(false, true, true) === null && hudFollows(true, true, false) === null, 'a declined HUD stays off, a ratio change leaves it alone')
  console.assert(stretchChoice(store(null)) === null, 'standalone stretch needs a local opt-in')
  console.assert(stretchChoice({ getItem: () => { throw new Error('storage denied') } }) === null, 'launch normally if storage is unavailable')
  console.assert(stretchChoice(store('1728x1080'))?.join('x') === '1728x1080', 'wide launch for the game monitor')
  console.assert(stretchChoice(store('1440x1080'))?.join('x') === '1440x1080', 'classic launch for the game monitor')
  for (const value of ['off', '0x0', '1920x1080', '800x300', '1440x1080extra']) {
    console.assert(stretchChoice(store(value)) === null, 'ignore unsupported stretch sizes')
  }
  console.assert(!stretchKey().startsWith('repakxtra.'), 'a display choice cannot sync to another copy')
  console.assert(new Set([stretchKey('dev'), stretchKey('test'), stretchKey('')]).size === 3, 'consent is separate per build')
  console.assert(stretchChoice(store('16x10'))?.join(':') === '16:10', 'auto passes the requested ratio')
  console.assert(choices([]).length === 0, 'no supported ratio without a display')
  console.assert(choices([[[1440, 1080]], [[1280, 960]]]).length === 1, 'only auto for different resolutions')
  const mixed = choices([[[2304, 1440], [1728, 1080], [1920, 1440]], [[1728, 1080]]])
  console.assert(mixed.map(size => size.join('x')).join() === '16x10,4x3,1728x1080', 'only pin a size supported across monitors')
  console.assert(choices([[[1728, 1080]], []]).map(size => size.join('x')).join() === '16x10', 'a clone group rules out pinned sizes')
  console.assert(partialSupport([[[1440, 1080]], [[1728, 1080]]], '4:3'), 'warn for a ratio available on just one monitor')
  console.assert(!partialSupport([[[1440, 1080]], [[1280, 960]]], '4:3'), 'different sizes support the same ratio')
}
