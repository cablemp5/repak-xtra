// repakxtra site: random lobby art, live counts, FAQ links, and the header Download
// The page works the same with this file off.

// Each visit draws different lobby scenes for the art behind the hero shot, the camera and lobby chapters, the QoL band, and the footer, and three skins for the skins chapter (no Iron Man)
{
  const pool = '1014300,1015002,1016501,1016502,1017002,1018300,1018800,1020300,1020308,1021500,1022504,1022506,1022801,1023002,1024303,1024304,1024308,1025300,1025302,1025304,1025502,1026501,1027303,1028301,1029002,1029300,1029303,1029304,1029305,1029503,1030502,1030801,1031301,1031305,1031308,1031309,1032304,1032501,1035303,1036803,1037300,1037304,1038300,1038301,1038304,1038502,1038804,1039503,1039800,1040304,1041304,1042302,1042305,1042306,1044300,1045300,1045301,1046302,1047002,1047302,1047502,1048301,1048302,1048304,1048506,1049300,1050301,1050302,1050508,1052300,1052306,1053300,1053309,1054301,1055500,1055504,1056500,1057002,1057302,1057500,1057801,1059500,1060002,1060302,1060501,1061303,1061500,1062302,1063300,1064300,1065501,1065801,1066300'.split(',')
  for (const slot of ['hero', 'cam', 'lobby', 'qol', 'foot']) {
    const id = pool.splice(Math.floor(Math.random() * pool.length), 1)[0]
    document.documentElement.style.setProperty(`--scene-${slot}`, `url("art/lobbies/${id}.webp")`)
  }
}

// Live counts, repakxtra page only: shown only when the call answers, never a stale or made-up number. Cached in this tab for 5 minutes.
async function cached(key, get) {
  try { const c = JSON.parse(sessionStorage.getItem(key)); if (c && Date.now() - c.t < 300000) return c.v } catch { /* storage off */ }
  const v = await get()
  try { sessionStorage.setItem(key, JSON.stringify({ t: Date.now(), v })) } catch { /* storage off */ }
  return v
}
const call = async url => {
  const r = await fetch(url, { signal: AbortSignal.timeout(6000), credentials: 'omit', referrerPolicy: 'no-referrer' })
  if (!r.ok) throw new Error(`${url} ${r.status}`)
  return r
}
const show = (name, text) => {
  const li = document.querySelector(`[data-live="${name}"]`)
  if (!li) return
  li.querySelector('b').textContent = text
  li.classList.add('on')
}
const n = v => v.toLocaleString('en-US')
if (document.querySelector('[data-live]')) {
  cached('discord', async () => {
    const d = await (await call('https://discord.com/api/v10/invites/C7geHdWBP5?with_counts=true')).json()
    if (!Number.isFinite(d.approximate_member_count) || !Number.isFinite(d.approximate_presence_count)) throw new Error('no counts')
    return [d.approximate_member_count, d.approximate_presence_count]
  }).then(([all, on]) => { show('members', n(all)); show('online', n(on)) }, () => {})
  // App downloads: the Windows zips and installers of every repakxtra release (not checksums, preview kits, or extended- releases)
  cached('downloads', async () => {
    let url = 'https://api.github.com/repos/cablemp5/repak-xtra/releases?per_page=100', sum = 0
    for (let page = 0; url && page < 10; page++) {
      const r = await call(url)
      for (const rel of await r.json()) {
        if (/^extended/.test(rel.tag_name)) continue
        for (const a of rel.assets || []) {
          if (!/-windows(-setup\.exe|\.zip)$/.test(a.name)) continue
          if (!Number.isSafeInteger(a.download_count) || a.download_count < 0) throw new Error('bad count')
          sum += a.download_count
        }
      }
      url = (/<([^>]+)>;\s*rel="next"/.exec(r.headers.get('link') || '') || [])[1]
    }
    if (url) throw new Error('more than 10 pages')
    return sum
  }).then(v => show('downloads', n(v)), () => {})
}

// A link to an FAQ answer (the header's How to buy, a shared #risk) opens it (without this script it still jumps there)
const openFromHash = () => { const d = document.getElementById(location.hash.slice(1)); if (d && d.tagName === 'DETAILS') d.open = true }
openFromHash()
addEventListener('hashchange', openFromHash)


// One violet Buy per view: the header's Buy steps aside while a page Buy is on screen (it always shows without this script)
const header = document.querySelector('.top'), pageBuys = document.querySelectorAll('main .buy'), seenBuys = new Set()
if (header && pageBuys.length) {
  const io = new IntersectionObserver(es => {
    for (const e of es) e.isIntersecting ? seenBuys.add(e.target) : seenBuys.delete(e.target)
    header.classList.toggle('hero-buy-on', seenBuys.size > 0)
    if (!header.classList.contains('io-ready')) requestAnimationFrame(() => requestAnimationFrame(() => header.classList.add('io-ready'))) // the hidden state paints first, so nothing slides on load
  })
  pageBuys.forEach(b => io.observe(b))
}

// Media rises in once as it scrolls into view (styles.css hides .rv only when this script runs and motion is allowed)
document.documentElement.classList.add('js')
const rv = document.querySelectorAll('.rv')
if (rv.length) {
  const io = new IntersectionObserver(es => { for (const e of es) if (e.isIntersecting) { e.target.classList.add('in'); io.unobserve(e.target) } }, { rootMargin: '0px 0px -12% 0px' })
  rv.forEach(el => io.observe(el))
}

// Bigger view: click a screenshot or clip to open it in a dialog; a click anywhere, Esc, or the back gesture closes it
const zoomables = document.querySelectorAll('main .shot-img, main .app-shot')
if (zoomables.length && window.HTMLDialogElement) {
  const lb = document.createElement('dialog')
  lb.className = 'lb'
  lb.setAttribute('aria-label', 'Bigger view, click to close')
  document.body.append(lb)
  lb.addEventListener('click', () => lb.close())
  lb.addEventListener('close', () => lb.replaceChildren())
  for (const el of zoomables) {
    const media = el.matches('.app-shot') ? el.querySelector('img') : el
    el.classList.add('zoomable')
    el.tabIndex = 0
    el.setAttribute('role', 'button')
    el.setAttribute('aria-label', `Show bigger: ${media.getAttribute('alt') || media.getAttribute('aria-label') || 'picture'}`)
    const open = () => {
      const big = media.cloneNode()
      big.removeAttribute('class')
      big.removeAttribute('width')
      big.removeAttribute('height')
      if (big.tagName === 'VIDEO') Object.assign(big, { autoplay: true, muted: true, loop: true, playsInline: true })
      lb.replaceChildren(big)
      lb.showModal()
    }
    el.addEventListener('click', open)
    el.addEventListener('keydown', e => { if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); open() } })
  }
}
