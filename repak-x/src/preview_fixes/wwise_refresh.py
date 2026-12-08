"""After a game patch the first sound preview reads the game's Wwise event names, vanilla banks and English text again
(wwise_names). The run's shared exporter can pass its 300 s on a loaded PC while the same export alone takes 10 s, so a
failed try runs once more in an exporter of its own. Each try writes to a new, empty folder of its own, moved over the
cache only when the export worked: a cut-off export never leaves a part-written file that counts as fresh. Both failing
is an error (the mod shows it, a dance too, nothing is cached), never a card made from the old files, and later sound
mods of the run fail at once instead of waiting the timeout again. The cache counts as fresh only with the marker this
code writes last: one an older build wrote straight into the cache (and may have cut off) is read again once, whole."""
import tempfile

WWISE_MARK, WWISE_VERSION = "names.version", "1"
_WWISE_FAILED = []


class WwiseRefreshError(RuntimeError):
    """The game's sound names could not be read: the mod's preview is an error, rendered again on the next run."""


def wwise_trusted():
    """The cache was written whole by this code (its marker): an older build's, or a cut-off publish, is not."""
    try:
        return (WWISE / WWISE_MARK).read_text(encoding="utf-8") == WWISE_VERSION
    except OSError:
        return False


def wwise_staged(steps, live, stage):
    """steps writing under stage instead of live (the cache); a step writing outside the cache is a kit this cannot move."""
    moved = lambda p: str(stage / Path(p).relative_to(live))
    return [{**s, **{k: moved(s[k]) for k in ("out", "raw_out") if k in s}} for s in steps]


def wwise_try_dir(work, n):
    """A new, empty folder for one try's spec, result and files: an exporter an earlier try or run left writing keeps its own."""
    work.mkdir(parents=True, exist_ok=True)
    d = Path(tempfile.mkdtemp(dir=work, prefix=f"wwise_try{n}_"))
    if any(d.iterdir()):
        raise WwiseRefreshError(f"{d} was not empty")
    return d


def wwise_alone(d, steps, config):
    """The export in a Cue4Export run of its own, the game alone (game.json), not the run's shared exporter."""
    spec, result = d / "wwise_alone.json", d / "wwise_alone.result.json"
    spec.write_text(json.dumps({"out": str(d / "out"), "overwrite": True, "steps": steps}), encoding="utf-8")
    run([CUE, spec, config], 300)
    if problems := result_problems(load_result(result)):
        raise RuntimeError("Cue4Export wwise: " + "; ".join(problems)[:1500])


def wwise_publish(out):
    """A try's files over the cache, the marker last. An untrusted cache is emptied first: files an older build may have
    cut off must not stay beside the marker."""
    try:
        if not wwise_trusted() and WWISE.exists():
            shutil.rmtree(WWISE)
        for f in [f for f in out.rglob("*") if f.is_file()]:
            (WWISE / f.relative_to(out)).parent.mkdir(parents=True, exist_ok=True)
            os.replace(f, WWISE / f.relative_to(out))
        (WWISE / WWISE_MARK).write_text(WWISE_VERSION, encoding="utf-8")
    except OSError as e:
        raise WwiseRefreshError(f"the game's sound names could not be saved: {e}") from e


def wwise_game(work, cfg):
    """game.json, the game alone (no extra_paks), the config both tries read."""
    game = (work / "game.json").resolve()
    game.write_text(json.dumps(cfg), encoding="utf-8")
    return game


def wwise_export(work, steps, cfg):
    if _WWISE_FAILED:
        raise WwiseRefreshError(f"the game's sound names could not be read this run: {_WWISE_FAILED[0]}")
    tries = [lambda d, s, game: export(d, s, name="wwise", out=d / "out", config=game), wwise_alone]
    for n, go in enumerate(tries, 1):
        d = None
        try:   # its config and try folder too: a disk that cannot write them is a failed try, never an error a dance swallows
            game = wwise_game(work, cfg)
            d = wwise_try_dir(work, n)
            go(d, wwise_staged(steps, WWISE, d / "out"), game)
        except Exception as e:
            if d:
                shutil.rmtree(d, ignore_errors=True)
            if n == len(tries):
                _WWISE_FAILED.append(e)
                raise WwiseRefreshError(f"the game's sound names could not be read: {e}") from e
            print(f"# wwise: the run's exporter failed ({e}), trying once in an exporter of its own", file=sys.stderr, flush=True)
            continue
        try:
            wwise_publish(d / "out")
        finally:
            shutil.rmtree(d, ignore_errors=True)
        return


def _wwise_check():
    """In memory: the exporters, the config, the try folders and the publish are stand-ins, so no file is touched."""
    import contextlib
    import io
    g = globals()
    real = g["export"], g["wwise_alone"], g["wwise_try_dir"], g["wwise_publish"], g["wwise_game"]
    work, calls, dirs, published = Path("<wwise check>"), [], [], []
    steps = [{"op": "files", "match": "e", "out": str(WWISE / "events.txt")}, {"op": "files", "match": "b", "raw_out": str(WWISE)}]

    def fake(ok):
        def go(d, s, *a, **k):
            calls.append(s)
            assert all(d / "out" in Path(x[k]).parents or Path(x[k]) == d / "out" for x in s for k in ("out", "raw_out") if k in x), s   # never the live cache
            if not ok:
                raise RuntimeError("took longer than 300 s")
        return go
    # quiet: the app logs the generator's stderr, and this runs at every start
    with contextlib.redirect_stderr(io.StringIO()):
        try:
            g["wwise_try_dir"] = lambda w, n: dirs.append(w / f"try{len(dirs)}") or dirs[-1]
            g["wwise_publish"] = published.append
            g["wwise_game"] = lambda w, cfg: w / "game.json"
            g["export"], g["wwise_alone"] = fake(False), fake(True)   # the shared one stalls, the one of its own works
            wwise_export(work, steps, {})
            assert len(calls) == 2 and not _WWISE_FAILED and published == [dirs[1] / "out"], (calls, published)
            assert len(set(dirs)) == 2, dirs   # every try its own new folder
            g["wwise_alone"] = fake(False)   # both fail: an error, remembered for the run, nothing published
            try:
                wwise_export(work, steps, {})
                raise AssertionError("a failed refresh must stay an error")
            except WwiseRefreshError as e:
                assert "300 s" in str(e) and len(_WWISE_FAILED) == 1 and len(published) == 1, e
            try:
                wwise_export(work, steps, {})   # the next sound mod: no third wait
                raise AssertionError("a refresh that failed this run must stay an error")
            except WwiseRefreshError as e:
                assert "this run" in str(e) and len(calls) == 4, (e, calls)
            _WWISE_FAILED.clear()
            g["wwise_try_dir"] = lambda w, n: dirs.append(n) or (_ for _ in ()).throw(PermissionError("mkdtemp: access denied"))
            try:   # no try folder can be made (a full disk, no access): both tries fail, the same error as an export
                wwise_export(work, steps, {})
                raise AssertionError("a try folder that cannot be made must stay a refresh error")
            except WwiseRefreshError as e:
                assert "access denied" in str(e) and len(_WWISE_FAILED) == 1 and dirs[-2:] == [1, 2] and len(calls) == 4, (e, dirs)
            _WWISE_FAILED.clear()
            g["wwise_game"] = lambda w, cfg: (_ for _ in ()).throw(PermissionError("game.json: access denied"))
            try:   # its config cannot be written: the same refresh error, before any try folder or export
                wwise_export(work, steps, {})
                raise AssertionError("a config that cannot be written must stay a refresh error")
            except WwiseRefreshError as e:
                assert "game.json" in str(e) and len(_WWISE_FAILED) == 1 and dirs[-2:] == [1, 2] and len(calls) == 4, (e, dirs)
            try:
                wwise_staged([{"out": "C:/elsewhere/x.txt"}], WWISE, work)
                raise AssertionError("an output outside the cache must not be moved")
            except ValueError:
                pass
        finally:
            g["export"], g["wwise_alone"], g["wwise_try_dir"], g["wwise_publish"], g["wwise_game"] = real
            _WWISE_FAILED.clear()


_wwise_check()
