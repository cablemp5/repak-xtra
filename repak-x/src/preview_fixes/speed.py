"""Faster previews, the same pictures. One exporter serves the whole run: it mounts the game once, and an exporter that
can swap (it prints "SWAP 1", Cue4Export's MOUNT line) takes each mod's paks on and off in about 0.01 s instead of
mounting the game again (about 2.3 s). An older one serves every "game alone" export of the run (a VFX mod's game
colors, sound banks, skin tables, the "before" renders) and each mod gets its own, as before. A VFX card's game colors
are cached per game version, so only instances no earlier card read are exported. The dance outline grows its alpha
with numpy, the same pixels as MaxFilter in a fifteenth of the time."""
import ctypes
import socket
# The bundled reader shares the app's asset tool, including single-shot list and repack calls.
if not UAT.is_file() and os.environ.get("REPAKXTRA_UAT"):
    UAT = Path(os.environ["REPAKXTRA_UAT"])
_kit_run_spec, _kit_close_exporters = run_spec, close_exporters

# ---------- helper programs kept running between runs (keeper.py) ----------
# Seconds a kept program waits for the next run before it ends. The app says how long (xtra_previews.rs: 300 with Faster
# processing on, 60 with it off: a 3D view opened after that loads the game again, 17 s instead of 4, and until then the
# helpers hold about 3 GB). The app ends them when the game starts (stop_kept)
KEEP_IDLE = int(v) if (v := os.environ.get("REPAKXTRA_KEEP_IDLE", "")).isdigit() else 90


def _running(pid, since=None):
    """Whether a process with this id is still running (true when it cannot tell: the connection then decides). With
    `since`, the time its state file was written, a process started after that is another one with a reused id."""
    try:
        k = ctypes.windll.kernel32
        k.OpenProcess.restype = ctypes.c_void_p   # a 64-bit handle, not the default 32-bit int
        h = k.OpenProcess(0x1000, False, pid)   # PROCESS_QUERY_LIMITED_INFORMATION
        if not h:
            return False
        h = ctypes.c_void_p(h)
        code = ctypes.c_ulong()
        ok = k.GetExitCodeProcess(h, ctypes.byref(code))
        made, other = ctypes.c_ulonglong(), ctypes.c_ulonglong()
        timed = since is not None and k.GetProcessTimes(h, ctypes.byref(made), ctypes.byref(other), ctypes.byref(other), ctypes.byref(other))
        k.CloseHandle(h)
        if timed and made.value / 1e7 - 11644473600 > since + 2:   # FILETIME to Unix seconds, 2 s for coarse file times
            return False
        return not ok or code.value == 259   # STILL_ACTIVE
    except Exception:
        return True


assert os.name != "nt" or (_running(os.getpid()) and not _running(0x7FFFFFF0)
                           and _running(os.getpid(), time.time()) and not _running(os.getpid(), time.time() - 3600))


class _Lines:
    """A kept program's output or errors: lines as they come, ended by its end or the connection's."""
    def __init__(self):
        self.q = queue.Queue()

    def __iter__(self):
        return self

    def __next__(self):
        line = self.q.get()
        if line is None:
            self.q.put(None)   # ended for every later reader too
            raise StopIteration
        return line


class _In:
    def __init__(self, kept):
        self.kept = kept

    def write(self, text):
        self.kept.sock.sendall(text.encode("utf-8"))

    def flush(self):
        pass

    def close(self):
        self.kept.release()


class _Kept:
    """What subprocess.Popen gives the generator (stdin, stdout, stderr, poll, wait, kill, args), for a program a keeper
    runs: closing its stdin hands it back still running, kill ends it."""
    def __init__(self, cmd, extra, merge):
        self.args = [str(c) for c in cmd]
        state = WORK.parent / "keep" / (hashlib.sha1(json.dumps([self.args, extra], sort_keys=True).encode()).hexdigest()[:16] + ".json")
        self.stdin, self.stdout, self.stderr = _In(self), _Lines(), _Lines()
        self.done = False
        self.sock = self._connect(state)
        if self.sock is None:
            state.unlink(missing_ok=True)   # a keeper that is gone left it behind
            subprocess.Popen([sys.executable, str(runtime / "keeper.py"), str(state), str(KEEP_IDLE), json.dumps(self.args), json.dumps(extra)],
                             stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL,
                             creationflags=NO_WINDOW | 0x00000200, close_fds=True)   # its own process group: Ctrl+C in a console run stays ours
            end = time.time() + 15
            while self.sock is None and time.time() < end:
                time.sleep(0.05)
                self.sock = self._connect(state)
            if self.sock is None:
                raise RuntimeError("the keeper did not start")
        errs = self.stdout if merge else self.stderr

        def pump():
            try:
                for line in self.lines:
                    (self.stdout if line[:1] == "O" else errs).q.put(line[1:])
            except (OSError, ValueError):
                pass
            self.done = True
            self.stdout.q.put(None)
            self.stderr.q.put(None)
        threading.Thread(target=pump, daemon=True).start()

    def _connect(self, state):
        """The keeper's socket once it has let us in (its line "K", after what the program printed at its start, which
        goes to stdout as if just printed); None without a keeper that answers."""
        try:
            st = json.loads(state.read_text(encoding="utf-8"))
            # a killed keeper's port refuses only after about 2 s on Windows, and its id may belong to a new process by now
            if not _running(int(st["pid"]), state.stat().st_mtime):
                return None
            sock = socket.create_connection(("127.0.0.1", int(st["port"])), timeout=3)
            sock.settimeout(10)
            sock.sendall((st["token"] + "\n").encode("utf-8"))
            lines = sock.makefile("r", encoding="utf-8", errors="replace", newline="\n")
            while True:
                line = lines.readline()
                if not line:   # a keeper on its way out took the connection and dropped it
                    sock.close()
                    return None
                if line[:1] == "K":
                    break
                if line[:1] == "O":
                    self.stdout.q.put(line[1:])
            sock.settimeout(None)
            self.lines = lines
            return sock
        except (OSError, ValueError, KeyError):
            return None

    def release(self):
        if not self.done:
            self.done = True
            try:
                self.sock.sendall(b"\0IDLE\n")
                self.sock.shutdown(socket.SHUT_WR)
            except OSError:
                pass

    def poll(self):
        return 0 if self.done else None

    def wait(self, timeout=None):
        return 0

    def kill(self):
        self.done = True
        try:
            self.sock.shutdown(socket.SHUT_RDWR)   # dropped without the idle line: the keeper ends the program. A plain
            self.sock.close()                      # close waits for the reader thread's file, and never reached it
        except OSError:
            pass


def kept(cmd, extra=None, merge=False):
    """The program started, or the one a keeper still has from the last run. Any trouble with the keeper: started the
    plain way, as before."""
    if os.environ.get("REPAKXTRA_KEEP", "1") != "0":
        try:
            return _Kept(cmd, extra or {}, merge)
        except Exception as e:
            print(f"# keeper: {e}, starting {Path(str(cmd[0])).name} the plain way", file=sys.stderr, flush=True)
    return subprocess.Popen([str(c) for c in cmd], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                            stderr=subprocess.STDOUT if merge else subprocess.PIPE, text=True, encoding="utf-8", errors="replace",
                            creationflags=NO_WINDOW, env={**os.environ, **(extra or {})})

_SHARED = {}   # (exe, the game's config text) -> {"server": (proc, lines), "swap": bool, "extra": [mounted mod folders]}
_ASKING = []   # non-empty while a line waits for its answer: a timeout then kills the shared exporters instead of asking them


def split_config(config):
    """(the config's text without its mods, the mod folders it mounts) or None when it cannot be read. An empty folder
    mounts nothing (a "before" render mounts one)."""
    try:
        cfg = json.loads(Path(config).read_text(encoding="utf-8"))
    except (OSError, ValueError):
        return None
    extra = [p for p in cfg.pop("extra_paks", None) or [] if Path(p).is_dir() and any(Path(p).iterdir())]
    return json.dumps(cfg, sort_keys=True), extra


_SHARED_LOCK = threading.Lock()   # warm_exporter starts it on a thread while a request may already wait for it


def shared_exporter(exe, text):
    """The run's exporter for this game config, started with the game alone; None when this build cannot serve."""
    with _SHARED_LOCK:
        return _shared_exporter(exe, text)


def warm_exporter(cfg):
    """The run's exporter started on a thread now, the game mounted with no mod: the first export after an unpack finds it
    ready. Its start and the game's mount (about 6 s) ran after the unpack (about 10 s cold) and now run beside it: a
    first 3D view of an encrypted mod took 24 s with no helper open. Any trouble: the export starts it as before."""
    text = json.dumps({k: v for k, v in cfg.items() if k != "extra_paks"}, sort_keys=True)
    def go():
        try:
            if str(CUE) not in _no_serve:
                shared_exporter(CUE, text)
        except Exception as e:
            print(f"# exporter warm-up: {e}", file=sys.stderr, flush=True)
    t = threading.Thread(target=go, daemon=True)
    _WARMING.append(t)
    t.start()


_WARMING = []   # warm_exporter's threads: joined before the run hands its exporters back (close_shared_exporters)


def paks_stamp(cfg):
    """The newest file in Paks, read the way the kit's sound-name freshness check reads it (wwise_names): a .pak-only patch
    changes it, game_stamp (.utoc files only) would not, and a kept exporter would serve the old names as new."""
    paks = Path(cfg.get("paks") or "")
    return max((f.stat().st_mtime for f in paks.iterdir() if f.is_file()), default=0) if paks.is_dir() else 0


def _game_exporter(exe, text):
    """The exporter serving this game config: the one the last run left mounted, when there is one and the game has not
    changed since (a patched game: a new one)."""
    config = WORK / "_game" / (hashlib.sha1(text.encode()).hexdigest()[:16] + ".json")
    config.parent.mkdir(parents=True, exist_ok=True)
    config.write_text(text, encoding="utf-8")
    return kept([str(exe), "--serve", str(config)], {"REPAKXTRA_GAME": str(paks_stamp(json.loads(text)))}, merge=True)


def start_exporter(cfg):
    """--warm (xtra_previews.rs warm_preview_reader): the exporter started with the game alone and handed to its keeper
    at once, still mounting, so the app's warm-up ends in under a second and the next run's first export waits only for
    what is left of the mount. One already kept is only touched, which restarts its idle time."""
    text = json.dumps({k: v for k, v in cfg.items() if k != "extra_paks"}, sort_keys=True)
    proc = _game_exporter(CUE, text)
    if isinstance(proc, _Kept):
        proc.release()
    else:   # no keeper: nothing would hold it for the next run
        stop(proc)


def _shared_exporter(exe, text):
    key = (str(exe), text)
    s = _SHARED.get(key)
    if s and s["server"][0].poll() is None:
        return s
    proc = _game_exporter(exe, text)
    q = queue.Queue()

    def pump():
        for line in proc.stdout:
            q.put(line)
        q.put(None)
    threading.Thread(target=pump, daemon=True).start()
    try:
        code, lines = _answer((proc, q), "READY", 300)
    except EOFError:   # no --serve in this build
        _no_serve.add(str(exe))
        return None
    except Exception:   # a hang past the timeout: never left running
        stop(proc)
        raise
    if code:
        stop(proc)
        raise RuntimeError(f"{Path(str(exe)).name} could not mount: {''.join(lines)[-800:]}")
    s = _SHARED[key] = {"server": (proc, q), "swap": any(l.startswith("SWAP ") for l in lines), "extra": []}
    return s


def stop(proc):
    try:
        proc.kill()
        proc.wait(10)
    except Exception:
        pass


def drop(key):
    """A shared exporter ended and forgotten: the next request starts a fresh one."""
    s = _SHARED.pop(key, None)
    if s:
        stop(s["server"][0])


def ask(server, line, timeout):
    """One line to the exporter and its DONE code, with the lines before it."""
    _ASKING.append(1)
    try:
        server[0].stdin.write(f"{line}\n")
        server[0].stdin.flush()
        return _answer(server, "DONE", timeout)
    except EOFError as e:
        raise RuntimeError(f"Cue4Export ended: {e}") from None
    finally:
        _ASKING.pop()


# ---------- the app's own reader (xtra_preview_read.rs), asked before Cue4Export ----------
READER = os.environ.get("REPAKXTRA_READER", "")   # "<port>:<token>" while the app answers this run
_PLAIN = set()   # mod folders mounted as they were shipped: a repacked one is always Cue4Export's


def _ask_app(request):
    port, token = READER.split(":")
    with socket.create_connection(("127.0.0.1", int(port)), timeout=5) as s:
        s.settimeout(120)
        s.sendall((json.dumps({"token": token, **request}) + "\n").encode("utf-8"))
        return s.makefile("r", encoding="utf-8").readline().strip()


def read_by_app(exe, spec, split):
    """The spec answered by the app, its files and its result as Cue4Export writes them. False: Cue4Export has to."""
    global READER
    if not READER or split is None or str(exe) != str(CUE) or any(p not in _PLAIN for p in split[1]):
        return False
    cfg = json.loads(split[0])
    try:
        answer = _ask_app({"spec": str(spec), "extra": split[1], "paks": cfg.get("paks"), "usmap": cfg.get("usmap")})
    except (OSError, ValueError) as e:
        answer = f"NO {e}"
        try:   # Cue4Export answers from here on: the app must not still be writing the same files
            _ask_app({"stop": True})
        except (OSError, ValueError):
            pass
        READER = ""
    if answer != "DONE":
        print(f"# app reader: {Path(spec).stem}: {answer[3:] or 'no answer'}", file=sys.stderr, flush=True)
    return answer == "DONE"


_EXPORTER = threading.Lock()   # Cue4Export answers one request at a time, the app several


def run_spec(exe, spec, config, timeout):
    split = split_config(config)
    if not read_by_app(exe, spec, split):
        with _EXPORTER:
            run_exporter(exe, spec, config, timeout, split)


def run_exporter(exe, spec, config, timeout, split):
    if split is None or str(exe) in _no_serve:
        return _kit_run_spec(exe, spec, config, timeout)
    text, extra = split
    s = shared_exporter(exe, text)
    if s is None or (extra and not s["swap"]):   # an older exporter: this mod's own, as before
        return _kit_run_spec(exe, spec, config, timeout)
    key = (str(exe), text)
    if s["extra"] != extra:
        try:
            code, lines = ask(s["server"], "MOUNT " + json.dumps(extra), 120)
        except Exception:
            drop(key)
            raise
        if code:   # the exporter ends after a failed swap: part of the mod may be mounted
            drop(key)
            raise RuntimeError(f"Cue4Export could not mount the mod: {''.join(lines)[-800:]}")
        s["extra"] = extra
    try:
        code, lines = ask(s["server"], spec, timeout)
    except Exception:   # a timeout or an ended exporter: a late DONE must not answer the next request
        drop(key)
        raise
    if code:
        tail = "".join(lines)
        print(f"# {Path(str(exe)).name} exit {code}\n# output: {tail[-1500:]}", file=sys.stderr, flush=True)
        raise RuntimeError(f"{Path(str(exe)).name} exit {code}: {tail[-800:]}")


def close_exporters():
    """The kit's (each mod's own exporters end), and the shared one lets go of the mod's files, which are deleted next:
    MOUNT with no folders. One that does not answer, or a timeout while waiting on one, ends it."""
    if READER:
        try:
            _ask_app({"close": True})
        except (OSError, ValueError) as e:
            print(f"# app reader: close: {e}", file=sys.stderr, flush=True)
    _kit_close_exporters()
    for key, s in list(_SHARED.items()):
        if _ASKING or s["server"][0].poll() is not None:   # a timeout while waiting on one: every shared exporter ends
            drop(key)
            continue
        if not s["extra"]:
            continue
        try:
            if ask(s["server"], "MOUNT []", 60)[0]:
                raise RuntimeError("no unmount")
            s["extra"] = []
        except Exception:
            drop(key)


def close_shared_exporters():
    for t in _WARMING:   # one still starting would be cut off by the run's end and ended by its keeper, not kept
        t.join(120)
    for s in _SHARED.values():
        try:
            s["server"][0].stdin.close()
            s["server"][0].wait(10)
        except Exception:
            s["server"][0].kill()
    _SHARED.clear()


atexit.register(close_shared_exporters)


_NO_VECTORS = set()   # exporters that do not know mode mi_vectors


def export_vectors(work, mis, name, out, config="config.json"):
    """The instances' JSON for mi_vectors: with only their vector parameters when the exporter can write that (mode
    mi_vectors, the same file names), else the full export of an older one."""
    if str(CUE) not in _NO_VECTORS:
        try:
            return export(work, [{"op": "export", "mode": "mi_vectors", "paths": mis}], name=name, out=out, config=config)
        except RuntimeError as e:
            if "unknown mode" not in str(e):
                raise
            _NO_VECTORS.add(str(CUE))
    return export(work, [{"op": "export", "mode": "json", "paths": mis}], name=name, out=out, config=config)


def vanilla_vectors(work, mis):
    """mi_vectors of the game's own copy of these instances, from the per game version cache; the rest exported with only
    the game mounted and cached (an instance the game lacks as missing: a mod's own adds no game colors)."""
    cfg = json.loads((work / "config.json").read_text(encoding="utf-8"))
    usmap = Path(cfg.get("usmap") or "")
    mappings = f"{usmap.name}|{usmap.stat().st_size}|{usmap.stat().st_mtime_ns}" if usmap.is_file() else ""
    # per game version and mappings (others may read an instance differently), a line each: hundreds of small files are slow
    cache = vanilla_dir(work) / "vfx_vectors" / (hashlib.sha1(mappings.encode()).hexdigest()[:12] + ".jsonl")
    known = {}
    for line in cache.read_text(encoding="utf-8", errors="replace").splitlines() if cache.is_file() else ():
        try:
            path, vectors = json.loads(line)
        except ValueError:   # a line cut off by an ended run: that instance is read again
            continue
        known[path] = vectors
    todo = [g for g in mis if g not in known]
    if todo:
        cfg.pop("extra_paks", None)
        (work / "vanilla.json").write_text(json.dumps(cfg), encoding="utf-8")
        found = {}
        for (p, n, i), rgb in mi_vectors(export_vectors(work, todo, "vfx_vanilla", work / "vfx_vanilla", "vanilla.json")).items():
            found.setdefault(p.lower(), []).append([p, n, i, rgb])
        fresh = {g: found.get(g.lower(), []) for g in todo}
        cache.parent.mkdir(parents=True, exist_ok=True)
        with cache.open("a", encoding="utf-8") as f:
            f.write("\n" + "".join(json.dumps(kv) + "\n" for kv in fresh.items()))
        known.update(fresh)
    return {(p, n, i): tuple(rgb) for g in mis for p, n, i, rgb in known[g]}


# Blender's optional kit carries NumPy. The bundled reader uses Pillow's existing filter.
_pillow_outline = outlined


def outlined(frame, px=2):
    """The kit's outline (a dark rim px wide around the figure), its alpha grown by a square max filter in numpy."""
    if not (KIT / "python/Lib/site-packages/numpy").is_dir():
        return _pillow_outline(frame, px)
    import numpy as np
    a = np.asarray(frame.getchannel("A"))
    p = np.pad(a, px)
    rows = np.max([p[i:i + a.shape[0]] for i in range(2 * px + 1)], axis=0)
    grown = np.max([rows[:, i:i + a.shape[1]] for i in range(2 * px + 1)], axis=0)
    rim = Image.new("RGBA", frame.size, OUTLINE + (0,))
    rim.putalpha(Image.fromarray(np.ascontiguousarray(grown)))
    rim.alpha_composite(frame)
    return rim


if os.environ.get("REPAKXTRA_SELF_CHECK") == "1":
    _t = Image.new("RGBA", (40, 30), (0, 0, 0, 0))
    ImageDraw.Draw(_t).rectangle((0, 5, 20, 25), fill=(158, 158, 163, 255))
    _k = Image.new("RGBA", _t.size, OUTLINE + (0,))
    _k.putalpha(_t.getchannel("A").filter(ImageFilter.MaxFilter(5)))
    _k.alpha_composite(_t)
    assert outlined(_t).tobytes() == _k.tobytes(), "the outline matches MaxFilter, edges included"


def link_or_copy(src, dst):
    """Hard-link when on the same filesystem, falling back to byte copy across drives."""
    src, dst = Path(src), Path(dst)
    dst.unlink(missing_ok=True)
    try:
        os.link(src, dst)
    except OSError:
        shutil.copyfile(src, dst)


_PROFILE = os.environ.get("REPAKXTRA_PROFILE") == "1"
_PROF_STAGE = [None, 0.0]


def _prof_log(label, ms):
    if _PROFILE:
        print(f"# profile: {label} {ms:.1f}ms", file=sys.stderr, flush=True)


if _PROFILE:
    _orig_stage = stage

    def stage(name):
        now = time.perf_counter()
        if _PROF_STAGE[0] is not None:
            _prof_log(f"stage:{_PROF_STAGE[0]}", (now - _PROF_STAGE[1]) * 1000.0)
        _PROF_STAGE[0], _PROF_STAGE[1] = name, now
        return _orig_stage(name)


def prefetch_listings(utocs):
    """List uncached mod containers in parallel and flush listings.json once."""
    global _listings
    if _listings is None:
        try:
            _listings = json.loads(LISTINGS.read_text(encoding="utf-8"))
        except (OSError, ValueError):
            _listings = {}
    todo = []
    seen = set()
    for utoc in utocs:
        if not utoc:
            continue
        path = str(Path(utoc).resolve())
        if path in seen:
            continue
        seen.add(path)
        try:
            st = Path(utoc).stat()
        except OSError:
            continue
        key = f"{path}|{st.st_size}|{st.st_mtime_ns}"
        if key not in _listings:
            todo.append((utoc, path, key))
    if not todo:
        return
    t0 = time.perf_counter()
    def _one(item):
        utoc, path, key = item
        r = run([UAT, "list_iostore", utoc], 120)
        return path, key, r.stdout + r.stderr
    results = on_threads(_one, todo, 6)
    drop = {path + "|" for path, _, _ in results}
    _listings = {k: v for k, v in _listings.items() if not any(k.startswith(p) for p in drop)}
    for _, key, text in results:
        _listings[key] = text
    LISTINGS.parent.mkdir(parents=True, exist_ok=True)
    tmp = LISTINGS.with_suffix(".tmp")
    tmp.write_text(json.dumps(_listings), encoding="utf-8")
    os.replace(tmp, LISTINGS)
    _prof_log(f"prefetch_listings({len(todo)})", (time.perf_counter() - t0) * 1000.0)


_keep_image = keep_only


def keep_only(out_dir, key, ext):
    _keep_image(out_dir, key, ext)
    if ext != ".webp" or os.environ.get("REPAKXTRA_DRAW") != "three":
        for tracks in (out_dir / f"{key}.dance", out_dir / f"{key}.dance2"):
            if (tracks / "model.json").is_file():
                shutil.rmtree(tracks, ignore_errors=True)


# Bound decoded audio even for a corrupt duration. The old WebP player uses at most 12 seconds.
def mix_wavs(paths, out, seconds=120 if os.environ.get("REPAKXTRA_DRAW") == "three" else AUDIO_SECONDS):
    """Mix signed 16-bit PCM, duplicating mono and clipping only after all tracks are added."""
    from array import array
    import wave

    mixed, rate = array("i"), None
    for path in paths:
        try:
            with wave.open(str(path)) as w:
                if w.getsampwidth() != 2 or (rate and rate != w.getframerate()):
                    continue
                channels = w.getnchannels()
                samples = array("h", w.readframes(min(w.getnframes(), w.getframerate() * seconds)))
                if len(samples) % channels:
                    continue
                rate = w.getframerate()
        except (OSError, EOFError, wave.Error, ValueError):
            continue
        frames = len(samples) // channels
        if len(mixed) < frames * 2:
            mixed.extend(array("i", [0]) * (frames * 2 - len(mixed)))
        right = int(channels > 1)
        for i in range(frames):
            mixed[2 * i] += samples[channels * i]
            mixed[2 * i + 1] += samples[channels * i + right]
    if not rate:
        return False
    out.parent.mkdir(parents=True, exist_ok=True)
    with wave.open(str(out), "wb") as w:
        w.setnchannels(2)
        w.setsampwidth(2)
        w.setframerate(rate)
        w.writeframes(array("h", (max(-32768, min(32767, x)) for x in mixed)).tobytes())
    return True

def on_threads(fn, items, most=16):
    """fn over items on a few threads, in order (Pillow's filters, resizes and encoders release the lock)."""
    from concurrent.futures import ThreadPoolExecutor
    with ThreadPoolExecutor(max(1, min(most, (os.cpu_count() or 2) - 1))) as pool:
        return list(pool.map(fn, items))


_UAT_SERVE = {}   # "proc": the app's tool in serve mode (kept), "q": its lines; "off": it cannot serve
_UAT_LOCK = threading.Lock()
_TEXTURE_SERVE = {}  # Collecting after a listing is costly in a process that has mounted the game.


def uat_extract(args, timeout=600, *, listing=False):
    """List or extract through the app's tool in serve mode when the app gave one (REPAKXTRA_UAT,
    xtra_uat_cli.rs): it keeps the game's containers loaded between requests, which a one-shot run opens every time (5 to
    9 s of each encrypted mod's unpack). One request at a time. Without it, or on any trouble: the kit's tool, one-shot."""
    tool = os.environ.get("REPAKXTRA_UAT")
    s = _TEXTURE_SERVE if listing else _UAT_SERVE
    if tool and not s.get("off"):
        with _UAT_LOCK:
            try:
                if not s.get("proc") or s["proc"].poll() is not None:
                    if listing:
                        proc = subprocess.Popen([tool, "serve"], stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                                                stderr=subprocess.STDOUT, text=True, encoding="utf-8", errors="replace",
                                                creationflags=NO_WINDOW)
                        if os.environ.get("REPAKXTRA_TIMING"):
                            mod = json.dumps(Path(args[1]).name, ensure_ascii=False)
                            print(f'[uat start] cli action="list_iostore" mod={mod} miss=texture-listing-absent pid={proc.pid}', flush=True)
                    else:
                        proc = kept([tool, "serve"], merge=True)
                    q = queue.Queue()
                    threading.Thread(target=lambda: ([q.put(l) for l in proc.stdout], q.put(None)), daemon=True).start()
                    s["proc"], s["q"] = proc, q
                # A package name can contain a newline and look like an answer.
                token = os.urandom(16).hex() if listing else None
                sent = [*args, "--serve-token", token] if listing else args
                marker = f"@@DONE:{token} " if listing else "@@DONE "
                lines = []
                s["proc"].stdin.write("\x1f".join(str(a) for a in sent) + "\n")
                s["proc"].stdin.flush()
                end = time.time() + timeout
                while True:
                    line = s["q"].get(timeout=max(1, end - time.time()))
                    if line is None or (listing and not line.endswith("\n")):
                        raise EOFError("the tool ended")
                    if line.startswith(marker):
                        code, *log = line[len(marker):].rstrip("\r\n").split("\x1f")
                        if code == "0":
                            if listing:
                                return subprocess.CompletedProcess(args, 0, "".join(lines), "\n".join(log))
                            return
                        raise RuntimeError(line[:300])
                    if listing:
                        if line.startswith("@@DONE ") and "serve runs extract_iostore_legacy only" in line:
                            raise RuntimeError("the tool cannot serve listings")
                        lines.append(line)
            except Exception as e:   # this run goes on one-shot
                print(f"# unpack: the tool's serve mode is off for this run ({e})", file=sys.stderr, flush=True)
                if s.get("proc"):
                    stop(s["proc"])
                s.clear()
                s["off"] = True
                if isinstance(e, queue.Empty):   # no answer in time: it may still be writing these files, so no second run on them
                    raise RuntimeError("the tool did not answer an unpack in time") from None
    return run([UAT, *args], timeout)


# The app has already filtered unchanged bundles. The kit's disk listing only checks the .utoc.
if "--texcheck" in sys.argv and "--force" in sys.argv:
    @functools.lru_cache(maxsize=1)
    def listing(utoc):
        if os.environ.get("REPAKXTRA_UAT_SERVE", "").lower() == "off":
            r = run([UAT, "list_iostore", utoc], 120)
        else:
            r = uat_extract(["list_iostore", utoc], 120, listing=True)
        return r.stdout + r.stderr

    _no_textures = json.loads(os.environ.pop("REPAKXTRA_NO_TEXTURES", "{}"))
    _texture_keys = {Path(p): k for p, k in json.loads(os.environ.pop("REPAKXTRA_TEXTURE_KEYS", "{}")).items()}
    if _texture_keys:
        # Only forced texture checks need every copy. Keep the kit's file pairing
        # but prevent its newest-per-name rule from merging jobs before the check.
        _kit_installed = installed

        def mod_key(stem):
            return stem

        def installed(mods_dirs, bare=False):
            return {_texture_keys[entry[1]]: entry for folder in mods_dirs
                    for entry in _kit_installed([folder], bare).values() if entry[1] in _texture_keys}

    _kit_mount, _kit_export = mount, export
    _empty_work = None

    def no_textures(utoc, ucas, pak):
        before = _no_textures.get(str(pak))
        if not before or not utoc or not ucas:
            return False
        # The app listed both indexes. Check the actual kit selection again after any rename or replacement.
        parts = [p.stat() for p in (pak, utoc, ucas)]
        names = listing(utoc)
        return (before == [[p.st_size, p.st_mtime_ns] for p in parts]
                and names and "<unknown:" not in names and not re.search(r"(^|[\\/])t_", names, re.I | re.M))

    def mount(work, cfg, entries):
        global _empty_work
        _empty_work = None
        if len(entries) == 1 and no_textures(*entries[0][1:]):
            _empty_work = work
            return
        return _kit_mount(work, cfg, entries)

    def export(work, steps, **kwargs):
        if work == _empty_work and steps == [{"op": "texcheck"}]:
            work.mkdir(parents=True, exist_ok=True)
            write_atomic(work / "texcheck.result.json", '{"steps":[{"checked":0,"unreadable":[]}]}')
            return
        return _kit_export(work, steps, **kwargs)


def close_uat_serve():
    proc = _TEXTURE_SERVE.get("proc")
    if proc:
        try:
            proc.stdin.close()
            proc.wait(5)
        except Exception:
            stop(proc)
    if _UAT_SERVE.get("proc"):
        try:
            _UAT_SERVE["proc"].stdin.close()   # kept: handed back running, for the next run
        except Exception:
            pass


atexit.register(close_uat_serve)


TOGETHER = [False]   # this mount repacks every mod of the set (repack_dir, mount() through runtime.py)


def repack_dir(entries, utoc, ucas, pak):
    """Where a mod's repacked container is kept. Alone (no encrypted mod in the set): by its own files, as the kit keeps
    it. Repacked with its set (TOGETHER): by its files and every other mod's of the set, which its references resolved
    against."""
    own = signature(utoc, ucas, current_pak(utoc, pak))
    if TOGETHER[0]:
        own += "|set|" + "|".join(sorted(signature(u, c, current_pak(u, p)) for _, u, c, p in entries if u))
    return WORK.parent / "cache" / "repacked" / hashlib.sha1(own.encode()).hexdigest()[:16]


def unpack_ahead(work, cfg, entries):
    """mount()'s unpack of every encrypted mod that is not kept yet, before it runs: mount() then finds each kept. A
    one-shot run loads the game in the tool each time (5 to 9 s), so a loadout's five took 36 s one after another. They
    go through the app's tool kept in serve mode (uat_extract), or without it all at once (16 s for the five).
    With an encrypted mod in a set of several, every mod of the set is unpacked together, in one extract with all of
    them mounted, and each is repacked from its own share of it. One mod's references into another (a mesh swap's hair
    slots pointing at a material only an encrypted mod ships) are written by package hash, and the repacked encrypted mod
    hashes its packages differently from the tool that made the original, so a mod left as shipped lost them: the
    HonnasPhoenix loadout rendered bald (its four hair slots read as no material, 2026-11-13)."""
    (_PLAIN.discard if any(e[1] and obfuscated(e[1]) for e in entries) else _PLAIN.add)(str(work / "paks"))
    if not READER or str(work / "paks") not in _PLAIN:
        warm_exporter(cfg)   # beside the unpack and the mounts, so the first export finds it mounted (1.6 s)
    TOGETHER[0] = len([e for e in entries if e[1]]) > 1 and any(e[1] and obfuscated(e[1]) for e in entries)
    if TOGETHER[0]:
        return unpack_together(work, cfg, entries)
    def kept_at(e):
        return repack_dir(entries, e[1], e[2], e[3])
    todo = [e for e in entries if obfuscated(e[1]) and not (kept_at(e) / (e[0] + ".utoc")).exists()]
    if not todo:
        return
    stage("unpack")
    def one(e):
        stem, utoc = e[0], e[1]
        repacked = kept_at(e)
        legacy, tmp = work / "legacy" / stem, repacked.with_name(repacked.name + ".tmp")
        shutil.rmtree(tmp, ignore_errors=True)
        tmp.mkdir(parents=True)
        uat_extract(["extract_iostore_legacy", cfg["paks"], legacy, "--mod", utoc, "--aes", cfg["aes"]])
        run([UAT, "create_mod_iostore", tmp / stem, legacy, "--usmap", cfg["usmap"]], 600)
        if (tmp / (stem + ".utoc")).exists():   # a failed one is left to mount(), which says why
            shutil.rmtree(repacked, ignore_errors=True)
            tmp.rename(repacked)
    on_threads(one, todo, 6)
    # mount() trims the kept ones to the 20 newest only when it unpacks one itself: here, never this run's own
    mine = {kept_at(e) for e in entries if e[1] and obfuscated(e[1])}
    old = sorted((d for d in (WORK.parent / "cache" / "repacked").iterdir() if d.is_dir() and not d.name.endswith(".tmp") and d not in mine),
                 key=lambda d: d.stat().st_mtime, reverse=True)
    for d in old[max(0, 80 - len(mine)):]:
        shutil.rmtree(d, ignore_errors=True)
    stage("mount")


def unpack_together(work, cfg, entries):
    """unpack_ahead for a set with an encrypted mod: one extract of every mod (all mounted, in their order, so a later
    mod's copy of a package wins as in the game), then each mod's own packages repacked into its kept folder."""
    mods = [e for e in entries if e[1]]
    todo = [e for e in mods if not (repack_dir(entries, e[1], e[2], e[3]) / (e[0] + ".utoc")).exists()]
    if not todo:
        return
    stage("unpack")
    legacy = work / "legacy" / "_set"
    shutil.rmtree(legacy, ignore_errors=True)
    uat_extract(["extract_iostore_legacy", cfg["paks"], legacy, "--mod", *[e[1] for e in mods], "--aes", cfg["aes"]])
    def one(e):
        stem, utoc = e[0], e[1]
        repacked = repack_dir(entries, utoc, e[2], e[3])
        own, tmp = work / "legacy" / stem, repacked.with_name(repacked.name + ".tmp")
        shutil.rmtree(own, ignore_errors=True)
        shutil.rmtree(tmp, ignore_errors=True)
        tmp.mkdir(parents=True)
        # its packages, as its listing names them (Marvel/Content/..., a plugin's Content/...): every file of each
        for rel in {m for m in re.findall(r"(?:\.\./)*(\S+?)\.uasset", listing(utoc))}:
            for f in (legacy / rel).parent.glob((legacy / rel).name + ".*"):
                if f.suffix.lower() in (".uasset", ".uexp", ".ubulk", ".uptnl") or f.name.lower().endswith(".m.ubulk"):
                    (own / rel).parent.mkdir(parents=True, exist_ok=True)
                    shutil.copyfile(f, own / f.relative_to(legacy))
        if not own.exists():
            return   # nothing of its own came out: mount() unpacks it alone, as before
        run([UAT, "create_mod_iostore", tmp / stem, own, "--usmap", cfg["usmap"]], 600)
        if (tmp / (stem + ".utoc")).exists():
            shutil.rmtree(repacked, ignore_errors=True)
            tmp.rename(repacked)
    on_threads(one, todo, 6)
    mine = {repack_dir(entries, e[1], e[2], e[3]) for e in mods}
    old = sorted((d for d in (WORK.parent / "cache" / "repacked").iterdir() if d.is_dir() and not d.name.endswith(".tmp") and d not in mine),
                 key=lambda d: d.stat().st_mtime, reverse=True)
    for d in old[max(0, 80 - len(mine)):]:
        shutil.rmtree(d, ignore_errors=True)
    stage("mount")


def prepare_viewer(a, out_dir):
    """--viewer --prepare (xtra_viewer.rs prepare_mod_viewer): what a 3D view of these mods would mount, unpacked now if
    an encrypted mod in it is not kept yet, the exporter started for any mod (plain ones too), and nothing else. The app asks while a loadout
    page or a mod's details are open, so a click on Rotate in 3D finds both ready: a first view of an encrypted mod took
    20 to 24 s with no helper open, most of it the unpack and the game's mount. Mounts what viewer() mounts, in its
    order, so the kept containers are the ones it looks for."""
    cfg = cue_config()
    wanted = lambda k: not (a.key and k not in a.key) and not (a.only and not re.search(a.only, k, re.I))
    mods = {k: v for k, v in installed(a.mods).items() if wanted(k)}
    jobs = [(a.set, list(mods))] if a.set else [(k, [k]) for k in mods]
    readable = [keys for _, keys in jobs if keys and not any(unreadable(mods[k][1]) for k in keys)]
    if any(not READER or any(obfuscated(mods[k][1]) for k in keys) for keys in readable):
        warm_exporter(cfg)   # plain views too, unless the app reads them: a first Rotate in 3D with no helper open waited 3.6 to 6 s on it
    for key, keys in jobs:
        if not any(obfuscated(mods[k][1]) for k in keys) or any(unreadable(mods[k][1]) for k in keys):
            continue   # nothing to unpack, or nothing that can be read
        mounted = keys
        if a.set:
            plan = plan_set({k: packages(mods[k][1]) for k in keys}, game_meshes(cfg))
            mounted = plan[2] if plan else []
        if not any(obfuscated(mods[k][1]) for k in mounted):
            continue
        work = WORK / ("p_" + re.sub(r"[^\w.+-]", "_", key))
        drop_work(work)
        try:
            unpack_ahead(work, cfg, [mods[k] for k in mounted])
        finally:
            shutil.rmtree(work, ignore_errors=True)
        print(f"VIEWER_PREPARED {key}", flush=True)


def write_webp(frames, path, duration):
    """A looping animated WebP (quality 80, method 2, every frame a key frame as save_webp explains), encoded in chunks on
    threads and joined: 279 frames of 512x724 took one encoder 8.8 s and eleven of them 1.7 s. Every frame decodes to the
    pixels the one encoder gives. The encoder stores an animation's first frame cropped to what is not clear, which
    compresses a little differently, so each later chunk starts one frame early (the frame before it) and that extra
    frame is left out of the join: every frame kept is then a whole-canvas key frame, as in the one encoder's file.
    Anything unexpected in a chunk falls back to the one encoder."""
    import io
    def encode(part, to=None):
        out = to or io.BytesIO()
        part[0].save(out, format="WEBP", save_all=True, append_images=part[1:], duration=duration, loop=0, quality=80, method=2, kmax=1)
        return None if to else out.getvalue()
    def chunks(data):
        at, found = 12, []
        while at + 8 <= len(data):
            end = at + 8 + int.from_bytes(data[at + 4:at + 8], "little")
            end += end - at & 1   # chunks are padded to an even size
            found.append((data[at:at + 4], data[at:end]))
            at = end
        return found
    n = min(16, (os.cpu_count() or 2) - 1, len(frames) // 8)   # one chunk per spare thread: the encoder is all CPU
    try:
        if n < 2:
            raise ValueError("too few frames to split")
        cuts = [i * len(frames) // n for i in range(n + 1)]
        parts = [chunks(d) for d in on_threads(encode, [frames[max(0, a - 1):b] for a, b in zip(cuts, cuts[1:])], n)]
        heads = [bytearray(next(c for f, c in p if f == b"VP8X")) for p in parts]
        for h in heads[1:]:
            heads[0][8] |= h[8]   # the file has alpha when any chunk has
        shown = [[bytearray(c) for f, c in p if f == b"ANMF"] for p in parts]
        for part in shown[1:]:   # the frame each later chunk started early on
            if not part:
                raise ValueError("a chunk is not an animation")
            ms = int.from_bytes(part[0][20:23], "little")   # ANMF: 8 header, X 3, Y 3, W 3, H 3, duration 3, flags 1
            if ms == duration:
                del part[0]
            elif ms > duration:   # equal frames after it were stored as this one picture, shown longer
                part[0][20:23] = (ms - duration).to_bytes(3, "little")
            else:
                raise ValueError("a chunk's first frame has no full duration")
            # what is kept must not lean on that frame: the whole canvas, not blended over what was there
            if not part or part[0][8:14] != bytes(6) or part[0][14:20] != heads[0][12:18] or not part[0][23] & 2:
                raise ValueError("a chunk does not start on a whole frame")
        if not shown[0]:
            raise ValueError("a chunk is not an animation")
        body = bytes(heads[0]) + next(c for f, c in parts[0] if f == b"ANIM") + b"".join(bytes(c) for part in shown for c in part)
        Path(path).write_bytes(b"RIFF" + (len(body) + 4).to_bytes(4, "little") + b"WEBP" + body)
    except (StopIteration, ValueError):
        with open(path, "wb") as f:
            encode(frames, f)
