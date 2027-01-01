import { restoreSounds, revertSounds, soundTarget, storeSound, withSound, encodeWav } from './SoundsScreen'
import screen from './SoundsScreen.tsx?raw'

if (import.meta.env.DEV) {
  const row = screen.slice(screen.indexOf('className={`snd-slot'), screen.indexOf('</ul>', screen.indexOf('className={`snd-slot')))
  console.assert(row.includes('snd-audition') && !/snd-progress|role="progressbar"|<ProgressBar|<GlideFill/.test(row), 'playing a sound draws no bar on its row')
  console.assert(/head=\{phase === 'stop' \? playhead : undefined\}/.test(row) && screen.includes('playhead.current.style.left ='), 'the open waveform keeps its marker, moved with the sound')
  const planes = [Float32Array.of(0.5, -2, 1), Float32Array.of(0, 0.25, -1)]
  const sound = { numberOfChannels: 2, length: 3, sampleRate: 48000, getChannelData: (c: number) => planes[c] ?? new Float32Array() } as Pick<AudioBuffer, 'numberOfChannels' | 'length' | 'sampleRate' | 'getChannelData'>
  const told = (frames?: number) => { const w = encodeWav(sound, frames); return [new DataView(w.buffer).getUint32(40, true), ...new Int16Array(w.buffer, 44)].join() }
  console.assert(told() === '12,16383,0,-32767,8191,32767,-32767' && told(2) === '8,16383,0,-32767,8191' && told(4) === '16,16383,0,-32767,8191,32767,-32767,0,0', 'a sound is saved up to its limit, and a last part frame is silent')
  type Ipc = { invoke: (cmd: string, args?: { path: string; slot: string }) => Promise<unknown> }
  const ipc = (globalThis as unknown as { __TAURI_INTERNALS__: Ipc }).__TAURI_INTERNALS__
  const original = ipc.invoke
  const paths: string[] = []
  const stamp = { size: 3, modified: 1, volume: 4, file: '99999999999999999', parts: [null, null, null] }
  const checked: string[] = []
  const target = (typed = '') => soundTarget(typed, () => true)
  try {
    ipc.invoke = async cmd => { throw new Error(cmd) }
    console.assert(await target().then(() => false, () => true), 'an unavailable folder cannot become a free name')
    let finish!: (paths: string[]) => void
    let current = true
    ipc.invoke = () => new Promise<string[]>(resolve => { finish = resolve })
    const delayed = soundTarget('A', () => current)
    current = false
    finish(['A_P.pak'])
    console.assert(await delayed === undefined, 'editing the name discards the slow lookup before any stamp or replacement')
    ipc.invoke = async (cmd, args) => {
      if (cmd === 'sounds_installed') return paths
      if (cmd === 'xtra_file_stamp' && args) { checked.push(args.path); return stamp }
      throw new Error(cmd)
    }
    console.assert((await target())?.name === 'Sound Mod 1' && (await target())?.name === 'Sound Mod 1', 'cancelling reserves no name')
    paths.push('C:/mods/Sound Mod 1_9999999_P.pak')
    console.assert((await target('  '))?.name === 'Sound Mod 2', 'a completed install advances the suggestion')
    paths.push('C:/mods/Sub/!Sound Mod 2_P.pak.bak_repak')
    console.assert((await target())?.name === 'Sound Mod 3' && !checked.length, 'the next completed install counts even when disabled')
    const taken = (await target('Sound Mod 2'))?.replace
    console.assert(taken?.name === 'Sound Mod 2' && taken.path === paths[1] && checked[0] === taken.path && taken.expect === stamp, 'the typed name, destination, and copy stay together')
    console.assert((await target('My name'))?.name === 'My name', 'a free typed name stays unchanged')
    let release!: () => void
    const stamping = new Promise<void>(resolve => {
      ipc.invoke = async cmd => {
        if (cmd === 'sounds_installed') return paths
        resolve()
        await new Promise<void>(go => { release = go })
        return stamp
      }
    })
    current = true
    const staleStamp = soundTarget('Sound Mod 2', () => current)
    await stamping
    current = false
    release()
    console.assert(await staleStamp === undefined, 'renaming while reading the file identity discards the old destination')
    ipc.invoke = async cmd => cmd === 'sounds_installed' ? paths : null
    console.assert(await target('Sound Mod 1').then(() => false, () => true), 'a missing copy cannot become an unguarded update')

    const cleared: string[] = []
    ipc.invoke = async (cmd, args) => {
      if (cmd === 'sounds_state') return { names: { a: 'Chime.wav', b: 'Unreadable', c: 'Locked' }, edits: { a: { start: 1, end: 2, db: 3 } } }
      if (cmd === 'sounds_source' && args?.slot !== 'b') return new Uint8Array([4, 8, 12]).buffer
      if (cmd === 'sounds_clear' && args) {
        cleared.push(args.slot)
        if (args.slot === 'a') return
      }
      throw new Error(cmd)
    }
    const newest: Record<string, number> = { empty: 1 }
    const { removed, failed } = await revertSounds(['a', 'b', 'c', 'empty'].map(id => ({ id, name: id, group: 'test', seconds: 1, sounds: [] })), newest, 2)
    console.assert(newest.empty === 1 && newest.a === 2 && !newest.b && !newest.c, 'Clear all keeps an earlier Undo for an already reverted slot and records only successful removals')
    console.assert(cleared.join() === 'a,c' && failed.length === 2, 'a failed backup or an empty slot never triggers a delete')
    console.assert(removed.length === 1 && removed[0]?.name === 'Chime.wav' && new Uint8Array(await removed[0].wav.arrayBuffer()).join() === '4,8,12' && removed[0].edit?.db === 3, 'Undo keeps the exact name, whole upload, and trim only for successfully reverted sounds')
    const slot = { id: 'a', name: 'a', group: 'test', seconds: 1, sounds: [] }, trim = { start: 1, end: 2, db: 3 }
    let had: unknown = ['Mine.wav', trim]
    const calls: string[] = []
    ipc.invoke = async cmd => {
      calls.push(cmd)
      if (cmd === 'sounds_saved') return had
      if (cmd === 'sounds_source') return new Uint8Array([4, 8]).buffer
      if (cmd === 'sounds_set') return 2.5
      throw new Error(cmd)
    }
    const first = await storeSound(slot, 'New.wav', new Uint8Array(), undefined, true)
    console.assert(calls.join() === 'sounds_saved,sounds_source,sounds_set' && first.seconds === 2.5, 'a save asks about its own slot only, and keeps the old upload before it goes')
    console.assert(first.old?.name === 'Mine.wav' && first.old.now === 'New.wav' && first.old.edit?.db === 3 && first.old.wav.size === 2, 'Undo gets the replaced upload with its name and trim')
    had = null; calls.length = 0
    console.assert((await storeSound(slot, 'New.wav', new Uint8Array(), undefined, true)).old === null && calls.join() === 'sounds_saved,sounds_set', 'an empty slot has nothing to undo')
    const before = { names: { a: 'Old.wav', b: 'B.wav' }, edits: { a: trim, b: trim }, seconds: { a: 9, b: 1 }, can_play_original: true }
    const now = withSound(before, 'a', 'New.wav', undefined, 2.5)
    console.assert(now.names.a === 'New.wav' && !('a' in now.edits) && now.seconds.a === 2.5 && now.edits.b === trim && now.names.b === 'B.wav' && now.can_play_original, 'a new sound starts whole and the other slots stay')
    console.assert(withSound(before, 'a', 'x', trim, null).edits.a === trim && !('a' in withSound(before, 'a', 'x', trim, null).seconds), 'Undo brings the trim back')
    const batch = ['saved', 'failed', 'replaced', 'changed'].map(id => ({ slot: { id, name: id, group: 'test', seconds: 1, sounds: [] }, name: id, wav: new Blob() }))
    const eligible = new Set(['saved', 'failed', 'changed'])
    const attempts: string[] = []
    const { retry, kept } = await restoreSounds(batch, slot => eligible.has(slot.id), async ({ name }) => {
      attempts.push(name)
      if (name === 'changed') eligible.delete(name)
      return name === 'saved'
    })
    console.assert(attempts.join() === 'saved,failed,changed' && kept === 2 && retry.length === 1 && retry[0]?.name === 'failed', 'Retry excludes successes and newer edits made before or during Undo')
  } finally {
    ipc.invoke = original
  }
}
