"""Rotate in 3D's lobby look, added to the preview kit's mod_previews.py (runtime.py; a kit that already has these
functions gets them replaced by these): each slot's master defaults (a hook in viewer_files), rig.json (the skin's lobby
light rig), showrim.json (its show rim light), sounds.json + sounds/<n>.wav (the sound cues of its lobby idle), model.json
v3, and --viewer --target <mesh> --set <key> (the game's own skin, no mod mounted: the viewer's Default skin)."""


def viewer_defaults(chain, slot=None):
    """A texture inherited from a master must not shadow a child using another name for the same input."""
    defaults = (chain.get("defaults") or {}).get("textures") or {}
    assigned = (chain.get("textures") or {}).keys() | (slot or {}).keys()
    result = {}
    for role in (("BaseColor", "PM_Diffuse", "DiffuseTex", "Diffuse", "BaseTex", "Albedo"),
                 ("FX_FlowTex",), ("FX_FlowMask",),
                 ("Normal", "PM_Normals"), ("ORM", "MRO"), ("Emissive", "PM_Emissive"),
                 ("IrisBaseColor", "IrisBaseColorLeft", "IrisBaseColorRight"),
                 ("ScleraBaseColor",), ("IrisBaseAO",), ("ToothBaseColor",), ("RimLightMask",),
                 ("ShadowColor(UV1)", "ShadowColor"), ("CubeMap_Mask",), ("SpecularTexture", "PM_SpecularMasks")):
        if assigned.isdisjoint(role):
            for name in role:
                path = defaults.get(name)
                if isinstance(path, str) and path.startswith("/Game/"):
                    result[name] = path
    return result

UE_M = ((1, 0, 0), (0, 0, 1), (0, 1, 0))   # Unreal (x, y, z) to three (x, z, y), and back


def ue_matrix(pitch, yaw, roll):
    """Unreal's FRotator (degrees) as a 3x3 matrix whose columns are the rotated local X, Y and Z."""
    p, y, r = (math.radians(a) for a in (pitch, yaw, roll))
    cp, sp, cy, sy, cr, sr = math.cos(p), math.sin(p), math.cos(y), math.sin(y), math.cos(r), math.sin(r)
    cols = ((cp * cy, cp * sy, sp), (sr * sp * cy - cr * sy, sr * sp * sy + cr * cy, -sr * cp), (-(cr * sp * cy + sr * sy), cy * sr - cr * sp * sy, cr * cp))
    return [[cols[j][i] for j in range(3)] for i in range(3)]


def mat_mul(a, b):
    return [[sum(a[i][k] * b[k][j] for k in range(3)) for j in range(3)] for i in range(3)]


def quat_of(m):
    """A rotation matrix as a quaternion [x, y, z, w]."""
    t = m[0][0] + m[1][1] + m[2][2]
    if t > 0:
        s4 = math.sqrt(t + 1) * 2
        q = ((m[2][1] - m[1][2]) / s4, (m[0][2] - m[2][0]) / s4, (m[1][0] - m[0][1]) / s4, s4 / 4)
    elif m[0][0] > m[1][1] and m[0][0] > m[2][2]:
        s4 = math.sqrt(1 + m[0][0] - m[1][1] - m[2][2]) * 2
        q = (s4 / 4, (m[0][1] + m[1][0]) / s4, (m[0][2] + m[2][0]) / s4, (m[2][1] - m[1][2]) / s4)
    elif m[1][1] > m[2][2]:
        s4 = math.sqrt(1 + m[1][1] - m[0][0] - m[2][2]) * 2
        q = ((m[0][1] + m[1][0]) / s4, s4 / 4, (m[1][2] + m[2][1]) / s4, (m[0][2] - m[2][0]) / s4)
    else:
        s4 = math.sqrt(1 + m[2][2] - m[0][0] - m[1][1]) * 2
        q = ((m[0][2] + m[2][0]) / s4, (m[1][2] + m[2][1]) / s4, s4 / 4, (m[1][0] - m[0][1]) / s4)
    return [round(v, 7) for v in q]


def srgb_linear(c):
    c /= 255
    return c / 12.92 if c <= 0.04045 else ((c + 0.055) / 1.055) ** 2.4


def blackbody(kelvin):
    """Unreal's MakeFromColorTemperature (Planckian locus, BT.709), its largest channel 1."""
    t = min(max(kelvin, 1000), 15000)
    u = (0.860117757 + 1.54118254e-4 * t + 1.28641212e-7 * t * t) / (1 + 8.42420235e-4 * t + 7.08145163e-7 * t * t)
    v = (0.317398726 + 4.22806245e-5 * t + 4.20481691e-8 * t * t) / (1 - 2.89741816e-5 * t + 1.61456053e-7 * t * t)
    x, y = 3 * u / (2 * u - 8 * v + 4), 2 * v / (2 * u - 8 * v + 4)
    X, Z = x / y, (1 - x - y) / y
    rgb = (3.2404542 * X - 1.5371385 - 0.4985314 * Z, -0.9692660 * X + 1.8760108 + 0.0415560 * Z, 0.0556434 * X - 0.2040259 + 1.0572252 * Z)
    top = max(rgb)
    return [max(c, 0) / top for c in rgb]


def rig_lights(data):
    """A <skin>_HeroDetail_LightBP's character-channel lights (Cue4Export json) as the viewer's rig.json rows, converted
    the way the game viewer's scene export does: intensity / PI, linear color (times the blackbody when the light uses
    its temperature, largest channel 1), quaternion M R M (local +X shines), position (X, Z, Y) cm to meters. A field the
    Blueprint leaves out keeps Unreal's component default (the Blueprint's parent is Actor): directional intensity 10,
    shadows on, white, source angle 0.5357; spot cone 44, attenuation 1000 cm."""
    rows = []
    for o in data:
        kind = {"DirectionalLightComponent": "directional", "SpotLightComponent": "spot"}.get(o.get("Type"))
        if not kind:
            continue
        p = o.get("Properties") or {}
        ch = p.get("LightingChannels") or {}
        if not ch.get("bChannel1") or p.get("bVisible") is False:   # the character channel only (channel 0 lights the stage)
            continue
        c = p.get("LightColor") or {}
        color = [srgb_linear(c.get(k, 255)) for k in ("R", "G", "B")]
        if p.get("bUseTemperature"):
            color = [a * b for a, b in zip(color, blackbody(p.get("Temperature", 6500)))]
            top = max(color) or 1
            color = [a / top for a in color]
        r = p.get("RelativeRotation") or {}
        rot = mat_mul(mat_mul(UE_M, ue_matrix(r.get("Pitch", 0), r.get("Yaw", 0), r.get("Roll", 0))), UE_M)
        loc = p.get("RelativeLocation") or {}
        row = {"name": o.get("Name", "").replace("_GEN_VARIABLE", ""), "kind": kind, "color": [round(a, 7) for a in color],
               "intensity": round(p.get("Intensity", 10) / math.pi, 7), "castShadow": p.get("CastShadows", True),
               "quaternion": quat_of(rot), "position": [round(loc.get(k, 0) * 0.01, 6) for k in ("X", "Z", "Y")],
               "specularScale": p.get("SpecularScale", 1), "sourceAngle": p.get("LightSourceAngle", 0.5357)}
        if kind == "spot":
            row.update(range=p.get("AttenuationRadius", 1000) / 100, outerConeAngle=p.get("OuterConeAngle", 44), innerConeAngle=p.get("InnerConeAngle", 0))
        rows.append(row)
    return rows


# M_RimLight_PP's own defaults, then the parameter names the show rim light reads
SHOW_RIM_DEFAULTS = {"direction": [7.889825, 4.957005, -1], "fresnelPower": 3, "range": 1, "separation": 0,
                     "color": [1, 1, 1], "outline": [0, 0, 0], "offset": [0, 0]}
SHOW_RIM_PARAMS = {"RimFresnelPower": "fresnelPower", "RimRange": "range", "ColorSeperationWidth_2": "separation",
                   "RimLightDirection": "direction", "RimLightColor": "color", "RimLightOutlineColor": "outline", "OutlineOffset": "offset"}


def viewer_lobby(work, target, dest, mounted=(), preview=None):
    """The lobby files beside the viewer files: the light rig and show rim (lobby_rig), the idle's sounds and the
    physics. Each on its own, so a skin without a rig still gets its sounds and physics. Card previews (preview=True)
    render frame 0 muted, so sounds and physics are skipped."""
    if preview is None:
        preview = bool(globals().get("_PREVIEW_MODE"))
    lobby_rig(work, target, dest, mounted)
    if not preview:
        viewer_sounds(work, dest)
        viewer_physics(work, dest)


def lobby_rig(work, target, dest, mounted=()):
    """rig.json (the skin's lobby light rig, rig_lights) and showrim.json (its show rim light: the skin's
    MI_<skin>_ShowRimLight_HeroDetails over its parents, M_RimLight_PP's defaults under them) beside the viewer files.
    A skin without its own (a recolor variant) takes the hero's default skin's. Never fatal: the viewer has fallbacks."""
    m = re.match(r"/Game/Marvel/Characters/(\d+)/(\d+)/", target)
    if not m:
        return
    hero, skin = m[1], m[2]
    try:
        overridden = any(re.search(r"(_HeroDetail_LightBP|_ShowRimLight_HeroDetails\w*)$", p) for p in (mounted or ()))
        cache_dir = None if overridden else (vanilla_dir(work) / "lobby_rig" / f"{hero}_{skin}")
        if cache_dir and (cache_dir / ".done").exists():
            for fname in ("rig.json", "showrim.json"):
                cached = cache_dir / fname
                if cached.is_file():
                    link_or_copy(cached, dest / fname)
            return
        rigs, rims = [], []
        for s in dict.fromkeys((skin, hero + "001")):   # each from the skin, else from the hero's default skin
            if rigs and rims:
                break
            lst = work / f"lobby_{s}.txt"
            export(work, [{"op": "list", "prefix": f"/Game/Marvel/Characters/{hero}/{s}/", "match": r"(_HeroDetail_LightBP|_ShowRimLight_HeroDetails\w*)$",
                           "out": str(lst)}], name=f"lobbylist_{s}")
            found = [x.strip() for x in lst.read_text(encoding="utf-8").splitlines() if x.strip()] if lst.exists() else []
            rigs = rigs or [x for x in found if x.endswith("_HeroDetail_LightBP")]
            rims = rims or sorted((x for x in found if "ShowRimLight_HeroDetails" in x), key=len)
        paths = [game_ref(x) for x in rigs[:1] + rims[:1]]
        if not paths:
            if cache_dir:
                cache_dir.mkdir(parents=True, exist_ok=True)
                (cache_dir / ".done").touch()
            return
        out = export(work, [{"op": "export", "mode": "json", "paths": paths}], name="lobby", out=work / "lobbyout")
        read = lambda g: json.loads((out / "Marvel" / "Content" / (g[len("/Game/"):] + ".json")).read_text(encoding="utf-8-sig"))
        if rigs:
            lights = rig_lights(read(game_ref(rigs[0])))
            if lights:
                (dest / "rig.json").write_text(json.dumps(lights, indent=1), encoding="utf-8")
        if rims:
            rim, cur, seen = dict(SHOW_RIM_DEFAULTS), game_ref(rims[0]), []
            chain = []
            # the instance, then its parents, up to the master (its defaults are SHOW_RIM_DEFAULTS)
            while cur.startswith("/Game/") and cur not in seen and len(seen) < 4 and not cur.endswith("/M_RimLight_PP"):
                seen.append(cur)
                f = out / "Marvel" / "Content" / (cur[len("/Game/"):] + ".json")
                if not f.exists():
                    export(work, [{"op": "export", "mode": "json", "paths": [cur]}], name="lobbyparent", out=work / "lobbyout")
                obj = next((o for o in read(cur) if str(o.get("Type", "")).startswith("Material")), {})
                chain.append(obj.get("Properties") or {})
                cur = game_ref(((obj.get("Properties") or {}).get("Parent") or {}).get("ObjectPath", ""))
            for props in reversed(chain):   # the nearest instance wins
                for v in props.get("ScalarParameterValues", []):
                    k = SHOW_RIM_PARAMS.get(v["ParameterInfo"]["Name"])
                    if k:
                        rim[k] = v["ParameterValue"]
                for v in props.get("VectorParameterValues", []):
                    k = SHOW_RIM_PARAMS.get(v["ParameterInfo"]["Name"])
                    if k:
                        c = v["ParameterValue"]
                        rim[k] = [c["R"], c["G"]] if k == "offset" else [c["R"], c["G"], c["B"]]
            (dest / "showrim.json").write_text(json.dumps(rim, indent=1), encoding="utf-8")
        if cache_dir:
            cache_dir.mkdir(parents=True, exist_ok=True)
            for fname in ("rig.json", "showrim.json"):
                src = dest / fname
                if src.is_file():
                    tmp_c = cache_dir / (fname + ".tmp")
                    shutil.copyfile(src, tmp_c)
                    os.replace(tmp_c, cache_dir / fname)
            (cache_dir / ".done").touch()
    except Exception as e:
        print(f"# viewer: lobby rig and rim left out: {e}", file=sys.stderr, flush=True)


def _limit(c, deg, motion):
    """A constraint angle: None when free (the cooked JSON leaves out Unreal's defaults: 45 degrees, free), 0 locked."""
    m = c.get(motion, "ACM_Free")
    return None if m.endswith("ACM_Free") else 0.0 if m.endswith("ACM_Locked") else float(c.get(deg, 45.0))


def physics_rows(data):
    """The viewer's physics.json from a PhysicsAsset (Cue4Export json): `sim`, each simulated body's bone with its
    swing and twist limits from its constraint (degrees, null = free), damping and gravity scale (Unreal's defaults when
    left out: 0.01, 0, 1) and its capsule radius; `colliders`, the kinematic bodies' shapes (the legs, pelvis, spine,
    arms and head the hair and cloth stay out of). Shapes in the glTF bone's own space and meters: Unreal's bone axes
    (x, y, z) are the glTF's (x, z, y) (UE_M), as for the light rig."""
    bodies = [(o.get("Properties") or {}) for o in data if o.get("Type") == "SkeletalBodySetup"]
    limits = {}
    for o in data:
        if o.get("Type") == "PhysicsConstraintTemplate":
            d = (o.get("Properties") or {}).get("DefaultInstance") or {}
            p = d.get("ProfileInstance") or {}
            cone, tw = p.get("ConeLimit") or {}, p.get("TwistLimit") or {}
            limits[d.get("ConstraintBone1")] = {"parent": d.get("ConstraintBone2"),
                                                "swing": [_limit(cone, "Swing1LimitDegrees", "Swing1Motion"), _limit(cone, "Swing2LimitDegrees", "Swing2Motion")],
                                                "twist": _limit(tw, "TwistLimitDegrees", "TwistMotion")}
    sim, colliders = [], []
    for b in bodies:
        bone, inst, geo = b.get("BoneName"), b.get("DefaultInstance") or {}, b.get("AggGeom") or {}
        caps = geo.get("SphylElems") or []
        if b.get("PhysicsType", "").endswith("PhysType_Simulated"):
            sim.append({"bone": bone, **limits.get(bone, {"parent": None, "swing": [None, None], "twist": None}),
                        "linear": inst.get("LinearDamping", 0.01), "angular": inst.get("AngularDamping", 0.0),
                        "gravity": inst.get("GravityScale", 1.0), "radius": round(max([c.get("Radius", 0) for c in caps] or [1.0]) * 0.01, 5)})
            continue
        for c in caps + [dict(s, Length=0) for s in geo.get("SphereElems") or []]:
            colliders.append(_collider(bone, c.get("Center"), c.get("Rotation"), c))
    return {"sim": sim, "colliders": colliders}


def _collider(bone, center, rot, c):
    """A capsule (a sphere when its Length is 0) in its bone's space as a collider row, glTF axes and meters."""
    ce, r = center or {}, rot or {}
    axis = [row[2] for row in mat_mul(UE_M, ue_matrix(r.get("Pitch", 0), r.get("Yaw", 0), r.get("Roll", 0)))]   # the capsule's local Z
    return {"bone": bone, "center": [round(ce.get(k, 0) * 0.01, 5) for k in ("X", "Z", "Y")],
            "axis": [round(a, 5) for a in axis], "half": round(c.get("Length", 0) * 0.005, 5), "radius": round(c.get("Radius", 0) * 0.01, 5)}


KAWAII_AXIS = {"X_Positive": [1, 0, 0], "X_Negative": [-1, 0, 0], "Y_Positive": [0, 0, 1], "Y_Negative": [0, 0, -1], "Z_Positive": [0, 1, 0], "Z_Negative": [0, -1, 0]}


def kawaii_rows(abp, limits_of):
    """The viewer's KawaiiPhysics chains from a post-process AnimBlueprint (Cue4Export json): what swings the hair,
    skirt, tail and straps of a skin (and of most mods with their own physics) that its PhysicsAsset does not simulate.
    Per chain: its node (chains collide with their own node's limits only), root bone, the bones left out, damping,
    stiffness, the bones' radius (meters), the angle limit (degrees, 0: none), gravity (m/s2, glTF axes, already times
    its scale), the leaf's dummy bone (length in meters and axis), `turn` (the share of a turn of the hero its bones lag
    behind by: 1 - WorldDampingRotation) and the curves over the chain's length (0 root to 1 tip, each scaling its value). Returns (chains, colliders): the nodes' capsule and outer sphere limits, with those
    of a limits data asset (`limits_of(path)` gives its json). shortcut: box, planar and inner sphere limits, bone
    constraints, wind and the wave are left out (13 limits and 4 chains of 397 in the game's own skins), and a curve
    is read as straight lines between its keys"""
    chains, colliders = [], []
    nodes = [n for o in abp for k, n in (o.get("Properties") or {}).items() if k.startswith("AnimGraphNode_KawaiiPhysics") and isinstance(n, dict)]
    for i, n in enumerate(nodes):
        asset = game_ref((n.get("LimitsDataAsset") or {}).get("ObjectPath") or "")
        shared = next(((o.get("Properties") or {}) for o in (limits_of(asset) if asset.startswith("/Game/") else []) if "LimitsDataAsset" in str(o.get("Type"))), {})
        for src in (n, shared):
            spheres = [dict(s, Length=0) for s in src.get("SphericalLimits") or [] if not str(s.get("LimitType", "")).endswith("Inner")]
            for l in [c for c in src.get("CapsuleLimits") or [] if c.get("Length", 0) > 0] + spheres:
                bone = (l.get("DrivingBone") or {}).get("BoneName")
                if l.get("bEnable", True) and l.get("Radius", 0) > 0 and bone and bone != "None":
                    colliders.append({**_collider(bone, l.get("OffsetLocation"), l.get("OffsetRotation"), l), "node": i})
        for c in n.get("Chains") or []:
            bs, ps, g = c.get("BoneSettings") or {}, c.get("PhysicsSettings") or {}, (c.get("ExternalForceSettings") or {}).get("Gravity") or {}
            p, root = ps.get("PhysicsSettings") or {}, (bs.get("RootBone") or {}).get("BoneName")
            if not root or root == "None":
                continue
            scale = p.get("GravityScale", 1.0) * 0.01
            row = {"node": i, "root": root, "exclude": [b.get("BoneName") for b in bs.get("ExcludeBones") or []],
                   "damping": p.get("Damping", 0.1), "stiffness": p.get("Stiffness", 0.05), "radius": round(p.get("Radius", 3.0) * 0.01, 5),
                   "limit": p.get("LimitAngle", 0.0), "gravity": [round(g.get(k, 0) * scale, 5) for k in ("X", "Z", "Y")],
                   "dummy": round(bs.get("DummyBoneLength", 0.0) * 0.01, 5), "turn": round(1 - p.get("WorldDampingRotation", 0.8), 5), "axis": KAWAII_AXIS.get(str(bs.get("BoneForwardAxis", "")).rsplit("::", 1)[-1], [1, 0, 0])}
            if ps.get("bUseCurve"):
                curves = {k: [[round(x.get("Time", 0), 5), round(x.get("Value", 0), 5)] for x in ((ps.get(f) or {}).get("EditorCurveData") or {}).get("Keys") or []]
                          for k, f in (("damping", "DampingCurveData"), ("stiffness", "StiffnessCurveData"), ("radius", "RadiusCurveData"), ("limit", "LimitAngleCurveData"))}
                row["curves"] = {k: v for k, v in curves.items() if v}
            chains.append(row)
    return chains, colliders


def _quat_matrix(q):
    x, y, z, w = (q.get(k, 0.0) for k in ("X", "Y", "Z", "W"))
    return [[1 - 2 * (y * y + z * z), 2 * (x * y - z * w), 2 * (x * z + y * w)],
            [2 * (x * y + z * w), 1 - 2 * (x * x + z * z), 2 * (y * z - x * w)],
            [2 * (x * z - y * w), 2 * (y * z + x * w), 1 - 2 * (x * x + y * y)]]


def driver_rows(abp, poses_of):
    """The viewer's pose drivers from a post-process AnimBlueprint (Cue4Export json): each AnimNode_PoseDriver that
    drives a PoseAsset's poses from one bone's rotation (Phoenix's skirt roots follow her thighs). Per driver: the source
    bone, its targets (the bone's local rotation, glTF quaternion), the RBF radius (null: automatic), the driven bones,
    and per target that pose's local transform of each driven bone ([qx, qy, qz, qw, tx, ty, tz], glTF meters; null:
    the bone's rest). `additive`: the PoseAsset holds each pose as its turn and move away from the rest (a mod's skirt
    read as whole poses collapsed onto the pelvis). `poses_of(path)` gives a PoseAsset's json."""
    rows = []
    for o in abp:
        for k, n in (o.get("Properties") or {}).items():
            if not k.startswith("AnimGraphNode_PoseDriver") or not isinstance(n, dict) or not n.get("DriveOutput", "").endswith("DrivePoses"):
                continue
            src, pa = [b.get("BoneName") for b in n.get("SourceBones") or []], game_ref((n.get("PoseAsset") or {}).get("ObjectPath") or "")
            if not src or not pa.startswith("/Game/"):
                continue
            pp = next((x for x in poses_of(pa) if x.get("Type") == "PoseAsset"), {}).get("Properties", {})
            pc = pp.get("PoseContainer") or {}
            names, tracks = pc.get("PoseFNames") or [], pc.get("Tracks") or []
            bones = [b.get("BoneName") for b in n.get("OnlyDriveBones") or [] if b.get("BoneName") in tracks]
            if not bones:
                continue
            targets, poses = [], []
            for t in n.get("PoseTargets") or []:
                r = ((t.get("BoneTransforms") or [{}])[0]).get("TargetRotation") or {}
                targets.append(quat_of(mat_mul(mat_mul(UE_M, ue_matrix(r.get("Pitch", 0), r.get("Yaw", 0), r.get("Roll", 0))), UE_M)))
                pi, row = names.index(t["DrivenName"]) if t.get("DrivenName") in names else -1, []
                for b in bones:
                    inf = next((i for i in (pc["TrackPoseInfluenceIndices"][tracks.index(b)].get("Influences") or []) if i.get("PoseIndex") == pi), None) if pi >= 0 else None
                    if inf is None:
                        row.append(None)
                        continue
                    lp = pc["Poses"][pi]["LocalSpacePose"][inf["BoneTransformIndex"]]
                    q = quat_of(mat_mul(mat_mul(UE_M, _quat_matrix(lp.get("Rotation") or {})), UE_M))
                    tr = lp.get("Translation") or {}
                    row.append(q + [round(tr.get(a, 0) * 0.01, 6) for a in ("X", "Z", "Y")])
                poses.append(row)
            rp = n.get("RBFParams") or {}
            # how far the source is from a target: the angle between the two rotations, or between their twist axes alone
            # (the viewer read every driver as the second, so a skirt keyed on the thigh's twist folded wrong). fromRef:
            # the targets are the source's turn away from its reference pose. normalize: "above1" leaves weights that
            # sum under 1 as they are, and the rest of the weight stays on the bone's own pose
            rows.append({"source": src[0], "targets": targets, "radius": None if rp.get("bAutomaticRadius") else rp.get("Radius", 45.0),
                         "bones": bones, "poses": poses, "method": "quat" if str(rp.get("DistanceMethod", "")).endswith("Quaternion") else "swing",
                         "additive": bool(pp.get("bAdditivePose")), "fromRef": bool(n.get("bEvalFromRefPose")), "normalize": "above1" if str(rp.get("NormalizeMethod", "")).endswith("OnlyNormalizeAboveOne") else "always"})
    return rows


def viewer_physics(work, dest):
    """physics.json beside the viewer files: the lobby mesh's PhysicsAsset (physics_rows), what makes its hair, skirt,
    cape and ornaments swing in the lobby (the idle never keys those bones). Always written ({} when the mesh has none
    or it could not be read), so the app knows the export had this pass. Never fatal."""
    rows = {}
    try:
        model = json.loads((dest / "model.json").read_text(encoding="utf-8")) if (dest / "model.json").exists() else {}
        mesh = model.get("mesh") or ""
        if mesh.startswith("/Game/"):
            out = work / "physout"
            read = lambda g: json.loads((out / "Marvel" / "Content" / (g[len("/Game/"):] + ".json")).read_text(encoding="utf-8-sig"))
            export(work, [{"op": "export", "mode": "json", "paths": [mesh]}], name="physmesh", out=out)
            sk = next((o for o in read(mesh) if o.get("Type") == "SkeletalMesh"), {})
            asset = game_ref(((sk.get("Properties") or {}).get("PhysicsAsset") or {}).get("ObjectPath") or "")
            if asset.startswith("/Game/"):
                export(work, [{"op": "export", "mode": "json", "paths": [asset]}], name="physasset", out=out)
                rows = physics_rows(read(asset))
            # the lobby mesh's post-process AnimBlueprint: its pose drivers (corrective poses the skirt or sleeves take
            # as a limb turns), run before the physics as the game does
            post = game_ref(((sk.get("Properties") or {}).get("PostProcessAnimBlueprint") or {}).get("ObjectPath") or "")
            if post.startswith("/Game/"):
                def poses_of(path):
                    export(work, [{"op": "export", "mode": "json", "paths": [path]}], name="physpose", out=out)
                    return read(path)
                abp = poses_of(post)
                drivers = driver_rows(abp, poses_of)
                if drivers:
                    rows["drivers"] = drivers
                chains, limits = kawaii_rows(abp, poses_of)
                if chains:
                    rows["kawaii"] = chains
                    rows["colliders"] = rows.get("colliders", []) + limits
    except Exception as e:
        print(f"# viewer: lobby physics left out: {e}", file=sys.stderr, flush=True)
    # v 2: the KawaiiPhysics chains and the pose drivers' distance, reference and normalize settings. v 3: additive
    # pose assets and the chains' turn share (the app makes an older export again)
    (dest / "physics.json").write_text(json.dumps({**rows, "v": 3}), encoding="utf-8")


def _check_physics_rows():
    # a capsule along the bone (Pitch -90 turns its Z onto X) stays along X; a hair link keeps its 16 degree swing
    data = [{"Type": "SkeletalBodySetup", "Properties": {"BoneName": "thigh_l", "PhysicsType": "EPhysicsType::PhysType_Kinematic",
             "AggGeom": {"SphylElems": [{"Center": {"X": -16}, "Rotation": {"Pitch": -90}, "Radius": 7, "Length": 23}]}}},
            {"Type": "SkeletalBodySetup", "Properties": {"BoneName": "h2", "PhysicsType": "EPhysicsType::PhysType_Simulated", "DefaultInstance": {"LinearDamping": 2}}},
            {"Type": "PhysicsConstraintTemplate", "Properties": {"DefaultInstance": {"ConstraintBone1": "h2", "ConstraintBone2": "h1", "ProfileInstance": {
                "ConeLimit": {"Swing1LimitDegrees": 16, "Swing1Motion": "EAngularConstraintMotion::ACM_Limited"}, "TwistLimit": {"TwistMotion": "EAngularConstraintMotion::ACM_Locked"}}}}}]
    r = physics_rows(data)
    c = r["colliders"][0]
    assert c["center"] == [-0.16, 0, 0] and abs(abs(c["axis"][0]) - 1) < 1e-6 and c["half"] == 0.115 and c["radius"] == 0.07, c
    s = r["sim"][0]
    assert s["parent"] == "h1" and s["swing"] == [16.0, None] and s["twist"] == 0.0 and s["linear"] == 2 and s["gravity"] == 1.0, s
    # a KawaiiPhysics node: its chain in meters and glTF axes (Unreal's -Z gravity is -Y), its capsule kept, an inner
    # sphere and a switched off capsule left out, a curve only where it has keys
    node = {"Chains": [{"BoneSettings": {"RootBone": {"BoneName": "hair_01"}, "ExcludeBones": [{"BoneName": "strap"}], "DummyBoneLength": 2.0, "BoneForwardAxis": "EBoneForwardAxis::Y_Negative"},
                        "PhysicsSettings": {"PhysicsSettings": {"Damping": 0.3, "Stiffness": 0.2, "Radius": 2.0, "LimitAngle": 40.0, "GravityScale": 2.0}, "bUseCurve": True,
                                            "RadiusCurveData": {"EditorCurveData": {"Keys": [{"Time": 0, "Value": 1}, {"Time": 1, "Value": 0.5}]}}, "DampingCurveData": {"EditorCurveData": {"Keys": []}}},
                        "ExternalForceSettings": {"Gravity": {"Z": -500.0}}}],
            "CapsuleLimits": [{"Radius": 9, "Length": 40, "DrivingBone": {"BoneName": "thigh_l"}, "OffsetRotation": {"Pitch": -90}},
                              {"Radius": 9, "Length": 40, "DrivingBone": {"BoneName": "thigh_r"}, "bEnable": False}],
            "SphericalLimits": [{"Radius": 11, "LimitType": "ESphericalLimitType::Inner", "DrivingBone": {"BoneName": "head"}}]}
    chains, limits = kawaii_rows([{"Properties": {"AnimGraphNode_KawaiiPhysics_1": node}}], lambda p: [])
    k = chains[0]
    assert k["root"] == "hair_01" and k["exclude"] == ["strap"] and k["gravity"] == [0, -10.0, 0] and k["radius"] == 0.02 and k["dummy"] == 0.02 and k["axis"] == [0, 0, -1], k
    assert k["turn"] == 0.2, k   # the plugin's own WorldDampingRotation (0.8) when the chain leaves it out
    assert k["curves"] == {"radius": [[0, 1], [1, 0.5]]} and k["node"] == 0, k
    assert len(limits) == 1 and limits[0]["bone"] == "thigh_l" and limits[0]["half"] == 0.2 and limits[0]["node"] == 0, limits


if os.environ.get("REPAKXTRA_SELF_CHECK") == "1":
    _check_physics_rows()


def _check_lobby_math():
    # Winter Soldier's Main_Light (P -12.471, Y -72.292, R 182.697) gives the game viewer's quaternion up to sign
    q = quat_of(mat_mul(mat_mul(UE_M, ue_matrix(-12.471029, -72.2924, 182.69667)), UE_M))
    assert all(abs(abs(a) - b) < 2e-3 for a, b in zip(q, (0.8040, 0.1015, 0.5841, 0.0452))), q
    assert [round(srgb_linear(c), 4) for c in (255, 218, 170)] == [1.0, 0.7011, 0.402]
    b = blackbody(12000)
    assert abs(b[2] - 1) < 1e-9 and 0.6 < b[1] < 0.7, b


if os.environ.get("REPAKXTRA_SELF_CHECK") == "1":
    _check_lobby_math()


def viewer_sounds(work, dest):
    """The lobby idle's sound cues (its AN_AkEvent notifies) as sounds.json [{"t": seconds, "file": "sounds/<n>.wav"}]
    with each event's layers and first variation decoded (vgmstream) and mixed, from the skin's display bank (the game's
    own, cached in WWISE). Never fatal: no sounds is the default."""
    try:
        # model.json names the idle (an export that shares its skin's mesh keeps idle.json in the shared base)
        model = json.loads((dest / "model.json").read_text(encoding="utf-8")) if (dest / "model.json").exists() else {}
        anim = (model.get("idle") or {}).get("anim")
        if not anim or not VGMSTREAM.exists():
            return
        out = export(work, [{"op": "export", "mode": "json", "paths": [anim]}], name="idlecues", out=work / "lobbyout")
        data = json.loads((out / "Marvel" / "Content" / (anim[len("/Game/"):] + ".json")).read_text(encoding="utf-8-sig"))
        seq = next((o for o in data if "AnimSequence" in str(o.get("Type", ""))), {})
        objs = {o.get("Name"): o for o in data}
        cues = []
        for n in (seq.get("Properties") or {}).get("Notifies", []):
            ref = ((n.get("Notify") or {}).get("ObjectName") or "").rstrip("'").rsplit(".", 1)[-1].rsplit(":", 1)[-1]
            ev = (((objs.get(ref) or {}).get("Properties") or {}).get("Event") or {}).get("AssetPathName", "")
            if ev:
                cues.append((float(n.get("LinkValue", n.get("Time", 0)) or 0), ev.rsplit(".", 1)[-1].lower()))
        if not cues:
            return
        sys.path.insert(0, str(SOUND))
        import bnk, bp_sound_data as sd
        cfg = json.loads((work / "config.json").read_text(encoding="utf-8"))
        rows = []
        for i, (t, ev) in enumerate(cues):
            m = re.match(r"(display|sfx)_(\d{7})_", ev)
            if not m:
                continue
            bank = f"Marvel/Content/WwiseAudio/bnk_{m[1]}_{m[2]}.bnk"
            wwise_names(work, cfg, [bank])
            if not (WWISE / bank).exists():
                continue
            b = (WWISE / bank).read_bytes()
            p = bnk.parse(b)
            didx = {mid: (o, size) for mid, o, size in p["didx"]}
            # each source's stream type: 0 in the bank, 1 prefetch (the bank holds only its first bytes), 2 streamed
            streamed = {struct.unpack_from("<IBI", body, 0)[2]: struct.unpack_from("<IBI", body, 0)[1] for kind, body in p["hirc"].values() if kind == bnk.HIRC_SOUND}
            sources = set(streamed)
            var, lay = sd.resolve(p["hirc"], set(didx) | sources, bnk.fnv1(ev))
            wavs = []
            for mid in lay + var[:1]:
                wem = work / "lobbysound" / f"{mid}.wem"
                wem.parent.mkdir(parents=True, exist_ok=True)
                if mid in didx and not streamed.get(mid):
                    o, size = didx[mid]
                    wem.write_bytes(b[p["data_offset"] + o:p["data_offset"] + o + size])
                else:   # streamed or prefetched media: its loose Media/<nn>/<id>.wem, the game alone
                    (work / "game.json").write_text(json.dumps(cfg), encoding="utf-8")
                    export(work, [{"op": "files", "match": f"Media/[0-9]+/{mid}[.]wem$", "raw_out": str(work / "lobbymedia")}], name="lobbymedia", config="game.json")
                    found = next((work / "lobbymedia").rglob(f"{mid}.wem"), None)
                    if not found:
                        continue
                    shutil.copyfile(found, wem)
                wav = wem.with_suffix(".wav")
                if subprocess.run([str(VGMSTREAM), "-o", str(wav), str(wem)], capture_output=True, timeout=120, creationflags=NO_WINDOW).returncode == 0:
                    wavs.append(wav)
            (dest / "sounds").mkdir(exist_ok=True)
            if wavs and mix_wavs(wavs, dest / "sounds" / f"{i}.wav"):
                rows.append({"t": round(t, 4), "file": f"sounds/{i}.wav", "event": ev})
        if rows:
            (dest / "sounds.json").write_text(json.dumps(rows, indent=1), encoding="utf-8")
    except Exception as e:
        print(f"# viewer: lobby sounds left out: {e}", file=sys.stderr, flush=True)


def viewer_default(a, out_dir):
    """--viewer --target <mesh> --set <key>: the game's own skin of that mesh, no mod mounted, as <out>/<key>.3d (the
    viewer's Default skin). Prints VIEWER <key> or VIEWER_FAIL <key> like viewer()."""
    key = a.set
    work = WORK / ("v_" + re.sub(r"[^\w.+-]", "_", key))
    try:
        if not key or not re.fullmatch(r"/Game/Marvel/Characters/\d+/\d+/Meshes/\w+", a.target or ""):
            raise RuntimeError(f"not a character mesh: {a.target}")
        cfg = cue_config()
        drop_work(work)
        stage("read")
        mount(work, cfg, [])
        export_viewer(work, a.target, [], game_meshes(cfg), out_dir / f"{key}.3d")
        print(f"VIEWER {key}", flush=True)
    except Exception as e:
        print(f"# {key}: default skin export failed: {e}", file=sys.stderr, flush=True)
        print(f"VIEWER_FAIL {key}", flush=True)



SLOT_MATERIALS = set()   # materials named_slots added: material_chains walks them like the MI_ ones


def named_slots(work, out, glb, mesh, mounted, dest, export_mats=True):
    """Slots the glTF export names "None" because it could not load their material. A mesh swap that re-binds a cosmetic
    mod's mesh onto another skin points its slots at that mod's materials through placeholders of another class, which
    the export cannot load and the game loads by path (Phoenix's Momiji hair Bangs301 and eyes MI_1054502_Eyes_Inst drew
    white). The slot's name is still there, and the mod's own mesh, also mounted, has a slot of that name with the
    material loaded: the slot takes that material's name, and the material is exported like a mod's own instance. Writes
    slots.json (the slots it named) in dest, so the app knows the export had this pass. shortcut: glTF primitive i is
    slot i, as the game's meshes order their sections; a mesh with another count keeps its "None" slots"""
    named = {}
    try:
        data = Path(glb).read_bytes()
        n = struct.unpack("<I", data[12:16])[0]
        j = json.loads(data[20:20 + n])
        mats = j.get("materials") or []
        none = lambda i: i is not None and 0 <= i < len(mats) and (mats[i].get("name") or "None") == "None"
        prims = [p for m in j.get("meshes") or [] for p in m.get("primitives") or []]
        if any(none(p.get("material")) for p in prims):
            lobby = mesh.endswith("_Lobby")
            donors = sorted((p for p in mounted if p != mesh and re.search(r"/Meshes/SK_\w+$", p) and p.endswith("_Lobby") == lobby), key=len)
            raw = work / "raw"
            ready = {m for m in (mesh, *donors) if content_file(raw, m, ".slots.json").is_file()}
            cached_export(work, [m for m in (mesh, *donors) if m not in ready], mounted, ".json", {"op": "export", "mode": "json"}, name="slots", out=raw)

            def slots_of(m):
                f = content_file(raw, m, ".slots.json" if m in ready else ".json")
                obj = next((o for o in json.loads(f.read_text(encoding="utf-8")) if o.get("Type") == "SkeletalMesh"), {}) if f.exists() else {}
                return [(s.get("MaterialSlotName"), game_ref((s.get("Material") or {}).get("ObjectPath") or "")) for s in obj.get("SkeletalMaterials") or []]
            own = slots_of(mesh)
            known = {}
            for d in donors:
                for slot, path in slots_of(d):
                    if path.startswith("/Game/"):
                        known.setdefault(slot, path)
            if len(own) == len(prims):
                for p, (slot, path) in zip(prims, own):
                    path = path if path.startswith("/Game/") else known.get(slot, "")
                    name = path.rsplit("/", 1)[-1]
                    if none(p.get("material")) and path.startswith("/Game/") and re.fullmatch(r"\w+", name):
                        at = next((i for i, m in enumerate(mats) if m.get("name") == name), None)
                        if at is None:
                            mats.append({"name": name, "pbrMetallicRoughness": {}})
                            at = len(mats) - 1
                        p["material"] = at
                        named[name] = path
            if named:
                j["materials"] = mats
                body = json.dumps(j, separators=(",", ":")).encode()
                body += b" " * (-len(body) % 4)
                rest = data[20 + n:]
                tmp_glb = Path(glb).with_suffix(".glb.tmp")
                tmp_glb.write_bytes(data[:8] + struct.pack("<I", 20 + len(body) + len(rest)) + struct.pack("<I", len(body)) + b"JSON" + body + rest)
                os.replace(tmp_glb, glb)
                SLOT_MATERIALS.update(named)
                if export_mats:
                    export(work, [{"op": "export", "paths": sorted(set(named.values())), "mode": "material"}], name="slotmats", out=out)
                    material_chains(work, out, mounted)
    except Exception as e:   # never fatal: the slots stay "None" and draw plain
        print(f"# viewer: unnamed slots left as they are: {e}", file=sys.stderr, flush=True)
    (Path(dest) / "slots.json").write_text(json.dumps(named, indent=1), encoding="utf-8")
    return named


VIEWER_HIDE = re.compile(r"armou?r|shell|lod|rim", re.I)


def viewer_slot_hidden(name):
    """True when scene.ts unconditionally hides this glTF material slot (never reads its material or textures)."""
    return bool(name) and (name == "M_Hide" or bool(VIEWER_HIDE.search(name)))


def cached_viewer_glb(work, mesh, pkgs, out):
    """Export a mesh as .glb with mesh_materials=False, caching vanilla meshes in vanilla_dir."""
    own = set(pkgs or ())
    c_glb = None if mesh in own else content_file(vanilla_dir(work) / "viewer_mesh", mesh, ".glb")
    if c_glb and c_glb.is_file():
        return c_glb
    # A mod's own mesh also returns its slot references from the same load (mesh_slots, an older reader ignores it), which
    # saves the full JSON export mesh_material_paths and named_slots would run
    slots = content_file(out, mesh, ".slots.json")
    kept = content_file(work / "raw", mesh, ".slots.json")
    slots.unlink(missing_ok=True)
    kept.unlink(missing_ok=True)
    export(work, [{"op": "export", "paths": [mesh], "mode": "mesh", "mesh_format": "gltf", "mesh_materials": False,
                   **({"mesh_slots": True} if mesh in own else {})}],
           name="viewer_mesh", out=out)
    if mesh in own and slots.is_file():
        kept.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(slots, kept)
    glb = content_file(out, mesh, ".glb")
    if not glb.is_file():
        glb = next(out.rglob(mesh.rsplit("/", 1)[1] + ".glb"), None)
    if not glb or not glb.is_file():
        return None
    if c_glb:
        c_glb.parent.mkdir(parents=True, exist_ok=True)
        tmp_c = c_glb.with_suffix(".glb.tmp")
        link_or_copy(glb, tmp_c)
        os.replace(tmp_c, c_glb)
        return c_glb
    return glb


def mesh_material_paths(work, mesh, pkgs):
    """/Game/... material paths referenced by a SkeletalMesh/StaticMesh's slots (via cached UE JSON)."""
    raw = work / "raw"
    f = content_file(raw, mesh, ".slots.json")   # cached_viewer_glb's, when the reader returned it
    if not f.is_file():
        cached_export(work, [mesh], pkgs, ".json", {"op": "export", "mode": "json"}, name="bodymesh", out=raw)
        f = content_file(raw, mesh, ".json")
    if not f.exists():
        return []
    data = json.loads(f.read_text(encoding="utf-8-sig"))
    paths = []
    for o in data:
        for s in o.get("SkeletalMaterials") or []:
            p = game_ref((s.get("Material") or {}).get("ObjectPath") or "")
            if p.startswith("/Game/"):
                paths.append(p)
        for s in o.get("StaticMaterials") or []:
            p = game_ref((s.get("MaterialInterface") or {}).get("ObjectPath") or "")
            if p.startswith("/Game/"):
                paths.append(p)
    return list(dict.fromkeys(paths))


def viewer_materials(work, out, mat_paths, mounted=(), extra_tex=()):
    """Export material JSONs and parent chains for visible slots via cached UE JSON (no texture decode),
    write simplified material + .chain.json files for viewer_files, and fetch referenced textures through
    cached_export so unchanged vanilla textures hard-link from vanilla_dir."""
    roots = sorted({p for p in mat_paths if isinstance(p, str) and p.startswith("/Game/")
                    and not viewer_slot_hidden(p.rsplit("/", 1)[-1])})
    raw = work / "raw"
    levels, raw_objs, todo = {}, {}, list(roots)
    for depth in range(6):
        todo = [x for x in dict.fromkeys(todo) if x not in levels]
        if not todo:
            break
        cached_export(work, todo, mounted, ".json", {"op": "export", "mode": "json"}, name=f"vmat{depth}", out=raw)
        nxt = []
        for g in todo:
            f = content_file(raw, g, ".json")
            data = json.loads(f.read_text(encoding="utf-8-sig")) if f.exists() else []
            obj = next((o for o in data if str(o.get("Type", "")).startswith("Material")), {})
            raw_objs[g] = obj
            levels[g] = {**obj.get("Properties", {}), "_cached": obj.get("CachedExpressionData") or {}}
            parent = game_ref((levels[g].get("Parent") or {}).get("ObjectPath", ""))
            if parent.startswith("/Game/"):
                nxt.append(parent)
        todo = nxt
    wanted = set()
    for g in roots:
        obj = raw_objs.get(g)
        if not obj:
            continue
        merged = merge_chain(g, levels)
        props = levels[g]
        own_textures = {}
        for t in props.get("TextureParameterValues") or []:
            name = (t.get("ParameterInfo") or {}).get("Name")
            if not name:
                continue
            path = (t.get("ParameterValue") or {}).get("ObjectPath")
            own_textures[name] = game_ref(path) if path else None
        switches = {}
        sp = props.get("StaticParametersRuntime") or props.get("StaticParameters") or obj.get("StaticParameters") or {}
        for sw in sp.get("StaticSwitchParameters") or []:
            sname = (sw.get("ParameterInfo") or {}).get("Name")
            if sname is not None and "Value" in sw:
                switches[sname] = bool(sw["Value"])
        params = {}
        over = props.get("BasePropertyOverrides") or {}
        if over:
            params["Properties"] = {"BasePropertyOverrides": over}
        if switches:
            params["Switches"] = switches
        blend = merged.get("blend") or ""
        if "Translucent" in blend or "Additive" in blend:
            params["IsTranslucent"] = True
        info = {"Textures": own_textures}
        if params:
            info["Parameters"] = params
        jf = content_file(out, g, ".json")
        jf.parent.mkdir(parents=True, exist_ok=True)
        jf.write_text(json.dumps(info, indent=1), encoding="utf-8")
        jf.with_name(jf.stem + ".chain.json").write_text(json.dumps(merged, indent=1), encoding="utf-8")
        parents = [c.rsplit("/", 1)[1] for c in merged.get("chain", [])[1:]]
        if parents and parents[-1] == "M_Hide":
            continue
        eff_tex = {**viewer_defaults(merged, own_textures), **merged.get("textures", {}), **own_textures}
        for ref in eff_tex.values():
            if isinstance(ref, str) and ref.startswith("/Game/"):
                wanted.add(game_ref(ref))
        if "IrisUVRadius" in (merged.get("defaults") or {}).get("scalars", {}):
            for ref in ((merged.get("defaults") or {}).get("textures") or {}).values():
                if isinstance(ref, str) and ref.startswith("/Game/"):
                    wanted.add(game_ref(ref))
    for ref in extra_tex or ():
        if isinstance(ref, str) and ref.startswith("/Game/"):
            wanted.add(game_ref(ref))
    missing = sorted(t for t in wanted if not content_file(out, t, ".png").exists())
    if missing:
        cached_export(work, missing, mounted, ".png", {"op": "export", "mode": "texture"}, name="vtex", out=out)


def cached_lobby_prop(work, target, pkgs, lobby, idles):
    """Cache vanilla lobby_prop lookup (including None) per (game_version, target, lobby)."""
    own = set(pkgs or ())
    m_hero = SKIN_DIR.search(target)
    can_cache = (not own) or (
        bool(m_hero) and lobby not in own and not any(
            p.startswith(f"/Game/Marvel/Characters/{m_hero[1]}/") and not re.search(r"/(Materials|Textures?)/", p)
            for p in own
        )
    )
    meta_file = None
    if can_cache:
        meta_key = hashlib.sha1(f"{target}|{lobby}".encode()).hexdigest()[:16]
        meta_file = vanilla_dir(work) / "lobby_prop_meta" / f"{meta_key}.json"
        if meta_file.is_file():
            try:
                return json.loads(meta_file.read_text(encoding="utf-8")).get("prop")
            except (OSError, ValueError):
                pass
    prop = lobby_prop(work, target, pkgs, lobby, idles)
    if meta_file is not None:
        meta_file.parent.mkdir(parents=True, exist_ok=True)
        tmp_m = meta_file.with_suffix(".json.tmp")
        tmp_m.write_text(json.dumps({"prop": prop}), encoding="utf-8")
        os.replace(tmp_m, meta_file)
    return prop


def _prop_cache_dir(work, prop):
    key = hashlib.sha1(
        f"{prop['mesh']}|{prop.get('idle') or ''}|{'|'.join(prop.get('materials') or ())}".encode()
    ).hexdigest()[:16]
    return vanilla_dir(work) / "lobby_prop" / key


def _apply_prop_files(src_dir, tmp):
    """Link a prop's Materials/*.json and tex/* + textures.json subset from src_dir into tmp."""
    if (src_dir / "Materials").is_dir():
        (tmp / "Materials").mkdir(parents=True, exist_ok=True)
        for f in (src_dir / "Materials").glob("*.json"):
            dst = tmp / "Materials" / f.name
            if not dst.exists():
                link_or_copy(f, dst)
    src_tj = src_dir / "textures.json"
    src_tex = json.loads(src_tj.read_text(encoding="utf-8")) if src_tj.is_file() else {}
    if src_tex:
        tj = tmp / "textures.json"
        old = json.loads(tj.read_text(encoding="utf-8")) if tj.is_file() else {}
        (tmp / "tex").mkdir(exist_ok=True)
        for ref, rel in src_tex.items():
            if ref in old:
                continue
            src_png = src_dir / rel
            if src_png.is_file():
                fname = src_png.name
                flat = fname if not (tmp / "tex" / fname).exists() else f"{hashlib.sha1(ref.encode()).hexdigest()[:8]}_{fname}"
                link_or_copy(src_png, tmp / "tex" / flat)
                old[ref] = f"tex/{flat}"
        tj.write_text(json.dumps(old, indent=1), encoding="utf-8")


def _prop_entry(prop, name, pidle):
    s = prop["socket"]
    q = s["q"]
    return {"glb": f"props/{name}.glb", "mesh": prop["mesh"], "bone": s["bone"],
            "t": [round(v * 0.01, 6) for v in (s["t"][0], s["t"][2], s["t"][1])],
            "q": [round(v, 6) for v in (-q[0], -q[2], -q[1], q[3])], "idle": pidle}


def _try_cached_prop(work, prop, pkgs, own_mi, tmp):
    """Link a cached vanilla prop into tmp and return its props.json entry, or None on miss/override."""
    own = set(pkgs or ())
    if prop["mesh"] in own or (prop.get("idle") and prop["idle"] in own):
        return None
    if any(m in own for m in (prop.get("materials") or ()) if m):
        return None
    cdir = _prop_cache_dir(work, prop)
    meta_f = cdir / "meta.json"
    if not meta_f.is_file():
        return None
    try:
        meta = json.loads(meta_f.read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    deps = set(meta.get("deps") or ())
    slot_stems = set(meta.get("slot_stems") or ())
    own_mi_stems = {p.rsplit("/", 1)[-1] for p in own_mi}
    if not own.isdisjoint(deps) or (slot_stems & own_mi_stems):
        return None
    name = meta.get("name") or ""
    cglb = cdir / f"{name}.glb"
    pidle = meta.get("pidle")
    if not name or not cglb.is_file() or (pidle and not (cdir / "idle.json").is_file()):
        return None
    (tmp / "props").mkdir(exist_ok=True)
    link_or_copy(cglb, tmp / "props" / f"{name}.glb")
    _apply_prop_files(cdir, tmp)
    for fname in ("idle.json", "idle.bin"):
        src_i = cdir / fname
        if src_i.is_file():
            (tmp / "props" / name).mkdir(parents=True, exist_ok=True)
            link_or_copy(src_i, tmp / "props" / name / fname)
    return _prop_entry(prop, name, pidle)


def _with_swaps(visible):
    """A blueprint skin's own materials stand in for its mesh's slots (skin_blueprint.py VIEWER_SWAPS)."""
    sw = globals().get("VIEWER_SWAPS")
    return visible | {s.replace(sw["from"], sw["to"]) for s in visible} if sw else visible


def lobby_export_viewer(work, target, pkgs, meshes, dest):
    """The 3D viewer's files for one mesh (repakxtra's Rotate in 3D), in dest (written in the work folder, then moved in).
    Caches vanilla .glb meshes, material JSONs and textures in vanilla_dir(work) via link_or_copy, and skips slots that
    scene.ts unconditionally hides (M_Hide, Armour/Armor, Shell, LOD, Rim)."""
    lobby = lobby_of(target, pkgs, meshes)
    own_mi = [p for p in pkgs if p.startswith(("/Game/Marvel/Characters/", "/Game/Marvel/VFX/")) and re.search(r"/MI_[^/]+$", p)]
    own_tex = [p for p in pkgs if p.startswith(("/Game/Marvel/Characters/", "/Game/Marvel/VFX/")) and re.search(r"/T_[^/]+$", p)]
    chars = [p for p in pkgs if p.startswith("/Game/Marvel/Characters/")]
    share = (not pkgs) or (bool(chars) and all(re.search(r"/(Materials|Textures?)/", p) for p in chars))
    cfg = json.loads((work / "config.json").read_text(encoding="utf-8"))
    bkey = hashlib.sha1(f"{VERSION}|{game_stamp(cfg)}|{target}|{lobby}".encode()).hexdigest()[:16]
    base_dir = dest.parent / VIEWER_BASE / bkey
    base = json.loads((base_dir / "base.json").read_text(encoding="utf-8")) if share and (base_dir / "base.json").exists() else None
    out = work / "vout"
    if base:
        stage("export")
        visible = _with_swaps({s for s in glb_materials(base_dir / "model.glb") if s and s != "None" and not viewer_slot_hidden(s)})
        mat_paths = [p for p in dict.fromkeys([*base["materials"], *own_mi]) if p.rsplit("/", 1)[-1] in visible]
        stage("materials")
        viewer_materials(work, out, mat_paths, pkgs, own_tex)
        tmp = work / "viewer3d"
        shutil.rmtree(tmp, ignore_errors=True)
        tmp.mkdir(parents=True)
        slots, textures, missing = viewer_files(out, base_dir / "model.glb", tmp, lobby.endswith("_Lobby"))
        (tmp / "model.json").write_text(json.dumps({**base["model"], "v": 3, "base": bkey, "materials": slots, "textures": textures,
                                                    "materialsMissing": missing}, indent=1), encoding="utf-8")
        viewer_lobby(work, target, tmp, pkgs)
        return place_viewer(tmp, dest)
    stage("export")
    glb = cached_viewer_glb(work, lobby, pkgs, out)
    if not glb:
        raise RuntimeError("the mesh did not export")
    tmp = work / "viewer3d"
    shutil.rmtree(tmp, ignore_errors=True)
    tmp.mkdir(parents=True)
    link_or_copy(glb, tmp / "model.glb")
    named = named_slots(work, out, tmp / "model.glb", lobby, pkgs, tmp, export_mats=False) or {}
    visible = _with_swaps({s for s in glb_materials(tmp / "model.glb") if s and s != "None" and not viewer_slot_hidden(s)})
    mesh_mats = mesh_material_paths(work, lobby, pkgs)
    mat_paths = [p for p in dict.fromkeys([*mesh_mats, *named.values(), *own_mi]) if p.rsplit("/", 1)[-1] in visible]
    stage("materials")
    viewer_materials(work, out, mat_paths, pkgs, own_tex)
    slots, textures, missing = viewer_files(out, tmp / "model.glb", tmp, lobby.endswith("_Lobby"))
    stage("pose")
    idles = game_idles(cfg)
    clips = idle_paths(target) + fallback_idles(target, idles)
    cached_idle(work, lobby, pkgs, clips, tmp / "model.glb", tmp)
    idle = json.loads((tmp / "idle.json").read_text(encoding="utf-8")) if (tmp / "idle.json").exists() else {}
    props = []
    prop = cached_lobby_prop(work, target, pkgs, lobby, idles)
    if prop:
        cached_entry = _try_cached_prop(work, prop, pkgs, own_mi, tmp)
        if cached_entry is not None:
            props.append(cached_entry)
        else:
            pout = work / "pout"
            pglb = cached_viewer_glb(work, prop["mesh"], pkgs, pout)
            if pglb:
                name = pglb.stem
                (tmp / "props").mkdir(exist_ok=True)
                link_or_copy(pglb, tmp / "props" / f"{name}.glb")
                pslots = glb_materials(pglb)
                swaps = {pslots[i]: m.rsplit("/", 1)[1] for i, m in enumerate(prop["materials"]) if i < len(pslots) and m}
                pstage = work / "pstage"
                shutil.rmtree(pstage, ignore_errors=True)
                (pstage / "Materials").mkdir(parents=True)
                for slot, m in swaps.items():
                    if m == "M_Hide":
                        (pstage / "Materials" / f"{slot}.json").write_text(json.dumps({"Parent": "M_Hide", "ParentChain": ["M_Hide"]}), encoding="utf-8")
                pvisible = {swaps.get(s) or s for s in pslots if s and s != "None" and not viewer_slot_hidden(s) and swaps.get(s) != "M_Hide"}
                pvisible = {s for s in pvisible if not viewer_slot_hidden(s)}
                pmesh_mats = mesh_material_paths(work, prop["mesh"], pkgs)
                pmats = [p for p in dict.fromkeys([*pmesh_mats,
                                                   *(m for m in prop["materials"] if m.startswith("/Game/") and not m.endswith("/M_Hide")),
                                                   *own_mi]) if p.rsplit("/", 1)[-1] in pvisible]
                viewer_materials(work, pout, pmats, pkgs, own_tex)
                viewer_files(pout, pglb, pstage, True, swaps)
                _apply_prop_files(pstage, tmp)
                pidle = None
                if prop.get("idle"):
                    export(work, [{"op": "idle", "paths": [prop["idle"]], "glb": str(tmp / "props" / f"{name}.glb"), "dir": str(tmp / "props" / name), "prop": True}],
                           CUE_ANIM if CUE_ANIM.exists() else CUE, "propidle", out=pout)
                    pidle_json = tmp / "props" / name / "idle.json"
                    pidle = f"props/{name}/idle.json" if pidle_json.is_file() and "anim" in json.loads(pidle_json.read_text(encoding="utf-8")) else None
                props.append(_prop_entry(prop, name, pidle))
                deps = {prop["mesh"], *pmesh_mats, *pmats}
                if prop.get("idle"):
                    deps.add(prop["idle"])
                deps.update(m for m in (prop.get("materials") or ()) if isinstance(m, str) and m.startswith("/Game/"))
                for p in pmats:
                    cf = content_file(pout, p, ".chain.json")
                    if cf.is_file():
                        for c in (json.loads(cf.read_text(encoding="utf-8")).get("chain") or ()):
                            if isinstance(c, str) and c.startswith("/Game/"):
                                deps.add(c)
                for f in (pstage / "Materials").glob("*.json"):
                    for ref in (json.loads(f.read_text(encoding="utf-8")).get("Textures") or {}).values():
                        if isinstance(ref, str) and ref.startswith("/Game/"):
                            deps.add(game_ref(ref))
                if (pstage / "textures.json").is_file():
                    for ref in json.loads((pstage / "textures.json").read_text(encoding="utf-8")):
                        if isinstance(ref, str) and ref.startswith("/Game/"):
                            deps.add(game_ref(ref))
                own = set(pkgs or ())
                own_mi_stems = {p.rsplit("/", 1)[-1] for p in own_mi}
                if own.isdisjoint(deps) and not (pvisible & own_mi_stems):
                    cdir = _prop_cache_dir(work, prop)
                    ctmp = cdir.with_name(cdir.name + ".tmp")
                    shutil.rmtree(ctmp, ignore_errors=True)
                    ctmp.mkdir(parents=True)
                    link_or_copy(pglb, ctmp / f"{name}.glb")
                    if (pstage / "Materials").is_dir():
                        (ctmp / "Materials").mkdir()
                        for f in (pstage / "Materials").glob("*.json"):
                            link_or_copy(f, ctmp / "Materials" / f.name)
                    if (pstage / "tex").is_dir():
                        (ctmp / "tex").mkdir()
                        for f in (pstage / "tex").iterdir():
                            if f.is_file():
                                link_or_copy(f, ctmp / "tex" / f.name)
                    if (pstage / "textures.json").is_file():
                        link_or_copy(pstage / "textures.json", ctmp / "textures.json")
                    for fname in ("idle.json", "idle.bin"):
                        src_i = tmp / "props" / name / fname
                        if src_i.is_file():
                            link_or_copy(src_i, ctmp / fname)
                    (ctmp / "meta.json").write_text(json.dumps({
                        "name": name, "pidle": pidle, "deps": sorted(deps), "slot_stems": sorted(pvisible),
                    }, indent=1), encoding="utf-8")
                    shutil.rmtree(cdir, ignore_errors=True)
                    try:
                        ctmp.rename(cdir)
                    except OSError:
                        shutil.rmtree(ctmp, ignore_errors=True)
        (tmp / "props.json").write_text(json.dumps(props, indent=1), encoding="utf-8")
    model = {"v": 3, "glb": "model.glb", "mesh": lobby, "target": target, "lobby": lobby.endswith("_Lobby"),
             "idle": {k: idle.get(k) for k in ("anim", "frames", "seconds", "none") if k in idle}, "props": props}
    extra = {"materials": slots, "textures": textures, "materialsMissing": missing}
    if share and not props:
        mats = sorted(p for p in mesh_mats if p.rsplit("/", 1)[-1] in visible)
        btmp = base_dir.with_name(bkey + ".tmp")
        shutil.rmtree(btmp, ignore_errors=True)
        btmp.mkdir(parents=True)
        for f in ("model.glb", "idle.json", "idle.bin"):
            if (tmp / f).exists():
                shutil.move(str(tmp / f), str(btmp / f))
        (btmp / "base.json").write_text(json.dumps({"materials": mats, "model": model, "stamp": base_stamp(cfg)}, indent=1), encoding="utf-8")
        shutil.rmtree(base_dir, ignore_errors=True)
        if not base_dir.exists():
            btmp.rename(base_dir)
        extra["base"] = bkey
    (tmp / "model.json").write_text(json.dumps({**model, **extra}, indent=1), encoding="utf-8")
    viewer_lobby(work, target, tmp, pkgs)
    place_viewer(tmp, dest)


if "VIEWER_SWAPS" in globals():
    _kit_export_viewer = lobby_export_viewer   # skin_blueprint.py's export_viewer, injected first, wraps this one
else:
    export_viewer = lobby_export_viewer


def cached_idle(work, lobby, pkgs, clips, glb_path, tmp_dir):
    """Cache vanilla lobby idle.json + idle.bin per (game_version, lobby, clip) when unmodded."""
    own = set(pkgs or ())
    can_cache = lobby not in own and all(c not in own for c in clips)
    cdir = None
    if can_cache and clips:
        key = hashlib.sha1(f"{lobby}|{lobby.endswith('_Lobby')}|{clips[0]}".encode()).hexdigest()[:16]
        cdir = vanilla_dir(work) / "idles" / key
        if (cdir / "idle.json").is_file() and (cdir / "idle.bin").is_file():
            link_or_copy(cdir / "idle.json", tmp_dir / "idle.json")
            link_or_copy(cdir / "idle.bin", tmp_dir / "idle.bin")
            return
    export(work, [{"op": "idle", "paths": clips, "glb": str(glb_path), "dir": str(tmp_dir), "lobby": lobby.endswith("_Lobby")}],
           CUE_ANIM if CUE_ANIM.exists() else CUE, "idle", out=work / "vout")
    if cdir and (tmp_dir / "idle.json").is_file() and (tmp_dir / "idle.bin").is_file():
        cdir.mkdir(parents=True, exist_ok=True)
        for fname in ("idle.json", "idle.bin"):
            tmp_c = cdir / (fname + ".tmp")
            shutil.copyfile(tmp_dir / fname, tmp_c)
            os.replace(tmp_c, cdir / fname)
