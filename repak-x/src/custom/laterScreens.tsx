// The main window's screens and dialogs most starts never open, in the order their code loads once the Library shows
import { firstLaunch } from './firstLaunch'
import { later, soon } from './later'
import { readBisect } from './crashBisect'
import { launchView } from './loadoutStore'

export const LoadoutsHome = later(() => import('./LoadoutsScreen'))
export const SettingsPanel = later(() => import('../components/SettingsPanel'))
export const InstallModPanel = later(() => import('./InstallPanel'))
export const SetupPanel = later(() => import('./SetupPanel').then(m => ({ default: m.SetupPanel })))
export const BlenderDialog = later(() => import('./SetupPanel').then(m => ({ default: m.BlenderDialog })))
export const ConflictsPanel = later(() => import('./ConflictsPanel'))
export const ToolsPanel = later(() => import('../components/ToolsPanel'))
export const SoundsScreen = later(() => import('./SoundsScreen'))
export const KoEditor = later(() => import('./ko/KoEditor'))
export const UpdateModModal = later(() => import('./UpdateModDialog'))
export const UpdateAppModal = later(() => import('./UpdateDialogs').then(m => ({ default: m.UpdateModal })))
export const ChangelogModal = later(() => import('./UpdateDialogs').then(m => ({ default: m.WhatsNewModal })))
export const CreditsPanel = later(() => import('../components/CreditsPanel'))
export const ShortcutsHelpModal = later(() => import('../components/ShortcutsHelpModal'))
export const Guides = later(() => import('./Guides'))
export const MergeSoundsWindow = later(() => import('./MergeSoundsWindow'))
export const BisectPanel = later(() => import('./BisectPanel'))
export const FirstRun = later(() => import('./FirstRun'))
export const UpdaterPanel = later(() => import('./vfx/VfxUpdaterWindow').then(m => ({ default: m.VfxUpdaterPanel })))
/** Update and Check in the right-click menu, with the updater's whole pipeline. */
export const vfxQuick = () => import('./vfx/quick')
soon(vfxQuick)

const VIEWS: Partial<Record<string, { get: () => Promise<unknown> }>> = { home: LoadoutsHome, sounds: SoundsScreen, ko: KoEditor, updater: UpdaterPanel }
/** The code this start shows first: its tab, the welcome, or a crash test left open. Read before the first render. */
export const launchCode = () => [VIEWS[launchView], firstLaunch() && FirstRun, readBisect() && BisectPanel].flatMap(part => part ? [part.get()] : [])
