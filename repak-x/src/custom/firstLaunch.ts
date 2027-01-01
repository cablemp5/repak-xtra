export const ONBOARDED = 'repakxtra.onboarded2'
export const firstLaunch = () => !localStorage.getItem(ONBOARDED)

// A returning player may already have a saved path. Leave it alone until setup starts or is dismissed.
export let resumeStartup: () => void
const startup = new Promise<void>(resolve => { resumeStartup = resolve })
export const waitForSetup = () => firstLaunch() ? startup : Promise.resolve()
