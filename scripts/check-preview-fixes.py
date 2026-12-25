"""Focused checks for the preview correction, without requiring Blender."""
import ast
from pathlib import Path
from types import SimpleNamespace
import importlib.util
import sys

sys.dont_write_bytecode = True

root = Path(__file__).resolve().parents[1]
source = root / "repak-x/src/preview_fixes/galactic_mane.py"
spec = importlib.util.spec_from_file_location("galactic_mane", source)
fix = importlib.util.module_from_spec(spec)
spec.loader.exec_module(fix)

spec = importlib.util.spec_from_file_location("material_fixes", root / "repak-x/src/preview_fixes/material_fixes.py")
materials = importlib.util.module_from_spec(spec)
spec.loader.exec_module(materials)
chain = {"vectors": {"A": 1, "B": 2}, "scalars": {"AOIntensity": 0.7}, "defaults": {"vectors": {"B": 9, "C": 3}, "scalars": {"AOIntensity": 0.0, "Metailic": 1.0}}}
merged = materials.with_defaults(chain)
assert merged["vectors"] == {"A": 1, "B": 2, "C": 3} and merged["scalars"] == {"AOIntensity": 0.7, "Metailic": 1.0}
assert materials.with_defaults(None) is None


class Basis:
    reset = False
    def identity(self): self.reset = True


class Bones(dict):
    def __iter__(self): return iter(self.values())


def skeleton():
    names = ["hair_c_01", "hair_03_01_l", "spine_05", "head"]
    bones = Bones((n, SimpleNamespace(name=n, matrix_basis=Basis())) for n in names)
    curves = [SimpleNamespace(data_path=f'pose.bones["{n}"].location') for n in names]
    action = SimpleNamespace(layers=[SimpleNamespace(strips=[SimpleNamespace(channelbags=[SimpleNamespace(fcurves=curves)])])])
    return SimpleNamespace(pose=SimpleNamespace(bones=bones), animation_data=SimpleNamespace(action=action)), curves


job = {"model": "SK_1026_1026300_Lobby.uemodel", "anim": "/1026001/Animations/HeroDetails/Lobby_Stand_Idle.ueanim"}
a, curves = skeleton()
assert fix.fix_lobby_mane(a, job) == 2
assert all(a.pose.bones[n].matrix_basis.reset for n in ["hair_c_01", "hair_03_01_l"])
assert not a.pose.bones["spine_05"].matrix_basis.reset
assert len(curves) == 2 and all('hair_' not in c.data_path for c in curves)
a, curves = skeleton()
assert fix.fix_lobby_mane(a, {**job, "anim": job["anim"].replace("1026001", "1026300")}) == 0
assert fix.fix_lobby_mane(a, {**job, "model": "SK_1029_1029001.uemodel"}) == 0
assert len(curves) == 4
def load(name):
    spec = importlib.util.spec_from_file_location(name, root / f"repak-x/src/preview_fixes/{name}.py")
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    return mod


layers = load("translucent_layers")
chain = lambda master, tex: {"chain": ["/Game/x/" + master], "textures": dict.fromkeys(tex, "/Game/t")}
assert layers.layer_kind("MI_1014001_Hair_03", {}, chain("M_Common_Translucent_Lobby", ["BaseColor", "OpacityMask"])) == "layer"
assert layers.layer_kind("MI_1014001_Hair_03", {}, chain("M_Common_Translucent", ["OpacityMask"])) is None          # no color: stays hidden
assert layers.layer_kind("MI_1014001_Eyes_02", {}, chain("M_SimpleGlass_EyesHighLight", ["HighlightMask"])) == "highlight"   # the catch-light glass, even by an eye name
assert layers.layer_kind("MI_1015001_Eyes_03", {}, chain("M_Common_Translucent", ["BaseColor", "OpacityMask"])) is None   # an eye overlay stays hidden
assert all(layers.FACE_SLOT.search(n) for n in ("MI_1015001_Head", "MI_1014001_Eyes_02", "MI_1017001_Eyeshighlight", "MI_1020001_Tooth"))
assert not any(layers.FACE_SLOT.search(n) for n in ("MI_1015001_Body", "MI_1014001_Hair_01", "MI_1012001_Headband", "MI_1015001_Equip_01"))
assert layers.layer_kind("MI_1014001_Hair_03", {}, chain("M_RimOnly", [])) is None and layers.layer_kind("x", {}, None) is None
try:
    import numpy as np
except ImportError:
    np = None
if np is not None:   # the renderer has numpy in Blender, this machine's python may not
    cosmic = load("cosmic_tuning")
    cosmic.np = np   # the renderer runs all the fixes in one namespace
    assert abs(cosmic.box_blur(np.full((9, 9), 0.3), 2) - 0.3).max() < 1e-9
for path in (root / "repak-x/src/preview_fixes").glob("*.py"):
    ast.parse(path.read_text(encoding="utf-8"))

# Ordinary PAKs keep their original read path. A stripped one is staged only after its names are checked.
import tempfile
sound = load("sound_pak")
sound.os = SimpleNamespace(environ={"REPAKXTRA_UAT": "asset-tool"})
sound.REPAK = SimpleNamespace(is_file=lambda: True)
with tempfile.TemporaryDirectory() as temp:
    work = Path(temp)
    calls = []
    def run(command, timeout):
        calls.append(command)
        return SimpleNamespace(stdout="Marvel/Content/WwiseAudio/test.bnk\n")
    sound.run = run
    assert sound.sound_pak(work, {"aes": "test-key"}, "original.pak") == "original.pak"
    assert len(calls) == 1 and not list(work.iterdir())
    def stripped(command, timeout):
        calls.append(command)
        return SimpleNamespace(stdout="Marvel/Content/WwiseAudio/test.bnk\n" if command[1] == "list_pak" else "")
    sound.run = stripped
    calls.clear()
    assert sound.sound_pak(work, {"aes": "test-key"}, "original.pak") == work / "sound.pak"
    assert [c[1] for c in calls] == ["list", "list_pak", "extract_pak", "pack"]
    for unsafe in ("../outside.bnk", "C:/outside.bnk", "a/../../outside.bnk", "a\\..\\outside.bnk"):
        sound.run = lambda command, timeout: SimpleNamespace(stdout=unsafe if command[1] == "list_pak" else "")
        try:
            sound.sound_pak(work, {"aes": "test-key"}, "original.pak")
            raise AssertionError("unsafe path was accepted")
        except RuntimeError as error:
            assert "unsafe" in str(error)
print("PASS: sound preview fallback preserves ordinary PAKs and refuses paths outside its staging folder")
print("PASS: borrowed idle mane tracks removed; body pose, own skin animations and other heroes preserved")
