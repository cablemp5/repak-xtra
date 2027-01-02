<p align="center">
  <img src=".github/banner.svg" alt="repakxtra" width="560">
</p>

<p align="center">
  <a href="https://github.com/cablemp5/repak-xtra/releases"><img src="https://img.shields.io/github/v/release/cablemp5/repak-xtra?include_prereleases&sort=semver&style=flat-square&color=111111&label=release" alt="Release"></a>
  <a href="https://github.com/cablemp5/repak-xtra/releases"><img src="https://img.shields.io/endpoint?url=https%3A%2F%2Fraw.githubusercontent.com%2Fcablemp5%2Frepak-xtra%2Fbadges%2Fdownloads.json&style=flat-square" alt="Users, estimated from downloads without updates"></a>
  <img src="https://img.shields.io/badge/platform-Windows-111111?style=flat-square" alt="Windows">
  <a href="LICENSE"><img src="https://img.shields.io/badge/license-GPL--3.0-111111?style=flat-square" alt="GPL-3.0 license"></a>
  <a href="https://github.com/X-zant/Repak-X"><img src="https://img.shields.io/badge/built%20on-Repak%20X-111111?style=flat-square" alt="Built on Repak X"></a>
</p>

<p align="center">
  <b>A Marvel Rivals mod manager with loadouts, rendered previews, and a mod updater for game patches.</b><br>
  <a href="https://cablemp5.github.io/repak-xtra/download.html">Download</a> ·
  <a href="https://cablemp5.github.io/repak-xtra/">Website</a> ·
  <a href="https://cablemp5.github.io/repak-xtra/how-to.html">How-to guides</a> ·
  <a href="https://cablemp5.github.io/repak-xtra/#faq">FAQ</a> ·
  <a href="https://discord.gg/C7geHdWBP5">Discord</a>
</p>

<img src=".github/screenshots/loadouts.png" alt="The Loadouts screen with loadouts sorted into Panther Looks, Other Heroes, and More Looks" width="100%">

repakxtra is a fork of **[Repak X](https://github.com/X-zant/Repak-X)** by **Xzant** (backend, founder) and **Saturn**
(frontend), with thanks to **Trumank**, **Krisan Thyme**, **Natimerry**, **amMatt**, and the **Marvel Rivals Modding
Server**. Installing, conflict checks, the Asset Explorer, and the rest of the core are Repak X's work. Please support
the original project.

> [!NOTE]
> repakxtra is unofficial. It is not made by the Repak X team, and not affiliated with NetEase or Marvel.

## Install

You need Windows 10 or 11 and Marvel Rivals.

1. [Download repakxtra](https://cablemp5.github.io/repak-xtra/download.html). The download starts by itself. You can also get the
   file ending in `-windows-setup.exe` from the [newest release](https://github.com/cablemp5/repak-xtra/releases/latest).
2. Close Marvel Rivals and run the setup. If Windows says "Windows protected your PC", click **More info**, then **Run anyway**.
3. In repakxtra, click **Continue**, then **Set up mods**. It finds the game and installs what mods need.

The [installation guide](https://cablemp5.github.io/repak-xtra/xtra-install.html) shows each screen. Close the game
before you install, switch, or delete mods.

## What it does

- **[Loadouts](https://cablemp5.github.io/repak-xtra/how-to.html#first-mod):** group a skin with its effects and sounds
  behind one switch, sort loadouts into collections, and pin one to `Ctrl+1` to `Ctrl+9`.
- **[Smart loadouts](https://cablemp5.github.io/repak-xtra/how-to.html#smart-loadouts):** sorts the mods you already
  have into loadouts by look.
- **[Previews](https://cablemp5.github.io/repak-xtra/how-to.html#previews):** preview every mod before you play, watch
  emotes as short clips with sound, and turn the hero around in [3D](https://cablemp5.github.io/repak-xtra/how-to.html#rotate-3d).
- **[Mod Updater](https://cablemp5.github.io/repak-xtra/how-to.html#mod-updater):** rebuilds VFX, material, UI, emote,
  and KO prompt mods on the new game files after a patch, and keeps their names and loadouts. A new mod that needs it is
  updated right after you install it. The website has [update times next to Repak X](https://cablemp5.github.io/repak-xtra/#compare).
- **[Conflicts and crashes](https://cablemp5.github.io/repak-xtra/how-to.html#conflicts):** finds mods that change the
  same files, explains the likely cause of a crash, and narrows a crash down to one mod.
- **[Sound Editor](https://cablemp5.github.io/repak-xtra/how-to.html#sound-editor):** replaces hit, kill, announcer, and
  ult voice sounds with your own files, trims them, sets their volume, and installs them as one mod.
- **[KO Editor](https://cablemp5.github.io/repak-xtra/how-to.html#ko-editor):** recolors a hero's KO prompt and installs
  it as a mod.
- **[Stretched resolution](https://cablemp5.github.io/repak-xtra/how-to.html#stretched-resolution) (experimental):**
  plays Rivals at 16:10 or 4:3, stretched to fill your screen, and puts your desktop back when you close the game.
- **Game tweaks:** skip the startup logos, show ATTACK or DEFEND as your objective, and keep modded skins in their real
  colors in MVP scenes. Each has a switch in **Settings > In-game**.
- **[Mod setup](https://cablemp5.github.io/repak-xtra/how-to.html#mod-setup):** says whether your mods will load and
  which part to fix when they will not.
- **Library:** filter by hero and type, find a hero's mods by typing the hero's name, search with typos or words in any
  order, and get deleted mods back for 7 days.
  **Backups** in Mod setup bring back mods, loadouts, tags, and most settings that go missing.

Press `F1` in the app for every keyboard shortcut.

## Help

The [FAQ](https://cablemp5.github.io/repak-xtra/#faq) answers the common questions. For a bug, update first, then
click **Copy troubleshooting report** in **Setup** and paste it on [Discord](https://discord.gg/C7geHdWBP5) with what happened.
The report leaves out your folder paths and user name.

## Building from source

**Requirements (Windows):** Git, [rustup](https://rustup.rs/) (`rust-toolchain.toml` picks the stable toolchain and the MSVC target), [Node.js](https://nodejs.org/) 22, the [.NET 8 SDK](https://dotnet.microsoft.com/download/dotnet/8.0), and Visual Studio Build Tools with the C++ workload (the MSVC linker). Git LFS is not needed: no file in the repo is stored with it.

Clone with submodules (the asset tool lives in `UAssetToolRivals`):

```powershell
git clone --recurse-submodules https://github.com/cablemp5/repak-xtra.git
cd repak-xtra
```

Build:

```powershell
# Live dev copy: the real app from the folder as it is, interface edits reloading on save (the first start compiles a debug build)
.\dev.ps1

# Builds the folder as it is, uncommitted edits included, into dist\Repak-X-Test\repakxtra.exe
.\build.ps1 -Test

# The same, plus its installer: dist\repakxtra-test-setup.exe (installs as "repakxtra test", beside a release copy)
.\build.ps1 -Test -Installer

# A release: only from a clean main whose check passed on GitHub. Builds the locked versions into
# dist\repak-xtra-standard-v<version>-windows.zip and its installer (-windows-setup.exe, checked file by file against
# what the zip ships, with 7-Zip), and copies the gh command that publishes both
.\build.ps1 -Release
```

There is no plain stable build: an installed copy updates itself from the releases (**Settings > General > App updates**).

> [!NOTE]
> The app runs one copy at a time and both builds share `%APPDATA%\repakxtra`: close the stable repakxtra before opening the test one.

<details>
<summary>What <code>build.ps1</code> runs</summary>

```powershell
dotnet publish UAssetToolRivals/src/UAssetTool/UAssetToolNative.csproj -c Release -r win-x64 -p:DebugType=none -p:DebugSymbols=false -o target/uassettool
cd repak-x
npm install
npm run build
cd ..
cargo build --profile testcopy --target x86_64-pc-windows-msvc --features custom-protocol
```

It then copies `REPAK-X.exe` as `repakxtra.exe`, with the asset tool and `data\character_data.json`, into the output folder.
A test build skips the `dotnet publish` steps when tools built from the same source are kept in `target\uassettool-<id>-<publish>\`.
`-Release` uses `npm ci`, fresh tools, and `cargo build --release --locked` instead, so it builds exactly the versions CI tested (`-Installer` also builds on `release`).
</details>

### Checks

Pull requests into `main` must pass **Typecheck, build and test** (`.github/workflows/checks.yml`). Run the same locally:

```powershell
cd repak-x
npm ci
npx tsc --noEmit -p .
npm run test:unit   # the interface's self-checks
npm run test:release-notes
npm run build
cd ..
cargo test --locked -p repak-x --bin REPAK-X
cargo test --locked -p uasset_app --lib
```

### Browser preview

```powershell
cd repak-x
npm run dev
```

This serves the interface in a normal browser with a mock backend (`src/dev/mockBackend.ts`) instead of the Rust one, so what it shows is fake data.

## Credits

- **[Repak X](https://github.com/X-zant/Repak-X)** by Xzant and Saturn, and everyone credited in its Credits panel.
- **Ultimate ASI Loader** by [ThirteenAG](https://github.com/ThirteenAG/Ultimate-ASI-Loader) (MIT), and the **UTOC Signature Bypass (Performance DLC Compatible)** from [Nexus Mods](https://www.nexusmods.com/marvelrivals/mods/14652).
- **[Project Galacta](https://github.com/0xSaturno/ProjectGalacta)** by 0xSaturno.
- [cuelume](https://cuelume-site.pages.dev/) sounds, [transitions.dev](https://transitions.dev/) motion recipes, [Geist](https://vercel.com/font) and [Lucide](https://lucide.dev/) icons.

## License

GPL-3.0, the same as Repak X. See [LICENSE](LICENSE).
