// Ordinary links still reach GitHub if the release lookup fails or scripts are off.
async function windowsDownload() {
  const repo = 'cablemp5/repak-xtra'
  const response = await fetch('https://api.github.com/repos/' + repo + '/releases/latest', {
    credentials: 'omit', referrerPolicy: 'no-referrer', signal: AbortSignal.timeout(6000)
  })
  if (!response.ok) return
  const { tag_name: tag, assets, prerelease, draft } = await response.json()
  if (prerelease || draft || !/^v\d+\.\d+\.\d+$/.test(tag)) return
  for (const suffix of ['-setup.exe', '.zip']) {
    const name = 'repak-xtra-standard-' + tag + '-windows' + suffix
    const file = assets.find(a => a.name === name && a.state === 'uploaded' && a.size > 0)
    if (!file) continue
    const url = 'https://github.com/' + repo + '/releases/download/' + tag + '/' + name
    if (file.browser_download_url !== url) continue
    const zip = suffix === '.zip'
    const format = zip ? 'ZIP' : 'Installer'
    for (const link of document.querySelectorAll('[data-windows]')) {
      link.href = url
      link.setAttribute('aria-label', 'Download repakxtra ' + tag + ' for Windows from GitHub (' + format + ')')
      if (!link.closest('.top')) link.querySelector('.buy-label').textContent = 'Download for Windows'
    }
    for (const info of document.querySelectorAll('[data-file]')) {
      info.textContent = tag + ' · ' + format + ' · ' + (file.size / 1e6).toFixed(1) + ' MB · '
    }
    const guide = document.querySelector('#installer')
    if (guide && !location.hash && !guide.open) guide.open = !zip
    document.addEventListener('click', event => {
      if (!event.target.closest('[data-windows]') || event.defaultPrevented) return
      const help = document.querySelector('#after-download')
      help.querySelector('span').textContent = zip
        ? 'Close Marvel Rivals. Right-click the ZIP, choose Extract All, then open repakxtra.exe in the extracted folder.'
        : 'Close Marvel Rivals, open the setup file in Downloads, then follow the installer.'
      help.hidden = false
      help.scrollIntoView({block: 'nearest'})
    })
    return
  }
}
windowsDownload().catch(() => { /* Keep the GitHub release links. */ })
