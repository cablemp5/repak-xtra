// repakxtra: the line under Setup's title says whether mods load, and names the one part to fix when they do not
export type BypassState = 'installed' | 'disabled' | 'outdated' | 'partial' | 'other' | 'missing'
type Loader = { installed: string | null; disabled: boolean; up_to_date: boolean | null; other_loader: string | null }
/** `ok`: true loads, false needs a look, null still reading */
export type SetupStatus = { ok: boolean | null; text: string }

/** `empty`: the install in use has no mods and another one does, both by launcher name. Pure. */
export function setupStatus({ bypass, loader, loaderName, failed = false, empty }: {
  bypass: BypassState | null; loader: Loader | null; loaderName: string; failed?: boolean; empty?: { here: string; home: string } | null
}): SetupStatus {
  const no = (text: string) => ({ ok: false, text })
  if (bypass === 'missing') return no('Your mods will not load yet. Install Signature bypass.')
  if (bypass === 'disabled') return no('Your mods will not load. Signature bypass is off.')
  if (bypass === 'outdated') return no('Your mods may not load. Update Signature bypass.')
  if (bypass === 'partial' || bypass === 'other') return no('Your mods may not load. Repair Signature bypass.')
  if (failed) return no('Could not check whether your mods will load.')
  if (!bypass || !loader) return { ok: null, text: 'Checking…' }
  const own = Boolean(loader.installed) && !loader.disabled
  if (loader.other_loader && own) return no(`Your mods may load twice. ${loader.other_loader} is on too.`)
  if (!loader.other_loader && !loader.installed) return no(`Some mods will not load yet. Install ${loaderName}.`)
  if (!loader.other_loader && loader.disabled) return no(`Some mods will not load. ${loaderName} is off.`)
  if (empty) return no(`No mods in ${empty.here} yet. Yours are in ${empty.home}.`)
  if (loader.other_loader) return { ok: null, text: `${loader.other_loader} is on instead of ${loaderName}.` }
  if (loader.up_to_date === false) return no(`Your mods will load. ${loaderName} has an update.`)
  return { ok: true, text: 'Your mods will load' }
}

if (import.meta.env?.DEV) {
  const loader: Loader = { installed: 'D:\\~mods', disabled: false, up_to_date: null, other_loader: null }
  const say = (o: Partial<Parameters<typeof setupStatus>[0]>) => setupStatus({ bypass: 'installed', loader, loaderName: 'Loader', ...o })
  console.assert(say({}).ok === true && say({ loader: { ...loader, up_to_date: true } }).ok === true, 'both on: mods load, offline too')
  console.assert((['missing', 'disabled', 'outdated', 'partial', 'other'] as const).every(bypass => say({ bypass }).ok === false && /Signature bypass/.test(say({ bypass }).text)), 'every bypass problem leads and names it')
  console.assert(say({ bypass: 'missing', loader: null }).ok === false && say({ bypass: null }).ok === null && say({ loader: null }).ok === null, 'a known problem never waits for the loader, and nothing reads as fine before both are read')
  console.assert(say({ bypass: null, failed: true }).ok === false, 'a failed read is not Checking for ever')
  console.assert(say({ loader: { ...loader, installed: null } }).ok === false && say({ loader: { ...loader, disabled: true } }).ok === false && say({ loader: { ...loader, up_to_date: false } }).ok === false, 'missing, off, or old loader')
  const other = { ...loader, other_loader: 'Another mod loader' }
  console.assert(/twice/.test(say({ loader: other }).text) && [{ ...other, installed: null }, { ...other, disabled: true }].every(l => say({ loader: l }).ok === null && !/twice|Install/.test(say({ loader: l }).text)), 'twice only when both loaders are on')
  console.assert(say({ empty: { here: 'Epic Games', home: 'Steam' } }).text === 'No mods in Epic Games yet. Yours are in Steam.', 'the other install has the mods')
}
