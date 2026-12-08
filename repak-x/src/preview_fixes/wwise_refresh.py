"""After a game patch the first sound preview reads the game's Wwise event names, vanilla banks and English text again
(wwise_names). The run's shared exporter can pass its 300 s on a loaded PC while the same export alone takes 10 s, so a
failed try runs once more in an exporter of its own. Each try writes to a folder of its own, moved over the cache only
when the export worked: a cut-off export never leaves a part-written file that counts as fresh. Both failing is an error
(the mod shows it, nothing is cached), never a card made from the old files, and later sound mods of the run fail at
once instead of waiting the timeout again."""
_WWISE_FAILED = []


def wwise_staged(steps, live, stage):
    """steps writing under stage instead of live (the cache); a step writing outside the cache is a kit this cannot move."""
    moved = lambda p: str(stage / Path(p).relative_to(live))
    return [{**s, **{k: moved(s[k]) for k in ("out", "raw_out") if k in s}} for s in steps]


def wwise_alone(work, steps, out):
    """The export in a Cue4Export run of its own, the game alone (game.json), not the run's shared exporter."""
    spec, result = work / "wwise_alone.json", work / "wwise_alone.result.json"
    spec.write_text(json.dumps({"out": str(out), "overwrite": True, "steps": steps}), encoding="utf-8")
    result.unlink(missing_ok=True)
    run([CUE, spec, work / "game.json"], 300)
    if problems := result_problems(load_result(result)):
        raise RuntimeError("Cue4Export wwise: " + "; ".join(problems)[:1500])


def wwise_export(work, steps):
    if _WWISE_FAILED:
        raise RuntimeError(f"the game's sound names could not be read this run: {_WWISE_FAILED[0]}")
    tries = [lambda s, o: export(work, s, name="wwise", out=o, config="game.json"), lambda s, o: wwise_alone(work, s, o)]
    for n, go in enumerate(tries, 1):
        out = work / f"wwise_try{n}"   # its own folder: a timed-out exporter may still be writing the last one
        shutil.rmtree(out, ignore_errors=True)
        try:
            go(wwise_staged(steps, WWISE, out), out)
            break
        except Exception as e:
            if n == len(tries):
                _WWISE_FAILED.append(e)
                raise
            print(f"# wwise: the run's exporter failed ({e}), trying once in an exporter of its own", file=sys.stderr, flush=True)
    for f in [f for f in out.rglob("*") if f.is_file()]:
        (WWISE / f.relative_to(out)).parent.mkdir(parents=True, exist_ok=True)
        os.replace(f, WWISE / f.relative_to(out))


def _wwise_check():
    """In memory: the exporters are stand-ins and every try fails or writes nothing, so no file is touched."""
    import contextlib
    import io
    g = globals()
    real = g["export"], g["wwise_alone"]
    work, calls = Path("<wwise check>"), []
    steps = [{"op": "files", "match": "e", "out": str(WWISE / "events.txt")}, {"op": "files", "match": "b", "raw_out": str(WWISE)}]

    def fake(ok):
        def go(*a, **k):
            s = a[1]
            calls.append(s)
            assert all(work in Path(x[k]).parents for x in s for k in ("out", "raw_out") if k in x), s   # never the live cache
            if not ok:
                raise RuntimeError("took longer than 300 s")
        return go
    # quiet: the app logs the generator's stderr, and this runs at every start
    with contextlib.redirect_stderr(io.StringIO()):
        try:
            g["export"], g["wwise_alone"] = fake(False), fake(True)   # the shared one stalls, the one of its own works
            wwise_export(work, steps)
            assert len(calls) == 2 and not _WWISE_FAILED, calls
            g["wwise_alone"] = fake(False)   # both fail: an error, remembered for the run
            try:
                wwise_export(work, steps)
                raise AssertionError("a failed refresh must stay an error")
            except RuntimeError as e:
                assert "300 s" in str(e) and len(_WWISE_FAILED) == 1, e
            try:
                wwise_export(work, steps)   # the next sound mod: no third wait
                raise AssertionError("a refresh that failed this run must stay an error")
            except RuntimeError as e:
                assert "this run" in str(e) and len(calls) == 4, (e, calls)
            try:
                wwise_staged([{"out": "C:/elsewhere/x.txt"}], WWISE, work)
                raise AssertionError("an output outside the cache must not be moved")
            except ValueError:
                pass
        finally:
            g["export"], g["wwise_alone"] = real
            _WWISE_FAILED.clear()


_wwise_check()
