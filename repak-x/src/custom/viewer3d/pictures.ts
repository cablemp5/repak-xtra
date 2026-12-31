/** A view's pictures: each file is decoded once, however many textures read it, and kept until the view closes. */
export function pictureStore<T extends { close: () => void }>(decode: (file: string, wanted: () => boolean) => Promise<T | null>, live: () => boolean) {
  const pictures = new Map<string, Promise<T>>(), open: T[] = []
  let closed = false
  const load = async (file: string) => {
    const image = await decode(file, () => !closed && live())
    if (image && !closed) { open.push(image); return image }
    image?.close() // it came after the view closed, so nothing else would close it
    throw new Error('closed')
  }
  return {
    get(file: string) {
      if (!pictures.has(file)) pictures.set(file, load(file))
      return pictures.get(file)!
    },
    close() { closed = true; open.splice(0).forEach(i => i.close()) },
  }
}

if (import.meta.env.DEV) void (async () => {
  let made = 0, shut = 0
  const store = pictureStore(async (_, wanted) => { await null; if (!wanted()) return null; made++; return { close: () => { shut++ } } }, () => true)
  const [a, b] = await Promise.all([store.get('a'), store.get('a')])
  console.assert(a === b && made === 1 && shut === 0, 'pictures: two textures of one file share one decode', made, shut)
  store.close(); store.close()
  console.assert(shut === 1, 'pictures: a view closes each picture once', shut)
  let late = 0, land = () => {}
  const gone = pictureStore(() => new Promise<{ close: () => void }>(f => { land = () => f({ close: () => { late++ } }) }), () => true)
  const refused = gone.get('a').then(() => false, () => true)
  gone.close(); land()
  console.assert(await refused && late === 1, 'pictures: one decoded after the view closed is closed at once', late)
})()
