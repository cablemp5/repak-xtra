// repakxtra: carries a mod's asset edits (material parameters, color properties) onto the game's JSON by name, not position
import type { ColorFilter } from './filter'
import { isExcluded, matchesFilter } from './filter'

type Json = any // UAssetAPI's JSON: deep, loosely typed, edited in place

export type ParamList = 'ScalarParameterValues' | 'VectorParameterValues' | 'TextureParameterValues'
export const PARAM_LISTS: ParamList[] = ['ScalarParameterValues', 'VectorParameterValues', 'TextureParameterValues']
export type ParamId = { name: string; association?: string; index?: number }

/** An object outside the asset, as an import names it: its package, its own name and class. */
export type ObjectRef = { package: string; object: string; className: string; classPackage: string }

/** One parameter entry of a mod's material instance. */
export type ModParam = {
  list: ParamList
  id: ParamId
  entry: Json
  /** Texture parameters: the texture it points at (null: none), or 'unportable' (not an import: cannot be carried) */
  texture?: ObjectRef | null | 'unportable'
  /** The export dependency lists that held the texture's import in the mod (the game's export gets the same) */
  deps?: string[]
}

export type PortResult = 'changed' | 'unchanged' | 'missing' | 'unportable'

/** Name, association and layer index of a material ParameterInfo struct. */
export function readParamId(paramInfo: Json): ParamId | undefined {
  const fields: Json[] = Array.isArray(paramInfo?.Value) ? paramInfo.Value : []
  const name = fields.find(p => p?.Name === 'Name')?.Value
  if (typeof name !== 'string') return undefined
  const association = fields.find(p => p?.Name === 'Association')?.Value
  const index = fields.find(p => p?.Name === 'Index')?.Value
  return { name, association: typeof association === 'string' ? association : undefined, index: typeof index === 'number' ? index : undefined }
}

const entryParamId = (entry: Json) => (Array.isArray(entry?.Value) ? readParamId(entry.Value.find((p: Json) => p?.Name === 'ParameterInfo')) : undefined)

// Unversioned properties drop zero-valued fields, so a missing field means the default
const sameParamId = (a: ParamId, b: ParamId) =>
  a.name === b.name && (a.association ?? 'GlobalParameter') === (b.association ?? 'GlobalParameter') && (a.index ?? -1) === (b.index ?? -1)

const importAt = (json: Json, index: number): Json | undefined => (index < 0 ? json?.Imports?.[-index - 1] : undefined)

/** The material instance export: found by its class, since some assets list their user data before it. */
function mainExport(json: Json): Json | undefined {
  const exps = json?.Exports
  if (!Array.isArray(exps)) return undefined
  return exps.find(e => /^MaterialInstance/.test(importAt(json, e?.ClassIndex)?.ObjectName ?? '')) ?? exps[0]
}

function paramList(json: Json, list: ParamList): Json[] | null {
  const data = mainExport(json)?.Data
  if (!Array.isArray(data)) return null
  const values = data.find((p: Json) => p?.Name === list)?.Value
  return Array.isArray(values) ? values : null
}

/** True when the asset's main export holds material parameter lists (a material instance). */
export const isMaterialInstance = (json: Json) => PARAM_LISTS.some(l => paramList(json, l) !== null)


/** The object an import index names, or undefined when it is not an object inside a package import. */
export function resolveImport(json: Json, index: number): ObjectRef | undefined {
  const obj = importAt(json, index)
  const pkg = obj && importAt(json, obj.OuterIndex)
  if (!obj || !pkg || pkg.ClassName !== 'Package' || pkg.OuterIndex !== 0) return undefined
  return { package: pkg.ObjectName, object: obj.ObjectName, className: obj.ClassName, classPackage: obj.ClassPackage }
}

/** The packages an asset points at (its import map's top-level packages): its parent material, meshes, textures. */
export function packageImports(json: Json): Set<string> {
  return new Set((Array.isArray(json?.Imports) ? json.Imports : []).filter((i: Json) => i?.ClassName === 'Package' && i.OuterIndex === 0).map((i: Json) => String(i.ObjectName)))
}

/** The name map entry an FName string needs: UAssetAPI stores "T_Foo_2" as "T_Foo" plus a number (FName.FromStringFragments). */
export function nameBase(value: string) {
  const m = value.match(/^(.+)_(\d+)$/)
  return m && (m[2].length === 1 || m[2][0] !== '0') && m[1].length >= 1 ? m[1] : value
}

function addNames(json: Json, names: string[]) {
  if (!Array.isArray(json.NameMap)) json.NameMap = []
  const have = new Set<string>(json.NameMap)
  for (const n of names.map(nameBase)) if (!have.has(n)) { json.NameMap.push(n); have.add(n) }
}

const IMPORT_TYPE = 'UAssetAPI.Import, UAssetAPI'
const newImport = (objectName: string, outer: number, classPackage: string, className: string) =>
  ({ $type: IMPORT_TYPE, ObjectName: objectName, OuterIndex: outer, ClassPackage: classPackage, ClassName: className, PackageName: null, bImportOptional: false })

/** The import index of `ref` in this asset, adding its package and object imports (and their names) when missing. */
export function ensureImport(json: Json, ref: ObjectRef): number {
  if (!Array.isArray(json.Imports)) json.Imports = []
  const imports: Json[] = json.Imports
  const index = (i: number) => -i - 1
  let pkg = imports.findIndex(im => im?.ClassName === 'Package' && im?.OuterIndex === 0 && im?.ObjectName === ref.package)
  const found = pkg < 0 ? -1 : imports.findIndex(im => im?.OuterIndex === index(pkg) && im?.ObjectName === ref.object && im?.ClassName === ref.className)
  if (found >= 0) return index(found)
  addNames(json, [ref.package, ref.object, ref.className, ref.classPackage, 'Package', '/Script/CoreUObject'])
  if (pkg < 0) pkg = imports.push(newImport(ref.package, 0, '/Script/CoreUObject', 'Package')) - 1
  return index(imports.push(newImport(ref.object, index(pkg), ref.classPackage, ref.className)) - 1)
}

const DEP_LISTS = ['SerializationBeforeSerializationDependencies', 'CreateBeforeSerializationDependencies', 'SerializationBeforeCreateDependencies', 'CreateBeforeCreateDependencies']


const valueField = (entry: Json) => (Array.isArray(entry?.Value) ? entry.Value.find((p: Json) => p?.Name === 'ParameterValue') : undefined)

/** A mod saved with versioned properties: its struct headers carry no fragments (its association is a ByteProperty). */
const versioned = (entry: Json) => entry?.OriginalStructHeader != null && entry.OriginalStructHeader.Fragments == null

/** copying a versioned entry whole breaks UAssetTool's write; the header is dropped so UAssetAPI rebuilds it from the value */
function carryValue(game: Json, mod: Json): Json {
  const out = structuredClone(game)
  const to = valueField(out), from = valueField(mod)
  if (to && from) { to.Value = structuredClone(from.Value); rezero(to) }
  out.OriginalStructHeader = null
  return out
}

/** A value UAssetAPI writes as zero: 0, false, null, or a float string such as "+0". */
const zeroValue = (v: unknown) => v === 0 || v === false || v === null || (typeof v === 'string' && /^[+-]?0+(\.0+)?$/.test(v))

/** IsZero follows the carried value, since a kept zero flag on a nonzero value makes UAssetAPI skip writing it; objects keep theirs */
function rezero(p: Json): boolean {
  if (Array.isArray(p.Value)) {
    const zero = p.Value.map((c: Json) => (c && typeof c === 'object' ? rezero(c) : zeroValue(c))).every(Boolean)
    if ('OriginalStructHeader' in p) p.OriginalStructHeader = null
    p.IsZero = zero
    return zero
  }
  if (p.Value && typeof p.Value === 'object') return Boolean(p.IsZero)
  p.IsZero = zeroValue(p.Value)
  return p.IsZero
}

/** Every parameter of the mod's material instance that the filter does not exclude. */
export function readModParams(json: Json, filter: ColorFilter): ModParam[] {
  const out: ModParam[] = []
  const exp = mainExport(json)
  for (const list of PARAM_LISTS) {
    for (const entry of paramList(json, list) ?? []) {
      const id = entryParamId(entry)
      if (!id || isExcluded(id.name, filter)) continue
      const p: ModParam = { list, id, entry }
      if (list === 'TextureParameterValues') {
        const v = valueField(entry)?.Value
        if (v === 0 || v === null || v === undefined) p.texture = null
        else {
          const ref = typeof v === 'number' ? resolveImport(json, v) : undefined
          p.texture = ref ?? 'unportable'
          if (ref) p.deps = DEP_LISTS.filter(d => Array.isArray(exp?.[d]) && exp[d].includes(v))
        }
      }
      out.push(p)
    }
  }
  return out
}

/** copies the mod's whole entry, since UAssetAPI writes the struct header verbatim and a flipped zero flag would desync it */
export function portParam(json: Json, p: ModParam): PortResult {
  const values = paramList(json, p.list)
  const i = values ? values.findIndex(e => { const id = entryParamId(e); return id !== undefined && sameParamId(id, p.id) }) : -1
  if (!values || i < 0) return 'missing'
  if (p.texture === 'unportable') return 'unportable'
  // The entry's own Name is its array slot, which is the game's, not the mod's
  const next = { ...(versioned(p.entry) ? carryValue(values[i], p.entry) : structuredClone(p.entry)), Name: values[i].Name }
  if (p.texture) {
    const field = valueField(next)
    const was = JSON.stringify(json.Imports ?? []), names = (json.NameMap ?? []).length
    const index = ensureImport(json, p.texture)
    field.Value = index
    if (JSON.stringify(values[i]) === JSON.stringify(next)) {
      // same texture already: nothing to add
      if (JSON.stringify(json.Imports) !== was) { json.Imports = JSON.parse(was); json.NameMap.length = names }
      return 'unchanged'
    }
    const exp = mainExport(json)
    for (const d of p.deps ?? []) if (Array.isArray(exp[d]) && !exp[d].includes(index)) exp[d].push(index)
  } else if (JSON.stringify(values[i]) === JSON.stringify(next)) return 'unchanged'
  values[i] = next
  return 'changed'
}


/** one step down the JSON: a key, an index, or the nth named element, which survives an update that reorders properties */
export type Step = string | number | { name: string; nth: number }
export type Rgba = { R: number; G: number; B: number; A: number }
export type ColorProp = { label: string; path: Step[]; rgba: Rgba; name: string; structType: string }

// color property names the filter picks up: image brushes, borders and progress bars, plus KO prompt colors
const COLOR_NAMES = new Set(['ColorAndOpacity', 'SpecifiedColor', 'BaseColor', 'HighlightColor', 'FontTopColor', 'FontButtomColor', 'VectorParameter',
  'ShadowColor', 'ContentColor', 'OutlineColor', 'Color', 'TextColor', 'BackgroundColor', 'Emissive', 'ParameterValue',
  'TintColor', 'SelectedBackgroundColor', 'BrushColor', 'FillColorAndOpacity'])

const nameOf = (el: Json): string | undefined => (typeof el?.Name === 'string' ? el.Name : typeof el?.ObjectName === 'string' ? el.ObjectName : undefined)

/** The step for array element i: by name when it has one. */
function stepFor(arr: Json[], i: number): Step {
  const name = nameOf(arr[i])
  if (name === undefined) return i
  let nth = 0
  for (let j = 0; j < i; j++) if (nameOf(arr[j]) === name) nth++
  return { name, nth }
}

export function walk(json: Json, path: Step[]): Json {
  let cur = json
  for (const s of path) {
    if (cur === null || typeof cur !== 'object') return undefined
    if (typeof s === 'object') {
      if (!Array.isArray(cur)) return undefined
      let n = s.nth
      cur = cur.find(el => nameOf(el) === s.name && n-- === 0)
    } else cur = cur[s]
  }
  return cur
}

const num = (v: unknown) => parseFloat(v as string) || 0
const rgbaOf = (c: Json): Rgba => ({ R: num(c.R), G: num(c.G), B: num(c.B), A: num(c.A) })

/** The LinearColor value inside a color property: LinearColor holds it at Value[0].Value, SlateColor in SpecifiedColor. */
function colorValuePath(node: Json): Step[] | null {
  if (node.StructType === 'LinearColor') return node?.Value?.[0]?.Value && typeof node.Value[0].Value.R !== 'undefined' ? ['Value', 0, 'Value'] : null
  if (node.StructType === 'SlateColor' && Array.isArray(node.Value)) {
    const i = node.Value.findIndex((e: Json) => e?.Name === 'SpecifiedColor' && e?.StructType === 'LinearColor')
    return i >= 0 && typeof node.Value[i]?.Value?.[0]?.Value?.R !== 'undefined' ? ['Value', stepFor(node.Value, i), 'Value', 0, 'Value'] : null
  }
  return null
}

function findColors(node: Json, path: Step[], owner: string, filter: ColorFilter, out: ColorProp[]) {
  if (!node || typeof node !== 'object') return
  if (!Array.isArray(node) && COLOR_NAMES.has(node.Name) && (node.StructType === 'LinearColor' || node.StructType === 'SlateColor')) {
    const inner = colorValuePath(node)
    const label = `${owner} - ${node.Name}`
    if (inner && matchesFilter(label, filter)) out.push({ label, path: [...path, ...inner], rgba: rgbaOf(walk(node, inner)), name: node.Name, structType: node.StructType })
    if (inner) return
  }
  if (Array.isArray(node)) node.forEach((el, i) => { path.push(stepFor(node, i)); findColors(el, path, owner, filter, out); path.pop() })
  else for (const key of Object.keys(node)) { path.push(key); findColors(node[key], path, owner, filter, out); path.pop() }
}

/** a blueprint's or data table's color properties that the filter picks; material vectors travel as parameters instead */
export function readColors(json: Json, filter: ColorFilter): ColorProp[] {
  const out: ColorProp[] = []
  if (isMaterialInstance(json) || !Array.isArray(json?.Exports)) return out
  const first = json.Exports[0]
  if (first?.$type === 'UAssetAPI.ExportTypes.DataTableExport, UAssetAPI' && Array.isArray(first.Table?.Data)) {
    first.Table.Data.forEach((row: Json, i: number) => {
      if (row?.StructType === 'RichTextStyleRow') findColors(row.Value, ['Exports', stepFor(json.Exports, 0), 'Table', 'Data', stepFor(first.Table.Data, i), 'Value'], row.Name, filter, out)
    })
    return out
  }
  json.Exports.forEach((exp: Json, i: number) => {
    if (Array.isArray(exp?.Data)) findColors(exp.Data, ['Exports', stepFor(json.Exports, i), 'Data'], exp.ObjectName || `Export_${i}`, filter, out)
  })
  return out
}

export type ColorResult = 'changed' | 'unchanged' | 'missing'

/** Writes the mod's color into the game's JSON at the same property, when that property is there and differs. */
export function applyColor(json: Json, c: ColorProp): ColorResult {
  const path = c.path
  const target = walk(json, path)
  // the property itself, a few steps up, must still be the same kind of color
  const owner = walk(json, path.slice(0, path.length - (c.structType === 'SlateColor' ? 5 : 3)))
  if (!target || typeof target !== 'object' || typeof target.R === 'undefined' || owner?.Name !== c.name || owner?.StructType !== c.structType) return 'missing'
  const now = rgbaOf(target)
  if (now.R === c.rgba.R && now.G === c.rgba.G && now.B === c.rgba.B && now.A === c.rgba.A) return 'unchanged'
  Object.assign(target, c.rgba)
  return 'changed'
}

if (import.meta.env.DEV) {
  const imp = (ObjectName: string, OuterIndex: number, ClassName: string, ClassPackage = '/Script/Engine') => ({ ObjectName, OuterIndex, ClassName, ClassPackage })
  const tex = (name: string, value: number) => ({ Name: '0', Value: [{ Name: 'ParameterInfo', Value: [{ Name: 'Name', Value: name }] }, { Name: 'ParameterValue', Value: value }] })
  const asset = (imports: object[], value: number, names: string[]) => ({
    NameMap: names, Imports: imports,
    Exports: [{ ClassIndex: -1, CreateBeforeSerializationDependencies: [-3], Data: [{ Name: 'TextureParameterValues', Value: [tex('BaseColor', value)] }] }],
  })
  const game = asset([imp('MaterialInstanceConstant', -4, 'Class'), imp('/Game/T/T_Old', 0, 'Package', '/Script/CoreUObject'), imp('T_Old', -2, 'Texture2D'), imp('/Script/Engine', 0, 'Package')], -3, ['T_Old'])
  const mod = asset([imp('MaterialInstanceConstant', -4, 'Class'), imp('/Game/T/T_New_2', 0, 'Package', '/Script/CoreUObject'), imp('T_New_2', -2, 'Texture2D'), imp('/Script/Engine', 0, 'Package')], -3, ['T_New'])
  const [p] = readModParams(mod, { includes: [], excludes: [] })
  console.assert(typeof p.texture === 'object' && p.texture?.object === 'T_New_2' && p.deps?.[0] === 'CreateBeforeSerializationDependencies', 'a texture parameter names its texture')
  console.assert(portParam(game, p) === 'changed', 'a new texture is carried')
  const at = (game.Exports[0].Data[0].Value[0].Value[1] as { Value: number }).Value
  console.assert(resolveImport(game, at)?.object === 'T_New_2' && game.Imports.length === 6, 'its imports are added to the game asset')
  console.assert(game.NameMap.includes('T_New') && game.NameMap.includes('/Game/T/T_New') && !game.NameMap.includes('T_New_2'), 'names go in as UAssetAPI splits them')
  console.assert((game.Exports[0].CreateBeforeSerializationDependencies as number[]).includes(at), 'the export depends on the new texture like the mod did')
  console.assert(portParam(game, p) === 'unchanged' && game.Imports.length === 6, 'a second port adds nothing')
  console.assert(nameBase('T_X_02') === 'T_X_02' && nameBase('T_X_2') === 'T_X' && nameBase('T_X_0') === 'T_X', 'name numbers follow FName rules')
  // a zero in the game, nonzero in a versioned mod: the carried value is written, its zero flags follow it
  const scalarGame = { Name: '0', OriginalStructHeader: { Fragments: [] }, Value: [{ Name: 'ParameterInfo', Value: [] }, { Name: 'ParameterValue', Value: '+0', IsZero: true }] }
  const scalarMod = { Name: '0', OriginalStructHeader: {}, Value: [{ Name: 'ParameterInfo', Value: [] }, { Name: 'ParameterValue', Value: 1, IsZero: false }] }
  const carried = carryValue(scalarGame, scalarMod)
  console.assert(valueField(carried).Value === 1 && valueField(carried).IsZero === false && carried.OriginalStructHeader === null, 'zero to nonzero: written')
  const color = (r: number) => ({ Name: 'ParameterValue', OriginalStructHeader: { Fragments: [] }, IsZero: r === 0, Value: [{ Name: 'R', Value: r, IsZero: r === 0 }, { Name: 'G', Value: 0, IsZero: true }] })
  const vec = carryValue({ Value: [color(0)] }, { OriginalStructHeader: {}, Value: [color(2)] })
  const v = valueField(vec)
  console.assert(v.IsZero === false && v.OriginalStructHeader === null && v.Value[0].IsZero === false && v.Value[1].IsZero === true, 'a vector rebuilds its flags and header')
  const off = valueField(carryValue({ Value: [color(2)] }, { OriginalStructHeader: {}, Value: [color(0)] }))
  console.assert(off.IsZero === true && off.Value[0].IsZero === true, 'nonzero to zero: flagged zero')
}

/** xtra_native_mod.rs Paint: a parameter's name, and its red, green, and blue */
export type Paint = [string, (number | null)[]]
/** Up to five colors a mod paints with, most used first, one a hue: its color parameters only, since other vectors are masks and offsets. */
export function paintColors(edits: Iterable<{ params: ModParam[]; colors: ColorProp[] }>, native: Paint[] = []): string[] {
  const seen = new Map<number, { n: number; css: string }>()
  const add = (c?: Json) => {
    const raw = (x: unknown) => Math.max(0, num(x) || 0), top = Math.max(raw(c?.R), raw(c?.G), raw(c?.B))
    if (top < 0.02 || top === Infinity) return
    const shown = (x: unknown) => (raw(x) / Math.max(1, top)) ** (1 / 2.2), r = shown(c?.R), g = shown(c?.G), b = shown(c?.B), hi = Math.max(r, g, b), d = hi - Math.min(r, g, b) // brighter than 1 is glow, the hue is what shows
    const hue = d < 0.12 ? -1 : Math.floor(((hi === r ? (g - b) / d + 6 : hi === g ? (b - r) / d + 2 : (r - g) / d + 4) % 6) * 2)
    const had = seen.get(hue)
    if (had) had.n++
    else seen.set(hue, { n: 1, css: `rgb(${[r, g, b].map(x => Math.round(x * 255)).join(' ')})` })
  }
  const paints = (name: string) => /colou?r|tint|emissive|glow/i.test(name)
  for (const e of edits) {
    e.params.filter(p => p.list === 'VectorParameterValues' && paints(p.id.name)).forEach(p => add(valueField(p.entry)?.Value?.[0]?.Value))
    e.colors.forEach(c => add(c.rgba))
  }
  for (const [name, [R, G, B]] of native) if (paints(name)) add({ R, G, B })
  return [...seen.values()].sort((a, b) => b.n - a.n).slice(0, 5).map(x => x.css)
}

if (import.meta.env.DEV) {
  const vec = (name: string, R: number, G: number, B: number) => ({ list: 'VectorParameterValues', id: { name }, entry: { Value: [{ Name: 'ParameterValue', Value: [{ Value: { R, G, B, A: 1 } }] }] } }) as unknown as ModParam
  const got = paintColors([{ params: [vec('Glow_Color', 0, 0, 8), vec('Rim_Tint', 1, 0, 0), vec('Tint2', 0.9, 0, 0), vec('UV_Offset', 0, 1, 0), vec('Color_Off', 0, 0, 0)], colors: [] }])
  console.assert(got.join() === 'rgb(255 0 0),rgb(0 0 255)', 'a mod\'s colors: most used first, glow kept in range, masks and black left out', got)
  console.assert(paintColors([], [['Glow_Color', [0, 0, 8]], ['Rim_Tint', [1, 0, 0]], ['Tint2', [0.9, 0, 0]], ['UV_Offset', [0, 1, 0]], ['Color_Off', [0, 0, 0]]]).join() === got.join(), 'the native reader gives the same colors')
}

/** packages the mod's copy names that the game's lacks, so the mod's copy stays. shortcut: only new references count, changed numbers are not seen */
export function uncarriedPackages(modPackages: Set<string>, game: Json, params: ModParam[]): string[] {
  const have = packageImports(game)
  const carried = new Set(params.flatMap(p => (p.texture && p.texture !== 'unportable' ? [p.texture.package] : [])))
  return [...modPackages].filter(k => !have.has(k) && !carried.has(k))
}

if (import.meta.env.DEV) {
  const pkg = (ObjectName: string) => ({ ObjectName, OuterIndex: 0, ClassName: 'Package', ClassPackage: '/Script/CoreUObject' })
  const game = { Imports: [pkg('/Game/M/M_Body'), pkg('/Game/T/T_Body')] }
  const recolor = packageImports({ Imports: [pkg('/Game/M/M_Body'), pkg('/Game/T/T_Body')] })
  const swapped = packageImports({ Imports: [pkg('/Game/M/M_Glow'), pkg('/Game/T/T_Mine')] })
  const mine = { list: 'TextureParameterValues', id: { name: 'Base' }, entry: {}, texture: { package: '/Game/T/T_Mine', object: 'T_Mine', className: 'Texture2D', classPackage: '/Script/Engine' } } as unknown as ModParam
  console.assert(uncarriedPackages(recolor, game, []).length === 0, 'a recolor points where the game does')
  console.assert(uncarriedPackages(swapped, game, [mine]).join() === '/Game/M/M_Glow', 'a new parent stays, a carried texture does not count')
}
