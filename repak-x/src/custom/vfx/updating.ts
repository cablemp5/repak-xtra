import { devSeed, rawVerdictOf, verdictOf } from '../brokenMods'
import { modStem } from '../loadoutIdentity'
import { noticeKey, reasonHash } from '../updateDismiss'

export const fileKey = (p: string) => modStem(p.replace(/\\/g, '/')).toLowerCase()
export const fileName = (p: string) => p.replace(/\\/g, '/').split('/').pop() ?? p

/** a Blueprint or widget by its file name or its Blueprints folder, but a KO prompt or an Animation Blueprint (xtra_never_touch.rs is_blueprint, the same rule) */
const isBlueprint = (file: string) => {
  const path = file.replace(/\\/g, '/').toLowerCase()
  const [, name] = /([^/]*)\.(?:uasset|umap|uexp|ubulk|uptnl)$/.exec(path) ?? []
  return name !== undefined && !/^(?:wbp_battle_kill|abp|t|m|mi|mf|sk|sm|ns|ne|img)_|(?:abp|animbp)$/.test(name)
    && (/^(?:w?bp|bpi)_|bp$/.test(name) || path.includes('/blueprints/'))
}

/** whether the updater can update a mod (VFX, material or KO prompt); a Blueprint mod, or one that may crash for what no update rebuilds, is never offered one */
export const canUpdateVfx = (d?: { category?: string; files?: string[] } | null, path?: string, action: 'update' | 'check' = 'update') => {
  const v = path !== undefined ? rawVerdictOf(path) : undefined
  return (action === 'check' || !v?.usmapWait) && !v?.offOnly && !v?.neverTouch && v?.kind !== 'broken' && !d?.files?.some(isBlueprint) && (
    d?.category === 'VFX' || Boolean(d?.files?.some(f => /^(mi_|wbp_battle_kill_).*\.uasset$/i.test(fileName(f)))) || v?.kind === 'vfx')
}

if (import.meta.env.DEV) {
  console.assert(!canUpdateVfx({ category: 'VFX', files: ['/Game/Marvel/MI_Glow.uasset', '/Game/Marvel/BP_Effect.uasset'] }), 'no Update on a mixed Blueprint')
  console.assert(canUpdateVfx({ category: 'VFX', files: ['/Game/Marvel/Blueprints/ABP_Skin.uasset'] }), 'an Animation Blueprint still updates')
  console.assert(canUpdateVfx({ category: 'VFX' }) && canUpdateVfx({ category: 'Texture', files: ['Marvel\\Content\\X\\mi_Body_Glow.uasset'] }), 'VFX or a material instance')
  console.assert(!canUpdateVfx({ category: 'Texture', files: ['a/T_Body.uasset', 'a/MI_Body.uexp', 'a/Mission_MI_01.bnk'] }) && !canUpdateVfx(undefined), 'no material instance')
  console.assert(canUpdateVfx({ category: 'UI', files: ['Marvel/Content/Marvel/UI/Blueprints/Battle/Custom/1026/WBP_Battle_Kill_1026_V3.uasset'] }), 'a KO prompt')
  const glow = 'Marvel/Content/Marvel/VFX/Materials/MI_Glow.uasset'
  for (const f of ['Marvel/UI/WBP_HeroHud.uasset', 'Marvel\\Blueprints\\BP_Lobby.uexp', 'Marvel/1026001_ChildBP.uasset', 'Marvel/Flames_BP.uasset', 'BPI_Settings.uasset', 'Marvel/UI/Blueprints/Battle/HeroHud.uasset'])
    console.assert(!canUpdateVfx({ category: 'VFX', files: [glow, f] }), `${f}: a Blueprint mod is never offered an update`)
  for (const f of ['Marvel/Post_1026001_LobbyAB.uasset', 'Marvel/ABP_1026.uasset', 'Marvel/ABP_1026_BP.uasset', 'Marvel/1026_AnimBP.uasset', 'Marvel/1026_ABP.uasset', 'Marvel/T_Flames_BP.uasset', 'Marvel/BP_Notes.txt', 'Marvel/Blueprints/T_Hud.uasset'])
    console.assert(canUpdateVfx({ category: 'Mesh', files: [glow, f] }), `${f}: not a Blueprint mod`)
  // a mod whose notice the user dismissed is offered no more than its verdict allows: the badge goes, Turn off only stays
  if (devSeed) {
    const vfx = ['Marvel/Content/Marvel/VFX/Particles/NS_Hit.uasset', 'Marvel/Content/Marvel/VFX/Materials/MI_Hit.uasset']
    const p = 'C:/G/~mods/Mesh_9999999_P.pak', b = 'C:/G/~mods/Gone_9999999_P.pak'
    const restore = devSeed([{ path: p, kind: 'risky', reason: 'x', offOnly: true, stamp: 's' }, { path: b, kind: 'broken', reason: 'x', stamp: 'u' }],
      { [noticeKey(p)]: { stamp: 's', kind: 'risky', reason: reasonHash('x') }, [noticeKey(b)]: { stamp: 'u', kind: 'broken', reason: reasonHash('x') } })
    console.assert(verdictOf(p) === undefined && rawVerdictOf(p)?.offOnly === true, 'dismissed: no badge, the verdict kept')
    console.assert(!canUpdateVfx({ category: 'Mesh', files: ['Marvel/Content/Marvel/Characters/1026/MI_Body.uasset'] }, p), 'a dismissed off-only mesh mod is never offered Update')
    console.assert(verdictOf(b) === undefined && rawVerdictOf(b)?.kind === 'broken' && !canUpdateVfx({ category: 'VFX', files: vfx }, b), 'nor a dismissed Broken one')
    restore()
    const wait = devSeed([{ path: p, kind: 'vfx', reason: 'Waiting for mappings', usmapWait: 1 }], {})
    console.assert(!canUpdateVfx({ category: 'VFX', files: vfx }, p), 'the context menu cannot update while mappings are missing')
    console.assert(canUpdateVfx({ category: 'VFX', files: vfx }, p, 'check'), 'the context menu can still check a mod that is waiting')
    wait()
  }
}
