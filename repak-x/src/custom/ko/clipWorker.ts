// repakxtra: draws a KO clip's frames off the page's thread, the same pixels record.ts draws there (its workers())
import fontUrl from '../fonts/RefrigeratorDeluxe-Heavy.woff2?url'
import { type Asset, type Material, readWidget } from './model'
import { KO_FONT, drawClear, frameFor, makeScene } from './render'

export type ClipInit = { asset: Asset; materials: [string, Material][]; images: [string, ImageBitmap][]; size: { w: number; h: number }; kills: number; colors: [string, string][] }

let draw: ((t: number) => Uint8ClampedArray) | null = null
self.onmessage = async (e: MessageEvent<{ init: ClipInit } | { id: number; t: number }>) => {
  const d = e.data
  if ('init' in d) {
    try {
      // as koFont.css declares it: the text is measured for its layout, so it must be the same face before the scene is made
      const face = new FontFace(KO_FONT, `url(${fontUrl})`, { weight: '400 900', display: 'block' })
      ;(self as unknown as { fonts: FontFaceSet }).fonts.add(await face.load())
      const { asset, materials, images, size, kills, colors } = d.init
      const scene = makeScene(readWidget(asset), new Map(materials), new Map(images))
      const ctx = new OffscreenCanvas(size.w, size.h).getContext('2d', { willReadFrequently: true }) as unknown as CanvasRenderingContext2D
      const o = { kills, colors: new Map(colors), frame: frameFor(scene.core, size) }
      draw = t => { drawClear(ctx, scene, t, size, o); return ctx.getImageData(0, 0, size.w, size.h).data }
      postMessage({ ready: true })
    } catch (err) { postMessage({ ready: false, error: String(err) }) }
    return
  }
  try {
    const data = draw!(d.t)
    postMessage({ id: d.id, data }, { transfer: [data.buffer] })
  } catch (err) { postMessage({ id: d.id, error: String(err) }) }
}
