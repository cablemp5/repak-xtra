import { RELEASE_PREFIX } from './edition'
// repakxtra: repakxtra's own version, bumped per repakxtra release; the Repak X version it is built on still comes from Cargo
export const REPAKXTRA_VERSION = '1.1.0'

/** which copy this is: dev from Vite, test from a -Test build; the app name's color and the version line mark both */
export const BUILD: 'dev' | 'test' | '' = import.meta.env.DEV ? 'dev' : import.meta.env.VITE_REPAKXTRA_TEST === '1' ? 'test' : ''
if (BUILD) document.documentElement.dataset.build = BUILD

/** The header's and Credits' version line: "v0.3.1 by cable" (dev and test copies add "dev build" or "test build", unless Release look is on). */
export const versionTag = () => `v${REPAKXTRA_VERSION}${BUILD && document.documentElement.dataset.build === BUILD ? ` ${BUILD} build` : ''} by cable`

/** the newest app release from the GitHub list, since releases/latest skips pre-releases and the list does not */
export async function latestRelease(): Promise<{ tag_name: string; body?: string } | null> {
  const res = await fetch('https://api.github.com/repos/cablemp5/repak-xtra/releases?per_page=30', { headers: { Accept: 'application/vnd.github.v3+json' } })
  if (!res.ok) return null
  const list: { tag_name: string; body?: string; draft?: boolean }[] = await res.json()
  const parts = (t: string) => t.slice(RELEASE_PREFIX.length).split('.').map(Number)
  const newer = (a: string, b: string) => { const x = parts(a), y = parts(b); const i = x.findIndex((n, k) => n !== y[k]); return i >= 0 && x[i] > y[i] }
  return list.filter(r => !r.draft && r.tag_name.startsWith(RELEASE_PREFIX) && /^\d+\.\d+\.\d+$/.test(r.tag_name.slice(RELEASE_PREFIX.length))).reduce<typeof list[0] | null>((best, r) => (!best || newer(r.tag_name, best.tag_name) ? r : best), null)
}
