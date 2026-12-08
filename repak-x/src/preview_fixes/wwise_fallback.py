"""After a game patch the first sound preview reads the game's Wwise event names and banks again (wwise_names). When that
export fails (the run's shared exporter can pass its 300 s on a loaded PC while the same export alone takes 10 s), the
last patch's cache still names an emote mod's sounds. So a failed refresh keeps the cache instead of failing the whole
sound card, and is tried once a run."""
_WWISE_FAILED = []


def wwise_refresh(do_export, events):
    if _WWISE_FAILED and events.exists():   # one failure a run: every later sound mod would wait the timeout again
        return
    try:
        do_export()
    except Exception as e:
        if not events.exists():   # no cache yet: nothing to fall back on
            raise
        _WWISE_FAILED.append(e)
        print(f"# wwise: the game's sound names could not be read again, the cached ones are used: {e}", file=sys.stderr, flush=True)


def _wwise_refresh_check():
    import contextlib
    import io
    import tempfile
    calls = []

    def hung():
        calls.append(1)
        raise RuntimeError("Cue4Export.exe took longer than 300 s")
    # quiet: the app logs the generator's stderr, and this check runs at every start
    with tempfile.TemporaryDirectory() as d, contextlib.redirect_stderr(io.StringIO()):
        events = Path(d) / "events.txt"
        try:
            wwise_refresh(hung, events)
            raise AssertionError("no cache: the failure must stay an error")
        except RuntimeError:
            pass
        events.write_text("x\n", encoding="utf-8")
        wwise_refresh(hung, events)   # a cache: kept, no error
        wwise_refresh(hung, events)   # and not tried again this run
        assert len(calls) == 2, calls
    _WWISE_FAILED.clear()
    ok = []
    with tempfile.TemporaryDirectory() as d:
        wwise_refresh(lambda: ok.append(1), Path(d) / "events.txt")
    assert ok == [1] and not _WWISE_FAILED


_wwise_refresh_check()
