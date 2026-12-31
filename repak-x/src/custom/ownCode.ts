// The app's own update and scan code (xtra_switches.rs): which of it runs, and whether UAssetTool may do what it declines
import { invoke } from '@tauri-apps/api/core'
import { APP_NAME } from './edition'

type OwnCode = { updates: boolean; scans: boolean; fallback: boolean }
export const ownCode = () => invoke<OwnCode | null>('xtra_own_code').catch(() => null).then(c => c ?? { updates: false, scans: false, fallback: true })

/** the setting's name, in Settings and wherever a mod is left alone because of it */
export const TOOL_FALLBACK = `Use UAssetTool for what ${APP_NAME} cannot do`
