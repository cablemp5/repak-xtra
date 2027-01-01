// repakxtra: Rotate in 3D's special materials, each built the way the game's master builds it from the slot's material file
import * as THREE from 'three/webgpu'
import {
  float, vec2, vec3, vec4, texture, uv, dot, max, pow, saturate, mix, smoothstep, step, normalize, reflect, abs, atan, clamp,
  floor, fract, time, cameraPosition, positionWorld, positionLocal, normalLocal, normalWorld, normalView, positionView, tangentWorld, luminance, normalMap, uniform, attribute, userData,
} from 'three/tsl'
import { maskClip, num, vec, col, galaxyLayer, normalTex, CHARACTER, NO_RIM, type Mat, type Tex, type Node, type Kit } from './toon'

function recordPan(rates: Set<number> | undefined, u: number, v: number, angle: number) {
  const c = Math.cos(angle), s = Math.sin(angle)
  rates?.add(u * c - v * s).add(u * s + v * c)
}

export function flameSheet(m: Mat, noise: Tex, mask: Tex, tile: Tex, edge: Tex, still: boolean, clock?: Node, rates?: Set<number>) {
  const u = uv().x, v = float(1).sub(uv().y)
  const phase = (clock ?? (still ? float(0) : time)).mul(num(m, ['Frequency'], 1))
  function pan(tex: Tex, key: string, x: number, y: number, atX: Node, atY: Node) {
    const get = (part: string, axis: string, d: number) => num(m, [key + part + '-' + axis, key + part + '\u2014' + axis], d)
    const angle = num(m, [key + 'Rotator'], 0) * Math.PI * 2, cs = Math.cos(angle), sn = Math.sin(angle)
    const speed = num(m, ['Frequency'], 1)
    recordPan(rates, speed * get('Speed', 'U', 0), -speed * get('Speed', 'V', 0), angle)
    const a = atX.mul(get('Tiling', 'U', 1)).add(x).add(phase.mul(get('Speed', 'U', 0)))
    const b = atY.mul(get('Tiling', 'V', 1)).add(y).sub(phase.mul(get('Speed', 'V', 0)))
    return texture(tex, vec2(a.mul(cs).sub(b.mul(sn)), float(1).sub(a.mul(sn).add(b.mul(cs))))).r
  }
  const drift = pan(noise, 'FireTEX_UV', .13, .31, u, v)
  const flex = drift.sub(.5).mul(num(m, ['WpoDistort'], .25)).mul(v)
  const x = u.add(flex)
  const streak = pan(tile, '（BLACK）FireTEX02', .23, .64, x, v)
  const detail = pan(noise, 'FireTEX_Detail', .57, .12, x, v)
  const wave = pan(mask, 'Mask_TEX01', .41, .07, x, v)
  const border = texture(edge, uv()).r.mul(num(m, ['Mask_TEX02_Multiply'], 1))
  const root = smoothstep(0, .16, v), tip = float(1).sub(smoothstep(.62, 1, v))
  const field = drift.mul(.43).add(detail.mul(.27)).add(wave.mul(.30))
  const body = field.mul(.71).add(streak.mul(.29)).mul(.88).add(.095)
  const heat = saturate(body.sub(v.mul(v).mul(num(m, ['Outer-Subtract_UP'], .7) * .69))).mul(root).mul(tip).mul(border)
  const shade = (k: string) => {
    const c = vec(m, [k], [0, .7, 1])
    return col(c.map(z => z / Math.max(1, ...c.slice(0, 3))))
  }
  let c = shade('Outer-A')
  for (const [a, b, k] of [[.28, .43, 'Outer-B'], [.43, .54, 'Middle-A'], [.54, .74, 'Middle-B-BInner-A'], [.74, .98, 'Inner-B']] as const)
    c = mix(c, shade(k), smoothstep(a, b, heat))
  const facing = saturate(float(1).sub(abs(dot(normalView, normalize(positionView)))))
  const alpha = smoothstep(.29, .62, heat).mul(mix(.025, .64, smoothstep(.32, .9, facing))).mul(mix(.42, 1, smoothstep(.18, .8, wave)))
  const mat = new THREE.MeshBasicNodeMaterial({ transparent: true, depthWrite: false, side: THREE.DoubleSide })
  const anchored = v.mul(root).mul(num(m, ['WP_Strength'], .1))
  mat.positionNode = positionLocal.add(normalLocal.mul(anchored).mul(drift.sub(.47))).add(vec3(flex.mul(anchored), 0, 0))
  mat.colorNode = vec4(c.mul(heat.mul(2.4).add(.9)), 1)
  mat.opacityNode = alpha
  mat.emissiveNode = c.mul(alpha).mul(heat).mul(.88)
  mat.mrtNode = NO_RIM
  mat.forceSinglePass = true
  mat.userData.order = 3
  mat.userData.fire = true
  return mat
}

/** A static switch of the instance, else `d` (the kit writes only the switches an instance sets itself). */
const on = (m: Mat, name: string, d: boolean) => m.Parameters?.Switches?.[name] ?? d
const translucent = (m: Mat) => /Translucent|Additive/.test(m.BlendMode ?? '') || Boolean(m.Parameters?.IsTranslucent)
const smooth01 = (x: Node) => smoothstep(0, 1, saturate(x))
/** uv turned by `deg` degrees about the middle of the tile. */
const turned = (p: Node, deg: number) => {
  if (!deg) return p
  const a = (deg * Math.PI) / 180, c = Math.cos(a), s = Math.sin(a), q = p.sub(0.5)
  return vec2(q.x.mul(c).sub(q.y.mul(s)), q.x.mul(s).add(q.y.mul(c))).add(0.5)
}
/** An equirect image read along a world direction. */
const along = (t: NonNullable<Tex>, R: Node) => {
  t.wrapS = THREE.RepeatWrapping
  t.needsUpdate = true
  return texture(t, vec2(atan(R.x.negate(), R.z).div(Math.PI * 2), float(1).sub(clamp(R.y, -1, 1).acos().div(Math.PI)))).rgb
}

export const isCrystal = (m: Mat) => /^M_(Common|\d+)_(Crystal|Gem)/i.test(m.Parent ?? '') && !/^M_Common_Crystal$/i.test(m.Parent ?? '')
export const isFoxTail = (m: Mat) => /^M_\d+FoxTail$/i.test(m.Parent ?? '') && Boolean(m.Textures?.SequencesTex)
export const isFlipbook = (m: Mat) => Boolean(m.Textures?.SequencesTex) && num(m, ['USequences'], 0) > 0 && num(m, ['VSequences'], 0) > 0
export const isHairCard = (m: Mat, name: string) => translucent(m) && (
  /eyeshadow|translucent/i.test(m.Parent ?? '') && /hair/i.test(name + ' ' + (m.Parent ?? '')) ||
  (/translucent/i.test(m.Parent ?? '') && Boolean(m.Textures?.BaseColor && m.Textures.OpacityMask) &&
    !/(^|_)(head|face|eye\w*|teeth|tooth|lash\w*|brow\w*|tongue|mouth)(_|\d|$)/i.test(name)))
export const isEyeShadow = (m: Mat) => /fakeeyeshadow/i.test(m.Parent ?? '')
export const isEyeGlint = (m: Mat) => /eyes?highlight|simpleglass.*eye/i.test(m.Parent ?? '')

/** the crystal master: lit like a plain surface, with cube-map and rim glints scaled by the brightness mask; no refraction, as the master has none */
export function crystalMaterial(m: Mat, t: { diffuse: Tex; normal: Tex; cube: Tex; base: Tex; dia: Tex; rimLine: Tex }, fx: Record<string, Tex>, masked: boolean, clock?: Node, drift?: Set<number>) {
  const mat = new THREE.MeshStandardNodeMaterial()
  if (t.normal) mat.normalNode = normalMap(normalTex(t.normal), uniform(new THREE.Vector2(1, -1)))
  const V = normalize(cameraPosition.sub(positionWorld)), N = normalWorld
  const edge = saturate(float(1).sub(saturate(dot(N, V))))
  const d = t.diffuse ? texture(t.diffuse, uv()) : vec4(1)
  const albedo = d.rgb.mul(col(vec(m, ['BaseColor'], [1, 1, 1]).map(x => Math.min(x, 1))))
  mat.colorNode = albedo
  mat.roughnessNode = float(0.5)
  mat.metalnessNode = float(0)
  const mask = t.base ? texture(t.base, uv()) : vec4(1)
  let extra: Node = vec3(0)
  if (t.cube) {
    const env = along(t.cube, reflect(V.negate(), N))
    const w = num(m, ['cubeMapWidth', 'CubeMapWidth'], 0.8)
    const shape = mix(mask.r, 1, pow(max(edge, 1e-4), w <= 0.01 ? 1 : w).mul(mask.r).mul(0.3))
    extra = env.div(env.add(1)).mul(shape).mul(num(m, ['cubeMapStrength', 'CubeMapStrength'], 0.7))
    if (t.dia) { // the facets: the same sky along a second normal, as one brightness in the crystal's color
      const n2 = texture(t.dia, uv()).rgb.mul(2).sub(1)
      const N2 = normalize(N.add(tangentWorld.mul(n2.x)).add(normalize(N.cross(tangentWorld)).mul(n2.y)))
      extra = extra.add(col(vec(m, ['Cyr_BaseColor'], [1, 1, 1]).map(x => Math.min(x, 1))).mul(saturate(luminance(along(t.cube, reflect(V.negate(), N2))))))
    }
  }
  const [rr = 1, rg = 1, rb = 1] = vec(m, ['RimLightColor'], [1, 1, 1]), top = Math.max(rr, rg, rb, 1e-4)
  const rimShape = t.rimLine ? texture(t.rimLine, uv()).r : pow(max(edge, 1e-4), Math.max(num(m, ['RimFresnelPower'], 5), 1.5))
  extra = extra.add(col([rr / top, rg / top, rb / top]).mul(rimShape).mul(Math.max(num(m, ['RimRange'], 0.4), 0) * Math.min(top, 1)))
  const e = num(m, ['EmissionWeight'], 0.4), hi = num(m, ['Cyr_Base_High'], e), lo = num(m, ['Cyr_Base_Low'], e)
  const bright = pow(max(mask.g, 1e-8), num(m, ['Cyr_DarkNum'], 0.5)).mul(hi).add(lo)
  let glow: Node = albedo.add(extra.mul(bright))
  if (fx.GalaxyTex1) glow = glow.add(galaxyLayer(m, fx, clock, drift))
  mat.emissiveNode = glow
  if (masked) { mat.opacityNode = d.a; mat.alphaTest = maskClip(m) }
  mat.mrtNode = CHARACTER
  return mat
}

/** the flipbook frame at the master's rate, one frame faded into the next, read inside each cell */
function sheet(m: Mat, seq: NonNullable<Tex>, local: Node, speed: number, clock: Node, rates?: Set<number>) {
  const U = Math.max(1, Math.round(num(m, ['USequences'], 1))), W = Math.max(1, Math.round(num(m, ['VSequences'], 1)))
  const N = U * W, P = Math.max(N - num(m, ['LastBlankNumber'], 0), 1)
  const rate = num(m, ['BP_PlaySpeed'], speed) * .25 * N / P
  rates?.add(rate)
  const pos = fract(clock.mul(rate)).mul(P)
  const cell = (i: Node) => vec2(i.mod(U).add(local.x).div(U), floor(i.div(U)).add(local.y).div(W))
  const a = floor(pos), b = a.add(1).mod(P)
  return mix(texture(seq, cell(a)), texture(seq, cell(b)), fract(pos))
}

/** the three-step ramp flipbook masters color with: each Step, softened by its Smooth, hands over to the next color */
function steps(m: Mat, x: Node, prefix = '') {
  const s = (i: number, d: number, ds: number) => smooth01(float(num(m, [`${prefix}Step${i}`], d)).sub(x).div(Math.max(num(m, [`${prefix}Step${i}_Smooth`], ds), 1e-5)))
  const s1 = s(1, 1, 0.1), s2 = s(2, 0.6, 0.1), s3 = s(3, 0.06, 0.1)
  return { s1, s2, s3, b1: saturate(s1.sub(s2)), b2: saturate(s2.sub(s3)), b3: saturate(s3) }
}

/** The liner color: a gradient across the mesh's own UV (turned by LinerColorRotate) between LinerColor02 and 01. */
function liner(m: Mat) {
  const r = (num(m, ['LinerColorRotate'], 0) * Math.PI) / 180, o = vec(m, ['LinerColor_Offset&Softness'], [1, 1, 0.5, 0.5])
  const q = dot(uv().sub(0.5), vec2(Math.cos(r), -Math.sin(r))).add(0.5)
  const w = smooth01(float(o[0]).sub(q).div(Math.max(o[1], 1e-5)))
  const lightness = num(m, ['Lightness'], 0)
  const tone = lightness ? pow(max(saturate(q), 1e-5), lightness) : step(1e-5, q)
  return { color: mix(col(vec(m, ['LinerColor02'], [0, 0, 0])), col(vec(m, ['LinerColor01'], [1, 1, 1])), w).mul(tone), q }
}

/** The length fade along the mesh's V (Linear_A, Linear_B and their hardness). */
function lengthFade(m: Mat, c: Node) {
  const a = saturate(c.sub(1).add(num(m, ['Linear_A'], 1)).div(Math.max(num(m, ['Linear_A_Hardness'], 0.2), 1e-5)))
  const b = saturate(float(num(m, ['Linear_B'], 1)).sub(c).div(Math.max(num(m, ['Linear_B_Hardness'], 0.2), 1e-5)))
  return { a, b }
}

function effect(color: Node, alpha: Node, m: Mat, cut: boolean) {
  const mat = new THREE.MeshBasicNodeMaterial({ side: m.TwoSided ? THREE.DoubleSide : THREE.FrontSide })
  if (cut) { // an opaque or masked effect: its glow as the color, cut where it fades out
    mat.colorNode = vec4(color, 1)
    mat.opacityNode = alpha
    mat.alphaTest = maskClip(m)
  } else { // a translucent one: added on top as light
    mat.colorNode = vec4(color.mul(alpha), 1)
    mat.transparent = true
    mat.depthWrite = false
    mat.blending = THREE.AdditiveBlending
  }
  mat.emissiveNode = cut ? color : color.mul(alpha)
  mat.mrtNode = NO_RIM
  mat.userData.fire = true // casts no shadow, takes no rim
  return mat
}

/** fox tail flame: two turned flipbook copies, lit only where they overlap. shortcut: its flow noise and fire rim are not drawn, no textures exported */
export function foxTailMaterial(m: Mat, seq: NonNullable<Tex>, clock = time, rates?: Set<number>) {
  seq.wrapS = seq.wrapT = THREE.RepeatWrapping
  seq.needsUpdate = true
  const tile = vec(m, ['UVS_BaseTexture'], [1, 0.9, 0, 0]), scope = num(m, ['UseRepeatTile_Scope'], 0.55), sharp = num(m, ['UseRepeatTile_Sharpness'], 1)
  const layer = (key: string, d: number[]) => {
    const o = vec(m, [key], d)
    const p = fract(turned(uv().mul(vec2(tile[0], tile[1])).add(vec2(tile[2], tile[3]).mul(clock)).add(vec2(o[0], o[1])), o[2]))
    recordPan(rates, tile[2], tile[3], o[2] * Math.PI / 180)
    const s = sheet(m, seq, p, 2.5, clock, rates)
    const win = (e: Node) => saturate(float(1).sub(abs(float(0.5).sub(e)).mul(scope)).mul(sharp))
    return s.g.add(s.a).mul(0.5).mul(win(p.x)).mul(win(p.y))
  }
  const x = saturate(float(1).sub(layer('UV_OffsetR_BaseTexture', [-0.25, 0.1, 180, 0]).mul(layer('UV_OffsetR_BaseTexture02', [0.25, 0.1, 180, 0]))))
  const k = steps(m, x), c = (i: number, d: number[]) => col(vec(m, [`Step${i}Color`], d))
  const stepColor = c(1, [0, 0.75, 0.75]).mul(saturate(float(1).sub(k.s2))).add(c(2, [0, 1, 1]).mul(k.b2)).add(c(3, [0, 1, 1]).mul(k.b3))
  const l = liner(m), v = uv().y
  const fres = max(abs(float(1).sub(max(dot(normalView, normalize(positionView.negate())), 0))), 1e-5)
  const f5 = pow(fres, 5)
  const edgeGlow = vec3(f5.mul(4.95).add(0.05), f5.mul(3.1812).add(0.0321), f5.mul(0.3352).add(0.0034))
  const tip = vec3(0, 3.82805, 4).mul(saturate(pow(fres, 1.5).mul(0.96).add(0.04).mul(7).sub(3))).mul(smooth01(v.sub(0.4).mul(1.66667)))
  const sum = edgeGlow.add(tip).add(l.color.mul(stepColor).mul(saturate(l.q.add(0.5)))).mul(num(m, ['EmissiveColorStrength'], 1))
  const color = mix(sum, vec3(luminance(sum)), num(m, ['FX_DesaturationDiss', 'FX_Desaturation'], 0.4))
  const f = lengthFade(m, v), strength = num(m, ['Linear_Strength'], 1)
  if (translucent(m)) return effect(color, f.a.mul(f.b).pow(2).mul(strength), m, false)
  const sm = (e: Node) => e.mul(e).mul(float(3).sub(e.mul(2)))
  return effect(color, sm(f.a).mul(sm(f.b)).mul(strength).sub(0.0834), m, true)
}

/** a flipbook effect: the sheet's green drives a tint or the step ramp, cut by length fade and mask. shortcut: no dissolve, depth fade or vertex offset */
export function flipbookMaterial(m: Mat, seq: NonNullable<Tex>, mask: Tex, hasVertexColor: boolean, clock = time, rates?: Set<number>) {
  const tile = vec(m, ['UVS_BaseTexture'], [1, 1, 0, 0]), o = vec(m, ['UV_OffsetR_BaseTexture'], [0, 0, 0, 0])
  const local = turned(uv().mul(vec2(tile[0], tile[1])).add(vec2(o[0], o[1])), o[2])
  const p = pow(max(sheet(m, seq, local, 3, clock, rates).g, 1e-7), num(m, ['SequencesTex_Power'], 1)).mul(num(m, ['SequencesTex_Strength'], 1))
  let color: Node, alpha: Node
  if (on(m, 'Use3Smooth', true)) {
    const k = steps(m, float(1).sub(p)), c = (i: number, d: number[]) => vec(m, [`Step${i}Color`], d)
    const first = on(m, 'UsePureColor', true) ? saturate(float(1).sub(k.s2)) : k.b1
    color = col(c(1, [1, 0, 0])).mul(first).add(col(c(2, [0, 1, 0])).mul(k.b2)).add(col(c(3, [0, 0, 1])).mul(k.b3)).mul(c(3, [0, 0, 1, 1])[3] ?? 1)
    alpha = saturate(k.b1.mul(num(m, ['Step1_Alpha'], 1)).add(k.b2.mul(num(m, ['Step2_Alpha'], 1))).add(k.b3.mul(num(m, ['Step3_Alpha'], 1))))
  } else {
    alpha = saturate(p)
    color = col(vec(m, ['BaseColor'], [1, 1, 1])).mul(alpha)
  }
  if (on(m, 'UseLinerColor', true)) color = color.mul(liner(m).color)
  color = color.mul(num(m, ['EmissiveColorStrength'], 1))
  if (on(m, 'UseLinearMask', true)) {
    const f = lengthFade(m, on(m, '13LinearMaskRotate', false) ? uv().x : uv().y)
    alpha = alpha.min(smooth01(f.a).mul(smooth01(f.b)).mul(num(m, ['Linear_Strength'], 1)))
  }
  if (mask && on(m, 'UseMask', false)) {
    const mt = vec(m, ['UV_TilingR_Mask'], [1, 1, 0, 0]), ms = vec(m, ['UV_S_O_Mask'], [0, 0, 0, 0])
    recordPan(rates, ms[0], ms[1], mt[2] * Math.PI / 180)
    const muv = turned(uv().mul(vec2(mt[0], mt[1])).add(vec2(ms[2], ms[3])).add(vec2(ms[0], ms[1]).mul(clock)), mt[2])
    alpha = alpha.mul(pow(max(texture(mask, muv).g, 1e-7), num(m, ['Mask_Power'], 1)).mul(num(m, ['Mask_Strength'], 1)))
  }
  const see = translucent(m)
  if (see && hasVertexColor) alpha = alpha.mul(attribute('color', 'vec4').a)
  return effect(color, saturate(alpha), m, !see)
}

/** a translucent hair card: the hair recipe, blended by its opacity mask over opaque hair, writing no depth */
export function asHairCard(mat: InstanceType<typeof THREE.MeshStandardNodeMaterial>, base: Tex, opacity: Tex) {
  mat.transparent = true
  mat.depthWrite = false
  mat.alphaTest = 0
  mat.opacityNode = opacity ? texture(opacity, uv()).r : base ? texture(base, uv()).a : float(1)
  mat.userData.fire = true // casts no shadow
  mat.userData.order = 2
  return mat
}

const FUR_LAYERS = 12
/** the fur coat as shells pushed out along the normals, each kept where its strand pattern stands higher. shortcut: no combing, density or growth maps */
export function furShells(kit: Kit, mesh: InstanceType<typeof THREE.Mesh>, m: Mat, make: () => InstanceType<typeof THREE.MeshStandardNodeMaterial>, pattern: Tex, ldtg: Tex) {
  if (!mesh.parent || !pattern) return
  pattern.wrapS = pattern.wrapT = THREE.RepeatWrapping
  pattern.needsUpdate = true
  const len = num(m, ['FurLength'], 3) * 0.01, tile = vec(m, ['UV_Scale'], [11, 11])
  const skinned = (mesh as { isSkinnedMesh?: boolean }).isSkinnedMesh
  // one material for every layer, its height and cut-off read from the layer: a material each had three build the same shader twelve times
  const mat = make()
  mat.positionNode = positionLocal.add(normalLocal.mul((ldtg ? texture(ldtg, uv()).r : float(1)).mul(userData('furHeight', 'float'))))
  mat.opacityNode = texture(pattern, uv().mul(vec2(tile[0], tile[1]))).r
  mat.alphaTestNode = userData('furCut', 'float')
  mat.userData.fire = true // casts no shadow
  kit.owned.push(mat)
  for (let i = 1; i <= FUR_LAYERS; i++) {
    const t = i / FUR_LAYERS
    const shell = skinned ? new THREE.SkinnedMesh(mesh.geometry, mat) : new THREE.Mesh(mesh.geometry, mat)
    if (skinned) shell.bind(mesh.skeleton, mesh.bindMatrix)
    shell.position.copy(mesh.position); shell.quaternion.copy(mesh.quaternion); shell.scale.copy(mesh.scale)
    shell.frustumCulled = false
    Object.assign(shell.userData, { furHeight: len * t, furCut: t * 0.9, layerOf: mesh })
    mesh.parent.add(shell)
  }
}

/** the eye shadow: one flat ShadowColor, its strength from the card's UV toward its sides and height, whichever is lower */
export function eyeShadowMaterial(m: Mat) {
  const mat = new THREE.MeshBasicNodeMaterial({ transparent: true, depthWrite: false, side: THREE.DoubleSide })
  const range = (x: Node, lo: number, hi: number) => saturate(x.sub(lo).div(Math.max(hi - lo, 1e-3)))
  const w = smoothstep(0, 1, range(abs(uv().x.mul(2).sub(1)), num(m, ['WidthRangeMin'], 0), num(m, ['WidthRangeMax'], 1)))
  const h = range(uv().y, num(m, ['HeightRangeMin'], 0), num(m, ['HeightRangeMax'], 1))
  const hh = mix(smoothstep(0, 1, h), pow(max(h, 1e-5), num(m, ['HeightLinearPower'], 2.2)), num(m, ['Height - UseLinearGradient', 'Height_UseLinearGradient'], 0))
  const flip = (x: Node, k: number) => (k > 0 ? float(1).sub(x) : x)
  const alpha = flip(w, num(m, ['ReverseWidth'], 0)).min(flip(hh, num(m, ['ReverseHeight'], 0))).mul(num(m, ['Height - TotalOpacity', 'Height_TotalOpacity'], 1))
  mat.colorNode = vec4(col(vec(m, ['ShadowColor'], [0, 0, 0])), saturate(alpha))
  mat.emissiveNode = vec3(0)
  mat.mrtNode = NO_RIM
  mat.userData.fire = true
  return mat
}

/** the eye's catchlight: a white glint from its mask, added over the eye. shortcut: steady, the master also slides and dims it */
export function eyeGlintMaterial(m: Mat, mask: Tex) {
  // Instances that clear HighlightMask to null disable the catchlight.
  if (!mask) return new THREE.MeshBasicMaterial({ visible: false })
  const mat = new THREE.MeshBasicNodeMaterial({ transparent: true, depthWrite: false, blending: THREE.AdditiveBlending, side: THREE.DoubleSide })
  const o = vec(m, ['UVOffset'], [0, 0, 0])
  const k = texture(mask, vec2(uv().x.add(o[0]).mul(num(m, ['TileX'], 1)), uv().y.add(o[1]).mul(num(m, ['TileY'], 1)))).r.mul(num(m, ['HighlightIntensity'], 1))
  mat.colorNode = vec4(vec3(k).mul(num(m, ['Opacity_HighLight'], 0.5)), 1)
  mat.emissiveNode = vec3(0)
  mat.polygonOffset = true
  mat.polygonOffsetFactor = mat.polygonOffsetUnits = -4
  mat.mrtNode = NO_RIM
  mat.userData.fire = true
  mat.userData.order = 1
  return mat
}

if (import.meta.env.DEV) {
  const hidden = eyeGlintMaterial({}, null)
  console.assert(hidden.visible === false, 'missing eye highlight mask stays hidden')
  hidden.dispose()
  const dummy = new THREE.Texture()
  const glint = eyeGlintMaterial({}, dummy)
  console.assert(glint.visible === true, 'eye highlight mask stays visible')
  glint.dispose()
  dummy.dispose()
}
