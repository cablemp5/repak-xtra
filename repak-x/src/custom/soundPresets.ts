// repakxtra: built-in sounds, recordings already leveled to -16.8 LUFS
import xpOrb from '../assets/builtin-sounds/minecraft-xp-orb.flac'
import pickUp from '../assets/builtin-sounds/minecraft-pick-up.flac'
import osuHit from '../assets/builtin-sounds/osu-hit.flac'
import elimination from '../assets/builtin-sounds/blizzard-elimination.flac'
import pvzKill from '../assets/builtin-sounds/pvz-kill.flac'

/** A built-in sound: `file` is a bundled URL. */
export type Preset = { id: string; name: string; file: string }

export const PRESETS: Preset[] = [
  { id: 'xp-orb', name: 'Minecraft XP Orb', file: xpOrb },
  { id: 'pick-up', name: 'Minecraft Pick up', file: pickUp },
  { id: 'osu-hit', name: 'Osu Hit', file: osuHit },
  { id: 'overwatch-elimination', name: 'Overwatch Elimination', file: elimination },
  { id: 'pvz-kill', name: 'PVZ Kill', file: pvzKill },
]

/** A built-in sound as its file holds it, decoded at 48 kHz. */
export async function renderPreset(p: Preset): Promise<AudioBuffer> {
  const bytes = await (await fetch(p.file)).arrayBuffer()
  const ctx = new AudioContext({ sampleRate: 48000 })
  return ctx.decodeAudioData(bytes).finally(() => void ctx.close())
}
