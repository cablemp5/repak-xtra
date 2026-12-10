// repakxtra: generated file names that break Windows rules: Unicode, trailing dots, reserved device names, very long names
import fc from 'fast-check'
import { flippedPath, memberKey, modBase, modsRoot, modStem, nameKey, rowName, setModsRoot } from './loadoutIdentity'

const piece = fc.oneof(
  fc.string({ unit: 'binary', minLength: 1, maxLength: 12 }).filter(s => !/[/\\:|\0]/.test(s)),
  fc.stringMatching(/^[a-z]{200,240}$/),
  fc.constantFrom('CON', 'nul', 'COM1', '.pak', '.PAK', '.bak_repak', '.pak.bak', '.utoc', '_9999999_P', '_disabled', '.pak_disabled', '!', ' ', '.', '\n', 'é', 'ß', '名', '🙂'),
)
export const modNames = fc.array(piece, { minLength: 1, maxLength: 4 }).map(p => p.join(''))
const dirs = fc.constantFrom('C:/Game/Paks/~mods', 'C:\\Game\\Paks\\~mods\\Sub dir. \\Deep', `C:/Game/Paks/~mods/${'d'.repeat(240)}`)

const check = (what: string, prop: fc.IProperty<[string, string]>) => {
  try {
    fc.assert(prop)
  } catch (e) {
    console.assert(false, `${what}: ${(e as Error).message.split('\n').slice(0, 3).join(' ')}`)
  }
}

if (import.meta.env.DEV) {
  const was = modsRoot()
  setModsRoot('C:/Game/Paks/~mods')
  check('a switch and its way back keep one mod for every name', fc.property(dirs, modNames, (dir, name) => {
    const sep = dir.includes('\\') ? '\\' : '/'
    const on = `${dir}${sep}${name}.pak`
    const off = flippedPath(on)
    const same = [on, off].every(p => modBase(p) === `${dir}${sep}${name}` && nameKey(p) === nameKey(on) && memberKey(p) === memberKey(on)
      && rowName({ path: p }).name === rowName({ path: on }).name)
    const legacy = `${dir}${sep}${name}.pak_disabled` // the off name older Repak X gave it
    return /\.bak_repak$/.test(off) && flippedPath(off) === on && same && nameKey(legacy) === nameKey(on) && flippedPath(legacy) === on
      && [`${dir}${sep}${name}.utoc`, `${dir}${sep}${name}.ucas`].every(p => modStem(p) === modBase(on))
  }))
  setModsRoot(was)
}
