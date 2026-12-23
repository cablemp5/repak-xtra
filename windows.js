// Finds the newest Windows installer, shows its version and size, and starts it on the download page.
// The page's own link still reaches GitHub if the lookup fails or scripts are off.
async function newestInstaller() {
  const repo = 'cablemp5/repak-xtra'
  const { tag_name: tag, assets, prerelease, draft } = await (await call('https://api.github.com/repos/' + repo + '/releases/latest')).json()
  if (prerelease || draft || !/^v\d+\.\d+\.\d+$/.test(tag)) throw new Error('not a release')
  const name = 'repak-xtra-standard-' + tag + '-windows-setup.exe'
  const url = 'https://github.com/' + repo + '/releases/download/' + tag + '/' + name
  const file = assets.find(a => a.name === name && a.state === 'uploaded' && a.size > 0 && a.browser_download_url === url)
  if (!file) throw new Error('no installer')
  return { tag, url, size: file.size }
}

async function showInstaller() {
  const link = document.querySelector('#download-link'), status = document.querySelector('#download-status')
  let file
  try { file = await cached('installer', newestInstaller) } catch {
    if (status) status.textContent = 'The download could not start by itself. On GitHub, choose the file ending in -windows-setup.exe.'
    return
  }
  for (const info of document.querySelectorAll('[data-file]')) info.textContent = `${file.tag} · Installer · ${(file.size / 1e6).toFixed(1)} MB · `
  if (!link) return
  link.href = file.url
  if (!/Windows NT/.test(navigator.userAgent)) {
    status.textContent = 'repakxtra is a Windows app. Open this page on your PC to install it.'
    return
  }
  // Coming back from the install guide must not download it again
  if (performance.getEntriesByType('navigation')[0]?.type === 'back_forward') return
  document.querySelector('#download-title').textContent = 'Your download is starting'
  // Leaving for the file before the page has loaded cancels the rest of the page
  if (document.readyState !== 'complete') await new Promise(done => addEventListener('load', done, { once: true }))
  location.href = file.url
}
showInstaller()
