# UAssetToolRivals patches

repakxtra builds UAssetTool (the in-app `UAssetTool.dll`) from the `UAssetToolRivals`
submodule, upstream's code, with these patches on top. `build.ps1` and `dev.ps1` apply them for the .NET publish and
take them out again (`apply.ps1`), so the submodule itself is never changed or forked. `uassettool-cli.exe` is a small
program of this repo (`uasset_toolkit/uasset_app/src/cli.rs`) that runs the same `UAssetTool.dll` in a process of its own (0044).

| Patch | What it fixes | Measured |
|---|---|---|
| `0001-no-huge-allocations-on-misread-counts.patch` | UAssetAPI reads GPU script data it cannot decode as counts and lengths, then allocates arrays that size (gigabytes) before the read fails and the export falls back to raw bytes. Now a count that cannot fit in the bytes left fails at once, and `ReadBytes` asks only for what is left. Same exports, same JSON. | 89 Niagara files: 65.9 GB to 4.7 GB peak memory, 131 GB to 14 GB allocated, JSON identical |
| `0002-faster-batch-json-and-detect.patch` | `batch_to_json` (only the VFX Updater calls it) writes unindented JSON straight into the file instead of building an indented string first. `detect_type` reads a batch's assets in parallel (as `batch_to_json` does), results in the same order. | 89 Niagara files: 17.2 s to 12.6 s, peak memory 1.9 GB to 0.7 GB, same values |
| `0003-serve-keeps-game-containers-loaded.patch` | `serve`: the command line stays running and takes `extract_iostore_legacy` requests on stdin, keeping the game's 23 containers loaded while their files are unchanged (each request works on its own copy of the index, and no game file stays open between requests). Exits after 90 s idle. `xtra_uat_cli.rs` drives it. | A one-file extract 4.5 s to 0.2 s, a mod extract 5.2 s to 0.9 s, files byte for byte the same |

0004 (one shared JSON contract resolver) and an earlier 0005 (`detect_type` reads headers only) were dropped with the
move to upstream `06be1e6`, which has the same fixes (`342eac5`, `06be1e6`). 0002 now runs upstream's header-only read in
its parallel loop.

`0005-encrypted-output-stays.patch`: upstream `df7bf64` (in `f893e63`) took the `obfuscate` option out of
`create_mod_iostore`, so its output is never encrypted. The install panel's Encrypt option sends it, and would have
installed plain mods without a word. The JSON request takes `obfuscate` again and encrypts the IoStore with the game's
key (upstream's own `IoStoreDeobfuscator.DefaultAesKey`, so the patch adds no copy of it), as before `f893e63`. The
command line's `--obfuscate` stays removed (the app never packs through it).

| `0006-faster-niagara-parse-and-json-members.patch` | Each element of a property array looked its type up again in the USMAP through the array's name and ancestry, which is the lookup the array itself just made: the array now hands its answer to its elements (`Usmap.ArrayHintName/Data`, thread-local, restored around nested arrays). And typed getters and setters for the members every property element carries (`UAssetContractResolver.CreateProperty`), which Newtonsoft otherwise reaches by reflection under NativeAOT. | 89 Niagara files in the app: 11.6 s to 9.6 s, then writing their JSON 33.7 to 25.7 CPU-seconds. JSON and rebuilt assets byte for byte the same |
| `0007-serve-never-answers-from-a-half-loaded-game.patch` | A `serve` load that came back incomplete (a container's name map or the script objects could not be read) was not kept, but still answered the request it was loaded for, and without the script objects every class reads `__ScriptImport_<hash>__`. That request now loads its own, as a one-shot run does. The two reads that failed silently say why on stderr (`xtra_uat_cli.rs` logs them). | Found by review (2026-10-24), not reproduced |

| `0008-extract-can-leave-out-bulk-data.patch` | `extract_iostore_legacy` takes `--no-bulk`: the conversion is told to leave out the bulk data (`.ubulk`, `.uptnl`, `.m.ubulk`), a flag `ZenToLegacyConverter.Convert` already had and nothing set. The `.uasset` and `.uexp` are the same. A read of texture settings needs only those (the game's textures hold 32 GB of pixel data). The command line and `serve` both take it (the library's JSON request does not). An older command line ignores the flag and extracts everything. | 1,000 real textures: 8.8 s to 6.2 s, 1,111 MB to 151 MB, 2,000 of 2,000 `.uasset` and `.uexp` byte for byte the same. 8,000 textures read the same settings as a read with pixel data |

| `0011-cli-to-json-streams-unindented.patch` | The command line's `to_json` writes unindented JSON straight into the file, as `batch_to_json` does since 0002, instead of building an indented string first (a Niagara system's is up to 30 MB). The effect built-ins decode through it, one process per file, several at once. Same values, whitespace only. | 16 Niagara files, 8 one after another 8.0 s to 7.0 s, 8 at once 3.5 s to 2.8 s. The three effect built-ins built from it come out byte for byte the same |

`0013-no-chunknames.patch`: upstream `f893e63` stopped writing the companion PAK's `chunknames` entry itself
(`CompanionPakWriter`), which is what this patch used to do. What is left: 0012's stripped-directory recovery also matches
the companion's own `chunknames` and `patched_files` entries, which no game PAK lists, so an older mod that carries them
reads unless it also carries its own loose files that no game PAK has (0012's existing limit).

`0014-malformed-files-fail-safely.patch`: a crafted or damaged mod file fails with an error instead of writing outside the
output folder, closing the app, freezing it, or eating memory. Every pak and IoStore extract (the library's `extract_pak_all`,
`extract_iostore`, `extract_iostore_legacy`, and the command line's pak and legacy extracts) resolves each output path and
refuses one outside the folder (`InsideOutput`): a rooted name, `//host/share`, a drive letter, or `..`. A root-level pak file
(`/chunknames`, UE's root directory is `/`) drops that one slash. `BuildFilePaths` walks the .utoc directory index as a loop
that takes each directory and file once (a directory that was its own child overflowed the stack, a sibling or file loop
never returned), builds a path only when it reaches its directory, and refuses a directory or file path over 1,024 characters before building it. A plain
container's loop is an error. More than 255 compression method names, or a short read of one, is an error (a count of
0xFFFFFFFF spun for ever). A pak entry may not claim more blocks than the file can hold, and each encoded entry offset is
decoded once however many names share it. `cargo test -p uasset_app --test malformed_files` runs the fixtures: 1,500 names on
one entry went from 1,610 MB to 17 MB, the six .utoc cases from a crash or a hang to an error in under 0.1 s, and 528 real
mod files list byte for byte the same.

Patches stack: each applies on top of the ones before it, in name order.

`0012-read-stripped-pak-directories.patch` recovers a mod's missing filename directory by matching its V11 path hashes
against the installed game's PAK filenames. It resolves mount points before hashing and refuses unresolved names instead
of reporting an empty mod. Normal directory indexes and empty companion PAKs keep their existing behavior.
Run `python scripts/check-stripped-pak.py --tool <built UAssetTool.exe>` for synthetic listing and extraction checks.

`0010-encrypt-existing-iostore.patch` adds `encrypt_iostore` and `encrypt_pak` JSON actions. They write to separate staging
paths, preserve container identity and chunk payloads, and reopen the encrypted output to verify every payload. Empty
companion PAKs are valid. Signed, multipart and memory-mapped containers are refused. The app supplies the selected
on/off companion explicitly, so encrypting a VFX-updated disabled mod does not lose its PAK. Originals are backed up and
disabled before the app publishes the verified bundle. `scripts/check-encryption-roundtrip.py` checks temporary copies
through the native library; run its Python host beside `oo2core_9_win64.dll`.

`0020-decrypt-iostore.patch` adds a `decrypt_iostore` JSON action, the reverse of 0010's `encrypt_iostore`: the same chunks,
container id, mount point, version and block size, the file list written in plain text, nothing encrypted. Season 11's file
check reports a mod whose file list it cannot read, and Project Galacta skips it. The game's key comes with the request (the
app holds it), so the source gains no copy of it. A container without a readable file list, or with a file its list does not
name, is refused, as are signed, multi-part, and memory-mapped ones. The output is read back with no key: it must not be
encrypted, and its chunk ids, file names, and every chunk's bytes must match. Four real mods decrypted (467, 4, 2, and 3
files, one without the Indexed flag), each listing every file afterwards.

`0021-moved-classes-and-unnamed-imports.patch`: Season 11 (game build 4042190) moved the class
`AnimNotifyState_SetComponentsInActorVisible` from `/Script/Marvel` to `/Script/MarvelAnimNotify`. An emote montage made
before it imports the hash of the old path, which the game no longer has. The extract wrote that import as a
`__ScriptImport_<hash>__` placeholder, and packing it again wrote a null import, so the updated mod's export had no class
and the game crashed loading it. Three changes. `ScriptObjectsDatabase.GetMoved` finds the one current script object whose
path hashes to a missing index once another script package's name stands in for its own (kept per index, about 0.6 s for
the first ask of each), and the extract reads the import at that place. Packing writes a `__ScriptImport_<hash>__` import
back as that hash instead of null. `list_iostore --types --class-marks` adds `!damaged` after the class of a package with
an export that has no class, and `!moved` after one that imports a class the game moved (`xtra_uat_cli.rs` reads both).
Checked on one dance emote (2026-11-14): its original lists `!moved` on both montages and extracts with the class
under `/Script/MarvelAnimNotify`, the copy an earlier update made lists `!damaged`, and the rebuilt mod lists neither, with
that export read whole like the game's own. The game's Character, VFX, and UI containers (312,027 packages) list no mark.

`0022-several-mappings-stay-parsed.patch`: 0018 kept one parsed mappings file. An update reads a mod with an older game
build's mappings and writes it with today's, in turn, so each switch parsed a file again (about 0.8 s, twice a mod). Up to
three stay parsed now, the least recently used one going first, all let go 60 s after the last use as before. Each call
still gets its own copy.

`0025-collect-when-done-memory.patch`: a `collect` action (library only) that lets 0022's parsed mappings go, compacts the
heap, and gives it back to Windows. The app asks for it when its checks end: the server collector keeps the heap it grew to
until its next collection, and with no work left there is none. Nothing about a read or a write changes, so a
`-memory.patch` is in no cache's key (`apply.ps1` Get-UatReadId, `build_xtra.rs`). After a full scan of 357 mods the app
kept 2,363 MB. With the collection alone 1,531 MB, with the mappings let go and the app's own heap given back too 332 MB.
The same results, in 830 s instead of 869 s.

## Refreshing a patch

When `build.ps1` says a patch no longer applies (the submodule moved to a newer upstream commit). `git apply --3way`
alone fails here ("lacks the necessary blob"): a patch's base is the old pin plus the patches before it, which no commit
holds. So rebuild that base as commits and let git rebase do the three-way merges:

1. In `UAssetToolRivals`, on a temporary branch from the old pin, apply each patch in name order and commit it with the
   patch's file name as the message.
2. `git rebase --onto <new pin> <old pin> <that branch>`. Fix each conflict in the submodule's files, then
   `git rebase --continue`.
3. For each rebased commit whose old patch no longer applies on the commit before it, write the patch again:
   `git diff <commit>~1 <commit> > ..\uassettool-patches\<name>.patch`. Leave the others as they are.
4. Check the whole stack on a clean new pin (apply every patch in order), then switch the submodule back to the pin and
   delete the temporary branches. `sync-upstream.ps1` runs `Test-UatBuild` (apply.ps1), which applies every patch and
   builds both tools before it pushes.

## The command line's build flags

`build.ps1` and `dev.ps1` compile the command line (`UAssetTool.csproj`, upstream's normal-.NET project) ahead of time
with `-p:PublishAot=true -p:TrimMode=partial`. Without `TrimMode=partial` the trimmer strips the field metadata of
UAssetAPI's `Export`, which `ConvertToChildExport` copies by reflection: every export loaded without parsing (packing
loads them that way) comes back with a null `ClassIndex`, and `create_mod_iostore` failed on every asset ("Object
reference not set"). Extracts never take that path, so the app's use of the command line was never affected. With the
flag, on 467 Niagara and material assets: packing works (1.1 s, every unpacked file the same as the preview kit's own
UAssetTool's output), extracts are byte for byte the same as before, and `serve` matches one-shot runs.

`0015-pak-readers-take-the-key-from-the-environment.patch`: the command line's `list_pak` and `extract_pak` take the game's
key from `REPAKXTRA_AES` when no `--aes` is given. The app's preview fixes (`preview_fixes\sound_pak.py`) run inside the
generator, which the app starts with that variable, so the key no longer shows on a helper's command line, where any
process and the kit's logs could read it. An `--aes` on the command line still wins.

`0016-oodle-loads-only-known-builds.patch`: the Oodle library loads only when its SHA-256 is one of three known builds (go-oodle's
Windows and Linux downloads, and the Windows build FModel and the preview kit ship), each read from the real file on
2026-11-11. A download that does not match is not saved, an unknown file in a search folder is not loaded (the tool
downloads the known one instead), and the download is written to a `.part` file and renamed, so a cut-off write never
leaves a half library under the real name.

`0017-batch-texture-extract-reads-the-mappings-once.patch`: `batch_extract_texture_png` read the USMAP again for every texture (about 0.8 s
and a few hundred MB each), which also kept its parallel run no faster than one at a time. The batch now reads it once and
hands it to each extract, as `batch_to_json` does. The same mappings, so the same files: a KO prompt's 44 textures (31 MP,
BC7) went from 28 to 54 s to 1.4 s, and the 44 PNGs have the same SHA-256 before and after (`xtra_ko.rs` `ko_bench`).

`0018-the-mappings-are-parsed-once-and-copied.patch`: every tool call parsed the USMAP again (about 0.8 s each, four times
in one mod update). `Usmap.Shared` parses the file once, hands each call its own copy of the name, enum, and schema
tables and custom versions (reading an asset adds to the tables and marks versions, so a call never sees what an earlier call learned), lets the parse
go 60 s after its last use, and reads it again when the file changes. A warm mod update went from 22 to 25 s to 19 to
21 s, and every file inside the packed mods is byte identical before and after (967 and 1,059 files, three runs each).

`0019-raw-export-counts-without-json.patch`: a new action, `batch_raw_export_counts`, loads each file as `batch_to_json` does
(the same mappings, the same preload of referenced assets) and answers with how many exports it kept as raw bytes,
one `count<TAB>path` line per file that loads. The app's read-back check before packing (`xtra_mi_layout.rs` `verify`)
asked for the whole JSON of every rebuilt file, 100 MB for a mod's 400 materials, to count the RawExport entries in it.
The check went from 2.0 s to 1.0 s. One difference: a file that loads but whose JSON could not be written used to
count as unreadable, and now counts by its exports. The packed mods are byte identical.

`0026-bones-by-name.patch`: a new action, `batch_bones`, loads each file as `batch_raw_export_counts` does and answers with the
bones by name of each skeletal mesh (and the package of the skeleton it is bound to) and each skeleton in it, one line
each. A file that does not load has none. The mesh check (`xtra_mesh.rs`) compared bone counts with the game's `<mesh>_Skeleton`
in a process per mesh: a prop with a rig of its own, which the mod brings itself, was called May crash for it.

`0027-stale-classes-against-the-game.patch`: `list_iostore --class-marks` with `--game-paks` adds `!stale` to a package with
an export whose class is a script import the game has nowhere (not as it is, not moved), when the game's own copy of the
same package has an export at the same path whose class there loads (a script class it has, or a class in another
package). It is checked before moved (a package with both cannot be repaired by repointing). Only the game's containers
count (pakchunk*, Patch_*, newest patch build first), and none when one of them cannot be opened. Emotes cooked before an update that renamed their Niagara notify classes crashed the game on
play with no badge (Panther Emote Wheel 5 v1, 2026-12-02). Anchored on the game's copy, so the game's own packages that keep
such an import and load get no mark. The game's containers open only for a package with such an import. Measured 2026-12-02: the library's 325 containers gave 28 with 72 stale packages and no other mark
changed. All 72, decoded with today's mappings (Cue4Export), have notify exports with no class that the game's copy decodes
as AnimNotifyState_TimedNiagaraEffectEx or AnimNotify_PlayNiagaraEffectEx. The game's own pakchunkCharacter, pakchunk0, and
both patch containers listed as a mod (449,412 packages) gave none. A cut `.ucas` or no game folder gives no mark. A
marked container's listing takes about 5 s more (it opens the game's tables), the rest the same.

`0028-moved-classes-are-kept.patch`: the search for a class the game moved (0021) takes about 20 CPU seconds for each missing
index, and each listing is a process of its own, so a scan made the same few searches again and again. Its answers, a miss
too, are kept in the file the environment variable `UASSETTOOL_MOVED` names (`xtra_uat_cli.rs` `tool`), keyed by the SHA-256 of the
script objects and of the tool's own file (its size and time: a new build of the tool searches again, never by a container's size or time) and closed by the SHA-256 of the file itself: another game's file, or one that is
cut short or changed, is no file. A class found is hashed once more at its place before it is used. Without the variable the tool
searches as before.

`0029-unsure-stale-check.patch`: a stale check (0027) that could not be made, because one of the game's containers could not be opened or
the game's copy could not be read, goes on as before and says so: `!moved-unsure` where it then finds a moved class, `!unsure` where it
finds nothing. Before, it said `!moved` or nothing, and that listing was kept, so a mod without animations could be offered an update that
cannot repair it. `xtra_uat_cli.rs` `named` keeps no listing with either mark, an emote counts `!moved-unsure` as moved (its badge as
before), a mod without animations gets no marks from it, and the Mod Updater stops on it with Try again (`pipeline.ts`).

`0030-serve-lists-too.patch`: `serve` takes `list_iostore` requests too: the listing's lines go to stdout before the done line
(the listing flushes its own writer before it returns), so the app reads them as a one-shot run's output. A listing keeps the game's
script objects parsed once for the very same bytes (SHA-256), read every time. A process start and the game's class names
were most of a mod's listing: 30 sample mods took 6.1 s one process each and 0.5 s in one, with the same lines (2026-12-02).
`xtra_uat_cli.rs` `list_served` keeps up to three listing servers, never the extracts' one, and runs one-shot when one cannot list.

`0031-a-listing-server-ends-without-its-decompressor.patch`: `OodleCompression.LoadFailed` (loading was tried and failed, read without trying
to load it), and a `serve` process ends itself after answering a listing once it is true: a decompressor that failed to load is remembered for the
process, so a listing server would otherwise go on without it (an older uncompressed copy of the class names could even hide that). Its done
line then ends in "@@ENDS", so `list_served` never keeps it for the next listing. The next listing starts a fresh one, as a one-shot run would.

`0032-parallel-block-compression-packaging.patch`: `IoStoreWriter` compresses a chunk's 128 KiB blocks side by side (Oodle Kraken
Normal, each block on its own as before), four blocks per worker at a time so a large chunk never holds all its compressed blocks at once,
and writes them in the same order, so a `.pak` or folder mod installs with the same compressed bytes. Encryption is unchanged. Checked 2026-12-10 on five real mods (mesh, VFX materials, material swap, texture, and audio): every chunk's data
and stored blocks, every path, and the container header entries equal the build without it, plain and encrypted (decrypted first). The pack
request alone, 5 alternating runs per side on a 12-thread desktop that was also running other builds, median: mesh 866 to 447 ms, material
swap 850 to 547 ms, texture 4413 to 2801 ms, the VFX and audio mods the same (their chunks are mostly one block). Packaging only, so it is
left out of the read id and the scan cache stamps.

`0033-preview-compression.patch` adds `ensure_oodle` to the asset tool. It uses the same checked
download as the game reader when the compression library is missing. The app checks the file hash
again before handing its path to the preview reader.

`0035-vfx-package-names-packaging.patch` adds `repair_package_names`: a mod package named as one name ("SK_1026_1026001",
number 0) gets the game's base name and number ("SK_1026", 1026002), which read as the same text but are another name to the
game. When the mod's name map lacks the base name, the game's entry (hash, length, and text) is added at the end of the
map and every header offset after it moves by the growth, padded to 8 bytes. The repaired header is read back and must keep
every old name in place and spell the game's name. Export data offsets count from the header's end, so they stay as they are.
Tested by `uasset_toolkit/uasset_app/tests/package_names.rs` on synthetic containers (`cargo test -p uasset_app --test package_names`).

`0043-imported-package-numbers-packaging.patch`: the packer writes an imported package as a base name and a number, as the game does
("MVP_1014001301" is "MVP" with 1014001302). Before, it wrote the whole text with number 0, which reads the same and is another name to the
game (0035 repairs the same thing in a package's own name). Checked 2026-12-25: read back from a built container, every import equals the
staged file's. Packaging only, so it is left out of the read id and the scan cache stamps.

`0044-command-line-in-the-library-packaging.patch` adds the export `uat_main` to the library: the command line's own `Main` with
its arguments as UTF-8, returning its exit code. `uassettool-cli.exe` used to be a second full build of the same source (32 MB).
It is now a small launcher that loads the `UAssetTool.dll` beside it and calls this export, still in a process of its own, so a
crash, a stop, or a hang in it never reaches the app. The kept class searches (0028) are keyed on the library, which holds the
code, not on the launcher. How files are read did not change, so it is left out of the read id.
The library is published with `-p:FullRuntimeName=Runtime.ServerGC`, which holds both of .NET's collectors: the app keeps the
workstation one, and `cli.rs` asks for the server one the old program had (without it an extract took 0.5 to 0.6 s longer).

`0045-mod-files-stay-free-memory.patch`: the library reads a mod's `.pak`, `.utoc`, and `.ucas` and still lets others rename or delete them
(it runs inside the app, which renames a mod's files itself), and a `.pak` it cannot read is closed at once. Before, such a file
stayed open until .NET's next collection, so the mod could not be renamed, switched, or deleted. Tested by
`uasset_toolkit/uasset_app/tests/open_files.rs` (`cargo test -p uasset_app --test open_files`, needs a built library). How files are
read did not change, so it is left out of the read id.
