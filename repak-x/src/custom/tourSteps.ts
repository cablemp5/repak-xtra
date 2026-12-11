// repakxtra: the tour: six steps for a newcomer, each showing the view its target lives in; a missing target centers the tip
import { openLoadout, setView } from './loadoutStore'

export type Placement = 'top' | 'bottom' | 'left' | 'right'
export type TourStep = { target: string; title: string; description: string; placement: Placement; onEnter?: () => void }

const home = () => { openLoadout(null); setView('home') }

export const TOUR_STEPS: TourStep[] = [
  {
    target: '[data-tour="view-tabs"]',
    title: 'Your mods live here',
    description: 'Loadouts are sets of mods that switch on together. Library lists every mod you installed.',
    placement: 'bottom',
    onEnter: home,
  },
  {
    target: '[data-loadout], .lo-first-run',
    title: 'Switch a loadout on',
    description: 'Turn on the switch, then start the game. Open the card to add or remove mods.',
    placement: 'right',
    onEnter: home,
  },
  {
    target: '[data-tour="add-mod-btn"]',
    title: 'Get more mods',
    description: 'Download a mod from Nexus Mods, then drop the file on this window or press Install.',
    placement: 'bottom',
    onEnter: () => setView('library'),
  },
  {
    target: '[data-tour="vfx-updater-btn"]',
    title: 'Tools for your mods',
    description: 'Mod Updater fixes mods after a game update. KO Editor recolors KO prompts, Sound Editor replaces game sounds, and Galacta Converter makes mods Project Galacta compatible.',
    placement: 'bottom',
    onEnter: home,
  },
  {
    target: '[data-tour="setup-btn"]',
    title: 'Mod not showing?',
    description: 'Setup checks what the game needs to load mods and installs anything missing.',
    placement: 'bottom',
    onEnter: home,
  },
  {
    target: '[data-tour="launch-btn"]',
    title: 'Play',
    description: 'Launch starts Marvel Rivals with your mods. Settings plays this tour again.',
    placement: 'bottom',
    onEnter: home,
  },
]
