"""Render through the app while the generator still owns the preview reservation."""
import base64
import glob
import io
import uuid
from PIL import Image


def save_effects(folder, batch):
    # Keep the canvas encoder's pixels. Stream whole-canvas WebP frames instead of
    # holding several GB of decoded textures for a long glow cycle.
    def chunk(tag, data):
        return tag + len(data).to_bytes(4, "little") + data + bytes(len(data) % 2)

    def pixels(encoded):
        raw = base64.b64decode(encoded, validate=True)
        with Image.open(io.BytesIO(raw), formats=["WEBP"]) as frame:
            if frame.size != (384, 543) or frame.is_animated:
                raise ValueError("Invalid effect frame")
        at, parts = 12, []
        while at + 8 <= len(raw):
            size = int.from_bytes(raw[at + 4:at + 8], "little")
            end = at + 8 + size + size % 2
            if raw[at:at + 4] in (b"ALPH", b"VP8 ", b"VP8L"):
                parts.append(raw[at:end])
            at = end
        if not parts or at != len(raw):
            raise ValueError("Incomplete WebP frame")
        return b"".join(parts)

    path = folder / "effects.webp"
    dimensions = (383).to_bytes(3, "little") + (542).to_bytes(3, "little")
    # The reply that ends this draw is not a list. A failure anywhere reads through it, or the next draw would read leftover frames.
    line = "[" if isinstance(batch, list) else ""
    try:
        count, index, first, changed = batch[0], 0, None, False
        with path.open("wb") as out:
            out.write(b"RIFF" + bytes(4) + b"WEBP")
            out.write(chunk(b"VP8X", bytes([0x12, 0, 0, 0]) + dimensions))
            out.write(chunk(b"ANIM", bytes(6)))
            while isinstance(batch, list):
                if batch[:2] != [count, index] or not 2 <= count <= 7200 or not 3 <= len(batch) <= 14:
                    raise ValueError("Invalid effect batch")
                for data in batch[2:]:
                    frame = pixels(data)
                    first = first or frame
                    changed |= frame != first
                    # 17, 16, 17 ms per three samples. Replace all pixels, including transparent ones.
                    duration = (17, 16, 17)[index % 3]
                    out.write(chunk(b"ANMF", bytes(6) + dimensions + bytes([duration, 0, 0, 2]) + frame))
                    index += 1
                line = sys.stdin.readline()
                batch = json.loads(line)
            if not batch or batch.get("count") != count or index != count:
                raise ValueError((batch or {}).get("error") or "Incomplete effect loop")
            size = out.tell() - 8
            out.seek(4)
            out.write(size.to_bytes(4, "little"))
    except Exception:
        while line.startswith("["):
            line = sys.stdin.readline()
        raise
    if not changed:
        path.unlink()
    return batch


_PREVIEW_MODE = False


def check_poster(folder):
    poster_path = folder / "poster.png"
    if not poster_path.is_file() or poster_path.stat().st_size == 0:
        raise ValueError("Missing preview poster")
    with Image.open(poster_path, formats=["PNG"]) as image:
        if not (0 < image.width <= 2048 and 0 < image.height <= 3072):
            raise ValueError("Invalid preview dimensions")
    return poster_path


def finish_reply(folder, reply):
    if isinstance(reply, list):
        t_fx = time.perf_counter()
        reply = save_effects(folder, reply)
        _prof_log("effect_encode", (time.perf_counter() - t_fx) * 1000.0)
    elif reply and reply.get("count"):
        raise ValueError("Missing effect frames")
    if not reply or reply.get("error"):
        raise RuntimeError((reply or {}).get("error") or "Three.js did not return a preview")
    if reply.get("hasEffects"):
        effects_path = folder / "effects.webm"
        if not effects_path.is_file() or effects_path.stat().st_size == 0:
            raise ValueError("Missing effect video")
    return reply


def draw_preview(folder, raw=False, early=None):
    stage("draw")
    t0 = time.perf_counter()
    print("PREVIEW_DRAW " + folder.stem, flush=True)
    reply = json.loads(sys.stdin.readline())
    if isinstance(reply, dict) and reply.get("still"):
        # The poster is saved and effects are still recording. early() publishes it; when it does, a failed or stopped
        # recording keeps that still and only drops the effects. The reply that ends the draw is always read.
        shown = False
        if early:
            try:
                shown = early(check_poster(folder))
            except Exception as e:
                print(f"# {folder.stem}: early still skipped: {e}", file=sys.stderr, flush=True)
        try:
            reply = finish_reply(folder, json.loads(sys.stdin.readline()))
        except Exception as e:
            if not shown or run_ended():   # a stopped run keeps the previous clip beside the early still
                raise
            print(f"# {folder.stem}: effects skipped: {e}", file=sys.stderr, flush=True)
            EXTRA["no_effects"] = True   # kept in its index entry so the next run records it again
            (folder / "effects.webm").unlink(missing_ok=True)
            (folder / "effects.webp").unlink(missing_ok=True)
            reply = {"savedPoster": True}
    else:
        reply = finish_reply(folder, reply)
    if reply.get("savedPoster"):
        poster_path = check_poster(folder)
        _prof_log("three_draw", (time.perf_counter() - t0) * 1000.0)
        if raw:
            return poster_path, reply.get("camera")
        with Image.open(poster_path, formats=["PNG"]) as image:
            return image.convert("RGBA"), reply.get("camera")
    stream = io.BytesIO(base64.b64decode(reply["image"], validate=True))
    with Image.open(stream, formats=["PNG"]) as image:
        if not (0 < image.width <= 2048 and 0 < image.height <= 3072):
            raise ValueError("Invalid preview dimensions")
        _prof_log("three_draw", (time.perf_counter() - t0) * 1000.0)
        return image.convert("RGBA"), reply.get("camera")


def run_ended():
    """A Stop, a user's Generate over a redraw, or the app closing ended the run under the mod in hand."""
    if (WORK.parent.parent / "cancel").exists():
        return True
    try:
        print(flush=True)   # a blank line the app skips: it fails once the app has closed its end
        return False
    except OSError:
        return True


def preview_folder():
    return WORK / ("draw-" + uuid.uuid4().hex + ".3d")


def three_character(work, targets, pkgs, out_png, bl, meshes=()):
    global _PREVIEW_MODE
    targets = [targets] if isinstance(targets, str) else targets
    made = []
    motion = []
    live = []
    for target in targets:
        folder = preview_folder()
        try:
            t_exp = time.perf_counter()
            _PREVIEW_MODE = True
            try:
                export_viewer(work, target, pkgs, meshes, folder)
            finally:
                _PREVIEW_MODE = False
            _prof_log("three_export", (time.perf_counter() - t_exp) * 1000.0)
            manifest = folder / "model.json"
            if pkgs and manifest.is_file():
                info = json.loads(manifest.read_text(encoding="utf-8"))
                info["effects"] = True
                manifest.write_text(json.dumps(info), encoding="utf-8")

            def early(poster):
                # One form only: a set of forms is published together after the last one is drawn.
                shown = work / "form-early.png"
                shutil.copyfile(poster, shown)
                publish(work, out_png, [out_png], [(shown, out_png)], stale=False)
                live.append(out_png)
                print(f"PREVIEW {out_png.stem}", flush=True)
                return True

            image, _ = draw_preview(folder, raw=True, early=early if len(targets) == 1 else None)
            path = out_png if not made else extra_png(out_png, len(made) + 1)
            tmp = work / f"form-{len(made)}.png"
            if live:
                tmp = None
            elif isinstance(image, Path):
                os.replace(image, tmp)
            else:
                image.save(tmp, compress_level=2)
            made.append((tmp, path))
            if (folder / "effects.webm").is_file():
                clip = work / f"effect-{len(made)}.webm"
                os.replace(folder / "effects.webm", clip)
                motion.append((clip, path.with_name(f"{path.stem}.effects.webm")))
            elif (folder / "effects.webp").is_file():
                clip = work / f"effect-{len(made)}.webp"
                os.replace(folder / "effects.webp", clip)
                clip.touch()
                motion.append((clip, path.with_suffix(".webp")))
        finally:
            shutil.rmtree(folder, ignore_errors=True)
    moves = [(tmp, path) for tmp, path in made if tmp] + motion
    if moves or live:
        publish(work, out_png, [path for _, path in made], moves)
    return len(made)


def publish(work, out_png, posters, moves, stale=True):
    # Stop takes the same lock before ending the process. Keep the previous set until all moves succeed.
    lock = acquire_lock(WORK.parent / "forms.lock")
    if lock is None:
        raise RuntimeError("Preview save interrupted")
    replaced = []
    try:
        published = {path for _, path in moves}
        for tmp, path in moves:
            backup = tmp.with_suffix(".old") if path.is_file() else None
            if backup:
                shutil.copyfile(path, backup)
            os.replace(tmp, path)
            replaced.append((path, backup))
        # Remove stale effect clips for the forms we just wrote (e.g. old .webp or removed .effects.webm).
        # An early still keeps the previous clip, so a run that is stopped while recording leaves its last complete set.
        for png_path in posters if stale else ():
            for old in (png_path.with_name(f"{png_path.stem}.effects.webm"), png_path.with_suffix(".webp")):
                if old not in published and old.is_file():
                    backup = work / f"stale-{uuid.uuid4().hex}.old"
                    os.replace(old, backup)
                    replaced.append((old, backup))
        # Obsolete forms must also be reversible until the entire set is published.
        for path in out_png.parent.glob(f"{glob.escape(out_png.stem)}@*.*"):
            stem = path.name[:-len(".effects.webm")] if path.name.endswith(".effects.webm") else path.stem
            number = stem[len(out_png.stem) + 1:]
            if not number.isascii() or not number.isdecimal() or int(number) <= len(posters):
                continue
            poster = (path.suffix in (".png", ".webp") or path.name.endswith(".effects.webm")) and path.is_file()
            tracks = path.suffix in (".dance", ".dance2") and (path / "model.json").is_file()
            if poster or tracks:
                backup = work / f"extra-{uuid.uuid4().hex}.old"
                os.replace(path, backup)
                replaced.append((path, backup))
    except OSError:
        for path, backup in reversed(replaced):
            if backup:
                os.replace(backup, path)
            else:
                path.unlink(missing_ok=True)
        raise
    finally:
        release_lock(lock)


_pick_clips = pick_clips


def pick_clips(meta, most=2):
    usable = {path: data for path, data in meta.items() if data[0] > 0 and data[1]}
    if meta and not usable:
        raise RuntimeError("Could not read animation lengths or skeletons. Check this mod against the current game version.")
    return _pick_clips(usable, most)


def three_dance(work, clips, meshes, out_webp):
    t_rig = time.perf_counter()
    montages = [p + "_MT" for p, _ in clips]
    dcache = vanilla_dir(work) / "dance_mesh"
    mesh, glb, mesh_json = None, None, None
    for m in meshes:
        c_glb = content_file(dcache, m, ".glb")
        c_json = content_file(dcache, m, ".json")
        if c_glb.is_file() and c_json.is_file():
            mesh, glb, mesh_json = m, c_glb, c_json
            break
    if mesh:
        out = export(work, [{"op": "export", "mode": "json", "paths": montages}],
                     CUE_ANIM, "rig", out=work / "rig") if montages else (work / "rig")
    else:
        out = export(work, [{"op": "export", "mode": "mesh", "mesh_format": "gltf",
                             "mesh_materials": False, "paths": meshes},
                            {"op": "export", "mode": "json", "paths": montages + meshes}],
                     CUE_ANIM, "rig", out=work / "rig")
        mesh, glb = next(((m, f) for m in meshes for f in out.rglob(m.rsplit("/", 1)[-1] + ".glb")), (None, None))
        if mesh and glb:
            mesh_json = content_file(out, mesh, ".json")
            c_glb = content_file(dcache, mesh, ".glb")
            c_json = content_file(dcache, mesh, ".json")
            c_glb.parent.mkdir(parents=True, exist_ok=True)
            link_or_copy(glb, c_glb)
            if mesh_json.is_file():
                link_or_copy(mesh_json, c_json)
    if not mesh or not glb:
        raise RuntimeError("Missing animation mesh")
    _prof_log("three_dance_rig", (time.perf_counter() - t_rig) * 1000.0)

    def read(path):
        f = mesh_json if path == mesh and mesh_json and mesh_json.is_file() else content_file(out, path, ".json")
        return json.loads(f.read_text(encoding="utf-8-sig")) if f.exists() else []

    skin = int(m[1]) if (m := re.search(r"/Characters/\d+/\d+(\d{3})/", mesh)) else 1
    hidden = hidden_materials([read(p) for p in montages], read(mesh), skin)
    folder = work / "dance"
    folder.mkdir()
    try:
        model = folder / "model.glb"
        link_or_copy(glb, model)
        steps = [{"op": "idle", "paths": [p], "glb": str(model), "dir": str(folder / str(i))}
                 for i, (p, _) in enumerate(clips)]
        stage("tracks")
        export(work, steps, CUE_ANIM, "tracks", out=work / "tracks")
        for i, (path, _) in enumerate(clips):
            directory = folder / str(i)
            track = json.loads((directory / "idle.json").read_text(encoding="utf-8-sig"))
            if (not track.get("tracks") or track["frames"] < 2 or track["seconds"] <= 0
                    or Path(track["anim"]).name != Path(path).name or track["bin"] != "idle.bin"
                    or not (directory / "idle.bin").stat().st_size):
                raise RuntimeError("Incomplete animation track for " + path)
        info = {"v": 2, "glb": model.name, "mesh": glb.stem, "dance": len(clips), "hide": hidden}
        manifest = folder / "model.json"
        manifest.write_text(json.dumps(info), encoding="utf-8")
        ready = preview_folder()
        folder.rename(ready)
        folder = ready
        manifest = folder / "model.json"
        image, info["camera"] = draw_preview(folder)
        manifest.write_text(json.dumps(info), encoding="utf-8")
        commit_dance(folder, image, out_webp)
    finally:
        shutil.rmtree(folder, ignore_errors=True)
    return True


def commit_dance(folder, image, poster):
    # Stop can kill the process between any two moves. Only the poster selects the active tracks.
    previous = b""
    if poster.is_file() and poster.stat().st_size >= 4:
        with poster.open("rb") as saved:
            saved.seek(-4, 2)
            previous = saved.read()
    second = previous == b"RXD1"
    dest = poster.with_suffix(".dance2" if second else ".dance")
    tmp = folder.with_suffix(".webp")
    try:
        image.save(tmp, quality=95, xmp=b"RXD2" if second else b"RXD1")
        if dest.is_dir():
            shutil.rmtree(dest)
        folder.rename(dest)
        os.replace(tmp, poster)
    finally:
        tmp.unlink(missing_ok=True)
    old = poster.with_suffix(".dance" if second else ".dance2")
    if (old / "model.json").is_file():
        shutil.rmtree(old, ignore_errors=True)


_kit_render_character = three_character
_cache_hit_effects = cache_hit


def cache_hit(last, sig, out_dir, key):
    """A still published without the effects it should have is rendered again."""
    return None if last.get("no_effects") else _cache_hit_effects(last, sig, out_dir, key)


assert cache_hit({"no_effects": True, "sig": "s", "kind": "character"}, "s", None, "K") is None
_generate = generate


def generate(a, out_dir):
    global VIEWER_BASE
    # Temporary draws use the locked scratch tree but still share Rotate in 3D meshes.
    root = out_dir.resolve()
    VIEWER_BASE = (root.parent if root.name == "three" else root) / "3d-base"
    return _generate(a, out_dir)
