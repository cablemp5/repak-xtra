// repakxtra: a KO prompt mod as the app's own reader gives it (xtra_preview_ko.rs), in the shape model.ts reads UAssetTool's JSON in
import { invoke } from '@tauri-apps/api/core'
import { type Asset, type Material, readMaterial, readWidget } from './model'
import { type Images, type Scene, KO_FONT, makeScene } from './render'

/* eslint-disable @typescript-eslint/no-explicit-any */
type Page = { Package: string; Objects: { Type: string; Name: string; Outer?: number; Properties?: Record<string, any> }[] }
type Read = { widget: Page; materials: Record<string, Page>; textures: [string, number][] }

export function assetOf(page: Page): Asset {
  const Imports: Asset['Imports'] = [], at = new Map<string, number>()
  const imported = (key: string, ObjectName: string, OuterIndex = 0) => {
    let i = at.get(key)
    if (!i) { i = -Imports.push({ ObjectName, OuterIndex, ClassName: '' }); at.set(key, i) }
    return i
  }
  /** an object is its number: the page's own by its place, another package's by an import of it */
  const object = (o: { ObjectName: string; ObjectPath: string }) => {
    const dot = o.ObjectPath.lastIndexOf('.'), pkg = dot < 0 ? o.ObjectPath : o.ObjectPath.slice(0, dot)
    if (pkg === page.Package) return Number(o.ObjectPath.slice(dot + 1)) + 1
    const name = o.ObjectName.replace(/^[^']*'|'$/g, '').split(/[.:]/).pop() ?? ''
    return imported(`${o.ObjectPath}|${name}`, name, imported(pkg, pkg))
  }
  const prop = (key: string, v: any): any => {
    const [, Name = key, slot] = /^(.*)\[(\d+)\]$/.exec(key) ?? []
    const as = (type: string, Value: any) => ({ $type: `${type}PropertyData`, Name, ArrayIndex: Number(slot ?? 0), Value })
    if (v === null) return as('Object', 0)
    if (Array.isArray(v)) return as('Array', v.map(x => prop(Name, x)))
    if (typeof v !== 'object') return as('Plain', v)
    if (typeof v.ObjectPath === 'string') return as('Object', object(v))
    if (v.Times && v.Values) return as('MovieSceneFloatChannel', v)
    if ('R' in v && 'Hex' in v && Object.keys(v)[0] === 'R') return as('LinearColor', v)
    return as('Struct', list(v))
  }
  const list = (o: Record<string, any> | undefined) => Object.entries(o ?? {}).map(([k, v]) => prop(k, v))
  const Exports = page.Objects.map(o => ({ ObjectName: o.Name, ClassIndex: imported(`class ${o.Type}`, o.Type), OuterIndex: (o.Outer ?? -1) + 1, Data: list(o.Properties) }))
  return { Imports, Exports }
}

/** null: not read here (off, or something in it is not known in full), so the caller reads it the longer way */
export async function readOwn(modPath: string): Promise<Scene | null> {
  try {
    const bytes = await invoke<ArrayBuffer>('xtra_ko_read', { modPath })
    return bytes.byteLength ? await sceneOf(bytes) : null
  } catch (e) {
    console.warn('KO preview: not read by the app itself, so the longer way:', e)
    return null
  }
}

export async function sceneOf(bytes: ArrayBuffer): Promise<Scene> {
  const font = document.fonts.load(`50px "${KO_FONT}"`).catch(() => undefined) // layout needs the font
  let at = 4 + new DataView(bytes).getUint32(0, true)
  const r: Read = JSON.parse(new TextDecoder().decode(new Uint8Array(bytes, 4, at - 4)))
  const images: Images = new Map(), materials = new Map<string, Material>(Object.entries(r.materials).map(([path, page]) => [path, readMaterial(assetOf(page))]))
  const pictures = r.textures.map(([path, size]) => { const png = new Blob([new Uint8Array(bytes, at, size)], { type: 'image/png' }); at += size; return createImageBitmap(png).then(b => { images.set(path, b) }) })
  await Promise.all([font, ...pictures])
  return makeScene(readWidget(assetOf(r.widget)), materials, images)
}

if (import.meta.env?.DEV) {
  const a = assetOf({ Package: '/Game/W', Objects: [
    { Type: 'WidgetTree', Name: 'WidgetTree', Properties: { RootWidget: { ObjectName: "Image'W:WidgetTree.Img'", ObjectPath: '/Game/W.1' } } },
    { Type: 'Image', Name: 'Img', Outer: 0, Properties: { ColorAndOpacity: { R: 1, G: 0.5, B: 0, A: 1, Hex: 'FFBC00' }, 'Shear[1]': 2, Brush: { ResourceObject: { ObjectName: "Texture2D'T'", ObjectPath: '/Game/T.0' } }, Slot: null } },
  ] })
  const w = readWidget(a), l = w.layers.get('Img')
  console.assert(w.root === 'Img' && l?.kind === 'image' && l.brush?.path === '/Game/T' && l.brush.name === 'T' && l.props['Shear#1'] === 2 && w.roles[0]?.rgba.G === 0.5, 'nativeRead: a widget as the tool gives it', w)
}
