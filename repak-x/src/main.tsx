import './custom/storageCarryOver' // repakxtra: settings saved under the old key prefix, before any module reads them
import './custom/devStorage' // repakxtra: the dev copy loads the app's saved loadouts; the app keeps that copy
import './custom/buildMark' // repakxtra: test and dev copies color every window's taskbar icon
import './dev/mockBackend' // repakxtra: fake backend for the browser preview, inert in the app
import React, { lazy, Suspense } from 'react'
import ReactDOM from 'react-dom/client'
import './custom/windowStyles' // repakxtra: the main window's styles, at their place in the cascade
import './custom/keyboardClickables' // repakxtra: keyboard use, dialog focus, and F3 work in every window
import './custom/dialogFocus'
import './custom/fpsMeter'
// repakxtra: each secondary window's code loads only in that window, so the main window never parses it
const GalactaWindow = lazy(() => import('./custom/GalactaWindow')) // repakxtra
import CrashScreen from './custom/CrashScreen' // repakxtra
const AssetExplorerPage = lazy(() => import('./modules/asset-explorer/AssetExplorerPage'))
import './custom/theme.css' // repakxtra: theme for every window, last so it wins the cascade
import './custom/assetExplorer.css' // repakxtra: the Asset Explorer window in that theme
import './custom/uiPrefs' // repakxtra: UI scale and optional controls in every window
import './custom/smoothCaret' // repakxtra: the gliding caret in every text field
import './custom/segSlide' // repakxtra: the sliding pill on every segmented bar
import './custom/dropdownGlide' // repakxtra: moving highlights in every dropdown and menu
import './custom/idlePause' // repakxtra: looping videos and animations pause while the window is in the background

// Disable default browser context menu
document.addEventListener('contextmenu', (e) => {
  e.preventDefault();
});

const rootElement = document.getElementById('root')

if (!rootElement) {
  throw new Error('Root element #root not found')
}

// Secondary windows share this bundle and are told apart by their route.
// Adding one here also means adding it to SECONDARY_WINDOW_ROUTES in
// index.html, which is what dismisses the splash overlay for them.
const SECONDARY_WINDOWS: { route: string; view: () => JSX.Element }[] = [
  { route: '/galacta', view: () => <GalactaWindow /> }, // repakxtra
  { route: 'asset-explorer', view: () => <AssetExplorerPage /> },
]

const secondary = SECONDARY_WINDOWS.find(w => window.location.href.includes(w.route))
const render = (view: React.ReactNode) => ReactDOM.createRoot(rootElement).render(
  <React.StrictMode>
    {/* repakxtra: never a blank window. MainWindow reports its start inside, so an update that crashes at start still rolls back */}
    <CrashScreen>{view}</CrashScreen>
  </React.StrictMode>,
)

const Failed = ({ error }: { error: unknown }): never => { throw error }
if (secondary) render(<Suspense fallback={null}>{secondary.view()}</Suspense>)
else import('./mainWindow').then(async ({ default: MainWindow, launchCode }) => {
  // what this start shows first is here before the first render, so it never shows an empty tab
  const needed = launchCode()
  if (needed.length) await Promise.allSettled(needed)
  render(<MainWindow />)
}).catch(error => render(<Failed error={error} />))
