"""Give the kit's sound renderer a named copy of a PAK with a stripped directory. The app's asset reader takes the game's
key from REPAKXTRA_AES (the environment the app gave this run), never from its command line."""


def sound_pak(work, cfg, pak):
    if REPAK.is_file() and run([REPAK, "list", pak], 120).stdout.strip():
        return pak
    tool = os.environ.get("REPAKXTRA_UAT")
    if not tool:
        raise RuntimeError("This PAK needs the app's asset reader to recover its filenames. Update the app.")
    # The reader's filter is a case-insensitive substring match. List exactly what it will extract.
    filters = [] if REPAK.is_file() else ["--filter", "Marvel/Content/WwiseAudio/"]
    paths = run([tool, "list_pak", pak, "--paths-only", *filters], 120).stdout.splitlines()
    if not paths and not filters:
        return pak
    # The native extractor joins names to its output folder. Refuse paths that could leave it.
    for path in paths:
        parts = path.replace("\\", "/").split("/")
        if any(p in ("", ".", "..") or ":" in p for p in parts):
            raise RuntimeError("This sound PAK contains an unsafe file path.")
    folder = work / "sound-files"
    folder.mkdir(parents=True, exist_ok=True)
    if paths:
        run([tool, "extract_pak", pak, folder, *filters], 120)
    if filters:
        return folder, paths
    named = work / "sound.pak"
    run([REPAK, "pack", folder, named, "--compression", "Zlib"], 120)
    return named
