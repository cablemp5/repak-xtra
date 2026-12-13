import * as THREE from 'three/webgpu'

type Group = InstanceType<typeof THREE.Group>
type Bone = InstanceType<typeof THREE.Bone>
type MatrixElements = [number, number, number, number, number, number, number, number,
  number, number, number, number, number, number, number, number]
type Vector = InstanceType<typeof THREE.Vector3>
export type Crop = [number, number, number, number, number] // target, yaw and distance
export type DanceClip = { clip: InstanceType<typeof THREE.AnimationClip>; frames: number }

// Borrowed lobby idles can have the same joint names but very different limb lengths.
export function fittedLegs(bones: Map<string, Bone>, tracks: { b: string; rt: number[] }[]) {
  const rest = new Map(tracks.map(t => [t.b.toLowerCase(), t.rt]))
  let spans = 0, changed = 0, legs = 0, original = 0
  for (const child of ['calf_l', 'foot_l', 'calf_r', 'foot_r', 'lowerarm_l', 'hand_l', 'lowerarm_r', 'hand_r', 'spine_02', 'spine_03', 'head']) {
    const bone = bones.get(child), source = rest.get(child)
    if (!bone || source?.length !== 3) continue
    const mesh = bone.position.length(), idle = Math.hypot(...source)
    if (!(mesh > 0 && idle > 0)) continue
    spans++
    if (Math.abs(idle - mesh) > .05 * mesh) changed++
    if (/^(calf|foot)_/.test(child)) { legs += mesh; original += idle }
  }
  return spans >= 6 && changed >= 2 && original > 0 ? legs / original : undefined
}

export function portrait(bones: Map<string, Bone>) {
  const head = bones.get('head'), pelvis = bones.get('pelvis')
  if (!head || !pelvis) return
  const rest = head.getWorldQuaternion(new THREE.Quaternion()).invert()
  const pos = (bone: Bone) => bone.getWorldPosition(new THREE.Vector3())
  const spine = pos(head).y - pos(pelvis).y
  return (model?: Group): Crop => {
    const h = pos(head), p = pos(pelvis), center = h.clone().lerp(p, .5)
    const direction = new THREE.Vector3(0, 0, 1).applyQuaternion(head.getWorldQuaternion(new THREE.Quaternion()).multiply(rest))
    const size = Math.max(.45, h.y - p.y, spine * .9)
    const yaw = Math.atan2(direction.x, direction.z)
    const lo = p.y - .55 * size, hi = h.y + .47 * size
    const crop: Crop = [center.x, (lo + hi) / 2 - .035 * (hi - lo), center.z, yaw, (hi - lo) * 85 / 36 + size * .3]
    if (!model) return crop
    const sn = Math.sin(yaw), cs = Math.cos(yaw), aspect = 640 / 905
    const band: number[] = [], v = new THREE.Vector3()
    let top = -Infinity
    model.updateMatrixWorld(true)
    model.traverseVisible((mesh: InstanceType<typeof THREE.Mesh>) => {
      if (!mesh.isMesh || mesh.material.visible === false) return
      const { index, attributes } = mesh.geometry
      const seen = index && new Uint8Array(attributes.position.count)
      for (let i = 0; i < (index ?? attributes.position).count; i++) {
        const id = index ? index.getX(i) : i
        if (seen?.[id]) continue
        if (seen) seen[id] = 1
        mesh.getVertexPosition(id, v).applyMatrix4(mesh.matrixWorld).sub(center)
        if (!Number.isFinite(v.x + v.y + v.z) || v.y + center.y < lo) continue
        top = Math.max(top, v.y + center.y)
        band.push(cs * v.x - sn * v.z, v.y + center.y, sn * v.x + cs * v.z)
      }
    })
    if (!band.length) return crop
    // Match the kit's headroom, including creatures whose spine extends forward.
    const ceiling = Math.max(hi, Math.min(top + .03 * size, h.y + .8 * Math.max(size, h.distanceTo(p))))
    let height = ceiling - lo, offset = 0
    const anchor = ((lo + ceiling) / 2 - h.y) / height - .035
    // Solve the projected top plane for frame height, keeping the head at the same relative height.
    let minHeight = height
    for (let i = 0; i < band.length; i += 3) {
      const above = band[i + 1]! - h.y + .47 * (band[i + 2]! - size * .3) * 36 / 85
      minHeight = Math.max(minHeight, above / (.47 + anchor))
    }
    const step = Math.max(1, Math.floor(band.length / 60000))
    const widths = new Float64Array(Math.ceil(band.length / (3 * step)))
    for (let pass = 0; pass <= 4; pass++) {
      const y = h.y + anchor * height, distance = height * 85 / 36 + size * .3
      crop[0] = center.x + cs * offset
      crop[1] = y
      crop[2] = center.z - sn * offset
      crop[4] = distance
      if (pass === 4) break
      // Match Blender's middle 90% so outstretched hands don't dictate the crop.
      let count = 0
      for (let i = 0; i < band.length; i += 3 * step) {
        const scale = 85 / 36 / Math.max(.05, distance - band[i + 2]!)
        widths[count++] = (band[i]! - offset) * scale / aspect
      }
      widths.sort()
      const edge = Math.floor(count / 20), left = widths[edge]!, right = widths[count - 1 - edge]!
      const zoom = (right - left) / 1.05
      if (!Number.isFinite(zoom) || (zoom <= 1.01 && height >= minHeight)) break
      if (zoom > 1.01) offset += (left + right) * .5 * height * aspect
      height = Math.max(minHeight, height * zoom)
    }
    return crop
  }
}

export function studioLights(scene: Group, rig: (InstanceType<typeof THREE.Light> | null)[], yaw: number, dance: boolean) {
  for (const l of rig) if (l) l.intensity *= (dance ? .12 : .81) * (l.isHemisphereLight ? .45 : 1)
  const sn = Math.sin(yaw), cs = Math.cos(yaw)
  const lamp = (color: number, power: number, x: number, y: number, z: number) => {
    const light = new THREE.DirectionalLight(color, power)
    light.position.set(cs * x + sn * z, y, cs * z - sn * x)
    scene.add(light, light.target)
    rig.push(light)
  }
  lamp(0xe9efff, dance ? 2.22 : .4, -.55, .6, 1)
  lamp(0xddeaff, dance ? 1 : .11, .8, .1, .6)
  lamp(0xc5e5ff, dance ? 1.05 : .12, .75, .25, -.9)
  const sky = new THREE.HemisphereLight(0xfffaff, 0xd5ddff, dance ? 1.03 : .23)
  scene.add(sky)
  rig.push(sky)
}

// Skin only indexed points with the shared bone palette. Invisible slots can share a vertex buffer.
function points(mesh: InstanceType<typeof THREE.Mesh>, ids: Uint32Array, inside: (box: InstanceType<typeof THREE.Box3>, matrix: MatrixElements, world: MatrixElements) => boolean) {
  const v: Vector = new THREE.Vector3()
  if (!mesh.isSkinnedMesh || mesh.morphTargetInfluences?.length) {
    return (visit: (p: Vector) => void) => {
      for (const id of ids) visit(mesh.getVertexPosition(id, v).applyMatrix4(mesh.matrixWorld))
    }
  }
  const { position, skinIndex, skinWeight } = mesh.geometry.attributes
  const xyz = new Float32Array(ids.length * 3)
  const bone = new Uint32Array(ids.length * 4), weight = new Float32Array(ids.length * 4)
  // Every skinned position is a blend of positions from its influencing bones.
  const groups = new Map<number, { box: InstanceType<typeof THREE.Box3>; vertices: number[] }>()
  const exact: number[] = []
  ids.forEach((id, i) => {
    v.fromBufferAttribute(position, id).applyMatrix4(mesh.bindMatrix).toArray(xyz, i * 3)
    let sum = 0
    v.fromArray(xyz, i * 3)
    for (let j = 0; j < 4; j++) {
      const b = skinIndex.getComponent(id, j) * 16
      const w = Math.fround(skinWeight.getComponent(id, j))
      bone[i * 4 + j] = b
      weight[i * 4 + j] = w
      if (!w) continue
      sum = w < 0 ? NaN : sum + w
      let group = groups.get(b)
      if (!group) {
        group = { box: new THREE.Box3(), vertices: [] }
        groups.set(b, group)
      }
      group.box.expandByPoint(v)
      group.vertices.push(i)
    }
    if (!(Math.abs(sum - 1) <= 1e-6)) exact.push(i)
  })
  const world = new THREE.Matrix4(), transform = new THREE.Matrix4()
  const seen = new Uint32Array(ids.length)
  let pose = 0
  return (visit: (p: Vector) => void) => {
    world.multiplyMatrices(mesh.matrixWorld, mesh.bindMatrixInverse)
    const m = mesh.skeleton.boneMatrices
    pose++
    const measure = (id: number) => {
      if (seen[id] === pose) return
      seen[id] = pose
      const i = id * 3, k = id * 4
      const x = xyz[i], y = xyz[i + 1], z = xyz[i + 2]
      if (x === undefined || y === undefined || z === undefined) throw new Error('Incomplete dance geometry')
      v.set(0, 0, 0)
      for (let j = k; j < k + 4; j++) {
        const w = weight[j], b = bone[j]
        if (!w) continue
        if (b === undefined || b + 15 >= m.length) throw new Error('Invalid dance joint')
        v.x += w * (m[b] * x + m[b + 4] * y + m[b + 8] * z + m[b + 12])
        v.y += w * (m[b + 1] * x + m[b + 5] * y + m[b + 9] * z + m[b + 13])
        v.z += w * (m[b + 2] * x + m[b + 6] * y + m[b + 10] * z + m[b + 14])
      }
      visit(v.applyMatrix4(world))
    }
    exact.forEach(measure)
    for (const [b, group] of groups) {
      if (b + 15 >= m.length) throw new Error('Invalid dance joint')
      transform.multiplyMatrices(world, transform.fromArray(m, b))
      if (!inside(group.box, transform.elements, world.elements)) group.vertices.forEach(measure)
    }
  }
}

// Fit the four frustum planes over all source poses once, then save the result with the tracks.
export async function danceCrop(root: Group, mixer: InstanceType<typeof THREE.AnimationMixer>, clips: DanceClip[], yaw: number, check: () => void): Promise<Crop> {
  const rigs = new Set<{ update(): void }>()
  const parts: ReturnType<typeof points>[] = []
  const sn = Math.sin(yaw), cs = Math.cos(yaw), fy = 85 / 18 * 1.095, fx = fy * 905 / 640
  let left = -Infinity, right = -Infinity, top = -Infinity, bottom = -Infinity
  const planes = [[sn - cs * fx, 0, cs + sn * fx], [sn + cs * fx, 0, cs - sn * fx], [sn, fy, cs], [sn, -fy, cs]] as const
  const inside = ({ min, max }: InstanceType<typeof THREE.Box3>, e: MatrixElements, world: MatrixElements) => {
    let i = 0
    for (const [x, y, z] of planes) {
      const u = x * e[0] + y * e[1] + z * e[2], v = x * e[4] + y * e[5] + z * e[6], w = x * e[8] + y * e[9] + z * e[10]
      const far = u * (u > 0 ? max.x : min.x) + v * (v > 0 ? max.y : min.y) + w * (w > 0 ? max.z : min.z)
        + x * e[12] + y * e[13] + z * e[14]
      const offset = x * world[12] + y * world[13] + z * world[14]
      // Weight normalization affects the bone projection before world translation.
      const bound = far + 1.01e-6 * (1 + Math.abs(far - offset))
      if (!(bound < (i === 0 ? left : i === 1 ? right : i === 2 ? top : bottom))) return false
      i++
    }
    return true
  }
  root.traverse((mesh: InstanceType<typeof THREE.Mesh>) => {
    if (!mesh.isMesh || !mesh.visible || !mesh.material.visible) return
    const g = mesh.geometry
    const ids = g.index ? Uint32Array.from(new Set<number>(g.index.array)) : Uint32Array.from({ length: g.attributes.position.count }, (_, i) => i)
    if (mesh.isSkinnedMesh && !mesh.morphTargetInfluences?.length) rigs.add(mesh.skeleton)
    parts.push(points(mesh, ids, inside))
  })
  const include = (v: Vector) => {
    const x = (cs * v.x - sn * v.z) * fx, y = v.y * fy, z = sn * v.x + cs * v.z
    left = Math.max(left, z - x)
    right = Math.max(right, z + x)
    top = Math.max(top, z + y)
    bottom = Math.max(bottom, z - y)
  }
  let start = performance.now()
  for (const { clip, frames } of clips) {
    mixer.stopAllAction()
    mixer.clipAction(clip).reset().setLoop(THREE.LoopOnce, 1).play().clampWhenFinished = true
    // Visit dispersed poses first. The last pose clamps the action and must stay last.
    const order: number[] = []
    for (let offset = 0; offset < 16; offset++) {
      for (let i = offset; i < frames - 1; i += 16) order.push(i)
    }
    order.push(frames - 1)
    for (const i of order) {
      mixer.setTime(frames > 1 ? i * clip.duration / (frames - 1) : 0)
      root.updateMatrixWorld(true)
      for (const rig of rigs) rig.update()
      for (const visit of parts) visit(include)
      if (performance.now() - start > 12) {
        await (globalThis as { scheduler?: { yield(): Promise<void> } }).scheduler?.yield()
        check()
        start = performance.now()
      }
    }
  }
  const x = (right - left) / (2 * fx), y = (top - bottom) / (2 * fy)
  const distance = Math.max(right + left, top + bottom) / 2
  if (!Number.isFinite(distance) || distance < .1 || distance > 60) throw new Error('No visible animation mesh')
  return [cs * x, y, -sn * x, yaw, distance]
}

export function dancePlayer(mixer: InstanceType<typeof THREE.AnimationMixer>, clips: DanceClip[]) {
  const loop = clips[clips.length - 1]?.clip
  if (!loop) throw new Error('Missing dance loop')
  const intro = clips.length > 1 ? clips[0]?.clip : null
  let elapsed = 0, current: typeof loop | null = null
  const seek = (seconds: number) => {
    elapsed = seconds
    const clip = intro && seconds < intro.duration ? intro : loop
    if (current !== clip) {
      mixer.stopAllAction()
      mixer.clipAction(clip).reset().setLoop(THREE.LoopRepeat, Infinity).play()
      current = clip
    }
    mixer.setTime(Math.max(0, seconds - (clip === intro ? 0 : intro?.duration ?? 0)) % clip.duration)
  }
  seek(0)
  return { position: () => elapsed, update: (dt: number) => seek(elapsed + dt), restart: () => seek(0), intro: intro?.duration ?? 0, loop: loop.duration }
}

if (import.meta.env.DEV) {
  const root = new THREE.Group(), head = new THREE.Bone(), pelvis = new THREE.Bone()
  head.position.y = 1.8
  pelvis.position.y = 1
  root.add(head, pelvis)
  const pose = portrait(new Map([['head', head], ['pelvis', pelvis]]))!
  const geometry = new THREE.BoxGeometry(.5, .7, .2)
  const mesh = new THREE.Mesh(geometry, new THREE.MeshBasicMaterial())
  root.add(mesh)
  mesh.position.y = 1.5
  console.assert(pose(root)[4] === pose()[4], 'a regular portrait keeps its original distance')
  mesh.scale.set(5, 4, 1)
  mesh.position.x = .3
  const [cx, cy, , , distance] = pose(root)
  const scale = 85 / 36 / (distance - .1)
  console.assert(Math.abs(cx - .3) < .05 && (2.9 - cy) * scale <= .471 && 2.5 * scale * 905 / 640 < 1.07, 'a wide tall portrait fits and recenters')
  geometry.dispose()
  mesh.material.dispose()
  const mixer = new THREE.AnimationMixer(new THREE.Group())
  const clips = [2, 13].map(t => ({ clip: new THREE.AnimationClip('dance' + t, t, []), frames: 30 * t }))
  const player = dancePlayer(mixer, clips)
  player.update(16.5)
  console.assert(player.position() === 16.5, 'video handoff keeps elapsed time including the intro')
  console.assert(mixer.time === 1.5 && player.loop === 13 && player.intro === 2, 'skip the intro after each complete loop')
  player.restart()
  console.assert(mixer.time === 0 && player.position() === 0, 'hover starts at the beginning of the intro')
  const single = dancePlayer(mixer, clips.slice(1))
  single.update(13.5)
  console.assert(single.intro === 0 && mixer.time === .5, 'single dance loops without adding an intro')
}
