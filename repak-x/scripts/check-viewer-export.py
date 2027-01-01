"""Exercise app renderer fixes against a local reader without loading any game files."""
import json
import math
import os
from pathlib import Path
import runpy
import shutil
import sys
import threading
import wave
from unittest.mock import patch
from tempfile import TemporaryDirectory


def check_textures(reader, root):
    content = root / "Marvel" / "Content"
    content.mkdir(parents=True)
    (content / "MI_Suit.json").write_text(json.dumps({
        "Textures": {"Mask": None, "Normal": "/Game/T_N.T_N"},
    }))
    (content / "MI_Suit.chain.json").write_text(json.dumps({
        "textures": {"Mask": "/Game/T_Parent", "Color": "/Game/T_C"},
    }))
    dest = root / "viewer"
    with patch.dict(reader, glb_materials=lambda glb: ["MI_Suit"]):
        assert reader["viewer_files"](root, None, dest, False) == (1, 0, [])
    info = json.loads((dest / "Materials" / "MI_Suit.json").read_text())
    assert info["Textures"] == {"Mask": None, "Normal": "/Game/T_N", "Color": "/Game/T_C"}


def check_vfx_colors(reader, root):
    """The game's own effect colors are kept for the next mod, however the reader split its files, and a cut off line is read again."""
    work = root / "vfx"
    work.mkdir()
    (work / "config.json").write_text("{}")
    red, blue, gone = "/Game/VFX/MI_Red", "/Game/VFX/MI_Blue", "/Game/VFX/MI_Gone"
    asked = []

    def export_vectors(work, mis, name, out, config):
        asked.append(sorted(mis))
        out.mkdir(exist_ok=True)
        objs = [{"Package": p, "Properties": {"VectorParameterValues": [{"ParameterInfo": {"Name": "Color"}, "ParameterValue": {"R": v}}]}}
                for p, v in ((red, 1.0), (blue, 2.0)) if p in mis]
        (out / f"{len(asked)}.json").write_text(json.dumps(objs))
        return out

    colors = lambda *mis: {k[0]: v[0] for k, v in reader["vanilla_vectors"](work, list(mis)).items()}
    with patch.dict(reader, export_vectors=export_vectors, vanilla_dir=lambda work: root / "vfx_kept"):
        assert colors(red, gone) == {red: 1.0} and colors(red, gone) == {red: 1.0}
        assert colors(red, blue) == {red: 1.0, blue: 2.0}
        assert asked == [sorted([red, gone]), [blue]], f"only what is not kept is read: {asked}"
        kept, = (root / "vfx_kept").rglob("*.jsonl")
        kept.write_bytes(kept.read_bytes()[:-9])
        assert colors(red, blue) == {red: 1.0, blue: 2.0} == colors(red, blue) and asked[2:] == [[blue]], asked


def check_effects(reader, root):
    import base64
    import io
    Image = reader["Image"]
    poster = root / "three" / "Legacy.png"
    poster.parent.mkdir(exist_ok=True)
    legacy = root / "Legacy.png"
    legacy.write_bytes(b"saved Blender preview")
    frames = []
    for color in ("red", "blue"):
        frame = Image.new("RGBA", (384, 543))
        frame.paste(color, (50, 50, 150, 150))
        data = io.BytesIO()
        frame.save(data, "WEBP")
        frames.append(base64.b64encode(data.getvalue()).decode())

    def export(*args):
        folder = args[-1]
        folder.mkdir()
        (folder / "model.json").write_text("{}")

    def draw(folder, raw=False, early=None):
        assert json.loads((folder / "model.json").read_text())["effects"]
        batches = [[600, i, *(frames * 6)] for i in range(0, 600, 12)]
        with patch.object(sys, "stdin", io.StringIO("\n".join(map(json.dumps, batches[1:] + [{"count": 600}])))):
            reader["save_effects"](folder, batches[0])
        return frame, None

    with patch.dict(reader, WORK=root, export_viewer=export, draw_preview=draw):
        assert reader["three_character"](root, ["A"], ["mod"], poster, None) == 1
    assert legacy.read_bytes() == b"saved Blender preview"
    assert reader["flow_newer"](poster.parent, poster.stem)
    with Image.open(poster.with_suffix(".webp")) as clip:
        assert clip.is_animated and clip.info["loop"] == 0
        assert clip.convert("RGBA").getpixel((0, 0))[3] == 0
        assert clip.n_frames == 600
        durations = []
        for i in range(clip.n_frames):
            clip.seek(i)
            clip.load()
            durations.append(clip.info["duration"])
        assert durations == [17, 16, 17] * 200 and sum(durations) == 10000


def check_forms(reader, root):
    poster = root / "forms.png"
    poster.write_bytes(b"old")
    image = reader["Image"].new("RGBA", (16, 16), "gray")
    with patch.dict(reader, WORK=root, export_viewer=lambda *a: None), \
            patch.dict(reader, draw_preview=lambda *a, **kw: next(draws)):
        def frames():
            yield image, None
            raise RuntimeError("second form failed")
        draws = frames()
        try:
            reader["three_character"](root, ["A", "B"], [], poster, None)
            raise AssertionError("Expected the second draw to fail")
        except RuntimeError as e:
            assert str(e) == "second form failed"
    assert poster.read_bytes() == b"old", "A failed form must preserve earlier forms"
    draws = iter([(image, None)] * 2)
    second = root / "forms@2.png"
    second.write_bytes(b"old second")
    replace = os.replace

    def locked(src, dest):
        if dest == second:
            raise PermissionError("locked")
        return replace(src, dest)

    with patch.dict(reader, WORK=root / "scratch", export_viewer=lambda *a: None,
                    draw_preview=lambda *a, **kw: next(draws)), patch("os.replace", side_effect=locked):
        try:
            reader["three_character"](root, ["A", "B"], [], poster, None)
            raise AssertionError("Expected the second write to fail")
        except PermissionError:
            pass
    assert poster.read_bytes() == b"old" and second.read_bytes() == b"old second"

    third = root / "forms@3.png"
    third.write_bytes(b"old third")

    def locked_extra(src, dest):
        if src == third:
            raise PermissionError("locked")
        return replace(src, dest)

    with patch.dict(reader, WORK=root / "scratch", export_viewer=lambda *a: None,
                    draw_preview=lambda *a, **kw: (image, None)), patch("os.replace", side_effect=locked_extra):
        try:
            reader["three_character"](root, ["A"], [], poster, None)
            raise AssertionError("Expected a locked obsolete form to prevent publication")
        except PermissionError:
            pass
    assert poster.read_bytes() == b"old" and second.read_bytes() == b"old second" and third.read_bytes() == b"old third"

    lock = root / "forms.lock"
    release = reader["release_lock"]
    webp = third.with_suffix(".webp")
    slots = [third.with_suffix(ext) for ext in (".dance", ".dance2")]
    neighbors = [root / name for name in ("forms@Alt@2.png", "forms@Alt@3.webp", "forms@\uff13.png", "forms@3.txt")]
    for path in neighbors:
        path.write_bytes(b"keep")
    for count in (1, 2):
        second.write_bytes(b"old second")
        third.write_bytes(b"old third")
        webp.write_bytes(b"old animation")
        for slot in slots:
            slot.mkdir()
            (slot / "model.json").write_text("{}")
        released = []

        def stop_after_save(fd):
            release(fd)
            released.append((second.exists(), any(p.exists() for p in [third, webp, *slots])))

        with patch.dict(reader, WORK=root / "scratch", export_viewer=lambda *a: None,
                        draw_preview=lambda *a, **kw: (image, None), release_lock=stop_after_save):
            assert reader["three_character"](root, ["A", "B"][:count], [], poster, None) == count
        for path in neighbors:
            assert path.is_file() and path.read_bytes() == b"keep", f"Changed unrelated preview {path.name}"
        assert lock.exists() and released == [(count == 2, False)], "Stop can see obsolete forms at unlock"


def check_failed_redraw(reader, root):
    # A preview drawn in an older look is drawn again, and a failed redraw keeps its still and glow loop
    poster = root / "redraw" / "Skin.png"
    poster.parent.mkdir()
    clip = poster.with_name("Skin.effects.webm")
    poster.write_bytes(b"older look")
    clip.write_bytes(b"older loop")
    assert reader["cache_hit"]({"sig": "1:x", "kind": "character"}, "2:x", poster.parent, "Skin") is None

    def fail(*a, **kw):
        raise RuntimeError("draw failed")
    with patch.dict(reader, WORK=root / "scratch", export_viewer=lambda *a: None, draw_preview=fail):
        try:
            reader["three_character"](root, ["A"], ["mod"], poster, None)
            raise AssertionError("Expected the redraw to fail")
        except RuntimeError as e:
            assert str(e) == "draw failed"
    assert poster.read_bytes() == b"older look" and clip.read_bytes() == b"older loop", "A failed redraw must keep the old preview"


def check_cancel_keeps_entry(reader, root):
    # A Stop, a user's Generate over a redraw, or the app closing breaks the mod in hand: no error saved at this look
    source = Path(reader["generate"].__code__.co_filename).read_text(encoding="utf-8")
    guard = '        except Exception as e:  # one broken mod must not stop the rest\n            if run_ended():\n                break\n            kind = f"error: {e}"\n'
    assert source.count(guard) == 1, "an ended run would save the mod in hand as an error, and it would never redraw"

    class Closed:
        def write(self, s): raise OSError(22, "Invalid argument")
        def flush(self): raise OSError(22, "Invalid argument")
    work = root / "ended" / "previews" / "work"
    work.mkdir(parents=True)
    with patch.dict(reader, WORK=work):
        assert not reader["run_ended"]()
        with patch.object(sys, "stdout", Closed()):
            assert reader["run_ended"](), "the app closing must end the run"
        (root / "ended" / "cancel").write_bytes(b"")
        assert reader["run_ended"](), "a Stop must end the run"


def check_stop_keeps_clip(reader, root):
    # A run ended while effects record after the early still: the draw fails, so the mod's previous clip is not removed
    import io
    folder = root / "stopped.3d"
    folder.mkdir()
    reader["Image"].new("RGBA", (16, 16), "gray").save(folder / "poster.png")
    for ended in (True, False):
        with patch.dict(reader, run_ended=lambda: ended), patch.object(sys, "stdin", io.StringIO('{"still": true}\nnull\n')):
            try:
                got = reader["draw_preview"](folder, raw=True, early=lambda poster: True)
            except RuntimeError:
                got = None
        assert (got is None) == ended, "an ended run must fail the draw" if ended else "a failed recording keeps the still"


def check_staging(reader, root):
    def before_stop(_, out):
        folder = reader["preview_folder"]()
        assert folder.parent == root / "work" / "work", "Stop must not strand a draw in the saved preview folder"
        assert reader["VIEWER_BASE"] == root / "3d-base", "Keep the shared Rotate mesh cache"
    with patch.dict(reader, _generate=before_stop):
        reader["generate"](None, root)
        reader["generate"](None, root / "three")


def check_index_lock(reader, root):
    index = root / "lock" / "index.json"
    index.parent.mkdir()
    index.write_text("{}")
    replace, tries = os.replace, []

    def held(src, dest):
        tries.append(dest)
        if len(tries) < 3:
            raise PermissionError("the app is reading it")
        return replace(src, dest)
    with patch("os.replace", side_effect=held), patch("time.sleep"):
        reader["write_atomic"](index, '{"A":{}}')
    assert index.read_text() == '{"A":{}}' and len(tries) == 3, "A briefly held index.json must be written after a retry"
    with patch("os.replace", side_effect=PermissionError("held")), patch("time.sleep"):
        try:
            reader["write_atomic"](index, '{"B":{}}')
            raise AssertionError("An index.json held past every retry must raise")
        except PermissionError:
            pass
    assert index.read_text() == '{"A":{}}', "A refused write must leave the old index.json"


def check_dance(reader, root):
    try:
        reader["pick_clips"]({"Dance": (0, "")})
        raise AssertionError("Incomplete animation metadata must preserve the old preview")
    except RuntimeError:
        pass
    poster = root / "test.webp"
    tracks = root / "test.dance"
    image = reader["Image"].new("RGBA", (16, 16), "gray")
    for i in range(2):
        staged = root / ("draw-" + str(i) + ".3d")
        staged.mkdir()
        (staged / "model.json").write_text(str(i))
        if i == 0:
            reader["commit_dance"](staged, image, poster)
            previous = poster.read_bytes()
            assert previous.endswith(b"RXD1")
        else:
            with patch("os.replace", side_effect=PermissionError("locked")):
                try:
                    reader["commit_dance"](staged, image, poster)
                    raise AssertionError("A locked poster must fail")
                except PermissionError:
                    pass
            assert poster.read_bytes() == previous
        assert (tracks / "model.json").read_text() == "0"
    staged.mkdir(exist_ok=True)
    (staged / "model.json").write_text("1")

    class Stopped(BaseException):
        pass
    with patch("os.replace", side_effect=Stopped):
        try:
            reader["commit_dance"](staged, image, poster)
            raise AssertionError("The poster must be the commit point")
        except Stopped:
            pass
    assert poster.read_bytes() == previous
    assert (tracks / "model.json").read_text() == "0", "Stop must leave the original tracks playing"
    staged.mkdir(exist_ok=True)
    (staged / "model.json").write_text("2")
    reader["commit_dance"](staged, image, poster)
    tracks = root / "test.dance2"
    assert poster.read_bytes().endswith(b"RXD2") and (tracks / "model.json").read_text() == "2"
    # The previous cleanup was interrupted after it had deleted the manifest.
    incomplete = root / "test.dance"
    incomplete.mkdir(exist_ok=True)
    (incomplete / "idle.bin").write_bytes(b"leftover")
    staged.mkdir()
    (staged / "model.json").write_text("3")
    reader["commit_dance"](staged, image, poster)
    assert poster.read_bytes().endswith(b"RXD1") and (incomplete / "model.json").read_text() == "3"
    assert not (incomplete / "idle.bin").exists()
    tracks = incomplete
    reader["keep_only"](root, "test", ".webp")
    assert tracks.is_dir()
    reader["keep_only"](root, "test", ".png")
    assert not tracks.exists()


def check_audio(reader, root):
    with patch.dict(reader, REPAK=root / "missing", run=lambda *args: type("Result", (), {
        "stdout": "Marvel/Content/WwiseAudio/song.wem\n../Marvel/Content/WwiseAudio/other.wem"
    })), patch.dict(os.environ, REPAKXTRA_UAT="reader"):
        try:
            reader["sound_pak"](root, {}, root / "music.pak")
            raise AssertionError("Validate the complete list before extracting sound files")
        except RuntimeError as error:
            assert "unsafe file path" in str(error)
    mono = root / "mono.wav"
    with wave.open(str(mono), "wb") as f:
        f.setparams((1, 2, 24000, 0, "NONE", ""))
        f.writeframes(bytes.fromhex("004000c00100"))
    dest = root / "mix.wav"
    assert reader["mix_wavs"]([mono, mono], dest)
    with wave.open(str(dest)) as f:
        assert f.getnchannels() == 2 and f.getframerate() == 24000
        assert f.readframes(3).hex() == "ff7fff7f0080008002000200"


def check_lamps(reader, root):
    lamp = lambda **p: {"Type": "SpotLightComponent", "Name": "Fill_Light", "Properties": {"LightingChannels": {"bChannel1": True}, **p}}
    cd = [round(r["intensity"] * math.pi, 3) for r in reader["rig_lights"]([
        lamp(Intensity=2000.0), lamp(Intensity=10.0, IntensityUnits="ELightUnits::Candelas"), lamp()])]
    assert cd == [3.2, 10, 8], f"a lamp without a unit is not in candelas: {cd}"

    # a skin's own lamps, not those of its second form
    own = "/Game/Marvel/Characters/1029/1029001/1029001_HeroDetail_LightBP"
    form = own.replace("1029001_Hero", "1029001_10291_Hero")
    picked, orig = [], reader["export"]
    try:
        def fake(w, steps, *a, **k):
            if steps[0]["op"] == "list":
                Path(steps[0]["out"]).write_text(f"{form}\n{own}\n", encoding="utf-8")
            else:
                picked.extend(steps[0]["paths"])
                raise RuntimeError("stop")   # nothing is read here
        reader["export"] = fake
        work = root / "lamp_work"
        work.mkdir()
        (work / "config.json").write_text('{"paks": ""}', encoding="utf-8")
        reader["lobby_rig"](work, "/Game/Marvel/Characters/1029/1029001/Meshes/SK_1029_1029001", root)
    finally:
        reader["export"] = orig
    assert picked[:1] == [own], f"lamps of {picked}"


def check_optimizations(reader, root):
    # 1. preview=True skips viewer_sounds and viewer_physics, preview=False calls all three.
    calls = []
    orig_rig, orig_snd, orig_phys = reader["lobby_rig"], reader["viewer_sounds"], reader["viewer_physics"]
    try:
        reader["lobby_rig"] = lambda w, t, d, m=(): calls.append(("rig", bool(m)))
        reader["viewer_sounds"] = lambda w, d: calls.append(("sounds",))
        reader["viewer_physics"] = lambda w, d: calls.append(("physics",))
        reader["viewer_lobby"](root, "/Game/Marvel/Characters/1014/1014001/Meshes/SK_1014001", root, (), preview=True)
        assert calls == [("rig", False)], f"preview=True should skip sounds/physics: {calls}"
        calls.clear()
        reader["viewer_lobby"](root, "/Game/Marvel/Characters/1014/1014001/Meshes/SK_1014001", root, (), preview=False)
        assert calls == [("rig", False), ("sounds",), ("physics",)], f"preview=False should run all three: {calls}"
    finally:
        reader["lobby_rig"], reader["viewer_sounds"], reader["viewer_physics"] = orig_rig, orig_snd, orig_phys

    # 2. link_or_copy hard-links on same filesystem.
    src = root / "orig.bin"
    dst = root / "linked.bin"
    src.write_bytes(b"hello-hardlink")
    reader["link_or_copy"](src, dst)
    assert dst.read_bytes() == b"hello-hardlink"
    assert os.stat(src).st_ino == os.stat(dst).st_ino

    # 3. cached_idle hits cache on second call when unmodded.
    work = root / "idle_work"
    work.mkdir(exist_ok=True)
    (work / "config.json").write_text('{"paks": ""}', encoding="utf-8")
    t1, t2 = root / "idle_t1", root / "idle_t2"
    t1.mkdir(exist_ok=True)
    t2.mkdir(exist_ok=True)
    exp_calls = []
    orig_exp = reader["export"]
    try:
        def fake_export(w, steps, *args, **kwargs):
            exp_calls.append(steps[0]["op"])
            d = Path(steps[0]["dir"])
            (d / "idle.json").write_text('{"anim": "A", "frames": 10}', encoding="utf-8")
            (d / "idle.bin").write_bytes(b"\x01\x02\x03\x04")
        reader["export"] = fake_export
        lobby = "/Game/Marvel/Characters/1014/1014001/Meshes/SK_1014001_Lobby"
        clips = ["/Game/Marvel/Characters/1014/1014001/Anim/Idle"]
        reader["cached_idle"](work, lobby, [], clips, t1 / "model.glb", t1)
        reader["cached_idle"](work, lobby, [], clips, t2 / "model.glb", t2)
        assert exp_calls == ["idle"], f"second cached_idle should hit cache: {exp_calls}"
        assert (t2 / "idle.json").read_text(encoding="utf-8") == '{"anim": "A", "frames": 10}'
        assert (t2 / "idle.bin").read_bytes() == b"\x01\x02\x03\x04"
    finally:
        reader["export"] = orig_exp


def _make_glb(path, mat_names):
    import struct
    body = json.dumps({"asset": {"version": "2.0"}, "materials": [{"name": n} for n in mat_names]}, separators=(",", ":")).encode()
    body += b" " * (-len(body) % 4)
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_bytes(b"glTF" + struct.pack("<III", 2, 20 + len(body), len(body)) + b"JSON" + body)


def list_idles(cfg):
    assert threading.current_thread() is threading.main_thread(), "listing the idles ends the exporters another step may be using"
    return []


def check_phase21_cache_and_hidden(reader, root):
    lobby = "/Game/Marvel/Characters/1014/1014001/Meshes/SK_1014001_Lobby"
    mi_body = "/Game/Marvel/Characters/1014/1014001/Materials/MI_1014001_Body"
    mi_hide = "/Game/Marvel/Characters/1014/1014001/Materials/M_Hide"
    mi_shell = "/Game/Marvel/Characters/1014/1014001/Materials/MI_1014001_Shell"
    master = "/Game/Marvel/Characters/Common/M_Common_Body"
    tex_base = "/Game/Marvel/Characters/1014/1014001/Textures/T_1014001_Body_D"
    tex_norm = "/Game/Marvel/Characters/1014/1014001/Textures/T_1014001_Body_N"
    tex_def = "/Game/Marvel/Characters/Common/T_Default_ORM"
    tex_cleared = "/Game/Marvel/Characters/Common/T_Parent_Mask"

    calls = []

    def fake_export(work, steps, exe=None, name="spec", out=None, config="config.json"):
        out = out or work / "out"
        for step in steps:
            mode = step.get("mode") or step.get("op")
            paths = list(step.get("paths") or [])
            calls.append((mode, list(paths), step.get("mesh_materials")))
            if mode == "mesh":
                for p in paths:
                    _make_glb(reader["content_file"](out, p, ".glb"),
                              ["MI_1014001_Body", "M_Hide", "MI_1014001_Shell"])
            elif mode == "json":
                for p in paths:
                    f = reader["content_file"](out, p, ".json")
                    f.parent.mkdir(parents=True, exist_ok=True)
                    if p == lobby:
                        doc = [{"Type": "SkeletalMesh", "SkeletalMaterials": [
                            {"MaterialSlotName": "Body", "Material": {"ObjectPath": mi_body + ".0"}},
                            {"MaterialSlotName": "Hide", "Material": {"ObjectPath": mi_hide + ".0"}},
                            {"MaterialSlotName": "Shell", "Material": {"ObjectPath": mi_shell + ".0"}},
                        ]}]
                    elif p == mi_body:
                        doc = [{"Type": "MaterialInstanceConstant", "Properties": {
                            "Parent": {"ObjectPath": master + ".0"},
                            "TextureParameterValues": [
                                {"ParameterInfo": {"Name": "BaseColor"}, "ParameterValue": {"ObjectPath": tex_base + ".0"}},
                                {"ParameterInfo": {"Name": "Normal"}, "ParameterValue": {"ObjectPath": tex_norm + ".0"}},
                                {"ParameterInfo": {"Name": "Mask"}, "ParameterValue": None},
                            ],
                        }}]
                    elif p == master:
                        doc = [{"Type": "Material", "Properties": {
                            "TextureParameterValues": [
                                {"ParameterInfo": {"Name": "Mask"}, "ParameterValue": {"ObjectPath": tex_cleared + ".0"}},
                            ],
                        }, "CachedExpressionData": {
                            "RuntimeEntries[3]": {"ParameterInfoSet": [{"Name": "ORM"}]},
                            "TextureValues": [{"AssetPathName": tex_def + ".T_Default_ORM"}],
                        }}]
                    else:
                        raise AssertionError(f"Hidden or unexpected material exported: {p}")
                    f.write_text(json.dumps(doc), encoding="utf-8")
            elif mode == "texture":
                for p in paths:
                    f = reader["content_file"](out, p, ".png")
                    f.parent.mkdir(parents=True, exist_ok=True)
                    f.write_bytes(b"PNG:" + p.encode())
            elif mode == "idle":
                d = Path(step["dir"])
                (d / "idle.json").write_text('{"anim": "Idle", "frames": 10}', encoding="utf-8")
                (d / "idle.bin").write_bytes(b"\x00\x01")
        return out

    w1 = root / "p21_w1"
    w2 = root / "p21_w2"
    for w in (w1, w2):
        w.mkdir()
        (w / "config.json").write_text('{"paks": ""}', encoding="utf-8")
    d1, d2 = root / "p21_d1.3d", root / "p21_d2.3d"

    with patch.dict(reader, export=fake_export, game_idles=list_idles,
                    lobby_prop=lambda *a: None, viewer_lobby=lambda *a: None,
                    idle_paths=lambda t: ["/Game/Marvel/Characters/1014/1014001/Anim/Lobby_Stand_Idle"]):
        # First export: vanilla skin (no mod overrides). Mesh exported with mesh_materials=False;
        # M_Hide and MI_1014001_Shell never exported; vanilla textures exported and cached.
        reader["export_viewer"](w1, lobby, [], [lobby], d1)
        mesh_calls = [c for c in calls if c[0] == "mesh"]
        assert mesh_calls == [("mesh", [lobby], False)], f"expected mesh_materials=False: {mesh_calls}"
        tex_calls = [p for m, ps, _ in calls if m == "texture" for p in ps]
        assert sorted(tex_calls) == sorted([tex_base, tex_norm, tex_def]), f"unexpected textures: {tex_calls}"
        assert tex_cleared not in tex_calls, "cleared override texture should not be exported"
        model1 = json.loads((d1 / "model.json").read_text(encoding="utf-8"))
        assert model1["materials"] == 1 and model1["materialsMissing"] == [], model1
        mat1 = json.loads((d1 / "Materials" / "MI_1014001_Body.json").read_text(encoding="utf-8"))
        assert mat1["Textures"]["Mask"] is None
        assert mat1["Textures"]["ORM"] == tex_def
        assert not (d1 / "Materials" / "M_Hide.json").exists()
        assert not (d1 / "Materials" / "MI_1014001_Shell.json").exists()

        # Second export: texture mod overriding only tex_base, with a fresh dest parent so 3d-base is not used.
        # Vanilla mesh (.glb), vanilla material JSONs, and unchanged vanilla textures (tex_norm, tex_def)
        # must all hit vanilla_dir cache; only mod-overridden tex_base exports fresh!
        calls.clear()
        d2_dir = root / "p21_other"
        d2_dir.mkdir()
        d2 = d2_dir / "mod.3d"
        reader["export_viewer"](w2, lobby, [tex_base], [lobby], d2)
        assert [c for c in calls if c[0] == "mesh"] == [], f"vanilla glb should hit cache: {calls}"
        assert [c for c in calls if c[0] == "json"] == [], f"vanilla material JSONs should hit cache: {calls}"
        tex_calls2 = [p for m, ps, _ in calls if m == "texture" for p in ps]
        assert tex_calls2 == [tex_base], f"only mod texture should export on 2nd run: {tex_calls2}"
        assert (d2 / "tex" / "T_1014001_Body_D.png").exists()
        assert (d2 / "tex" / "T_1014001_Body_N.png").exists()
        assert (d2 / "tex" / "T_Default_ORM.png").exists()

        # Third export: same dest parent (3d-base hit) with mod overriding tex_base.
        calls.clear()
        w3 = root / "p21_w3"
        w3.mkdir()
        (w3 / "config.json").write_text('{"paks": ""}', encoding="utf-8")
        d3 = root / "p21_d3.3d"
        reader["export_viewer"](w3, lobby, [tex_base], [lobby], d3)
        assert [c for c in calls if c[0] in ("mesh", "json", "idle")] == [], f"3d-base hit should skip mesh/json/idle: {calls}"
        tex_calls3 = [p for m, ps, _ in calls if m == "texture" for p in ps]
        assert tex_calls3 == [tex_base], f"3d-base hit should only export mod texture: {tex_calls3}"
        model3 = json.loads((d3 / "model.json").read_text(encoding="utf-8"))
        assert model3.get("base") and model3["materials"] == 1 and model3["materialsMissing"] == [], model3


def check_lobby_prop_cache(reader, root):
    lobby = "/Game/Marvel/Characters/1023/1023001/Meshes/SK_1023001_Lobby"
    mi_body = "/Game/Marvel/Characters/1023/1023001/Materials/MI_1023001_Body"
    tex_body = "/Game/Marvel/Characters/1023/1023001/Textures/T_1023001_Body_D"
    prop_mesh = "/Game/Marvel/Characters/1023/1023001/Weapons/Meshes/SK_1023_Weapon"
    prop_mi = "/Game/Marvel/Characters/1023/1023001/Weapons/Materials/MI_1023_Weapon"
    prop_tex = "/Game/Marvel/Characters/1023/1023001/Weapons/Textures/T_1023_Weapon_D"
    prop_idle = "/Game/Marvel/Characters/1023/1023001/Weapons/Anim/Weapon_Idle"
    prop_info = {
        "mesh": prop_mesh,
        "materials": [""],
        "socket": {"bone": "WeaponPoint", "t": [10, 20, 30], "q": [0, 0, 0, 1]},
        "idle": prop_idle,
    }

    lobby_none = "/Game/Marvel/Characters/1025/1025001/Meshes/SK_1025001_Lobby"
    mi_none = "/Game/Marvel/Characters/1025/1025001/Materials/MI_1025001_Body"
    tex_none = "/Game/Marvel/Characters/1025/1025001/Textures/T_1025001_Body_D"

    calls = []
    prop_lookups = []

    def fake_lobby_prop(work, target, pkgs, lob, idles):
        prop_lookups.append(target)
        return prop_info if target == lobby else None

    def fake_export(work, steps, exe=None, name="spec", out=None, config="config.json"):
        out = out or work / "out"
        for step in steps:
            mode = step.get("mode") or step.get("op")
            paths = list(step.get("paths") or [])
            calls.append((mode, list(paths), bool(step.get("prop"))))
            if mode == "mesh":
                for p in paths:
                    mat = "MI_1023_Weapon" if p == prop_mesh else ("MI_1025001_Body" if p == lobby_none else "MI_1023001_Body")
                    _make_glb(reader["content_file"](out, p, ".glb"), [mat])
            elif mode == "json":
                for p in paths:
                    f = reader["content_file"](out, p, ".json")
                    f.parent.mkdir(parents=True, exist_ok=True)
                    if p == lobby:
                        doc = [{"Type": "SkeletalMesh", "SkeletalMaterials": [
                            {"MaterialSlotName": "Body", "Material": {"ObjectPath": mi_body + ".0"}}]}]
                    elif p == lobby_none:
                        doc = [{"Type": "SkeletalMesh", "SkeletalMaterials": [
                            {"MaterialSlotName": "Body", "Material": {"ObjectPath": mi_none + ".0"}}]}]
                    elif p == prop_mesh:
                        doc = [{"Type": "SkeletalMesh", "SkeletalMaterials": [
                            {"MaterialSlotName": "Weapon", "Material": {"ObjectPath": prop_mi + ".0"}}]}]
                    elif p in (mi_body, mi_none, prop_mi):
                        tex = prop_tex if p == prop_mi else (tex_none if p == mi_none else tex_body)
                        doc = [{"Type": "MaterialInstanceConstant", "Properties": {
                            "TextureParameterValues": [
                                {"ParameterInfo": {"Name": "BaseColor"}, "ParameterValue": {"ObjectPath": tex + ".0"}},
                            ]}}]
                    else:
                        doc = []
                    f.write_text(json.dumps(doc), encoding="utf-8")
            elif mode == "texture":
                for p in paths:
                    f = reader["content_file"](out, p, ".png")
                    f.parent.mkdir(parents=True, exist_ok=True)
                    f.write_bytes(b"PNG:" + p.encode())
            elif mode == "idle":
                d = Path(step["dir"])
                d.mkdir(parents=True, exist_ok=True)
                tag = "WeaponIdle" if step.get("prop") else "BodyIdle"
                (d / "idle.json").write_text(json.dumps({"anim": tag, "frames": 12}), encoding="utf-8")
                (d / "idle.bin").write_bytes(b"\x01\x02" if step.get("prop") else b"\x03\x04")
        return out

    def make_work(name):
        w = root / name
        w.mkdir()
        (w / "config.json").write_text('{"paks": ""}', encoding="utf-8")
        return w

    with patch.dict(reader, export=fake_export, game_idles=lambda cfg: [],
                    lobby_prop=fake_lobby_prop, viewer_lobby=lambda *a: None,
                    idle_paths=lambda t: [t.rsplit("/Meshes/", 1)[0] + "/Anim/Lobby_Stand_Idle"]):
        # 1. Vanilla export of a skin with a lobby prop populates both lobby_prop_meta and lobby_prop caches.
        d1 = root / "prop_d1.3d"
        reader["export_viewer"](make_work("prop_w1"), lobby, [], [lobby], d1)
        assert prop_lookups == [lobby], f"expected 1 lobby_prop lookup: {prop_lookups}"
        assert any(m == "mesh" and prop_mesh in ps for m, ps, _ in calls)
        assert any(m == "idle" and is_prop for m, _, is_prop in calls)
        assert (d1 / "props.json").is_file()
        assert (d1 / "props" / "SK_1023_Weapon.glb").is_file()
        assert (d1 / "props" / "SK_1023_Weapon" / "idle.json").is_file()
        assert (d1 / "Materials" / "MI_1023_Weapon.json").is_file()
        assert prop_tex in json.loads((d1 / "textures.json").read_text(encoding="utf-8"))

        # 2. Repeat export (body texture mod) hits both lobby_prop_meta and lobby_prop caches:
        # no lobby_prop call, no prop mesh/idle/material/texture export, identical prop outputs.
        calls.clear()
        prop_lookups.clear()
        d2 = root / "prop_d2.3d"
        reader["export_viewer"](make_work("prop_w2"), lobby, [tex_body], [lobby], d2)
        assert prop_lookups == [], f"repeat export should hit lobby_prop_meta cache: {prop_lookups}"
        assert not any(m == "mesh" and prop_mesh in ps for m, ps, _ in calls), f"prop mesh should hit cache: {calls}"
        assert not any(m == "idle" and is_prop for m, _, is_prop in calls), f"prop idle should hit cache: {calls}"
        assert [p for m, ps, _ in calls if m == "texture" for p in ps] == [tex_body], f"only body mod tex should export: {calls}"
        assert (d2 / "props.json").read_text(encoding="utf-8") == (d1 / "props.json").read_text(encoding="utf-8")
        assert (d2 / "props" / "SK_1023_Weapon.glb").read_bytes() == (d1 / "props" / "SK_1023_Weapon.glb").read_bytes()
        assert (d2 / "props" / "SK_1023_Weapon" / "idle.json").read_text(encoding="utf-8") == (d1 / "props" / "SK_1023_Weapon" / "idle.json").read_text(encoding="utf-8")
        assert (d2 / "props" / "SK_1023_Weapon" / "idle.bin").read_bytes() == (d1 / "props" / "SK_1023_Weapon" / "idle.bin").read_bytes()
        assert (d2 / "Materials" / "MI_1023_Weapon.json").read_text(encoding="utf-8") == (d1 / "Materials" / "MI_1023_Weapon.json").read_text(encoding="utf-8")
        assert prop_tex in json.loads((d2 / "textures.json").read_text(encoding="utf-8"))

        # 3. Mod overriding a prop texture bypasses the prop cache and exports the prop texture fresh.
        calls.clear()
        prop_lookups.clear()
        d3 = root / "prop_d3.3d"
        reader["export_viewer"](make_work("prop_w3"), lobby, [prop_tex], [lobby], d3)
        assert prop_lookups == [], f"texture-only mod should still hit lobby_prop_meta cache: {prop_lookups}"
        assert any(m == "texture" and prop_tex in ps for m, ps, _ in calls), f"overridden prop tex must export fresh: {calls}"
        assert any(m == "idle" and is_prop for m, _, is_prop in calls), f"bypassed prop should re-run prop idle: {calls}"

        # 4. Negative caching: skin with lobby_prop(...) == None does not re-query lobby_prop on second run.
        calls.clear()
        prop_lookups.clear()
        n1_dir = root / "prop_none_1"
        n2_dir = root / "prop_none_2"
        n1_dir.mkdir()
        n2_dir.mkdir()
        reader["export_viewer"](make_work("prop_wn1"), lobby_none, [], [lobby_none], n1_dir / "skin.3d")
        reader["export_viewer"](make_work("prop_wn2"), lobby_none, [], [lobby_none], n2_dir / "skin.3d")
        assert prop_lookups == [lobby_none], f"negative lobby_prop lookup should be cached: {prop_lookups}"
        assert not (n2_dir / "skin.3d" / "props.json").exists()


if __name__ == "__main__":
    os.environ.setdefault("REPAKXTRA_KIT", str(Path(os.environ["APPDATA"]) / "repakxtra" / "preview-kit"))
    with TemporaryDirectory() as tmp:
        root = Path(tmp)
        os.environ["REPAKXTRA_WORK"] = str(root / "work")
        runtime = shutil.copytree(Path(__file__).resolve().parents[1] / "src/preview_fixes", root / "rt")
        os.environ["REPAKXTRA_DRAW"] = "three"
        sys.argv.append("--viewer")
        reader = runpy.run_path(str(runtime / "runtime.py"))["main"].__globals__
        lobby = reader["lobby_export_viewer"]
        assert reader["_kit_export_viewer"] is lobby and reader["export_viewer"] is not lobby, "a blueprint skin's export wraps the lobby export"
        check_textures(reader, root)
        check_audio(reader, root)
        check_forms(reader, root)
        check_failed_redraw(reader, root)
        check_cancel_keeps_entry(reader, root)
        check_stop_keeps_clip(reader, root)
        check_effects(reader, root)
        check_vfx_colors(reader, root)
        check_dance(reader, root)
        check_staging(reader, root)
        check_index_lock(reader, root)
        check_lamps(reader, root)
        check_optimizations(reader, root)
        check_phase21_cache_and_hidden(reader, root)
        check_lobby_prop_cache(reader, root)
        print("Viewer export passed")
