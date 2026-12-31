// repakxtra: the main window and the services only it runs, apart from main.tsx so the other windows never load them
import App from './App'
import { launchCode } from './custom/laterScreens'
import { startPreviews } from './custom/previews'
import StartedOk from './custom/startedOk' // an update keeps its rollback until the window has rendered
import ZipMoveGate from './custom/ZipMove' // a ZIP copy's move to the installed app, in place of the app

startPreviews()

export { launchCode }
export default function MainWindow() {
  return <><ZipMoveGate><App /></ZipMoveGate><StartedOk /></>
}
